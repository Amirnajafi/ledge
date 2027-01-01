//! The speech models Ledge offers, and downloading, checking and deleting them. They come from the
//! sherpa-onnx project's GitHub releases and from TinyASR's Hugging Face page; every file must match the
//! checksum pinned here.

use super::engine::Recognizer;
use super::tiny::{Tiny, PACKS};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sherpa_onnx::{OfflineModelConfig, OfflineRecognizerConfig, OfflineTransducerModelConfig, OfflineWhisperModelConfig};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

const BASE: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/";
const TINY_BASE: &str = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/e536ec4abc61625b162a37275b9bdb6b23c1cc5d/models/";

pub enum Kind {
    Parakeet,
    /// File name prefix inside the archive.
    Whisper(&'static str),
    Tiny,
    /// Not for speech: a language model that cleans up dictated text (`dictate/tidy.rs`).
    Writer,
}

pub struct Model {
    pub id: &'static str,
    pub name: &'static str,
    pub maker: &'static str,
    pub about: &'static str,
    pub kind: Kind,
    pub archive: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
    /// For a model that has to be told which of its languages is spoken. Empty = it finds out by itself.
    pub languages: &'static [&'static str],
}

const LARGE: [Model; 5] = [
    Model {
        id: "parakeet-v3",
        name: "Parakeet v3",
        maker: "NVIDIA",
        about: "Best choice for most: very fast, 25 European languages",
        kind: Kind::Parakeet,
        archive: "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2",
        sha256: "45894326b0394a80b928be7f80dad937e94275acd0ebbd8de356c95f4d539f9d",
        bytes: 488_140_948,
        languages: &[],
    },
    Model {
        id: "parakeet-v2",
        name: "Parakeet v2",
        maker: "NVIDIA",
        about: "Very fast, English only",
        kind: Kind::Parakeet,
        archive: "sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8.tar.bz2",
        sha256: "32138e576b4f074155bb3c51f3a7c242c741948b5fce2c6e670cfbf43ccd4775",
        bytes: 482_423_982,
        languages: &[],
    },
    Model {
        id: "whisper-turbo",
        name: "Whisper Large v3 Turbo",
        maker: "OpenAI",
        about: "99 languages, the most accurate Whisper here. Needs a fast computer",
        kind: Kind::Whisper("turbo"),
        archive: "sherpa-onnx-whisper-turbo.tar.bz2",
        sha256: "b11acbbcd660b44a8e0df33724feb5aaa709cf65668f2823d59f656312544f22",
        bytes: 563_790_207,
        languages: &[],
    },
    Model {
        id: "whisper-small",
        name: "Whisper Small",
        maker: "OpenAI",
        about: "99 languages, a balance of speed and accuracy",
        kind: Kind::Whisper("small"),
        archive: "sherpa-onnx-whisper-small.tar.bz2",
        sha256: "486a46afbb7ba798507190ffe02fea2dd726049af212e774537efac6afb210a6",
        bytes: 639_387_718,
        languages: &[],
    },
    Model {
        id: "whisper-base",
        name: "Whisper Base",
        maker: "OpenAI",
        about: "99 languages, for slower computers. Less accurate",
        kind: Kind::Whisper("base"),
        archive: "sherpa-onnx-whisper-base.tar.bz2",
        sha256: "911b2083efd7c0dca2ac3b358b75222660dc09fb716d64fbfc417ba6c99ff3de",
        bytes: 207_557_382,
        languages: &[],
    },
];

const WRITER: Model = Model {
    id: "tidy",
    name: "Gemma 4 E2B",
    maker: "Google",
    about: "Cleans up dictated text",
    kind: Kind::Writer,
    archive: "gemma-4-E2B-it-qat-UD-Q4_K_XL.gguf",
    sha256: "e531007218dfab990486a5de7676a6932d6ea8dea233d1f698d7c21cf8a16889",
    bytes: 2_620_370_976,
    languages: &[],
};
const WRITER_BASE: &str = "https://huggingface.co/unsloth/gemma-4-E2B-it-qat-GGUF/resolve/66a399f68ddd113b06dff02fca9523e55465d11d/";
/// The program that runs it, llama.cpp. (release file, sha256)
const RUNTIME_BASE: &str = "https://github.com/ggml-org/llama.cpp/releases/download/b13880/";
const RUNTIME: (&str, &str) = if cfg!(windows) {
    ("llama-b13880-bin-win-vulkan-x64.zip", "7cdfd16bd222b31295d97ef27154d55a0604b097fa6231e773dd00152900b95a")
} else {
    ("llama-b13880-bin-macos-arm64.tar.gz", "9f245b4069528caf10d583ab8a99d784d5419fbae10915ec8f6af888b120d782")
};
const SERVER: &str = if cfg!(windows) { "llama-server.exe" } else { "llama-server" };

/// The clean-up model and the program to run it with, once downloaded.
pub fn writer(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    WRITER.installed(dir).then(|| (dir.join(WRITER.id).join("model.gguf"), dir.join(WRITER.id).join(SERVER)))
}

/// Needed with every speech model: finds speech, and tells voices apart. (release path, sha256)
const VAD: (&str, &str) = ("asr-models/silero_vad.onnx", "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6");
const VOICE: (&str, &str) = (
    "speaker-recongition-models/nemo_en_titanet_small.onnx", // the release tag really is spelled this way
    "ad4a1802485d8b34c722d2a9d04249662f2ece5d28a7a039063ca22f515a789e",
);

/// TinyASR needs a newer one. (file name, sha256)
const TINY_VAD: (&str, &str) = ("silero_vad.onnx.gz", "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13");

/// Tells which language is spoken. (file name, sha256)
const TINY_DETECTOR: (&str, &str) = ("tinylid.bin.gz", "40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876");

fn detector(dir: &Path) -> PathBuf {
    dir.join("tinylid.bin")
}

pub fn vad(dir: &Path) -> PathBuf {
    dir.join("silero_vad.onnx")
}
pub fn voice(dir: &Path) -> PathBuf {
    dir.join("nemo_en_titanet_small.onnx")
}

/// Finds where one speaker takes over from another (pyannote segmentation 3.0).
const TURNS: (&str, &str) =
    ("speaker-segmentation-models/sherpa-onnx-pyannote-segmentation-3-0.tar.bz2", "24615ee884c897d9d2ba09bb4d30da6bb1b15e685065962db5b02e76e4996488");

pub fn turns(dir: &Path) -> PathBuf {
    dir.join("turns").join("model.int8.onnx")
}

pub fn catalog() -> impl Iterator<Item = &'static Model> {
    static ALL: ([Model; 5], [Model; PACKS.len()], [Model; 1]) = (LARGE, PACKS, [WRITER]);
    ALL.0.iter().chain(ALL.1.iter()).chain(ALL.2.iter())
}

pub fn find(id: &str) -> Option<&'static Model> {
    catalog().find(|m| m.id == id)
}

/// All the TinyASR files together, as one model that knows the languages of each.
const TINY: &str = "tiny";

/// A speech model as chosen in Settings: what to load, and for which languages.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub name: &'static str,
    /// (model, language)
    parts: Vec<(&'static str, String)>,
    /// With several languages to choose from, whether the file to tell them apart is there.
    detector: bool,
}

/// `language` is a list ("en,fa") for `TINY`. None when there is nothing downloaded that fits.
pub fn pick(dir: &Path, id: &str, language: &str) -> Option<Pick> {
    if id != TINY {
        let m = find(id).filter(|m| !matches!(m.kind, Kind::Writer) && m.installed(dir))?;
        return Some(Pick { name: m.name, parts: vec![(m.id, m.language(language))], detector: false });
    }
    let pack = |code: &str| PACKS.iter().find(|m| m.languages.contains(&code) && m.installed(dir));
    let parts: Vec<_> = language.split(',').filter_map(|code| Some((pack(code)?.id, code.to_string()))).collect();
    let detector = parts.len() > 1 && detector(dir).is_file();
    (!parts.is_empty()).then_some(Pick { name: PACKS[0].name, parts, detector })
}

impl Pick {
    /// For the log.
    pub fn label(&self) -> String {
        self.parts.iter().map(|(id, language)| format!("{id} {language}")).collect::<Vec<_>>().join(", ")
    }

    pub fn needs_detector(&self) -> bool {
        self.parts.len() > 1 && !self.detector
    }

    /// After `get_detector`.
    pub fn again(self, dir: &Path) -> Self {
        Self { detector: self.parts.len() > 1 && detector(dir).is_file(), ..self }
    }

    pub fn open(&self, dir: &Path) -> Result<Recognizer, String> {
        let first = find(self.parts[0].0).ok_or("unknown model")?;
        if !matches!(first.kind, Kind::Tiny) {
            return first.recognizer(dir, &self.parts[0].1);
        }
        let mut ids: Vec<&str> = vec![];
        let mut languages = vec![];
        for (id, language) in &self.parts {
            let i = ids.iter().position(|x| x == id).unwrap_or_else(|| {
                ids.push(id);
                ids.len() - 1
            });
            languages.push((language.clone(), i));
        }
        let packs = ids.iter().map(|id| load_tiny(&dir.join(id))).collect::<Result<_, _>>()?;
        let ear = self.detector.then(|| -> Result<_, String> {
            let mut d = tinyasr::lid::Model::from_file(detector(dir))?;
            d.set_vad(&fs::read(dir.join(ids[0]).join("vad.onnx")).map_err(|e| e.to_string())?)?;
            d.set_threads(threads().min(4) as usize);
            Ok(d)
        });
        Ok(Recognizer::Tiny(Tiny::new(packs, languages, ear.transpose()?)))
    }
}

const BROKEN: &str = "The model didn't load. Delete it and download it again";

fn load_tiny(home: &Path) -> Result<tinyasr::Models, String> {
    let mut m = tinyasr::Models::load_file(home.join("model.tzf"), home.join("vad.onnx")).map_err(|e| format!("{BROKEN} ({e})"))?;
    m.set_threads(threads().min(4) as usize);
    Ok(m)
}

impl Model {
    fn files(&self) -> Vec<String> {
        match self.kind {
            Kind::Parakeet => ["encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx", "tokens.txt"].map(String::from).to_vec(),
            Kind::Whisper(p) => vec![format!("{p}-encoder.int8.onnx"), format!("{p}-decoder.int8.onnx"), format!("{p}-tokens.txt")],
            Kind::Tiny => ["model.tzf", "vad.onnx"].map(String::from).to_vec(),
            Kind::Writer => ["model.gguf", SERVER].map(String::from).to_vec(),
        }
    }

    pub fn multilingual(&self) -> bool {
        matches!(self.kind, Kind::Whisper(_))
    }

    /// What to tell the model about the language: one it knows, or nothing if it finds out by itself.
    pub fn language(&self, wanted: &str) -> String {
        match self.kind {
            Kind::Parakeet | Kind::Writer => String::new(),
            Kind::Whisper(_) => wanted.chars().filter(char::is_ascii_lowercase).take(3).collect(),
            Kind::Tiny => self.languages.iter().find(|l| **l == wanted).unwrap_or(&self.languages[0]).to_string(),
        }
    }

    fn recognizer(&self, dir: &Path, language: &str) -> Result<Recognizer, String> {
        let r = sherpa_onnx::OfflineRecognizer::create(&self.config(dir)).ok_or(BROKEN)?;
        Ok(Recognizer::Large(r, self.language(language)))
    }

    /// Only complete, checked downloads end up under the model's own name.
    pub fn installed(&self, dir: &Path) -> bool {
        let home = dir.join(self.id);
        let alone = matches!(self.kind, Kind::Writer);
        self.files().iter().all(|f| home.join(f).is_file()) && (alone || [vad(dir), voice(dir), turns(dir)].iter().all(|f| f.is_file()))
    }

    fn config(&self, dir: &Path) -> OfflineRecognizerConfig {
        let f: Vec<Option<String>> = self.files().iter().map(|f| Some(dir.join(self.id).join(f).to_string_lossy().into_owned())).collect();
        let mut m = OfflineModelConfig { num_threads: threads(), tokens: f.last().cloned().flatten(), ..Default::default() };
        match self.kind {
            Kind::Parakeet => {
                m.transducer = OfflineTransducerModelConfig { encoder: f[0].clone(), decoder: f[1].clone(), joiner: f[2].clone() };
                m.model_type = Some("nemo_transducer".into());
            }
            Kind::Whisper(_) => {
                m.whisper = OfflineWhisperModelConfig { encoder: f[0].clone(), decoder: f[1].clone(), task: Some("transcribe".into()), ..Default::default() };
            }
            Kind::Tiny | Kind::Writer => {} // not sherpa's
        }
        OfflineRecognizerConfig { model_config: m, ..Default::default() }
    }
}

fn threads() -> i32 {
    std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).clamp(2, 6)) as i32
}

// ---------- downloads ----------

#[derive(Clone, Debug, Default)]
struct Job {
    done: u64,
    cancel: bool,
    /// Downloaded; checking and unpacking.
    unpacking: bool,
    error: Option<String>,
}

static JOBS: Mutex<Option<HashMap<&'static str, Job>>> = Mutex::new(None);

fn job<T>(id: &'static str, f: impl FnOnce(&mut Job) -> T) -> Option<T> {
    JOBS.lock().unwrap().as_mut().and_then(|j| j.get_mut(id)).map(f)
}

#[derive(Serialize, Clone, Debug)]
pub struct ModelInfo {
    id: &'static str,
    name: &'static str,
    maker: &'static str,
    about: &'static str,
    /// Download size.
    bytes: u64,
    multilingual: bool,
    languages: &'static [&'static str],
    installed: bool,
    /// Bytes so far, while downloading.
    downloading: Option<u64>,
    unpacking: bool,
    error: Option<String>,
}

pub fn list(dir: &Path) -> Vec<ModelInfo> {
    let jobs = JOBS.lock().unwrap();
    catalog()
        .map(|m| {
            let j = jobs.as_ref().and_then(|j| j.get(m.id));
            ModelInfo {
                id: m.id,
                name: m.name,
                maker: m.maker,
                about: m.about,
                bytes: m.bytes,
                multilingual: m.multilingual(),
                languages: m.languages,
                installed: m.installed(dir),
                downloading: j.filter(|j| j.error.is_none()).map(|j| j.done),
                unpacking: j.is_some_and(|j| j.unpacking),
                error: j.and_then(|j| j.error.clone()),
            }
        })
        .collect()
}

pub fn cancel(id: &str) {
    if let Some(m) = find(id) {
        job(m.id, |j| j.cancel = true);
    }
}

pub fn delete(dir: &Path, id: &str) -> Result<(), String> {
    let m = find(id).ok_or("unknown model")?;
    fs::remove_dir_all(dir.join(m.id)).map_err(|e| e.to_string())
}

pub fn download(app: AppHandle, dir: PathBuf, id: &str) -> Result<(), String> {
    let m = find(id).ok_or("unknown model")?;
    {
        let mut jobs = JOBS.lock().unwrap();
        let jobs = jobs.get_or_insert_with(HashMap::new);
        if jobs.get(m.id).is_some_and(|j| j.error.is_none()) {
            return Ok(()); // already on its way
        }
        jobs.insert(m.id, Job::default());
    }
    std::thread::spawn(move || {
        let tell = || drop(app.emit("transcribe-models", list(&dir)));
        tell();
        let result = install(m, &dir, &tell);
        let cancelled = job(m.id, |j| j.cancel).unwrap_or(false);
        match result {
            Err(e) if !cancelled => {
                crate::diag::log(&format!("transcribe: {} download failed: {e}", m.id));
                job(m.id, |j| *j = Job { error: Some(e.to_string()), ..Default::default() });
            }
            _ => drop(JOBS.lock().unwrap().as_mut().map(|j| j.remove(m.id))),
        }
        tell();
    });
    Ok(())
}

fn install(m: &'static Model, dir: &Path, tell: &dyn Fn()) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let archive = dir.join(m.archive);
    if let Kind::Writer = m.kind {
        return install_writer(m, &archive, dir, tell);
    }
    let tiny = matches!(m.kind, Kind::Tiny);
    let from = if tiny { format!("{TINY_BASE}{}", m.archive) } else { format!("{BASE}asr-models/{}", m.archive) };
    fetch(m.id, &from, m.sha256, &archive, tell)?;
    static SHARED: Mutex<()> = Mutex::new(()); // two models finishing together both want these files
    let shared = SHARED.lock().unwrap();
    for ((path, sha), to) in [(VAD, vad(dir)), (VOICE, voice(dir))] {
        if !to.is_file() {
            fetch(m.id, &format!("{BASE}{path}"), sha, &to, tell)?;
        }
    }
    job(m.id, |j| j.unpacking = true);
    tell();
    if !turns(dir).is_file() {
        let small = dir.join("turns.tar.bz2");
        fetch(m.id, &format!("{BASE}{}", TURNS.0), TURNS.1, &small, tell)?;
        unpack_into(m.id, &small, &dir.join("turns"))?;
    }
    drop(shared);
    if tiny {
        fetch_detector(m.id, dir, tell)?;
        let vad = dir.join(format!("{}.vad.gz", m.id));
        fetch(m.id, &format!("{TINY_BASE}{}", TINY_VAD.0), TINY_VAD.1, &vad, tell)?;
        return unpack_tiny(&archive, &vad, &dir.join(m.id));
    }
    unpack_into(m.id, &archive, &dir.join(m.id))
}

fn install_writer(m: &'static Model, model: &Path, dir: &Path, tell: &dyn Fn()) -> io::Result<()> {
    if cfg!(windows) && !Path::new(r"C:\Windows\System32\vcruntime140_1.dll").is_file() {
        return Err(io::Error::other("This needs Microsoft's Visual C++ runtime. Install it from aka.ms/vc14/vc_redist.x64.exe, then try again"));
    }
    let (home, program) = (dir.join(m.id), dir.join(RUNTIME.0));
    fetch(m.id, &format!("{RUNTIME_BASE}{}", RUNTIME.0), RUNTIME.1, &program, tell)?;
    fetch(m.id, &format!("{WRITER_BASE}{}", m.archive), m.sha256, model, tell)?;
    job(m.id, |j| j.unpacking = true);
    tell();
    let stage = home.with_extension("unpacking");
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(&stage)?;
    // both systems come with a tar that reads this; the Mac archive has everything inside one folder
    let mut tar = crate::update::quiet(if cfg!(windows) { r"C:\Windows\System32\tar.exe" } else { "/usr/bin/tar" });
    tar.arg("-xf").arg(&program).arg("-C").arg(&stage);
    if cfg!(not(windows)) {
        tar.args(["--strip-components", "1"]);
    }
    let unpacked = tar.status().and_then(|s| if s.success() { Ok(()) } else { Err(io::Error::other("The download couldn't be unpacked")) });
    let _ = fs::remove_file(&program);
    let moved = unpacked.and_then(|()| fs::rename(model, stage.join("model.gguf"))).and_then(|()| {
        let _ = fs::remove_dir_all(&home);
        fs::rename(&stage, &home)
    });
    let _ = fs::remove_dir_all(&stage);
    moved?;
    crate::dictate::try_out(dir);
    Ok(())
}

/// Gets the file that tells languages apart, for people who downloaded theirs before it was needed.
pub fn get_detector(dir: &Path) {
    const ID: &str = "tinylid";
    {
        let mut jobs = JOBS.lock().unwrap();
        let jobs = jobs.get_or_insert_with(HashMap::new);
        if jobs.contains_key(ID) {
            return;
        }
        jobs.insert(ID, Job::default());
    }
    if let Err(e) = fetch_detector(ID, dir, &|| ()) {
        crate::diag::log(&format!("transcribe: language detector download failed: {e}"));
    }
    drop(JOBS.lock().unwrap().as_mut().map(|j| j.remove(ID)));
}

fn fetch_detector(id: &'static str, dir: &Path, tell: &dyn Fn()) -> io::Result<()> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap();
    let to = detector(dir);
    if to.is_file() {
        return Ok(());
    }
    let (packed, part) = (dir.join(TINY_DETECTOR.0), dir.join("tinylid.unpacking"));
    fetch(id, &format!("{TINY_BASE}{}", TINY_DETECTOR.0), TINY_DETECTOR.1, &packed, tell)?;
    gunzip(&packed, &part)?;
    let _ = fs::remove_file(&packed);
    fs::rename(&part, &to)
}

fn gunzip(from: &Path, to: &Path) -> io::Result<()> {
    let mut from = flate2::read::GzDecoder::new(BufReader::new(File::open(from)?));
    io::copy(&mut from, &mut File::create(to)?).map(drop)
}

/// A TinyASR model is two gzipped files. Like `unpack_into`, `home` only ever holds a complete copy.
fn unpack_tiny(model: &Path, vad: &Path, home: &Path) -> io::Result<()> {
    let stage = home.with_extension("unpacking");
    let _ = fs::remove_dir_all(&stage);
    let unpacked = fs::create_dir_all(&stage).and_then(|()| gunzip(model, &stage.join("model.tzf"))).and_then(|()| gunzip(vad, &stage.join("vad.onnx")));
    let moved = unpacked.and_then(|()| {
        let _ = fs::remove_dir_all(home);
        fs::rename(&stage, home)
    });
    let _ = fs::remove_dir_all(&stage);
    let _ = fs::remove_file(model);
    let _ = fs::remove_file(vad);
    moved
}

/// Unpacks next to `home` first, so `home` only ever holds a complete copy. The archive goes either way.
fn unpack_into(id: &'static str, archive: &Path, home: &Path) -> io::Result<()> {
    let stage = home.with_extension("unpacking");
    let _ = fs::remove_dir_all(&stage);
    let moved = unpack(archive, &stage, || job(id, |j| j.cancel).unwrap_or(false)).and_then(|()| {
        let _ = fs::remove_dir_all(home);
        fs::rename(&stage, home)
    });
    let _ = fs::remove_dir_all(&stage);
    let _ = fs::remove_file(archive);
    moved
}

/// Downloads into `<to>.part` (picking up where an earlier try stopped), then checks and renames it.
fn fetch(id: &'static str, url: &str, sha256: &str, to: &Path, tell: &dyn Fn()) -> io::Result<()> {
    let part = PathBuf::from(format!("{}.part", to.display()));
    let mut child = crate::update::curl()
        .args(["--speed-limit", "1000", "--speed-time", "60", "--retry", "3", "-C", "-", "-o"])
        .arg(&part)
        .arg(url)
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if job(id, |j| j.cancel).unwrap_or(true) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = fs::remove_file(&part);
            return Err(io::Error::other("cancelled"));
        }
        job(id, |j| j.done = fs::metadata(&part).map_or(0, |m| m.len()));
        tell();
        std::thread::sleep(Duration::from_millis(400));
    };
    if !status.success() {
        let mut why = String::new();
        let _ = child.stderr.take().map(|mut e| e.read_to_string(&mut why));
        return Err(io::Error::other(format!("Download failed: {}", why.trim().trim_start_matches("curl: "))));
    }
    if sha256_of(&part)? != sha256 {
        let _ = fs::remove_file(&part);
        return Err(io::Error::other("The download was damaged. Try again"));
    }
    fs::rename(&part, to)
}

fn sha256_of(p: &Path) -> io::Result<String> {
    let (mut file, mut hash, mut buf) = (File::open(p)?, Sha256::new(), vec![0; 1 << 20]);
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect());
        }
        hash.update(&buf[..n]);
    }
}

/// Which archive entries Ledge uses: files right inside the top folder, and only the compact (int8)
/// weights. Returns the name to store it under.
fn wanted(entry: &Path) -> Option<String> {
    let parts: Vec<_> = entry.components().filter(|c| !matches!(c, Component::CurDir)).collect();
    let [Component::Normal(_), Component::Normal(name)] = parts[..] else { return None };
    let name = name.to_str()?;
    let weights = name.ends_with(".onnx") || name.ends_with(".weights");
    let text = name.ends_with(".txt") || name.starts_with("LICENSE");
    (text || weights && name.contains(".int8.")).then(|| name.to_string())
}

fn unpack(archive: &Path, to: &Path, cancelled: impl Fn() -> bool) -> io::Result<()> {
    fs::create_dir_all(to)?;
    let mut tar = tar::Archive::new(bzip2::read::BzDecoder::new(BufReader::new(File::open(archive)?)));
    for entry in tar.entries()? {
        let mut entry = entry?;
        if cancelled() {
            return Err(io::Error::other("cancelled"));
        }
        if let (true, Some(name)) = (entry.header().entry_type().is_file(), wanted(&entry.path()?)) {
            io::copy(&mut entry, &mut File::create(to.join(name))?)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_files_the_engine_loads_are_unpacked() {
        let w = |p: &str| wanted(Path::new(p));
        assert_eq!(w("whisper-base/base-encoder.int8.onnx").as_deref(), Some("base-encoder.int8.onnx"));
        assert_eq!(w("parakeet/encoder.int8.weights").as_deref(), Some("encoder.int8.weights"));
        assert_eq!(w("./whisper-base/base-tokens.txt").as_deref(), Some("base-tokens.txt"));
        assert_eq!(w("whisper-base/base-encoder.onnx"), None);
        assert_eq!(w("pyannote/LICENSE").as_deref(), Some("LICENSE"));
        assert_eq!(w("pyannote/run.sh"), None);
        assert_eq!(w("whisper-base/test_wavs/0.wav"), None);
        assert_eq!(w("whisper-base/../../evil.txt"), None);
        assert_eq!(w("/etc/passwd"), None);
    }

    #[test]
    fn catalog_is_complete() {
        let mut ids = std::collections::HashSet::new();
        for m in catalog() {
            assert!(ids.insert(m.id), "{} twice", m.id);
            assert_eq!(m.sha256.len(), 64, "{}", m.id);
            let tiny = matches!(m.kind, Kind::Tiny);
            assert_eq!(tiny, !m.languages.is_empty(), "{}", m.id);
            let (least, ending) = match m.kind {
                Kind::Tiny => (20_000_000, ".tzf.gz"),
                Kind::Writer => (1_000_000_000, ".gguf"),
                _ => (100_000_000, ".tar.bz2"),
            };
            assert!(m.bytes > least && m.archive.ends_with(ending), "{}", m.id);
        }
    }

    #[test]
    fn a_model_is_only_told_a_language_it_knows() {
        let tell = |id, lang| find(id).unwrap().language(lang);
        assert_eq!(tell("tiny-en-ru-uk", "ru"), "ru");
        assert_eq!(tell("tiny-en-ru-uk", "fa"), "en");
        assert_eq!(tell("tiny-zh", ""), "zh-Hans");
        assert_eq!(tell("whisper-base", "fa"), "fa");
        assert_eq!(tell("whisper-base", ""), "");
        assert_eq!(tell("parakeet-v3", "fa"), "");
    }

    #[test]
    fn tiny_languages_come_from_whatever_is_downloaded() {
        let dir = std::env::temp_dir().join(format!("ledge-pick-{}", std::process::id()));
        let put = |f: PathBuf| fs::create_dir_all(f.parent().unwrap()).and_then(|()| fs::write(f, "")).unwrap();
        [vad(&dir), voice(&dir), turns(&dir)].into_iter().for_each(put);
        for id in ["tiny-en-ru-uk", "tiny-fa"] {
            ["model.tzf", "vad.onnx"].into_iter().for_each(|f| put(dir.join(id).join(f)));
        }
        let parts = |id, language| pick(&dir, id, language).map(|p| (p.label(), p.needs_detector()));
        assert_eq!(parts("tiny", "en,fa"), Some(("tiny-en-ru-uk en, tiny-fa fa".into(), true)));
        assert_eq!(parts("tiny", "fa,de"), Some(("tiny-fa fa".into(), false)), "no German here");
        assert_eq!(parts("tiny", ""), None);
        assert_eq!(parts("tiny-fa", ""), Some(("tiny-fa fa".into(), false)));
        assert_eq!(parts("parakeet-v3", ""), None);
        put(detector(&dir));
        assert_eq!(parts("tiny", "en,fa").map(|p| p.1), Some(false));
        ["model.gguf", SERVER].into_iter().for_each(|f| put(dir.join("tidy").join(f)));
        assert!(writer(&dir).is_some() && parts("tidy", "").is_none(), "it can't hear");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Downloads one TinyASR model for real into `LEDGE_MODELS`, next to the shared files already there.
    #[test]
    #[ignore]
    fn live_download_tiny() {
        let dir = PathBuf::from(std::env::var("LEDGE_MODELS").unwrap());
        let m = find(&std::env::var("LEDGE_TINY").unwrap_or("tiny-fa".into())).unwrap();
        JOBS.lock().unwrap().get_or_insert_with(HashMap::new).insert(m.id, Job::default());
        install(m, &dir, &|| ()).unwrap();
        assert!(m.installed(&dir));
        assert!(!dir.join(m.archive).exists());
        assert!(matches!(m.kind, Kind::Writer) || detector(&dir).is_file());
    }

    /// Unpacks archives already in `LEDGE_ARCHIVES` into `LEDGE_MODELS` the way a download would be.
    #[test]
    #[ignore]
    fn live_unpack() {
        let (from, dir) = (PathBuf::from(std::env::var("LEDGE_ARCHIVES").unwrap()), PathBuf::from(std::env::var("LEDGE_MODELS").unwrap()));
        fs::create_dir_all(&dir).unwrap();
        for f in ["silero_vad.onnx", "nemo_en_titanet_small.onnx"] {
            fs::copy(from.join(f), dir.join(f)).unwrap();
        }
        unpack(&from.join("sherpa-onnx-pyannote-segmentation-3-0.tar.bz2"), &dir.join("turns"), || false).unwrap();
        std::thread::scope(|s| {
            for m in LARGE.iter().filter(|m| from.join(m.archive).is_file()) {
                let (from, dir) = (&from, &dir);
                s.spawn(move || {
                    assert_eq!(sha256_of(&from.join(m.archive)).unwrap(), m.sha256);
                    assert_eq!(fs::metadata(from.join(m.archive)).unwrap().len(), m.bytes);
                    unpack(&from.join(m.archive), &dir.join(m.id), || false).unwrap();
                    assert!(m.installed(dir), "{}", m.id);
                });
            }
        });
    }
}
