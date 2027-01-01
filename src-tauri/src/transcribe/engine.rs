//! Speech → text. Each source (microphone, computer audio) runs through its own voice detector; every
//! utterance it cuts out is transcribed and given a speaker. While someone is still talking the part
//! heard so far is transcribed again and again, so text shows up live.

use super::speakers::Speakers;
use serde::Serialize;
use sherpa_onnx::{
    FastClusteringConfig, OfflineRecognizer, OfflineSpeakerDiarization, OfflineSpeakerDiarizationConfig,
    OfflineSpeakerSegmentationModelConfig, OfflineSpeakerSegmentationPyannoteModelConfig, SileroVadModelConfig, SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig,
    VadModelConfig, VoiceActivityDetector,
};
use std::path::Path;
use std::time::{Duration, Instant};

pub const RATE: usize = 16_000;
/// The voice detector notices speech a little late: keep this much from before.
const PRE_ROLL: usize = RATE / 2;
const MIN_PRINT: usize = RATE * 4 / 10;
/// Utterances from this long can hold two people answering each other without a pause.
const MIN_SPLIT: usize = RATE * 5 / 2;
/// A turn shorter than this stays with its neighbour.
const MIN_TURN: f32 = 0.5;
const LIVE_EVERY: Duration = Duration::from_millis(900);
/// Dictation shows one person's words while they wait for them.
const DICTATION_EVERY: Duration = Duration::from_millis(250);
/// Lines this close in time can be the same words, once from the computer and once through the microphone.
const ECHO_WINDOW: f64 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Mic = 0,
    System = 1,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Line {
    pub id: u64,
    pub speaker: String,
    /// Seconds from the start of the transcript.
    pub at: f64,
    pub text: String,
    /// Still being spoken: text and speaker may change.
    pub live: bool,
    #[serde(skip)]
    pub end: f64,
    #[serde(skip)]
    pub mic: bool,
}

#[derive(Clone, Debug)]
pub enum Update {
    Line(Line),
    Remove(u64),
}

/// Speech → text for one stretch of sound. The string is the language, where the model needs telling.
pub enum Recognizer {
    Large(OfflineRecognizer, String),
    Tiny(tinyasr::Models, String),
}

impl Recognizer {
    pub fn text(&self, samples: &[f32]) -> String {
        match self {
            Recognizer::Large(r, language) => {
                let stream = r.create_stream();
                if !language.is_empty() {
                    stream.set_option("language", language);
                }
                stream.accept_waveform(RATE as i32, samples);
                r.decode(&stream);
                clean(&stream.get_result().map(|r| r.text).unwrap_or_default())
            }
            Recognizer::Tiny(m, language) => {
                let Ok(mut t) = tinyasr::Transcription::new(m, language, tinyasr::DEFAULT_BEAM) else { return String::new() };
                t.push(samples);
                t.finish();
                clean(&joined(&t.by_ref().flatten().collect::<Vec<_>>()))
            }
        }
    }
}

/// TinyASR's words as text: some languages are written without spaces.
pub fn joined(words: &[tinyasr::Word]) -> String {
    words.iter().enumerate().fold(String::new(), |t, (i, w)| t + if i == 0 || w.join { "" } else { " " } + &w.text)
}

struct Track {
    vad: VoiceActivityDetector,
    /// Samples taken in so far (16 kHz): this source's clock.
    pos: usize,
    /// The utterance in progress, or just the pre-roll during silence.
    recent: Vec<f32>,
    talking: bool,
    live_id: Option<u64>,
    next_live: Instant,
}

pub struct Engine {
    recognizer: Recognizer,
    live_every: Duration,
    prints: Option<SpeakerEmbeddingExtractor>,
    turns: Option<OfflineSpeakerDiarization>,
    speakers: Speakers,
    tracks: [Track; 2],
    finals: Vec<Line>,
    /// What the computer is saying right now, to spot its echo in the microphone.
    system_live: String,
    next_id: u64,
}

fn track(vad: &Path) -> Result<Track, String> {
    let config = VadModelConfig {
        silero_vad: SileroVadModelConfig {
            model: Some(vad.to_string_lossy().into_owned()),
            threshold: 0.5,
            min_silence_duration: 0.3,
            min_speech_duration: 0.25,
            window_size: 512,
            max_speech_duration: 18.0,
        },
        sample_rate: RATE as i32,
        num_threads: 1,
        ..Default::default()
    };
    let vad = VoiceActivityDetector::create(&config, 60.0).ok_or("The voice detector didn't load")?;
    Ok(Track { vad, pos: 0, recent: vec![], talking: false, live_id: None, next_live: Instant::now() })
}

impl Engine {
    /// For one person: no telling voices apart, and quicker live text.
    pub fn dictation(recognizer: Recognizer, vad: &Path) -> Result<Self, String> {
        Self::build(recognizer, DICTATION_EVERY, vad, None, None)
    }

    pub fn new(recognizer: Recognizer, vad: &Path, voice: &Path, turns: &Path) -> Result<Self, String> {
        let voice = SpeakerEmbeddingExtractorConfig { model: Some(voice.to_string_lossy().into_owned()), num_threads: 2, ..Default::default() };
        let prints = SpeakerEmbeddingExtractor::create(&voice);
        let turns = OfflineSpeakerDiarization::create(&OfflineSpeakerDiarizationConfig {
            segmentation: OfflineSpeakerSegmentationModelConfig {
                pyannote: OfflineSpeakerSegmentationPyannoteModelConfig { model: Some(turns.to_string_lossy().into_owned()), ..Default::default() },
                num_threads: 2,
                ..Default::default()
            },
            embedding: voice,
            clustering: FastClusteringConfig { num_clusters: -1, threshold: 0.6, ..Default::default() },
            min_duration_on: 0.3,
            min_duration_off: 0.3,
        });
        Self::build(recognizer, LIVE_EVERY, vad, prints, turns)
    }

    fn build(
        recognizer: Recognizer,
        live_every: Duration,
        vad: &Path,
        prints: Option<SpeakerEmbeddingExtractor>,
        turns: Option<OfflineSpeakerDiarization>,
    ) -> Result<Self, String> {
        Ok(Self {
            recognizer,
            live_every,
            prints,
            turns,
            speakers: Speakers::default(),
            tracks: [track(vad)?, track(vad)?],
            finals: vec![],
            system_live: String::new(),
            next_id: 1,
        })
    }

    /// Seconds of audio taken in from `source`.
    pub fn clock(&self, source: Source) -> f64 {
        self.tracks[source as usize].pos as f64 / RATE as f64
    }

    pub fn silence(&mut self, source: Source, secs: f64) -> Vec<Update> {
        self.feed(source, &vec![0.0; (secs * RATE as f64) as usize])
    }

    /// Takes 16 kHz mono samples; returns the utterances that ended in them.
    pub fn feed(&mut self, source: Source, samples: &[f32]) -> Vec<Update> {
        let mut out = vec![];
        for chunk in samples.chunks(512 * 8) {
            let t = &mut self.tracks[source as usize];
            t.pos += chunk.len();
            t.recent.extend_from_slice(chunk);
            t.vad.accept_waveform(chunk);
            self.drain(source, &mut out);
            let t = &mut self.tracks[source as usize];
            let was = std::mem::replace(&mut t.talking, t.vad.detected());
            if !t.talking && t.recent.len() > PRE_ROLL {
                t.recent.drain(..t.recent.len() - PRE_ROLL);
            }
            if t.talking && !was {
                t.next_live = Instant::now() + self.live_every;
            }
        }
        out
    }

    /// End of the recording: whatever is still in the detectors becomes final.
    pub fn finish(&mut self) -> Vec<Update> {
        let mut out = vec![];
        for source in [Source::Mic, Source::System] {
            self.tracks[source as usize].vad.flush();
            self.drain(source, &mut out);
            out.extend(self.tracks[source as usize].live_id.take().map(Update::Remove));
        }
        out
    }

    fn drain(&mut self, source: Source, out: &mut Vec<Update>) {
        while let Some(seg) = self.tracks[source as usize].vad.front() {
            let t = &mut self.tracks[source as usize];
            t.vad.pop();
            // keep only what came after this utterance
            let end = seg.start().max(0) as usize + seg.samples().len();
            let keep = t.pos.saturating_sub(end).min(t.recent.len());
            t.recent.drain(..t.recent.len() - keep);
            let mut id = t.live_id.take();
            if source == Source::System {
                self.system_live.clear();
            }
            let start = seg.start().max(0) as f64 / RATE as f64;
            let cuts = self.cuts(seg.samples());
            for w in cuts.windows(2) {
                let update = self.utterance(source, start + w[0] as f64 / RATE as f64, &seg.samples()[w[0]..w[1]], id.take(), out);
                out.extend(update);
            }
        }
    }

    fn utterance(&mut self, source: Source, at: f64, samples: &[f32], live: Option<u64>, out: &mut Vec<Update>) -> Option<Update> {
        let text = self.recognizer.text(samples);
        let secs = samples.len() as f64 / RATE as f64;
        let end = at + secs;
        let mic = source == Source::Mic;
        if text.is_empty() || (mic && self.echo_of_system(at, end, &text)) {
            return live.map(Update::Remove);
        }
        if !mic {
            // the microphone may have finished first with the same words
            let echoes: Vec<u64> = self.finals.iter().filter(|l| l.mic && near(l, at, end) && echoes(&l.text, &text)).map(|l| l.id).collect();
            self.finals.retain(|l| !echoes.contains(&l.id));
            out.extend(echoes.into_iter().map(Update::Remove));
        }
        let print = self.print(samples);
        let speaker = self.speakers.assign(source, print.as_deref(), secs);
        let line = Line { id: live.unwrap_or_else(|| self.id()), speaker, at, text, live: false, end, mic };
        self.finals.push(line.clone());
        if self.finals.len() > 24 {
            self.finals.remove(0);
        }
        Some(Update::Line(line))
    }

    /// Where one speaker takes over from another inside an utterance, with both ends.
    fn cuts(&self, samples: &[f32]) -> Vec<usize> {
        let whole = vec![0, samples.len()];
        let Some(d) = self.turns.as_ref().filter(|_| samples.len() >= MIN_SPLIT) else { return whole };
        let Some(r) = d.process(samples).filter(|r| r.num_speakers() > 1) else { return whole };
        let turns: Vec<_> = r.sort_by_start_time().iter().map(|s| (s.start, s.end, s.speaker)).collect();
        let mut cuts = vec![0];
        cuts.extend(handovers(&turns).into_iter().map(|t| ((t * RATE as f32) as usize).min(samples.len())));
        cuts.push(samples.len());
        cuts
    }

    /// The text so far of whoever is talking, for the sources that are due one.
    pub fn live(&mut self) -> Vec<Update> {
        let mut out = vec![];
        for source in [Source::System, Source::Mic] {
            let t = &self.tracks[source as usize];
            if !t.talking || Instant::now() < t.next_live || t.recent.len() < RATE / 2 {
                continue;
            }
            let began = Instant::now();
            let samples = t.recent.clone();
            let end = t.pos as f64 / RATE as f64;
            let at = end - samples.len() as f64 / RATE as f64;
            let text = self.recognizer.text(&samples);
            let mic = source == Source::Mic;
            let skip = text.is_empty() || (mic && (self.echo_of_system(at, end, &text) || echoes(&text, &self.system_live)));
            if !mic {
                self.system_live = text.clone();
            }
            if !skip {
                let print = self.print(&samples);
                let speaker = self.speakers.guess(source, print.as_deref());
                let id = self.tracks[source as usize].live_id.unwrap_or_else(|| self.id());
                self.tracks[source as usize].live_id = Some(id);
                out.push(Update::Line(Line { id, speaker, at, text, live: true, end, mic }));
            }
            // a slow model must not spend all its time on previews
            self.tracks[source as usize].next_live = Instant::now() + self.live_every.max(began.elapsed() * 3);
        }
        out
    }

    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn echo_of_system(&self, at: f64, end: f64, text: &str) -> bool {
        self.finals.iter().any(|l| !l.mic && near(l, at, end) && echoes(text, &l.text))
    }

    /// The model alone, e.g. to go over everything once more.
    pub fn recognizer(&self) -> &Recognizer {
        &self.recognizer
    }

    /// Ready for the next recording, without loading the model again.
    pub fn into_recognizer(self) -> Recognizer {
        self.recognizer
    }

    fn print(&self, samples: &[f32]) -> Option<Vec<f32>> {
        let x = self.prints.as_ref().filter(|_| samples.len() >= MIN_PRINT)?;
        let stream = x.create_stream()?;
        stream.accept_waveform(RATE as i32, samples);
        stream.input_finished();
        x.is_ready(&stream).then(|| x.compute(&stream)).flatten()
    }
}

/// Times at which the speaker changes, from (start, end, speaker) turns in order. Interjections too
/// short to transcribe on their own don't count.
fn handovers(turns: &[(f32, f32, i32)]) -> Vec<f32> {
    let long: Vec<_> = turns.iter().filter(|(a, b, _)| b - a >= MIN_TURN).collect();
    long.windows(2).filter(|w| w[0].2 != w[1].2).map(|w| (w[0].1 + w[1].0) / 2.0).collect()
}

fn near(l: &Line, at: f64, end: f64) -> bool {
    at < l.end + ECHO_WINDOW && end > l.at - ECHO_WINDOW
}

/// Whisper describes noise as "[Music]" or "(coughs)": not speech, so not a line.
fn clean(text: &str) -> String {
    let t = text.trim();
    let noise = (t.starts_with('[') && t.ends_with(']')) || (t.starts_with('(') && t.ends_with(')'));
    if noise || !t.chars().any(char::is_alphanumeric) { String::new() } else { t.to_string() }
}

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

/// Most of what `heard` says is in `said`.
fn echoes(heard: &str, said: &str) -> bool {
    let (h, mut s) = (words(heard), words(said));
    let hits = h.iter().filter(|w| s.iter().position(|x| x == *w).map(|i| s.swap_remove(i)).is_some()).count();
    !h.is_empty() && hits as f64 >= h.len() as f64 * 0.6
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_echo_is_recognised_even_when_misheard_a_little() {
        assert!(echoes("so the release goes out on friday", "So, the release goes out Friday."));
        assert!(!echoes("I think we should wait", "So, the release goes out Friday."));
        assert!(!echoes("", "anything"));
    }

    #[test]
    fn turns_split_where_the_speaker_changes() {
        assert_eq!(handovers(&[(0.0, 2.0, 0), (2.0, 4.0, 0), (4.5, 6.0, 1), (6.1, 6.3, 0), (6.4, 8.0, 1)]), vec![4.25]);
        assert!(handovers(&[(0.0, 5.0, 0)]).is_empty());
    }

    #[test]
    fn noise_is_not_a_line() {
        assert_eq!(clean(" [Music] "), "");
        assert_eq!(clean("..."), "");
        assert_eq!(clean(" Hello there. "), "Hello there.");
    }

    /// Transcribes a real recording as if it were live:
    /// `LEDGE_MODELS=<dir> LEDGE_WAV=<16 kHz mono wav> cargo test live_engine -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_engine_transcribes_a_file() {
        let dir = std::path::PathBuf::from(std::env::var("LEDGE_MODELS").unwrap());
        let wav = sherpa_onnx::Wave::read(&std::env::var("LEDGE_WAV").unwrap()).unwrap();
        for m in super::super::models::catalog().filter(|m| m.installed(&dir)) {
            let t0 = Instant::now();
            let mut e = Engine::new(m.recognizer(&dir, "").unwrap(), &super::super::models::vad(&dir), &super::super::models::voice(&dir), &super::super::models::turns(&dir)).unwrap();
            println!("== {} loaded in {:?}", m.name, t0.elapsed());
            let (t0, mut lives) = (Instant::now(), 0);
            // what the microphone hears: the same file is an echo, another one is me
            let mic = std::env::var("LEDGE_MIC").ok().map(|f| sherpa_onnx::Wave::read(&f).unwrap().samples().to_vec());
            for (i, chunk) in wav.samples().chunks(1600).enumerate() {
                let mut ups = e.feed(Source::System, chunk);
                if let Some(heard) = mic.as_ref().and_then(|m| m.chunks(1600).nth(i)) {
                    ups.extend(e.feed(Source::Mic, &heard.iter().map(|x| x * 0.3).collect::<Vec<_>>()));
                }
                ups.iter().for_each(|u| println!("{u:?}"));
                lives += e.live().len();
            }
            e.finish().iter().for_each(|u| println!("{u:?}"));
            println!("{:.1}s of audio in {:?}, {lives} live updates", e.clock(Source::System), t0.elapsed());
        }
    }
}
