//! Hold to talk: while the key is down the microphone is turned into text, shown live on one floating line
//! in the active window; letting go types it where the cursor is, or copies it when there is nowhere to
//! type. Same local models as `transcribe`; the sound is never stored.

mod hold;
mod pill;
mod place;

use crate::transcribe::capture::Chunk;
use crate::transcribe::engine::{joined, Engine, Line, Recognizer, Source, Update, RATE};
use crate::transcribe::{models, models_dir, Input};
use pill::Show;
use place::Placed;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::AppHandle;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    Down,
    Up,
    /// The key turned out to be part of an ordinary shortcut.
    Cancel,
}

#[derive(Clone, Default)]
struct Settings {
    model: String,
    language: String,
}

/// People let go of the key while still finishing the last word.
const TAIL: Duration = Duration::from_millis(200);
/// Seconds of sound, `TAIL` included, below which it was a slip of the finger and not speech.
const SLIP: f64 = 0.5;
/// A key that got stuck must not listen for ever.
const LONGEST: Duration = Duration::from_secs(600);
/// A loaded model takes up to a gigabyte of memory, but makes the next dictation start at once.
const KEEP_MODEL: Duration = Duration::from_secs(600);
/// Up to this much is gone over once more as a whole: sentences cut at pauses lose their context.
const SECOND_LOOK: usize = RATE * 25;

static KEYS: OnceLock<Sender<Key>> = OnceLock::new();
static SETTINGS: Mutex<Option<Settings>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);

/// Someone is dictating: don't restart or delete models now.
pub fn busy() -> bool {
    BUSY.load(Ordering::SeqCst)
}

/// `hold`: a single modifier key to watch ("Fn", "AltRight", …); empty when the key is an ordinary
/// shortcut, which reports through `dictate`, or when there is none.
#[tauri::command(async)] // builds a window, which deadlocks on Windows' main thread
pub fn dictate_configure(app: AppHandle, on: bool, hold: String, model: String, language: String) -> Result<(), String> {
    *SETTINGS.lock().unwrap() = Some(Settings { model, language });
    hold::watch(if on { &hold } else { "" }, |k| send(k));
    if !on {
        return Ok(());
    }
    KEYS.get_or_init(|| {
        let (tx, rx) = channel();
        let app = app.clone();
        std::thread::spawn(move || work(&app, &rx));
        tx
    });
    pill::prepare(&app)
}

/// The shortcut went down or came back up. Not async: the two must arrive in order.
#[tauri::command]
pub fn dictate(down: bool) {
    send(if down { Key::Down } else { Key::Up });
}

fn send(k: Key) {
    if let Some(tx) = KEYS.get() {
        let _ = tx.send(k);
    }
}

struct Loaded {
    id: &'static str,
    language: String,
    recognizer: Recognizer,
    used: Instant,
}

fn work(app: &AppHandle, keys: &Receiver<Key>) {
    let mut kept: Option<Loaded> = None;
    let mut hide_at: Option<Instant> = None;
    loop {
        let wait = hide_at.map_or(Duration::from_secs(30), |t| t.saturating_duration_since(Instant::now()));
        match keys.recv_timeout(wait) {
            Ok(Key::Down) => {
                BUSY.store(true, Ordering::SeqCst);
                let result = dictate_once(app, keys, &mut kept);
                BUSY.store(false, Ordering::SeqCst);
                let (show, stay) = match &result {
                    Ok(None) => (None, 0),
                    Ok(Some((Placed::Typed, _))) => (Some(Show::Done), 350),
                    Ok(Some((Placed::Copied, _))) => (Some(Show::Note("Copied. Paste it anywhere".into())), 1800),
                    Ok(Some((Placed::Both, _))) => (Some(Show::Note("Pasted, and copied in case it didn't land".into())), 1800),
                    Ok(Some((Placed::NotAllowed, _))) => (Some(Show::Note("Copied. Allow Accessibility so Ledge can type it".into())), 4000),
                    Err(e) => (Some(Show::Problem(e.clone())), 3500),
                };
                match &result {
                    Ok(Some((how, secs))) => crate::diag::log(&format!("dictate: {secs:.1}s, {how:?}")), // never the words
                    Err(e) => crate::diag::log(&format!("dictate: {e}")),
                    Ok(None) => {}
                }
                if let Some(s) = show {
                    pill::tell(app, s);
                }
                hide_at = Some(Instant::now() + Duration::from_millis(stay));
            }
            Ok(_) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            Err(_) => {
                if hide_at.take().is_some() {
                    pill::close(app);
                }
                if kept.as_ref().is_some_and(|k| k.used.elapsed() > KEEP_MODEL) {
                    kept = None;
                }
            }
        }
    }
}

/// From key down to the text in place; None = nothing was meant. Also returns how many seconds were heard.
fn dictate_once(app: &AppHandle, keys: &Receiver<Key>, kept: &mut Option<Loaded>) -> Result<Option<(Placed, f64)>, String> {
    let began = Instant::now();
    pill::open(app);
    let Settings { model, language } = SETTINGS.lock().unwrap().clone().unwrap_or_default();
    let dir = models_dir(app)?;
    let m = models::find(&model).filter(|m| m.installed(&dir)).ok_or("Download a speech model first: Settings → Transcribe")?;
    if !crate::permissions::ask_microphone() {
        return Err("Ledge isn't allowed to use the microphone: Settings → Privacy".into());
    }
    // listening starts before the model is there: what is said meanwhile waits in the channel
    let (tx, sound) = channel();
    let (mut mic, opened) = Input::new(Source::Mic, &tx);
    opened?;
    if crate::audio::mic_muted() {
        return Err("Your microphone is muted".into());
    }
    let language = m.language(&language);
    let recognizer = match kept.take().filter(|k| k.id == m.id && k.language == language) {
        Some(k) => k.recognizer,
        None => {
            let t = Instant::now();
            let r = m.recognizer(&dir, &language)?;
            crate::diag::log(&format!("dictate: loaded {} in {:?}", m.id, t.elapsed()));
            r
        }
    };
    let (recognizer, heard) = listen(app, keys, &mut mic, &sound, recognizer, &models::vad(&dir));
    *kept = recognizer.map(|recognizer| Loaded { id: m.id, language, recognizer, used: Instant::now() });
    let Some((text, secs)) = heard? else { return Ok(None) };
    if secs < SLIP && began.elapsed() < Duration::from_secs(2) {
        return Ok(None);
    }
    if text.is_empty() {
        return Err(if mic.heard() { "Didn't catch that" } else { "No sound from the microphone" }.into());
    }
    Ok(Some((place::put(app, &text), secs)))
}

type Heard = Result<Option<(String, f64)>, String>;

fn listen(app: &AppHandle, keys: &Receiver<Key>, mic: &mut Input, sound: &Receiver<Chunk>, recognizer: Recognizer, vad: &Path) -> (Option<Recognizer>, Heard) {
    match recognizer {
        Recognizer::Tiny(models, language) => {
            let heard = tinyasr::Session::new(&models, &language, Default::default()).and_then(|session| {
                let mut s = Streaming { session, done: vec![], open: vec![] };
                hear(app, keys, mic, sound, &mut s)
            });
            (Some(Recognizer::Tiny(models, language)), heard)
        }
        large => match Engine::dictation(large, vad) {
            Ok(engine) => {
                let mut s = InPieces { engine, lines: vec![], all: vec![] };
                let heard = hear(app, keys, mic, sound, &mut s);
                (Some(s.engine.into_recognizer()), heard)
            }
            Err(e) => (None, Err(e)),
        },
    }
}

/// Turns sound into text as it comes in.
trait Speech {
    fn feed(&mut self, samples: &[f32]);
    /// Everything said so far; the end may still change.
    fn so_far(&mut self) -> String;
    fn finish(&mut self) -> String;
}

/// TinyASR writes along by itself.
struct Streaming<'m> {
    session: tinyasr::Session<'m>,
    done: Vec<tinyasr::Word>,
    open: Vec<tinyasr::Word>,
}

impl Streaming<'_> {
    fn take(&mut self, events: Vec<tinyasr::Event>) {
        for e in events {
            match e {
                tinyasr::Event::Commit(words) => self.done.extend(words),
                tinyasr::Event::Replace(words) => self.done = words,
                tinyasr::Event::Partial { open, tail } => self.open = [open, tail].concat(),
                tinyasr::Event::Eou { .. } => {}
            }
        }
    }
}

impl Speech for Streaming<'_> {
    fn feed(&mut self, samples: &[f32]) {
        let events = self.session.push(samples);
        self.take(events);
    }
    fn so_far(&mut self) -> String {
        joined(&[&self.done[..], &self.open[..]].concat())
    }
    fn finish(&mut self) -> String {
        let events = self.session.finish();
        self.take(events);
        joined(&self.done)
    }
}

/// The other models only read finished sound: what was said so far is read again and again.
struct InPieces {
    engine: Engine,
    lines: Vec<Line>,
    all: Vec<f32>,
}

impl InPieces {
    fn take(&mut self, updates: Vec<Update>) {
        for u in updates {
            let (Update::Line(Line { id, .. }) | Update::Remove(id)) = &u;
            self.lines.retain(|l| l.id != *id);
            if let Update::Line(l) = u {
                self.lines.push(l);
            }
        }
    }
    fn text(&self) -> String {
        self.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ")
    }
}

impl Speech for InPieces {
    fn feed(&mut self, samples: &[f32]) {
        self.all.extend_from_slice(samples);
        let updates = self.engine.feed(Source::Mic, samples);
        self.take(updates);
    }
    fn so_far(&mut self) -> String {
        let updates = self.engine.live();
        self.take(updates);
        self.text()
    }
    fn finish(&mut self) -> String {
        let updates = self.engine.finish();
        self.take(updates);
        if self.lines.len() > 1 && self.all.len() <= SECOND_LOOK {
            let whole = self.engine.recognizer().text(&self.all);
            if !whole.is_empty() {
                return whole;
            }
        }
        self.text()
    }
}

fn hear(app: &AppHandle, keys: &Receiver<Key>, mic: &mut Input, sound: &Receiver<Chunk>, speech: &mut dyn Speech) -> Heard {
    let began = Instant::now();
    let (mut shown, mut samples) = (String::new(), 0);
    let mut feed = |mic: &mut Input, c: &Chunk, speech: &mut dyn Speech| {
        let s = mic.to_16k(c);
        samples += s.len();
        pill::level(app, loudness(&s));
        speech.feed(&s);
    };
    let mut until: Option<Instant> = None; // the key is up: listen just a little longer
    loop {
        match keys.try_recv() {
            Ok(Key::Cancel) => return Ok(None),
            Ok(Key::Up) if until.is_none() => {
                until = Some(Instant::now() + TAIL);
                pill::tell(app, Show::Working);
            }
            _ => {}
        }
        if until.is_some_and(|t| Instant::now() >= t) || began.elapsed() > LONGEST {
            break;
        }
        if let Ok(c) = sound.recv_timeout(Duration::from_millis(30)) {
            feed(mic, &c, speech);
            while let Ok(c) = sound.try_recv() {
                feed(mic, &c, speech);
            }
        }
        let text = speech.so_far();
        if text != shown {
            pill::tell(app, Show::Text(text.clone()));
            shown = text;
        }
    }
    mic.close();
    while let Ok(c) = sound.try_recv() {
        feed(mic, &c, speech);
    }
    Ok(Some((speech.finish(), samples as f64 / RATE as f64)))
}

/// 0 (silence) … 1 (loud), for the moving bars.
fn loudness(samples: &[f32]) -> f32 {
    let power = samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32;
    ((10.0 * (power + 1e-9).log10() + 55.0) / 40.0).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_rest_in_silence_and_fill_when_loud() {
        assert_eq!(loudness(&[]), 0.0);
        assert_eq!(loudness(&[0.0; 100]), 0.0);
        assert!(loudness(&[0.02; 100]) > 0.3);
        assert_eq!(loudness(&[0.9; 100]), 1.0);
    }

    /// Dictates a recording to every installed model, as fast as it was spoken:
    /// `LEDGE_MODELS=<dir> LEDGE_WAV=<16 kHz mono wav> cargo test live_dictation -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_dictation_of_a_file() {
        let dir = std::path::PathBuf::from(std::env::var("LEDGE_MODELS").unwrap());
        let wav = sherpa_onnx::Wave::read(&std::env::var("LEDGE_WAV").unwrap()).unwrap();
        let only = std::env::var("LEDGE_ONLY").unwrap_or_default();
        for m in models::catalog().filter(|m| m.installed(&dir) && m.id.contains(&only)) {
            let t = Instant::now();
            let r = m.recognizer(&dir, &m.language("")).unwrap();
            println!("== {} loaded in {:?}", m.id, t.elapsed());
            let play = |s: &mut dyn Speech| {
                let (t, mut first, mut slowest, mut n) = (Instant::now(), None, Duration::ZERO, 0);
                let mut shown = String::new();
                for (i, c) in wav.samples().chunks(1600).enumerate() {
                    std::thread::sleep((t + Duration::from_millis(100 * (i as u64 + 1))).saturating_duration_since(Instant::now()));
                    let step = Instant::now();
                    s.feed(c);
                    let text = s.so_far();
                    slowest = slowest.max(step.elapsed());
                    if text != shown {
                        first.get_or_insert(t.elapsed());
                        n += 1;
                        shown = text;
                    }
                }
                let end = Instant::now();
                println!("live:  {shown}\nfinal: {}\nfirst text {first:?}, {n} updates, slowest step {slowest:?}, finish {:?}", s.finish(), end.elapsed());
            };
            match r {
                Recognizer::Tiny(models, language) => {
                    play(&mut Streaming { session: tinyasr::Session::new(&models, &language, Default::default()).unwrap(), done: vec![], open: vec![] })
                }
                large => play(&mut InPieces { engine: Engine::dictation(large, &models::vad(&dir)).unwrap(), lines: vec![], all: vec![] }),
            }
        }
    }
}
