//! The update checker. **The only automatic network request in the program.**
//!
//! At most once a day (and on "Check now"), a background thread makes one
//! HTTPS GET to GitHub's "latest release" endpoint for this repository and
//! compares the tag with the running version. Nothing about the user or the
//! machine is sent (no id, no system information; the `User-Agent` is the
//! program name and version, which GitHub requires). It never downloads or
//! installs anything: a newer release only shows a notice with a link that
//! opens the release page in the browser.
//!
//! Failures (no network, no `curl`, timeouts, rate limits, a repository
//! without releases) are silent and logged at debug level.
//!
//! The request goes through the system `curl`, as model downloads do, so the
//! program gains no HTTP/TLS dependency. The [`Http`] trait lets tests use a
//! fake client.

use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The endpoint: the latest published, non-draft, non-prerelease release.
pub const API_URL: &str = "https://api.github.com/repos/NothingGaming12/Void-Editor/releases/latest";
/// Where release pages live; links from the API are only opened under it.
pub const RELEASES_URL: &str = "https://github.com/NothingGaming12/Void-Editor/releases";
/// Seconds between automatic checks.
pub const INTERVAL_SECS: u64 = 24 * 60 * 60;
/// How long after start-up the first automatic check waits, so it never
/// competes with loading a project.
const STARTUP_DELAY: Duration = Duration::from_secs(5);
/// How often the running program looks at whether a check is due.
const POLL_EVERY: Duration = Duration::from_secs(30 * 60);

// ----------------------------------------------------------------- versions

/// One dot-separated part of a pre-release (`beta`, `2`).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ident {
    Num(u64),
    Text(String),
}

impl Ord for Ident {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering::*;
        match (self, other) {
            (Ident::Num(a), Ident::Num(b)) => a.cmp(b),
            (Ident::Num(_), Ident::Text(_)) => Less,
            (Ident::Text(_), Ident::Num(_)) => Greater,
            (Ident::Text(a), Ident::Text(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for Ident {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// A semantic version: `1.2.3`, optionally `v`-prefixed, with a pre-release
/// (`-beta.1`) and build metadata (`+abc`, ignored). Missing minor and patch
/// are 0 (`v2` is 2.0.0).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    core: [u64; 3],
    pre: Vec<Ident>,
}

impl Version {
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
        let s = s.split('+').next()?;
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (s, None),
        };
        let mut nums = [0u64; 3];
        for (n, part) in core.split('.').enumerate() {
            *nums.get_mut(n)? = part.parse().ok()?;
        }
        let pre = match pre {
            None => vec![],
            Some("") => return None,
            Some(p) => p
                .split('.')
                .map(|id| {
                    if id.is_empty() {
                        None
                    } else {
                        Some(id.parse().map(Ident::Num).unwrap_or_else(|_| Ident::Text(id.to_string())))
                    }
                })
                .collect::<Option<_>>()?,
        };
        Some(Self { core: nums, pre })
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering::*;
        self.core.cmp(&other.core).then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
            (true, true) => Equal,
            (true, false) => Greater, // a release is newer than its own pre-releases
            (false, true) => Less,
            (false, false) => self.pre.cmp(&other.pre),
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// `latest` is a newer version than `running`. Anything unparsable is "no".
pub fn is_newer(latest: &str, running: &str) -> bool {
    match (Version::parse(latest), Version::parse(running)) {
        (Some(l), Some(r)) => l > r,
        _ => false,
    }
}

// ----------------------------------------------------------------- throttle

/// An automatic check is due: enabled, and none for a day. A clock that went
/// backwards (the last check is in the future) counts as due, so a wrong
/// clock cannot switch the check off for good.
pub fn due(enabled: bool, last_check: u64, now: u64) -> bool {
    enabled && (last_check == 0 || last_check > now || now - last_check >= INTERVAL_SECS)
}

/// Seconds since the Unix epoch.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// "never", "just now", "5 minutes ago", "3 hours ago", "2 days ago".
pub fn ago(last: u64, now: u64) -> String {
    if last == 0 {
        return "never".into();
    }
    let s = now.saturating_sub(last);
    let (n, unit) = match s {
        0..=59 => return "just now".into(),
        60..=3599 => (s / 60, "minute"),
        3600..=86399 => (s / 3600, "hour"),
        _ => (s / 86400, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

// --------------------------------------------------------------------- HTTP

/// A response: status and body.
#[derive(Clone, Debug)]
pub struct Response {
    pub status: u16,
    pub body: String,
}

/// Why no response arrived.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchError {
    /// Could not reach the server (offline, DNS, refused).
    Offline(String),
    Timeout,
    /// Anything else, including `curl` not being installed.
    Other(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::Offline(e) => write!(f, "offline: {e}"),
            FetchError::Timeout => write!(f, "timed out"),
            FetchError::Other(e) => write!(f, "{e}"),
        }
    }
}

/// One HTTPS GET. Implemented by [`Curl`]; tests use fakes.
pub trait Http: Send + Sync {
    fn get(&self, url: &str, user_agent: &str) -> Result<Response, FetchError>;
}

/// `curl`: no config file, HTTPS only, 10 s limit, 1 MB limit, redirects
/// followed. Sends the URL, `Accept` and `User-Agent` and what curl always
/// sends; no cookies, no body.
pub struct Curl;

impl Http for Curl {
    fn get(&self, url: &str, user_agent: &str) -> Result<Response, FetchError> {
        let out = void_media::process::command(void_media::tools::curl())
            .args(["-q", "--silent", "--show-error", "--location", "--proto", "=https", "--proto-redir", "=https"])
            .args(["--connect-timeout", "5", "--max-time", "10", "--max-filesize", "1048576"])
            .args(["-H", "Accept: application/vnd.github+json", "-A", user_agent])
            .args(["-w", "\n%{http_code}", url])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| FetchError::Other(format!("cannot run curl: {e}")))?;
        let text = String::from_utf8_lossy(&out.stdout);
        if out.status.success() {
            let (body, code) = text.rsplit_once('\n').unwrap_or(("", &text));
            let status = code.trim().parse().map_err(|_| FetchError::Other(format!("odd status {code:?}")))?;
            return Ok(Response { status, body: body.to_string() });
        }
        let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(match out.status.code() {
            Some(28) => FetchError::Timeout,
            Some(5..=7) | Some(35) | Some(52) | Some(55) | Some(56) | Some(60) => FetchError::Offline(why),
            _ => FetchError::Other(why),
        })
    }
}

// ------------------------------------------------------------------ result

/// A release newer than the running version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    /// Page of the release (notes and downloads), always under [`RELEASES_URL`].
    pub url: String,
}

/// What a completed check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// The latest release is not newer than this build.
    UpToDate,
    /// There are no published releases (404).
    NoReleases,
    Newer(Release),
}

/// Why a check gave no answer. All are silent for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckError {
    Fetch(FetchError),
    /// 403 / 429: rate limited. Try again later.
    RateLimited,
    /// Another status or a body without a usable tag.
    Unexpected(String),
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CheckError::Fetch(e) => write!(f, "{e}"),
            CheckError::RateLimited => write!(f, "rate limited"),
            CheckError::Unexpected(e) => write!(f, "{e}"),
        }
    }
}

/// Ask GitHub for the latest release and compare with `running`.
pub fn check(http: &dyn Http, running: &str) -> Result<Found, CheckError> {
    let ua = format!("void-editor/{running}");
    let resp = http.get(API_URL, &ua).map_err(CheckError::Fetch)?;
    match resp.status {
        200 => {}
        404 => return Ok(Found::NoReleases),
        403 | 429 => return Err(CheckError::RateLimited),
        s => return Err(CheckError::Unexpected(format!("HTTP {s}"))),
    }
    let fields = json_fields(&resp.body);
    let text = |k: &str| match fields.iter().find(|(n, _)| n == k) {
        Some((_, Json::Str(s))) => Some(s.clone()),
        _ => None,
    };
    let flag = |k: &str| matches!(fields.iter().find(|(n, _)| n == k), Some((_, Json::Bool(true))));
    if flag("draft") || flag("prerelease") {
        return Ok(Found::UpToDate);
    }
    let tag = text("tag_name").ok_or_else(|| CheckError::Unexpected("no tag_name".into()))?;
    if Version::parse(&tag).is_none() {
        return Err(CheckError::Unexpected(format!("unreadable tag {tag:?}")));
    }
    if !is_newer(&tag, running) {
        return Ok(Found::UpToDate);
    }
    let url =
        text("html_url").filter(|u| u.starts_with(RELEASES_URL)).unwrap_or_else(|| format!("{RELEASES_URL}/latest"));
    Ok(Found::Newer(Release { tag, url }))
}

// -------------------------------------------------------------- JSON fields

/// A top-level JSON value, as far as the checker cares.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Json {
    Str(String),
    Bool(bool),
    Other,
}

/// The top-level fields of a JSON object: strings and booleans decoded,
/// everything else (numbers, nulls, nested objects and arrays) as `Other`.
/// Tolerant: stops at the first thing it cannot read.
fn json_fields(text: &str) -> Vec<(String, Json)> {
    let b: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut out = vec![];
    let ws = |i: &mut usize| {
        while *i < b.len() && b[*i].is_whitespace() {
            *i += 1;
        }
    };
    ws(&mut i);
    if b.get(i) != Some(&'{') {
        return out;
    }
    i += 1;
    loop {
        ws(&mut i);
        if b.get(i) == Some(&',') {
            i += 1;
            continue;
        }
        let Some(key) = json_string(&b, &mut i) else { return out };
        ws(&mut i);
        if b.get(i) != Some(&':') {
            return out;
        }
        i += 1;
        ws(&mut i);
        let value = match b.get(i) {
            Some('"') => match json_string(&b, &mut i) {
                Some(s) => Json::Str(s),
                None => return out,
            },
            Some('{') | Some('[') => {
                // Skip the balanced value, honouring strings.
                let mut depth = 0;
                while i < b.len() {
                    match b[i] {
                        '"' => {
                            if json_string(&b, &mut i).is_none() {
                                return out;
                            }
                            continue;
                        }
                        '{' | '[' => depth += 1,
                        '}' | ']' => {
                            depth -= 1;
                            if depth == 0 {
                                i += 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                    i += 1;
                }
                Json::Other
            }
            Some(_) => {
                let start = i;
                while i < b.len() && !matches!(b[i], ',' | '}') && !b[i].is_whitespace() {
                    i += 1;
                }
                match b[start..i].iter().collect::<String>().as_str() {
                    "true" => Json::Bool(true),
                    "false" => Json::Bool(false),
                    _ => Json::Other,
                }
            }
            None => return out,
        };
        out.push((key, value));
        ws(&mut i);
        if b.get(i) == Some(&'}') || i >= b.len() {
            return out;
        }
    }
}

/// A JSON string starting at `b[*i] == '"'`; leaves `*i` after the closing quote.
fn json_string(b: &[char], i: &mut usize) -> Option<String> {
    if b.get(*i) != Some(&'"') {
        return None;
    }
    *i += 1;
    let mut s = String::new();
    while *i < b.len() {
        let c = b[*i];
        *i += 1;
        match c {
            '"' => return Some(s),
            '\\' => {
                let e = *b.get(*i)?;
                *i += 1;
                match e {
                    'n' => s.push('\n'),
                    't' => s.push('\t'),
                    'r' => s.push('\r'),
                    'b' | 'f' => {}
                    'u' => {
                        let hex: String = b.get(*i..*i + 4)?.iter().collect();
                        *i += 4;
                        s.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?).unwrap_or('\u{fffd}'));
                    }
                    other => s.push(other), // " \ /
                }
            }
            c => s.push(c),
        }
    }
    None
}

// ------------------------------------------------------------------ runtime

/// The background checker: at most one request in flight, polled each frame.
pub struct Updates {
    http: Arc<dyn Http>,
    rx: Option<crossbeam_channel::Receiver<Result<Found, CheckError>>>,
    started: Instant,
    last_poll: Option<Instant>,
    /// Version the running program reports (overridable for tests).
    running: String,
}

/// What a finished check changes in the settings.
pub struct Applied {
    pub changed: bool,
    pub found: Result<Found, CheckError>,
}

impl Updates {
    pub fn new() -> Self {
        Self::with_client(Arc::new(Curl), env!("CARGO_PKG_VERSION"))
    }

    pub fn with_client(http: Arc<dyn Http>, running: &str) -> Self {
        Self { http, rx: None, started: Instant::now(), last_poll: None, running: running.to_string() }
    }

    /// A check is running.
    pub fn checking(&self) -> bool {
        self.rx.is_some()
    }

    /// Start a check now (the "Check now" button). Ignored while one runs.
    pub fn check_now(&mut self, ctx: &egui::Context) {
        self.spawn(Duration::ZERO, ctx.clone());
    }

    fn spawn(&mut self, delay: Duration, ctx: egui::Context) {
        if self.rx.is_some() {
            return;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.rx = Some(rx);
        let http = self.http.clone();
        let running = self.running.clone();
        // A panic drops `tx`; `tick` then forgets the check (retried later).
        let spawned = void_media::guard::spawn("update-check", "the update check", move || {
            std::thread::sleep(delay);
            let r = check(http.as_ref(), &running);
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        if spawned.is_err() {
            self.rx = None;
        }
    }

    /// Call every frame. Starts the daily check when it is due (never in the
    /// first moments of a run, never while `hold` is set, e.g. the first-run
    /// welcome is still open) and applies a finished one to `settings`.
    pub fn tick(
        &mut self,
        settings: &mut crate::settings::Settings,
        hold: bool,
        ctx: &egui::Context,
    ) -> Option<Applied> {
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(found) => {
                    self.rx = None;
                    return Some(apply(settings, &found, unix_now()));
                }
                Err(crossbeam_channel::TryRecvError::Empty) => {}
                Err(_) => self.rx = None,
            }
            return None;
        }
        if hold || self.last_poll.is_some_and(|t| t.elapsed() < POLL_EVERY) {
            return None;
        }
        self.last_poll = Some(Instant::now());
        if due(settings.update_check, settings.update_last_check, unix_now()) {
            let wait = STARTUP_DELAY.saturating_sub(self.started.elapsed());
            self.spawn(wait, ctx.clone());
        }
        None
    }
}

impl Default for Updates {
    fn default() -> Self {
        Self::new()
    }
}

/// Record a check's outcome. A completed check (even "no releases") sets the
/// time; a failed one does not, so it is tried again soon, silently.
pub fn apply(settings: &mut crate::settings::Settings, found: &Result<Found, CheckError>, now: u64) -> Applied {
    let before = (settings.update_last_check, settings.update_latest.clone(), settings.update_latest_url.clone());
    match found {
        Ok(f) => {
            settings.update_last_check = now;
            match f {
                Found::Newer(r) => {
                    settings.update_latest = r.tag.clone();
                    settings.update_latest_url = r.url.clone();
                }
                Found::UpToDate | Found::NoReleases => {
                    settings.update_latest.clear();
                    settings.update_latest_url.clear();
                }
            }
        }
        Err(e) => log::debug!("update check: {e}"),
    }
    let after = (settings.update_last_check, settings.update_latest.clone(), settings.update_latest_url.clone());
    Applied { changed: before != after, found: found.clone() }
}

/// A check's outcome in words, for Preferences.
pub fn describe(found: &Result<Found, CheckError>) -> String {
    match found {
        Ok(Found::Newer(r)) => format!("Version {} is available.", r.tag),
        Ok(Found::UpToDate) => "You are up to date.".into(),
        Ok(Found::NoReleases) => "No releases have been published yet.".into(),
        Err(CheckError::Fetch(FetchError::Offline(_))) => {
            "Couldn't reach GitHub (offline?). Nothing was changed.".into()
        }
        Err(CheckError::Fetch(FetchError::Timeout)) => "GitHub didn't answer in time. Try again later.".into(),
        Err(CheckError::RateLimited) => "GitHub is limiting requests right now. Try again later.".into(),
        Err(_) => "Couldn't check for updates right now.".into(),
    }
}

/// The notice to show: a newer release is known and not dismissed. Checked
/// against the *running* version, so a notice goes away after updating.
pub fn notice(settings: &crate::settings::Settings) -> Option<Release> {
    let tag = &settings.update_latest;
    if tag.is_empty() || *tag == settings.update_dismissed || !is_newer(tag, env!("CARGO_PKG_VERSION")) {
        return None;
    }
    let url = if settings.update_latest_url.starts_with(RELEASES_URL) {
        settings.update_latest_url.clone()
    } else {
        format!("{RELEASES_URL}/latest")
    };
    Some(Release { tag: tag.clone(), url })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use std::sync::Mutex;

    #[test]
    fn versions_compare_like_semver() {
        let newer = |a, b| is_newer(a, b);
        assert!(newer("0.2.0", "0.1.0") && newer("1.0.0", "0.9.9") && newer("0.1.10", "0.1.9"));
        assert!(!newer("0.1.0", "0.1.0") && !newer("0.1.0", "0.2.0"));
        // v prefix on either side, and missing parts.
        assert!(newer("v0.2.0", "0.1.0") && newer("V1", "0.9") && !newer("v0.1.0", "0.1.0"));
        // Pre-releases come before their release and order among themselves.
        assert!(newer("0.2.0", "0.2.0-beta.1") && !newer("0.2.0-beta.1", "0.2.0"));
        assert!(newer("0.2.0-beta.2", "0.2.0-beta.1") && newer("0.2.0-beta.10", "0.2.0-beta.9"));
        assert!(newer("0.2.0-rc.1", "0.2.0-beta.7") && newer("0.2.0-beta.1", "0.2.0-beta"));
        assert!(newer("0.2.0-alpha.1", "0.1.9") && newer("0.2.0-1.1", "0.2.0-1"));
        // Build metadata is ignored.
        assert!(!newer("0.1.0+abc", "0.1.0") && !newer("0.1.0", "0.1.0+zzz"));
        // Junk never counts as newer.
        for junk in ["", "latest", "nightly", "1.2.3.4", "1..2", "v", "1.x", "1.0.0-"] {
            assert!(!newer(junk, "0.1.0"), "{junk:?}");
            assert!(!newer("9.9.9", junk), "{junk:?}");
        }
        assert_eq!(Version::parse(" v1.2.3-rc.1+b5 ").unwrap().core, [1, 2, 3]);
    }

    #[test]
    fn automatic_checks_are_throttled_to_once_a_day() {
        let day = INTERVAL_SECS;
        assert!(due(true, 0, 1_000_000), "never checked");
        assert!(!due(true, 1_000_000, 1_000_000 + day - 1));
        assert!(due(true, 1_000_000, 1_000_000 + day));
        assert!(!due(false, 0, 1_000_000), "opt-out wins");
        assert!(!due(false, 5, 5 + 10 * day));
        assert!(due(true, 2_000_000, 1_000_000), "a clock that went back still checks");
        assert_eq!(ago(0, 100), "never");
        assert_eq!(ago(100, 130), "just now");
        assert_eq!(ago(1, 1 + 60), "1 minute ago");
        assert_eq!(ago(1, 1 + 3 * 3600), "3 hours ago");
        assert_eq!(ago(1, 1 + 2 * 86400 + 5), "2 days ago");
    }

    /// Replays a canned answer and counts requests.
    struct Fake {
        answer: Mutex<Result<Response, FetchError>>,
        calls: Mutex<Vec<(String, String)>>,
    }

    impl Fake {
        fn new(answer: Result<Response, FetchError>) -> Arc<Self> {
            Arc::new(Self { answer: Mutex::new(answer), calls: Mutex::new(vec![]) })
        }
    }

    impl Http for Fake {
        fn get(&self, url: &str, ua: &str) -> Result<Response, FetchError> {
            self.calls.lock().unwrap().push((url.into(), ua.into()));
            self.answer.lock().unwrap().clone()
        }
    }

    fn ok(body: &str) -> Result<Response, FetchError> {
        Ok(Response { status: 200, body: body.into() })
    }

    const RELEASE: &str = r#"{"url":"https://api.github.com/x","tag_name":"v0.3.0","name":"Void \"0.3\"",
        "draft":false,"prerelease":false,"assets":[{"name":"a","tag_name":"nested"}],
        "html_url":"https://github.com/NothingGaming12/Void-Editor/releases/tag/v0.3.0","body":"notes {with} braces \" and ]"}"#;

    #[test]
    fn a_newer_release_is_found_and_only_the_documented_request_is_made() {
        let fake = Fake::new(ok(RELEASE));
        let found = check(fake.as_ref(), "0.1.0").unwrap();
        assert_eq!(
            found,
            Found::Newer(Release {
                tag: "v0.3.0".into(),
                url: "https://github.com/NothingGaming12/Void-Editor/releases/tag/v0.3.0".into()
            })
        );
        let calls = fake.calls.lock().unwrap();
        assert_eq!(calls.len(), 1, "exactly one request");
        assert_eq!(calls[0].0, API_URL);
        assert_eq!(calls[0].1, "void-editor/0.1.0", "the user agent is the program and its version, nothing else");
        // Same or older: up to date.
        assert_eq!(check(Fake::new(ok(RELEASE)).as_ref(), "0.3.0").unwrap(), Found::UpToDate);
        assert_eq!(check(Fake::new(ok(RELEASE)).as_ref(), "1.0.0").unwrap(), Found::UpToDate);
    }

    #[test]
    fn links_outside_the_repository_are_not_trusted() {
        let body = RELEASE
            .replace("https://github.com/NothingGaming12/Void-Editor/releases/tag/v0.3.0", "https://evil.example/x");
        match check(Fake::new(ok(&body)).as_ref(), "0.1.0").unwrap() {
            Found::Newer(r) => assert_eq!(r.url, format!("{RELEASES_URL}/latest")),
            f => panic!("{f:?}"),
        }
        let mut s =
            Settings { update_latest: "v9.0.0".into(), update_latest_url: "http://x".into(), ..Settings::default() };
        assert_eq!(notice(&s).unwrap().url, format!("{RELEASES_URL}/latest"));
        s.update_dismissed = "v9.0.0".into();
        assert!(notice(&s).is_none(), "dismissed");
    }

    #[test]
    fn drafts_prereleases_and_odd_bodies_are_not_updates() {
        for patch in [("\"draft\":false", "\"draft\":true"), ("\"prerelease\":false", "\"prerelease\":true")] {
            let body = RELEASE.replace(patch.0, patch.1);
            assert_eq!(check(Fake::new(ok(&body)).as_ref(), "0.1.0").unwrap(), Found::UpToDate);
        }
        for body in
            ["", "not json", "[]", "{}", r#"{"tag_name": 5}"#, r#"{"tag_name":"nightly"}"#, r#"{"tag_name":"v1"#]
        {
            assert!(check(Fake::new(ok(body)).as_ref(), "0.1.0").is_err(), "{body:?}");
        }
        // A nested tag_name does not count; only the top-level one does.
        assert!(check(Fake::new(ok(r#"{"assets":[{"tag_name":"v9.9.9"}]}"#)).as_ref(), "0.1.0").is_err());
    }

    #[test]
    fn no_releases_offline_timeouts_and_rate_limits_are_quiet_non_events() {
        let none = Fake::new(Ok(Response { status: 404, body: r#"{"message":"Not Found"}"#.into() }));
        assert_eq!(check(none.as_ref(), "0.1.0").unwrap(), Found::NoReleases);
        for (answer, want) in [
            (Err(FetchError::Offline("dns".into())), CheckError::Fetch(FetchError::Offline("dns".into()))),
            (Err(FetchError::Timeout), CheckError::Fetch(FetchError::Timeout)),
            (
                Err(FetchError::Other("cannot run curl".into())),
                CheckError::Fetch(FetchError::Other("cannot run curl".into())),
            ),
            (Ok(Response { status: 403, body: "rate limit".into() }), CheckError::RateLimited),
            (Ok(Response { status: 429, body: String::new() }), CheckError::RateLimited),
            (Ok(Response { status: 500, body: String::new() }), CheckError::Unexpected("HTTP 500".into())),
        ] {
            assert_eq!(check(Fake::new(answer).as_ref(), "0.1.0").unwrap_err(), want);
        }
    }

    #[test]
    fn a_completed_check_sets_the_time_and_a_failed_one_does_not() {
        let mut s = Settings::default();
        let newer = Ok(Found::Newer(Release { tag: "v0.3.0".into(), url: format!("{RELEASES_URL}/tag/v0.3.0") }));
        let a = apply(&mut s, &newer, 1000);
        assert!(a.changed && s.update_last_check == 1000 && s.update_latest == "v0.3.0");
        // Offline later: nothing changes, the known notice stays, no new time.
        let a = apply(&mut s, &Err(CheckError::Fetch(FetchError::Offline("x".into()))), 2000);
        assert!(!a.changed && s.update_last_check == 1000 && s.update_latest == "v0.3.0");
        // The repository has no release now: the notice goes.
        apply(&mut s, &Ok(Found::NoReleases), 3000);
        assert!(s.update_last_check == 3000 && s.update_latest.is_empty() && s.update_latest_url.is_empty());
        // Up to date again a day later: only the time moves.
        let a = apply(&mut s, &Ok(Found::UpToDate), 3000);
        assert!(!a.changed);
        // The throttle then holds until a day has passed.
        assert!(
            !due(s.update_check, s.update_last_check, 3000 + 60)
                && due(s.update_check, s.update_last_check, 3000 + INTERVAL_SECS)
        );
    }

    #[test]
    fn the_background_checker_makes_one_request_and_reports_it() {
        let fake = Fake::new(ok(RELEASE));
        let mut up = Updates::with_client(fake.clone(), "0.1.0");
        let ctx = egui::Context::default();
        let mut s = Settings::default();
        up.check_now(&ctx);
        up.check_now(&ctx); // ignored while one runs
        assert!(up.checking());
        let mut applied = None;
        for _ in 0..200 {
            if let Some(a) = up.tick(&mut s, true, &ctx) {
                applied = Some(a);
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let a = applied.expect("the check finishes");
        assert!(a.changed && s.update_latest == "v0.3.0");
        assert_eq!(fake.calls.lock().unwrap().len(), 1);
        assert!(!up.checking());
    }

    #[test]
    fn automatic_checks_wait_for_the_hold_and_respect_the_opt_out() {
        let fake = Fake::new(ok(RELEASE));
        let ctx = egui::Context::default();
        let mut s = Settings { update_check: false, ..Settings::default() };
        let mut up = Updates::with_client(fake.clone(), "0.1.0");
        assert!(up.tick(&mut s, false, &ctx).is_none() && !up.checking(), "opted out: nothing starts");
        s.update_check = true;
        let mut up = Updates::with_client(fake.clone(), "0.1.0");
        up.tick(&mut s, true, &ctx);
        assert!(!up.checking(), "held while the welcome flow is open");
        // Checked an hour ago: not due.
        s.update_last_check = unix_now() - 3600;
        up.tick(&mut s, false, &ctx);
        assert!(!up.checking() && fake.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn json_fields_survive_escapes_nesting_and_garbage() {
        let f = json_fields(r#" {"a":"x\"yA\n","b":true,"c":{"d":"}"},"e":[1,"]"],"f":null,"g":12.5,"h":"z"} "#);
        let names: Vec<_> = f.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["a", "b", "c", "e", "f", "g", "h"]);
        assert_eq!(f[0].1, Json::Str("x\"yA\n".into()));
        assert_eq!(f[1].1, Json::Bool(true));
        assert_eq!(f[6].1, Json::Str("z".into()));
        assert!(json_fields("").is_empty() && json_fields("garbage").is_empty() && json_fields("{\"a\"").is_empty());
    }
}
