//! The speech models Ledge offers, and downloading, checking and deleting them. They come from the
//! sherpa-onnx project's GitHub releases; every file must match the checksum pinned here.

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

pub enum Kind {
    Parakeet,
    /// File name prefix inside the archive.
    Whisper(&'static str),
}

pub struct Model {
    pub id: &'static str,
    pub name: &'static str,
    pub maker: &'static str,
    pub about: &'static str,
    kind: Kind,
    archive: &'static str,
    sha256: &'static str,
    bytes: u64,
}

pub const CATALOG: [Model; 5] = [
    Model {
        id: "parakeet-v3",
        name: "Parakeet v3",
        maker: "NVIDIA",
        about: "Best choice for most: very fast, 25 European languages",
        kind: Kind::Parakeet,
        archive: "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2",
        sha256: "45894326b0394a80b928be7f80dad937e94275acd0ebbd8de356c95f4d539f9d",
        bytes: 488_140_948,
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
    },
];

/// Needed with every model: finds speech, and tells voices apart. (release path, sha256)
const VAD: (&str, &str) = ("asr-models/silero_vad.onnx", "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6");
const VOICE: (&str, &str) = (
    "speaker-recongition-models/nemo_en_titanet_small.onnx", // the release tag really is spelled this way
    "ad4a1802485d8b34c722d2a9d04249662f2ece5d28a7a039063ca22f515a789e",
);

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

pub fn find(id: &str) -> Option<&'static Model> {
    CATALOG.iter().find(|m| m.id == id)
}

impl Model {
    fn files(&self) -> Vec<String> {
        match self.kind {
            Kind::Parakeet => ["encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx", "tokens.txt"].map(String::from).to_vec(),
            Kind::Whisper(p) => vec![format!("{p}-encoder.int8.onnx"), format!("{p}-decoder.int8.onnx"), format!("{p}-tokens.txt")],
        }
    }

    pub fn multilingual(&self) -> bool {
        matches!(self.kind, Kind::Whisper(_))
    }

    /// Only complete, checked downloads end up under the model's own name.
    pub fn installed(&self, dir: &Path) -> bool {
        let home = dir.join(self.id);
        self.files().iter().all(|f| home.join(f).is_file()) && [vad(dir), voice(dir), turns(dir)].iter().all(|f| f.is_file())
    }

    pub fn config(&self, dir: &Path) -> OfflineRecognizerConfig {
        let f: Vec<Option<String>> = self.files().iter().map(|f| Some(dir.join(self.id).join(f).to_string_lossy().into_owned())).collect();
        let threads = std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).clamp(2, 6)) as i32;
        let mut m = OfflineModelConfig { num_threads: threads, tokens: f.last().cloned().flatten(), ..Default::default() };
        match self.kind {
            Kind::Parakeet => {
                m.transducer = OfflineTransducerModelConfig { encoder: f[0].clone(), decoder: f[1].clone(), joiner: f[2].clone() };
                m.model_type = Some("nemo_transducer".into());
            }
            Kind::Whisper(_) => {
                m.whisper = OfflineWhisperModelConfig { encoder: f[0].clone(), decoder: f[1].clone(), task: Some("transcribe".into()), ..Default::default() };
            }
        }
        OfflineRecognizerConfig { model_config: m, ..Default::default() }
    }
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
    installed: bool,
    /// Bytes so far, while downloading.
    downloading: Option<u64>,
    unpacking: bool,
    error: Option<String>,
}

pub fn list(dir: &Path) -> Vec<ModelInfo> {
    let jobs = JOBS.lock().unwrap();
    CATALOG
        .iter()
        .map(|m| {
            let j = jobs.as_ref().and_then(|j| j.get(m.id));
            ModelInfo {
                id: m.id,
                name: m.name,
                maker: m.maker,
                about: m.about,
                bytes: m.bytes,
                multilingual: m.multilingual(),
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
    fetch(m.id, &format!("asr-models/{}", m.archive), m.sha256, &archive, tell)?;
    static SHARED: Mutex<()> = Mutex::new(()); // two models finishing together both want these files
    let shared = SHARED.lock().unwrap();
    for ((path, sha), to) in [(VAD, vad(dir)), (VOICE, voice(dir))] {
        if !to.is_file() {
            fetch(m.id, path, sha, &to, tell)?;
        }
    }
    job(m.id, |j| j.unpacking = true);
    tell();
    if !turns(dir).is_file() {
        let small = dir.join("turns.tar.bz2");
        fetch(m.id, TURNS.0, TURNS.1, &small, tell)?;
        unpack_into(m.id, &small, &dir.join("turns"))?;
    }
    drop(shared);
    unpack_into(m.id, &archive, &dir.join(m.id))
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
fn fetch(id: &'static str, path: &str, sha256: &str, to: &Path, tell: &dyn Fn()) -> io::Result<()> {
    let part = PathBuf::from(format!("{}.part", to.display()));
    let mut child = crate::update::curl()
        .args(["--speed-limit", "1000", "--speed-time", "60", "--retry", "3", "-C", "-", "-o"])
        .arg(&part)
        .arg(format!("{BASE}{path}"))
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
        for m in &CATALOG {
            assert_eq!(m.sha256.len(), 64, "{}", m.id);
            assert!(m.bytes > 100_000_000 && m.archive.ends_with(".tar.bz2"), "{}", m.id);
        }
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
            for m in CATALOG.iter().filter(|m| from.join(m.archive).is_file()) {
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
