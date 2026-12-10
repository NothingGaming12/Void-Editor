//! Which external programs the editor runs (`ffmpeg`, `ffprobe`, `curl`).
//!
//! Linux: the bare name, found on `PATH` exactly as before. Windows: `ffmpeg`
//! and `ffprobe` next to `void-editor.exe` first (a release bundles them),
//! then `PATH`; `curl` is the one Windows ships in `System32`, called by full
//! path so a `curl.exe` planted in the working folder never runs.

use std::ffi::OsString;

/// The `ffmpeg` program to run.
pub fn ffmpeg() -> OsString {
    program("ffmpeg")
}

/// The `ffprobe` program to run.
pub fn ffprobe() -> OsString {
    program("ffprobe")
}

/// The `curl` program to run (update check, model downloads).
pub fn curl() -> OsString {
    #[cfg(windows)]
    {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let p = std::path::Path::new(&root).join("System32").join("curl.exe");
        if p.is_file() {
            return p.into_os_string();
        }
    }
    "curl".into()
}

#[cfg(not(windows))]
fn program(name: &str) -> OsString {
    name.into()
}

#[cfg(windows)]
fn program(name: &str) -> OsString {
    use std::sync::OnceLock;
    static FOUND: OnceLock<std::sync::Mutex<Vec<(String, OsString)>>> = OnceLock::new();
    let cache = FOUND.get_or_init(Default::default);
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, p)) = cache.iter().find(|(n, _)| n == name) {
        return p.clone();
    }
    let resolved = resolve(name);
    log::info!("using {name}: {}", std::path::Path::new(&resolved).display());
    cache.push((name.to_owned(), resolved.clone()));
    resolved
}

/// Next to our own exe, then each `PATH` folder; the bare name otherwise
/// (`CreateProcess` then reports "not found" as it always did).
#[cfg(windows)]
fn resolve(name: &str) -> OsString {
    let exe = format!("{name}.exe");
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(&exe)));
    let on_path = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join(&exe));
    beside.into_iter().chain(on_path).find(|p| p.is_file()).map(|p| p.into_os_string()).unwrap_or_else(|| name.into())
}

#[cfg(test)]
mod tests {
    #[cfg(not(windows))]
    #[test]
    fn linux_names_are_unchanged() {
        assert_eq!(super::ffmpeg(), "ffmpeg");
        assert_eq!(super::ffprobe(), "ffprobe");
        assert_eq!(super::curl(), "curl");
    }

    #[cfg(windows)]
    #[test]
    fn windows_curl_is_the_system_one() {
        let c = super::curl();
        let c = std::path::Path::new(&c);
        if c.is_absolute() {
            assert!(c.ends_with("System32/curl.exe") || c.ends_with("System32\\curl.exe"), "{c:?}");
        }
    }
}
