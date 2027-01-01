//! Live transcription of the computer's sound and the microphone, on this machine only: audio is never
//! stored or sent anywhere. The transcript is written to a Markdown file as it grows, so quitting (or a
//! crash) mid-meeting loses at most the sentence being spoken.

pub mod capture;
pub mod engine;
pub mod models;
mod speakers;
pub mod tiny;

use capture::{Capture, Chunk};
use engine::{Engine, Line, Source, Update, RATE};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Serialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    #[default]
    Idle,
    Loading,
    Live,
    /// Stopped listening; the last words are being transcribed.
    Finishing,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Status {
    phase: Phase,
    /// Seconds since recording began.
    elapsed: f64,
    /// Something is missing but the rest works, e.g. no microphone.
    warnings: Vec<String>,
    error: Option<String>,
    /// The transcript's file, once written.
    file: Option<String>,
}

#[derive(Default)]
struct Session {
    status: Status,
    began: Option<Instant>,
    lines: Vec<Line>,
    title: String,
    model: &'static str,
    stop: bool,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut Session) -> T) -> T {
    f(SESSION.lock().unwrap().get_or_insert_with(Session::default))
}

/// A transcript is being made: don't restart for an update now.
pub fn busy() -> bool {
    with(|s| s.status.phase != Phase::Idle)
}

fn status() -> Status {
    with(|s| Status { elapsed: s.began.map_or(0.0, |b| b.elapsed().as_secs_f64()), ..s.status.clone() })
}

fn tell(app: &AppHandle) {
    let _ = app.emit("transcribe", status());
}

pub fn models_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().app_local_data_dir().map(|d| d.join("models")).map_err(|e| e.to_string())
}

/// The folder chosen in Settings, or Documents.
fn folder(app: &AppHandle, chosen: &str) -> Result<PathBuf, String> {
    if chosen.is_empty() { app.path().document_dir().map_err(|e| e.to_string()) } else { Ok(PathBuf::from(chosen)) }
}

// ---------- commands ----------

#[derive(Serialize)]
pub struct Snapshot {
    status: Status,
    lines: Vec<Line>,
    models: Vec<models::ModelInfo>,
    default_folder: String,
}

#[tauri::command(async)]
pub fn transcribe_state(app: AppHandle) -> Result<Snapshot, String> {
    Ok(Snapshot {
        status: status(),
        lines: with(|s| s.lines.clone()),
        models: models::list(&models_dir(&app)?),
        default_folder: folder(&app, "")?.to_string_lossy().into_owned(),
    })
}

/// `title` is the local date and time, used in the file name (Rust's std has no time zones).
#[tauri::command(async)]
pub fn transcribe_start(app: AppHandle, model: String, language: String, folder: String, title: String) -> Result<(), String> {
    let dir = models_dir(&app)?;
    let pick = models::pick(&dir, &model, &language).ok_or("Download a model first: Settings → Transcribe")?;
    let to = self::folder(&app, &folder)?;
    let title: String = title.chars().filter(|c| c.is_ascii_digit() || " -.".contains(*c)).take(32).collect();
    let started = with(|s| {
        let idle = s.status.phase == Phase::Idle;
        if idle {
            *s = Session { status: Status { phase: Phase::Loading, ..Default::default() }, title, model: pick.name, ..Default::default() };
        }
        idle
    });
    if !started {
        return Ok(());
    }
    tell(&app);
    std::thread::spawn(move || {
        let result = record(&app, pick, &dir, &to);
        if let Err(e) = &result {
            crate::diag::log(&format!("transcribe: {e}"));
        }
        let saved = save(&to, true);
        with(|s| {
            s.status = Status { error: result.err().or(saved.err()), file: s.status.file.take(), ..Default::default() };
            s.began = None;
        });
        tell(&app);
    });
    Ok(())
}

#[tauri::command]
pub fn transcribe_stop(app: AppHandle) {
    with(|s| {
        s.stop = true;
        if s.status.phase == Phase::Live {
            s.status.phase = Phase::Finishing;
        }
    });
    tell(&app);
}

/// Writes the finished transcript again, e.g. to another folder after the first one failed.
#[tauri::command(async)]
pub fn transcribe_save(app: AppHandle, folder: String) -> Result<(), String> {
    if busy() {
        return Err("Still transcribing".into());
    }
    let to = self::folder(&app, &folder)?;
    save(&to, true)?;
    with(|s| s.status.error = None);
    tell(&app);
    Ok(())
}

/// Shows the last transcript in Finder / Explorer.
#[tauri::command(async)]
pub fn transcribe_reveal() -> Result<(), String> {
    let file = with(|s| s.status.file.clone()).ok_or("Nothing saved yet")?;
    let file = Path::new(&file).canonicalize().map_err(|_| "file no longer exists".to_string())?;
    crate::files::show_in_folder(&file)
}

#[tauri::command(async)]
pub fn transcribe_model(app: AppHandle, id: String, action: String) -> Result<(), String> {
    let dir = models_dir(&app)?;
    match action.as_str() {
        "download" => models::download(app.clone(), dir.clone(), &id)?,
        "cancel" => models::cancel(&id),
        "delete" if busy() || crate::dictate::busy() => return Err("End the transcription first".into()),
        "delete" => {
            crate::dictate::release(&id);
            models::delete(&dir, &id)?;
        }
        _ => return Err("unknown action".into()),
    }
    let _ = app.emit("transcribe-models", models::list(&dir));
    Ok(())
}

// ---------- recording ----------

const RETRY: Duration = Duration::from_secs(3);
const AUTOSAVE: Duration = Duration::from_secs(5);
/// How far a source's clock may fall behind before silence fills the gap. Windows sends nothing at
/// all while nothing plays; without this an utterance would never end and times would drift.
const GAP: f64 = 0.7;
/// Seconds of perfect silence, delivered as sound, before we say that computer audio may be blocked.
const SILENT_TAP: f64 = 15.0;
const BLOCKED: &str = "No computer audio yet. If something is playing, allow Ledge under Screen & System Audio Recording (Settings → Privacy)";

/// One source's capture, reopened when the device changes.
pub struct Input {
    source: Source,
    capture: Option<Capture>,
    key: String,
    tried: Instant,
    resampler: Option<(u32, sherpa_onnx::LinearResampler)>,
    heard: bool,
    /// Seconds of nothing but zeros since it opened.
    zeros: f64,
}

impl Input {
    pub fn new(source: Source, tx: &Sender<Chunk>) -> (Self, Result<(), String>) {
        let mut i = Input { source, capture: None, key: String::new(), tried: Instant::now(), resampler: None, heard: false, zeros: 0.0 };
        let r = i.open(tx);
        (i, r)
    }

    fn open(&mut self, tx: &Sender<Chunk>) -> Result<(), String> {
        self.capture = None; // the old one must be gone before a new one opens
        self.key = capture::device_key(self.source);
        self.tried = Instant::now();
        self.zeros = 0.0;
        self.capture = Some(capture::open(self.source, tx.clone())?);
        Ok(())
    }

    /// Stops listening. What was heard until now is still in the channel.
    pub fn close(&mut self) {
        self.capture = None;
    }

    /// Anything but perfect silence so far.
    pub fn heard(&self) -> bool {
        self.heard
    }

    fn follow_device(&mut self, tx: &Sender<Chunk>) {
        if self.tried.elapsed() < RETRY {
            return;
        }
        self.tried = Instant::now();
        if self.capture.is_none() || capture::device_key(self.source) != self.key {
            let r = self.open(tx);
            crate::diag::log(&format!("transcribe: {:?} reopened: {r:?}", self.source));
        }
    }

    pub fn to_16k(&mut self, c: &Chunk) -> Vec<f32> {
        self.heard |= c.samples.iter().any(|s| *s != 0.0);
        self.zeros += c.samples.len() as f64 / c.rate as f64;
        if c.rate as usize == RATE {
            return c.samples.clone();
        }
        if self.resampler.as_ref().is_none_or(|(rate, _)| *rate != c.rate) {
            self.resampler = sherpa_onnx::LinearResampler::create(c.rate as i32, RATE as i32).map(|r| (c.rate, r));
        }
        self.resampler.as_ref().map(|(_, r)| r.resample(&c.samples, false)).unwrap_or_default()
    }
}

fn record(app: &AppHandle, mut pick: models::Pick, dir: &Path, to: &Path) -> Result<(), String> {
    let mic_allowed = crate::permissions::ask_microphone();
    if pick.needs_detector() {
        models::get_detector(dir);
        pick = pick.again(dir);
    }
    let mut engine = Engine::new(pick.open(dir)?, &models::vad(dir), &models::voice(dir), &models::turns(dir))?;
    if with(|s| s.stop) {
        return Ok(());
    }

    let (tx, rx) = channel();
    let (mic, mic_result) = Input::new(Source::Mic, &tx);
    let (system, system_result) = Input::new(Source::System, &tx);
    let mic_result = if mic_allowed { mic_result } else { Err("Ledge isn't allowed to use the microphone. Settings → Privacy".into()) };
    if let (Err(a), Err(b)) = (&mic_result, &system_result) {
        return Err(format!("{a}. {b}"));
    }
    let began = Instant::now();
    with(|s| {
        s.began = Some(began);
        s.status.phase = if s.stop { Phase::Finishing } else { Phase::Live };
        s.status.warnings = [mic_result, system_result].into_iter().filter_map(Result::err).collect();
    });
    crate::diag::log(&format!("transcribe: started with {}", pick.label()));
    tell(app);

    let mut inputs = [mic, system];
    listen(app, &mut engine, &mut inputs, &tx, &rx, began, to);
    inputs.iter_mut().for_each(|i| i.capture = None);
    // what the devices delivered before they closed
    while let Ok(c) = rx.try_recv() {
        let samples = inputs[c.source as usize].to_16k(&c);
        publish(app, engine.feed(c.source, &samples));
    }
    publish(app, engine.finish());
    Ok(())
}

fn listen(app: &AppHandle, engine: &mut Engine, inputs: &mut [Input; 2], tx: &Sender<Chunk>, rx: &Receiver<Chunk>, began: Instant, to: &Path) {
    let mut saved = Instant::now();
    let mut warned = false;
    while !with(|s| s.stop) {
        let mut next = rx.recv_timeout(Duration::from_millis(100));
        while let Ok(c) = next {
            // the chunk's first sample was heard this long after the start
            let start = c.at.duration_since(began).as_secs_f64() - c.samples.len() as f64 / c.rate as f64;
            let behind = start - engine.clock(c.source);
            if behind > GAP {
                publish(app, engine.silence(c.source, behind));
            }
            let samples = inputs[c.source as usize].to_16k(&c);
            publish(app, engine.feed(c.source, &samples));
            next = rx.try_recv().map_err(|_| RecvTimeoutError::Timeout);
        }
        // Everything received is in: a source still behind has sent nothing.
        let now = began.elapsed().as_secs_f64();
        for source in [Source::Mic, Source::System] {
            let behind = now - engine.clock(source);
            if behind > GAP * 2.0 {
                publish(app, engine.silence(source, behind - GAP));
            }
        }
        publish(app, engine.live());
        inputs.iter_mut().for_each(|i| i.follow_device(tx));

        // macOS doesn't say when it blocks computer audio: it delivers zeros. (Nothing playing = nothing
        // delivered.) Reopening picks up a permission given since.
        let system = &mut inputs[1];
        if cfg!(target_os = "macos") && !system.heard && system.zeros > SILENT_TAP {
            let _ = system.open(tx);
            if !warned {
                warned = true;
                with(|s| s.status.warnings.push(BLOCKED.into()));
                tell(app);
            }
        } else if warned && system.heard {
            warned = false;
            with(|s| s.status.warnings.retain(|w| w != BLOCKED));
            tell(app);
        }
        if saved.elapsed() > AUTOSAVE {
            saved = Instant::now();
            if let Err(e) = save(to, false) {
                crate::diag::log(&format!("transcribe: autosave: {e}"));
            }
        }
    }
}

fn publish(app: &AppHandle, updates: Vec<Update>) {
    for u in updates {
        with(|s| match &u {
            Update::Remove(id) => s.lines.retain(|l| l.id != *id),
            Update::Line(l) => {
                s.lines.retain(|x| x.id != l.id);
                let i = s.lines.iter().rposition(|x| x.at <= l.at).map_or(0, |i| i + 1);
                s.lines.insert(i, l.clone());
            }
        });
        let _ = match &u {
            Update::Line(l) => app.emit("transcribe-line", l),
            Update::Remove(id) => app.emit("transcribe-remove", id),
        };
    }
}

// ---------- the file ----------

fn clock(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) }
}

/// Consecutive lines by one speaker become one paragraph.
fn markdown(title: &str, model: &str, lines: &[Line]) -> String {
    let mut out = format!("# Transcript {title}\n\n");
    let end = lines.iter().map(|l| l.end).fold(0.0, f64::max);
    out += &format!("{} · transcribed on this computer with {model}\n", clock(end));
    let mut last = "";
    for l in lines {
        if l.speaker == last {
            out += &format!(" {}", l.text);
        } else {
            out += &format!("\n\n**{}** ({})  \n{}", l.speaker, clock(l.at), l.text);
        }
        last = &l.speaker;
    }
    out + "\n"
}

/// Writes the transcript to its file, picking an unused name the first time. Without `finished`, an
/// unchanged transcript isn't an error. Nothing said = no file.
fn save(to: &Path, finished: bool) -> Result<(), String> {
    let (lines, title, model, file) = with(|s| {
        let lines: Vec<Line> = s.lines.iter().filter(|l| !l.live).cloned().collect();
        (lines, s.title.clone(), s.model, s.status.file.clone())
    });
    if lines.is_empty() {
        return Ok(());
    }
    let text = markdown(&title, model, &lines);
    // a retry after the folder changed starts a new file there
    let path = match file.map(PathBuf::from).filter(|f| f.parent() == Some(to)) {
        Some(f) => f,
        None => {
            fs::create_dir_all(to).map_err(|e| format!("Can't save to {}: {e}", to.display()))?;
            (1..)
                .map(|n| to.join(if n == 1 { format!("Transcript {title}.md") } else { format!("Transcript {title} ({n}).md") }))
                .find(|p| !p.exists())
                .ok_or("no free file name")?
        }
    };
    fs::write(&path, text).map_err(|e| format!("Can't save to {}: {e}", to.display()))?;
    with(|s| s.status.file = Some(path.to_string_lossy().into_owned()));
    if finished {
        crate::diag::log("transcribe: saved");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(speaker: &str, at: f64, text: &str) -> Line {
        Line { id: at as u64, speaker: speaker.into(), at, text: text.into(), live: false, end: at + 2.0, mic: false }
    }

    #[test]
    fn a_transcript_reads_as_a_conversation() {
        let md = markdown("2026-12-30 14.05", "Parakeet v3", &[line("Me", 1.0, "Hi."), line("Me", 4.0, "Can you hear me?"), line("Speaker 1", 3661.0, "Yes.")]);
        assert_eq!(
            md,
            "# Transcript 2026-12-30 14.05\n\n1:01:03 · transcribed on this computer with Parakeet v3\n\n\n**Me** (00:01)  \nHi. Can you hear me?\n\n**Speaker 1** (1:01:01)  \nYes.\n"
        );
    }

    #[test]
    fn saving_never_overwrites_another_transcript() {
        let dir = std::env::temp_dir().join(format!("ledge-transcribe-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        with(|s| *s = Session { title: "t".into(), model: "m", ..Default::default() });
        save(&dir, true).unwrap();
        assert!(!dir.exists(), "nothing said, nothing written");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Transcript t.md"), "older").unwrap();
        with(|s| s.lines = vec![line("Me", 0.0, "one"), Line { live: true, ..line("Me", 3.0, "unfinished") }]);
        save(&dir, false).unwrap();
        with(|s| s.lines.push(line("Me", 5.0, "two")));
        save(&dir, true).unwrap();
        assert_eq!(fs::read_to_string(dir.join("Transcript t.md")).unwrap(), "older");
        let ours = fs::read_to_string(dir.join("Transcript t (2).md")).unwrap();
        assert!(ours.contains("one two") && !ours.contains("unfinished"), "{ours}");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(&dir).unwrap();
        with(|s| *s = Session::default());
    }
}
