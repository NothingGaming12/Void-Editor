//! Where an update's files come from: the release on GitHub, over HTTPS,
//! from GitHub's own hosts only. Used only after the user clicked "Update now".
//!
//! Redirects are followed one at a time so each next address is checked
//! against [`HOSTS`] before anything is asked of it. The system `curl` does
//! the transfer, as for the update check and the caption models.
//!
//! Tests and debug builds can read the files from a folder instead; release
//! builds have no such switch.

use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The hosts a release file may come from: the release page and the two
/// storage hosts GitHub redirects downloads to.
pub const HOSTS: [&str; 3] = ["github.com", "release-assets.githubusercontent.com", "objects.githubusercontent.com"];
/// GitHub uses one redirect; a few more are allowed for changes on its side.
const MAX_HOPS: usize = 5;

/// Why a file did not arrive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GetError {
    Cancelled,
    /// In words for the user.
    Failed(String),
}

/// How much of a file has arrived: bytes so far, and in all when known.
pub type OnProgress<'a> = &'a dyn Fn(u64, Option<u64>);

/// Fetches one file of the release `tag` into `to` (a new file), at most `max` bytes.
pub trait Source: Send + Sync {
    fn get(
        &self,
        tag: &str,
        name: &str,
        to: &Path,
        max: u64,
        progress: OnProgress,
        cancel: &AtomicBool,
    ) -> Result<(), GetError>;
}

/// `url` is `https://<one of HOSTS>/…`, with no user name, port or anything
/// else that could make it mean another host.
pub fn allowed(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let Some((host, _)) = rest.split_once('/') else { return false };
    HOSTS.contains(&host) && !url.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\')
}

/// The release on GitHub.
pub struct GitHub;

impl Source for GitHub {
    fn get(
        &self,
        tag: &str,
        name: &str,
        to: &Path,
        max: u64,
        progress: OnProgress,
        cancel: &AtomicBool,
    ) -> Result<(), GetError> {
        let mut url = format!("{}/download/{tag}/{name}", super::RELEASES_URL);
        for _ in 0..MAX_HOPS {
            if !allowed(&url) {
                return Err(GetError::Failed("GitHub sent the download to an unexpected address.".into()));
            }
            match transfer(&url, to, max, progress, cancel)? {
                None => return Ok(()),
                Some(next) => url = next,
            }
        }
        Err(GetError::Failed("GitHub redirected the download too many times.".into()))
    }
}

/// The `curl` arguments for one hop: no config file, HTTPS only, no redirects
/// followed, bounded size, and giving up on a stalled connection.
pub(super) fn curl_arguments(url: &str, to: &Path, headers: &Path, max: u64) -> Vec<std::ffi::OsString> {
    let max = max.to_string();
    let mut a: Vec<std::ffi::OsString> = [
        "-q",
        "--silent",
        "--show-error",
        "--proto",
        "=https",
        "--connect-timeout",
        "20",
        "--speed-limit",
        "1000",
        "--speed-time",
        "60",
        "--max-filesize",
        &max,
        "-A",
        concat!("void-editor/", env!("CARGO_PKG_VERSION")),
        "-w",
        "%{http_code}\n%{redirect_url}",
        "--output",
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    a.extend([to.into(), "--dump-header".into(), headers.into(), "--url".into(), url.into()]);
    a
}

/// `Content-Length` in the header lines `curl` wrote so far.
fn content_length(headers: &str) -> Option<u64> {
    headers.lines().find_map(|l| {
        let (name, value) = l.split_once(':')?;
        name.trim().eq_ignore_ascii_case("content-length").then(|| value.trim().parse().ok())?
    })
}

/// One request. `Some(address)` when the answer was a redirect.
fn transfer(
    url: &str,
    to: &Path,
    max: u64,
    progress: OnProgress,
    cancel: &AtomicBool,
) -> Result<Option<String>, GetError> {
    let headers = to.with_extension("headers");
    let _ = std::fs::remove_file(&headers);
    let mut cmd = void_media::process::command(void_media::tools::curl());
    cmd.args(curl_arguments(url, to, &headers, max));
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = void_media::process::spawn_tied(&mut cmd)
        .map_err(|e| GetError::Failed(format!("Couldn't run curl, which downloads the update: {e}")))?;
    let stop = |child: &mut std::process::Child, e: GetError| {
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_file(&headers);
        Err(e)
    };
    let mut total = None;
    let status = loop {
        if cancel.load(Ordering::SeqCst) {
            return stop(&mut child, GetError::Cancelled);
        }
        let done = std::fs::metadata(to).map_or(0, |m| m.len());
        if done > max {
            return stop(&mut child, GetError::Failed("The download is larger than an update can be.".into()));
        }
        total = total.or_else(|| content_length(&std::fs::read_to_string(&headers).unwrap_or_default()));
        progress(done, total);
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return stop(&mut child, GetError::Failed(e.to_string())),
        }
    };
    let _ = std::fs::remove_file(&headers);
    // Both are short, so they fit the pipes and can be read after the exit.
    let (mut out, mut err) = (String::new(), String::new());
    if let Some(mut o) = child.stdout.take() {
        let _ = o.read_to_string(&mut out);
    }
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut err);
    }
    if !status.success() {
        return Err(GetError::Failed(curl_failure(status.code(), err.trim())));
    }
    let (code, next) = out.split_once('\n').unwrap_or((&out, ""));
    match code.trim() {
        "200" => Ok(None),
        "301" | "302" | "303" | "307" | "308" if !next.trim().is_empty() => Ok(Some(next.trim().to_string())),
        "404" => Err(GetError::Failed("This release has no download for this computer yet. Try again later.".into())),
        "403" | "429" => Err(GetError::Failed("GitHub is limiting requests right now. Try again later.".into())),
        c => Err(GetError::Failed(format!("GitHub answered with an error (HTTP {c}). Try again later."))),
    }
}

/// `curl`'s exit code in words.
fn curl_failure(code: Option<i32>, why: &str) -> String {
    match code {
        Some(5..=7) => "Couldn't reach GitHub. Check your internet connection and try again.".into(),
        Some(18 | 52 | 55 | 56 | 92) => "The connection was lost before the download finished. Try again.".into(),
        Some(28) => "GitHub didn't answer in time, or the download stalled. Try again later.".into(),
        Some(23) => "Couldn't write the download: is the disk full?".into(),
        Some(63) => "The download is larger than an update can be.".into(),
        Some(35 | 51 | 58 | 60) => format!("Couldn't make a secure connection to GitHub ({why})."),
        _ => format!("The download failed ({why})."),
    }
}

/// A folder standing in for the release: `<folder>/<name>`. Tests and debug
/// builds only; a release build has no way to choose it.
#[cfg(any(test, debug_assertions))]
pub struct Folder(pub std::path::PathBuf);

#[cfg(any(test, debug_assertions))]
impl Source for Folder {
    fn get(
        &self,
        _tag: &str,
        name: &str,
        to: &Path,
        max: u64,
        progress: OnProgress,
        cancel: &AtomicBool,
    ) -> Result<(), GetError> {
        use std::io::Write;
        let fail = |e: std::io::Error| GetError::Failed(format!("{name}: {e}"));
        let mut from = std::fs::File::open(self.0.join(name)).map_err(fail)?;
        let total = from.metadata().map_err(fail)?.len();
        let mut out = std::fs::File::create(to).map_err(fail)?;
        let (mut buf, mut done) = (vec![0u8; 1 << 20], 0);
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(GetError::Cancelled);
            }
            let n = from.read(&mut buf).map_err(fail)?;
            if n == 0 {
                return Ok(());
            }
            done += n as u64;
            if done > max {
                return Err(GetError::Failed("The download is larger than an update can be.".into()));
            }
            out.write_all(&buf[..n]).map_err(fail)?;
            progress(done, Some(total));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_githubs_hosts_over_https() {
        for ok in [
            "https://github.com/NothingGaming12/Void-Editor/releases/download/v1.2.0/SHA256SUMS",
            "https://release-assets.githubusercontent.com/x?sig=1",
            "https://objects.githubusercontent.com/x",
        ] {
            assert!(allowed(ok), "{ok}");
        }
        for bad in [
            "http://github.com/x",
            "https://github.com.evil.example/x",
            "https://github.com@evil.example/x",
            "https://evil.example/github.com/",
            "https://github.com:8443/x",
            "https://raw.githubusercontent.com/x",
            "https://GITHUB.com/x",
            "https://github.com",
            "https://github.com\\@evil.example/x",
            "file:///etc/passwd",
            "",
        ] {
            assert!(!allowed(bad), "{bad}");
        }
    }

    #[test]
    fn curl_is_bounded_and_follows_nothing_by_itself() {
        let a = curl_arguments("https://github.com/x", Path::new("/t/f"), Path::new("/t/h"), 77);
        let a: Vec<_> = a.iter().map(|s| s.to_str().unwrap()).collect();
        assert_eq!(a[0], "-q", "the user's curl configuration is not read");
        assert!(!a.iter().any(|s| *s == "--location" || *s == "-L" || *s == "--insecure"));
        assert!(
            a.windows(2).any(|w| w == ["--proto", "=https"]) && a.windows(2).any(|w| w == ["--max-filesize", "77"])
        );
        assert_eq!(content_length("HTTP/2 200\r\nContent-Length: 42\r\n"), Some(42));
        assert_eq!(content_length("HTTP/2 200\r\n"), None);
    }

    #[test]
    fn failures_are_in_words() {
        assert!(curl_failure(Some(6), "x").contains("internet connection"));
        assert!(curl_failure(Some(18), "x").contains("lost before"));
        assert!(curl_failure(Some(99), "odd").contains("odd"));
    }
}
