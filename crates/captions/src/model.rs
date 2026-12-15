//! Whisper models: what exists, where it lives, and the one place the
//! program uses the network: downloading a model when the user asks for it.
//!
//! Models are plain `ggml-*.bin` files from the whisper.cpp project on Hugging
//! Face. They go to `~/.local/share/void-editor/models/` and nothing is
//! bundled. The download runs the system `curl` (a child process that dies
//! with the app, resumable after a cancel) into a `.partial` file and is
//! accepted only if it has the right size and the ggml header.

use parking_lot::Mutex;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A model the program knows how to fetch.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Model {
    Tiny,
    Base,
    Small,
    Medium,
    /// Large v3 turbo, 5-bit quantised: the best accuracy that is still quick.
    LargeTurbo,
}

/// Where the files come from.
const BASE_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";

impl Model {
    pub const ALL: [Model; 5] = [Model::Tiny, Model::Base, Model::Small, Model::Medium, Model::LargeTurbo];
    /// What a new install uses: good words on most voices, a few seconds per
    /// minute of speech on the CPU and far less on the GPU.
    pub const DEFAULT: Model = Model::Small;

    /// Stable name (`settings.toml`).
    pub fn id(self) -> &'static str {
        match self {
            Model::Tiny => "tiny",
            Model::Base => "base",
            Model::Small => "small",
            Model::Medium => "medium",
            Model::LargeTurbo => "large-v3-turbo",
        }
    }

    pub fn parse(s: &str) -> Option<Model> {
        Self::ALL.into_iter().find(|m| m.id() == s)
    }

    pub fn label(self) -> &'static str {
        match self {
            Model::Tiny => "Tiny",
            Model::Base => "Base",
            Model::Small => "Small",
            Model::Medium => "Medium",
            Model::LargeTurbo => "Large v3 turbo",
        }
    }

    /// One line for the picker.
    pub fn note(self) -> &'static str {
        match self {
            Model::Tiny => "fastest, rough on names and accents",
            Model::Base => "fast, fine for clear speech",
            Model::Small => "recommended: good accuracy, quick on the GPU",
            Model::Medium => "slower, better with accents and noise",
            Model::LargeTurbo => "best accuracy, needs a few GB of memory",
        }
    }

    pub fn file_name(self) -> &'static str {
        match self {
            Model::Tiny => "ggml-tiny.bin",
            Model::Base => "ggml-base.bin",
            Model::Small => "ggml-small.bin",
            Model::Medium => "ggml-medium.bin",
            Model::LargeTurbo => "ggml-large-v3-turbo-q5_0.bin",
        }
    }

    pub fn url(self) -> String {
        format!("{BASE_URL}/{}", self.file_name())
    }

    /// The published file size in bytes (shown before downloading, and used
    /// to reject a truncated file).
    pub fn bytes(self) -> u64 {
        match self {
            Model::Tiny => 77_691_713,
            Model::Base => 147_951_465,
            Model::Small => 487_601_967,
            Model::Medium => 1_533_763_059,
            Model::LargeTurbo => 574_041_195,
        }
    }

    /// "466 MB" style size for the UI.
    pub fn size_label(self) -> String {
        let mb = self.bytes() as f64 / 1_048_576.0;
        if mb >= 1000.0 { format!("{:.1} GB", mb / 1024.0) } else { format!("{mb:.0} MB") }
    }

    pub fn path(self) -> PathBuf {
        models_dir().join(self.file_name())
    }

    /// Present and complete (right size, ggml header).
    pub fn installed(self) -> bool {
        is_complete(&self.path(), self.bytes())
    }
}

/// Folder chosen in the Preferences window (`None`: [`default_models_dir`]).
static MODELS_DIR: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// The models folder: the one set with [`set_models_dir`], else
/// `~/.local/share/void-editor/models`.
pub fn models_dir() -> PathBuf {
    MODELS_DIR.read().ok().and_then(|d| d.clone()).unwrap_or_else(default_models_dir)
}

/// `~/.local/share/void-editor/models`; on Windows
/// `%LOCALAPPDATA%\void-editor\models`, where models an earlier build put in
/// Roaming are moved on first use (no download again).
pub fn default_models_dir() -> PathBuf {
    void_media::paths::local_data_sub("models")
        .unwrap_or_else(|| std::env::temp_dir().join("void-editor").join("models"))
}

/// Use `dir` for models from now on (`None`: the default folder). Models are
/// not moved; a download in progress keeps its folder.
pub fn set_models_dir(dir: Option<PathBuf>) {
    if let Ok(mut d) = MODELS_DIR.write() {
        *d = dir;
    }
}

/// A whisper.cpp model file starts with the magic `ggml` (stored little
/// endian, so the bytes read `lmgg`) and has about the published size.
pub fn is_complete(path: &Path, expected: u64) -> bool {
    let Ok(meta) = std::fs::metadata(path) else { return false };
    if meta.len() < expected / 10 * 9 {
        return false;
    }
    let mut magic = [0u8; 4];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut magic)).is_ok() && &magic == b"lmgg"
}

/// Where a model is, for the UI.
#[derive(Clone, Debug, PartialEq)]
pub enum ModelState {
    Missing,
    Downloading { done: u64, total: u64 },
    Failed(String),
    Ready,
}

/// A download in progress (or its result).
pub struct Download {
    pub model: Model,
    state: Arc<Mutex<ModelState>>,
    cancel: Arc<AtomicBool>,
}

impl Download {
    pub fn state(&self) -> ModelState {
        self.state.lock().clone()
    }

    /// Stop it (the partial file is kept, so the next try resumes).
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn finished(&self) -> bool {
        !matches!(*self.state.lock(), ModelState::Downloading { .. })
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// The `curl` arguments for fetching `url` into `partial`, resuming one.
pub fn curl_arguments(url: &str, partial: &Path) -> Vec<String> {
    [
        "--location",
        "--fail",
        "--silent",
        "--show-error",
        "--connect-timeout",
        "20",
        "--retry",
        "2",
        "--continue-at",
        "-",
        "--output",
    ]
    .into_iter()
    .map(String::from)
    .chain([partial.display().to_string(), url.to_string()])
    .collect()
}

/// Start downloading `model` in the background. Call only after the user
/// agreed to the size shown.
pub fn start_download(model: Model) -> Download {
    let state = Arc::new(Mutex::new(ModelState::Downloading { done: 0, total: model.bytes() }));
    let cancel = Arc::new(AtomicBool::new(false));
    let (s, c, s2) = (state.clone(), cancel.clone(), state.clone());
    void_media::guard::spawn_with(
        "model-download",
        "the model download",
        move || {
            let result = run_download(model, &s, &c);
            *s.lock() = match result {
                Ok(()) => ModelState::Ready,
                Err(e) => ModelState::Failed(e),
            };
        },
        move |e| *s2.lock() = ModelState::Failed(e.to_string()),
    )
    .expect("spawn download thread");
    Download { model, state, cancel }
}

fn run_download(model: Model, state: &Mutex<ModelState>, cancel: &AtomicBool) -> Result<(), String> {
    let dir = models_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("couldn't create {}: {e}", dir.display()))?;
    let target = model.path();
    let partial = dir.join(format!("{}.partial", model.file_name()));
    let mut cmd = void_media::process::command(void_media::tools::curl());
    cmd.args(curl_arguments(&model.url(), &partial)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    // The child dies with the app, like every other child process here.
    let mut child = void_media::process::spawn_tied(&mut cmd)
        .map_err(|e| format!("couldn't run curl ({e}); install curl to download models"))?;
    loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("download cancelled".into());
        }
        let done = std::fs::metadata(&partial).map_or(0, |m| m.len());
        *state.lock() = ModelState::Downloading { done, total: model.bytes().max(done) };
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    let mut err = String::new();
                    if let Some(mut e) = child.stderr.take() {
                        let _ = e.read_to_string(&mut err);
                    }
                    let err = err.trim();
                    return Err(if err.is_empty() { format!("curl failed ({status})") } else { err.to_string() });
                }
                break;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(200)),
            Err(e) => return Err(e.to_string()),
        }
    }
    if !is_complete(&partial, model.bytes()) {
        let _ = std::fs::remove_file(&partial);
        return Err("the downloaded file is incomplete or isn't a whisper model".into());
    }
    std::fs::rename(&partial, &target).map_err(|e| format!("couldn't move the model into place: {e}"))
}

/// Delete an installed model (and any partial file).
pub fn remove(model: Model) -> std::io::Result<()> {
    let _ = std::fs::remove_file(models_dir().join(format!("{}.partial", model.file_name())));
    match std::fs::remove_file(model.path()) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_consistent() {
        for m in Model::ALL {
            assert_eq!(Model::parse(m.id()), Some(m));
            assert!(m.file_name().starts_with("ggml-") && m.file_name().ends_with(".bin"));
            assert!(m.url().starts_with("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-"));
            assert!(m.bytes() > 50_000_000);
            assert!(m.path().starts_with(models_dir()));
        }
        // `VOID_DATA_DIR` (isolated test runs) moves the folder.
        if std::env::var_os("VOID_DATA_DIR").is_none() {
            assert!(models_dir().ends_with("void-editor/models"));
        }
        assert_eq!(Model::parse("huge"), None);
        assert_eq!(Model::Small.size_label(), "465 MB");
        assert_eq!(Model::Medium.size_label(), "1.4 GB");
        assert_eq!(Model::DEFAULT, Model::Small);
    }

    #[test]
    fn a_file_counts_only_with_the_header_and_the_size() {
        let dir = std::env::temp_dir().join(format!("void-models-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let good = dir.join("good.bin");
        let mut bytes = b"lmgg".to_vec();
        bytes.resize(1000, 0);
        std::fs::write(&good, &bytes).unwrap();
        assert!(is_complete(&good, 1000));
        assert!(is_complete(&good, 1050), "within 10 %");
        assert!(!is_complete(&good, 5000), "truncated");
        let bad = dir.join("bad.bin");
        std::fs::write(&bad, vec![b'x'; 1000]).unwrap();
        assert!(!is_complete(&bad, 1000), "not a ggml file");
        assert!(!is_complete(&dir.join("missing.bin"), 10));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn curl_resumes_and_follows_redirects_into_a_partial_file() {
        let a = curl_arguments("https://example.org/m.bin", Path::new("/x/m.bin.partial"));
        assert!(a.contains(&"--location".to_string()) && a.contains(&"--fail".to_string()));
        let at = a.iter().position(|s| s == "--continue-at").unwrap();
        assert_eq!(a[at + 1], "-");
        assert_eq!(&a[a.len() - 2..], ["/x/m.bin.partial", "https://example.org/m.bin"]);
    }
}
