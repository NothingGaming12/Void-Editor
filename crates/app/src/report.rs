//! Local bug and crash reports. **Nothing here touches the network.**
//!
//! This module keeps a ring buffer of recent log lines ([`init_logging`]),
//! gathers facts about the machine ([`SysInfo`]), redacts the home directory
//! and user name ([`Redactor`]), assembles the report text ([`assemble`]) and
//! builds a prefilled GitHub "new issue" link that fits URL limits
//! ([`issue_url`]). The user always sees and edits the text before anything
//! leaves the program, and the program itself never sends it.

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

/// The repository issues are filed in.
pub const ISSUES_NEW: &str = "https://github.com/NothingGaming12/Void-Editor/issues/new";
/// Longest prefilled link we build. GitHub and the usual browsers and `xdg-open`
/// handlers accept ~8 000 characters; stay under it.
pub const MAX_URL: usize = 7000;
/// Log lines kept in memory.
const LOG_CAPACITY: usize = 400;
/// Log lines a report includes.
pub const REPORT_LOG_LINES: usize = 80;
/// Heading of the log section, which [`issue_url`] shortens first.
pub const LOG_HEADING: &str = "## Log";

// ---------------------------------------------------------------- logging

fn ring() -> &'static Mutex<VecDeque<String>> {
    static RING: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
    RING.get_or_init(|| Mutex::new(VecDeque::with_capacity(LOG_CAPACITY)))
}

/// `env_logger` plus a copy of every line it prints in the ring buffer.
struct Tee {
    inner: env_logger::Logger,
    start: std::time::Instant,
}

impl log::Log for Tee {
    fn enabled(&self, m: &log::Metadata) -> bool {
        self.inner.enabled(m)
    }

    fn log(&self, r: &log::Record) {
        if !self.inner.matches(r) {
            return;
        }
        self.inner.log(r);
        let mut line =
            format!("{:>9.3} {:<5} {}: {}", self.start.elapsed().as_secs_f64(), r.level(), r.target(), r.args());
        if line.len() > 400 {
            let mut cut = 400;
            while !line.is_char_boundary(cut) {
                cut -= 1;
            }
            line.truncate(cut);
        }
        if let Ok(mut q) = ring().lock() {
            if q.len() == LOG_CAPACITY {
                q.pop_front();
            }
            q.push_back(line);
        }
    }

    fn flush(&self) {
        self.inner.flush();
    }
}

/// Install the logger (what `env_logger::init` did) with the ring buffer.
pub fn init_logging() {
    let inner =
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info,wgpu=warn,naga=warn")).build();
    let max = inner.filter();
    if log::set_boxed_logger(Box::new(Tee { inner, start: std::time::Instant::now() })).is_ok() {
        log::set_max_level(max);
    }
}

/// The last `n` log lines, oldest first. Never blocks: if the buffer is busy
/// (a panic inside the logger), it is empty.
pub fn recent_log(n: usize) -> Vec<String> {
    match ring().try_lock() {
        Ok(q) => q.iter().skip(q.len().saturating_sub(n)).cloned().collect(),
        Err(_) => vec![],
    }
}

// ------------------------------------------------------------ system facts

static GPU: OnceLock<String> = OnceLock::new();
static BACKENDS: Mutex<String> = Mutex::new(String::new());

/// Remember the GPU line (adapter, API, driver) for reports; the panic hook
/// reads this instead of asking the GPU.
pub fn set_gpu(info: &str) {
    let _ = GPU.set(info.to_string());
}

/// Remember the hardware backend summary (`Detection::summary`).
pub fn set_backends(summary: &str) {
    if let Ok(mut b) = BACKENDS.lock() {
        *b = summary.to_string();
    }
}

/// Facts about this build and machine. Collected from memory and two small
/// files, never from the network and never from the GPU.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SysInfo {
    pub version: String,
    pub commit: String,
    pub os: String,
    pub kernel: String,
    pub gpu: String,
    pub backends: String,
}

impl SysInfo {
    pub fn gather() -> Self {
        Self {
            version: env!("CARGO_PKG_VERSION").to_string(),
            commit: env!("VOID_COMMIT").to_string(),
            os: os_name(),
            kernel: kernel(),
            gpu: GPU.get().cloned().unwrap_or_else(|| "unknown (not initialised)".into()),
            backends: BACKENDS
                .try_lock()
                .map(|b| b.clone())
                .ok()
                .filter(|b| !b.is_empty())
                .unwrap_or_else(|| "not detected yet".into()),
        }
    }
}

#[cfg(windows)]
fn os_name() -> String {
    windows_version().0
}

#[cfg(windows)]
fn kernel() -> String {
    windows_version().1
}

/// ("Windows 11 Pro 25H2", "10.0.26200.7462") from the registry
/// (HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion). ProductName still
/// says "Windows 10" on Windows 11, so the build number decides (22000 and up
/// is Windows 11).
#[cfg(windows)]
fn windows_version() -> (String, String) {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW};
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let key = wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let text = |name: &str| -> Option<String> {
        let mut buf = [0u16; 256];
        let mut len = std::mem::size_of_val(&buf) as u32;
        // SAFETY: the buffer and its size in bytes are passed together.
        let r = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                wide(name).as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut len,
            )
        };
        let n = (len as usize / 2).saturating_sub(1).min(buf.len());
        (r == 0).then(|| String::from_utf16_lossy(&buf[..n])).filter(|s| !s.is_empty())
    };
    let number = |name: &str| -> Option<u32> {
        let (mut v, mut len) = (0u32, 4u32);
        // SAFETY: a DWORD out-value and its size.
        let r = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                wide(name).as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut v as *mut u32).cast(),
                &mut len,
            )
        };
        (r == 0).then_some(v)
    };
    let build = text("CurrentBuildNumber").or_else(|| text("CurrentBuild")).unwrap_or_default();
    let mut product = text("ProductName").unwrap_or_else(|| "Windows".into());
    if build.parse::<u32>().is_ok_and(|b| b >= 22000) {
        product = product.replacen("Windows 10", "Windows 11", 1);
    }
    let name = match text("DisplayVersion") {
        Some(v) => format!("{product} {v}"),
        None => product,
    };
    let kernel = match number("UBR") {
        Some(ubr) => format!("10.0.{build}.{ubr}"),
        None => format!("10.0.{build}"),
    };
    (name, kernel)
}

#[cfg(not(windows))]
fn os_name() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|t| t.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string())))
        .unwrap_or_else(|| std::env::consts::OS.to_string())
}

#[cfg(not(windows))]
fn kernel() -> String {
    std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| std::env::consts::ARCH.to_string())
}

// -------------------------------------------------------------- redaction

/// Replaces the home directory with `~` and the user name, where it appears
/// as a path component, with `<user>`.
#[derive(Clone, Debug, Default)]
pub struct Redactor {
    home: Option<String>,
    user: Option<String>,
}

impl Redactor {
    pub fn new(home: Option<&str>, user: Option<&str>) -> Self {
        Self {
            home: home.map(|h| h.trim_end_matches(['/', '\\']).to_string()).filter(|h| h.len() > 1),
            user: user.map(str::to_string).filter(|u| !u.is_empty()),
        }
    }

    /// For this machine: `$HOME` / the platform home, and `$USER` / `$USERNAME`
    /// or the home folder's name.
    pub fn system() -> Self {
        let home = dirs::home_dir();
        let user = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .ok()
            .or_else(|| home.as_ref().and_then(|h| h.file_name()).map(|n| n.to_string_lossy().into_owned()));
        Self::new(home.as_ref().map(|h| h.to_string_lossy()).as_deref(), user.as_deref())
    }

    pub fn apply(&self, text: &str) -> String {
        let mut out = text.to_string();
        if let Some(home) = &self.home {
            out = out.replace(home.as_str(), "~");
            // The same folder written with the other separator.
            let other = if home.contains('\\') { home.replace('\\', "/") } else { home.replace('/', "\\") };
            if other != *home {
                out = out.replace(other.as_str(), "~");
            }
        }
        if let Some(user) = &self.user {
            out = replace_component(&out, user, "<user>");
        }
        out
    }
}

/// Replace `name` where it is a whole path component: preceded by `/` or
/// `\` and followed by a separator or a character that cannot continue a name.
fn replace_component(text: &str, name: &str, with: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(name) {
        let before = rest[..i].chars().next_back().or_else(|| out.chars().next_back());
        let after = rest[i + name.len()..].chars().next();
        let name_char = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
        let starts = matches!(before, Some('/') | Some('\\'));
        let ends = after.is_none_or(|c| !name_char(c));
        out.push_str(&rest[..i]);
        out.push_str(if starts && ends { with } else { name });
        rest = &rest[i + name.len()..];
    }
    out.push_str(rest);
    out
}

// ---------------------------------------------------------------- reports

/// What a report is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bug,
    Crash,
}

/// Everything a report is made of.
#[derive(Clone, Debug)]
pub struct ReportInput {
    /// The user's words ("what happened").
    pub description: String,
    pub sys: SysInfo,
    /// Panic message and backtrace, for crashes.
    pub crash: Option<String>,
    /// Log lines, oldest first.
    pub log: Vec<String>,
}

/// The placeholder under "What happened" in a fresh bug report.
pub const DESCRIPTION_HINT: &str = "(Describe what you did, what you expected and what happened instead.)";

/// The report as Markdown, redacted. This exact text is what the dialog shows.
pub fn assemble(input: &ReportInput, red: &Redactor) -> String {
    let mut s = String::new();
    s.push_str("## What happened\n\n");
    let d = input.description.trim();
    s.push_str(if d.is_empty() { DESCRIPTION_HINT } else { d });
    s.push_str("\n\n## Environment\n\n");
    let i = &input.sys;
    s.push_str(&format!("- Void Editor: {} (commit {})\n", i.version, i.commit));
    s.push_str(&format!("- OS: {} (kernel {})\n", i.os, i.kernel));
    s.push_str(&format!("- GPU: {}\n", i.gpu));
    s.push_str(&format!("- Hardware backends: {}\n", i.backends));
    if let Some(c) = &input.crash {
        s.push_str("\n## Crash\n\n```\n");
        s.push_str(c.trim_end());
        s.push_str("\n```\n");
    }
    s.push_str(&format!("\n{LOG_HEADING} (last {} lines)\n\n```\n", input.log.len()));
    for l in &input.log {
        s.push_str(l);
        s.push('\n');
    }
    s.push_str("```\n");
    red.apply(&s)
}

/// A suggested issue title.
pub fn title_for(kind: Kind, text: &str) -> String {
    let first = text
        .lines()
        .skip_while(|l| !l.starts_with("## What happened"))
        .skip(1)
        .take_while(|l| !l.starts_with("## "))
        .map(str::trim)
        .find(|l| !l.is_empty() && *l != DESCRIPTION_HINT)
        .unwrap_or("");
    let first: String = first.chars().take(70).collect();
    match (kind, first.is_empty()) {
        (Kind::Bug, true) => "Bug report".into(),
        (Kind::Bug, false) => first,
        (Kind::Crash, true) => "Crash report".into(),
        (Kind::Crash, false) => format!("Crash: {first}"),
    }
}

/// Percent-encode for a URL query (everything but unreserved characters).
pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn link(title: &str, body: &str) -> String {
    format!("{ISSUES_NEW}?title={}&body={}", percent_encode(title), percent_encode(body))
}

/// A prefilled "new issue" link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssueLink {
    pub url: String,
    /// The text was shortened to fit; the full report needs "Copy report".
    pub truncated: bool,
}

/// Build the link, shortening the log (oldest lines first) and, if that is not
/// enough, the end of the text, until the URL fits [`MAX_URL`].
pub fn issue_url(title: &str, body: &str) -> IssueLink {
    issue_url_within(title, body, MAX_URL)
}

/// [`issue_url`] with an explicit limit (tests).
pub fn issue_url_within(title: &str, body: &str, max: usize) -> IssueLink {
    let full = link(title, body);
    if full.len() <= max {
        return IssueLink { url: full, truncated: false };
    }
    let note = |dropped: usize| {
        format!("(... {dropped} earlier log lines left out to fit the link; the full report was copied separately)\n")
    };
    // Shorten the fenced log first.
    if let Some(h) = body.find(&format!("\n{LOG_HEADING}")) {
        let (head, section) = body.split_at(h + 1);
        let open = section.find("```\n").map(|i| i + 4);
        let close = section.rfind("```");
        if let (Some(open), Some(close)) = (open, close)
            && open <= close
        {
            let intro = &section[..open];
            let lines: Vec<&str> = section[open..close].lines().collect();
            let build = |keep: usize| {
                let dropped = lines.len() - keep;
                let mut b = String::from(head);
                b.push_str(intro);
                if dropped > 0 {
                    b.push_str(&note(dropped));
                }
                for l in &lines[dropped..] {
                    b.push_str(l);
                    b.push('\n');
                }
                b.push_str("```\n");
                b
            };
            // Largest number of kept lines whose link fits.
            let (mut lo, mut hi) = (0, lines.len());
            while lo < hi {
                let mid = (lo + hi).div_ceil(2);
                if link(title, &build(mid)).len() <= max {
                    lo = mid;
                } else {
                    hi = mid - 1;
                }
            }
            let body = build(lo);
            let url = link(title, &body);
            if url.len() <= max {
                return IssueLink { url, truncated: true };
            }
        }
    }
    // No log section to shorten (or it was not enough): cut the text itself.
    let mut cut = body.len();
    let suffix = "\n\n(... cut to fit the link; the full report was copied separately)";
    loop {
        while cut > 0 && !body.is_char_boundary(cut) {
            cut -= 1;
        }
        let candidate = format!("{}{suffix}", &body[..cut]);
        let url = link(title, &candidate);
        if url.len() <= max || cut == 0 {
            return IssueLink { url, truncated: true };
        }
        // Each lost byte frees up to 3 characters of link; take big steps.
        cut = cut.saturating_sub(((url.len() - max) / 3).max(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_reports_name_the_release_and_build() {
        let (name, kernel) = windows_version();
        assert!(name.starts_with("Windows "), "{name}");
        assert!(kernel.starts_with("10.0.") && kernel.len() > 6, "{kernel}");
        let build: u32 = kernel.split('.').nth(2).unwrap().parse().unwrap();
        // Client editions: build 22000 and up is Windows 11. Server editions
        // (CI runners: Windows Server 2025 is build 26100) keep their name.
        if !name.contains("Server") {
            assert_eq!(name.contains("Windows 11"), build >= 22000, "{name} / {kernel}");
        }
    }
    fn sys() -> SysInfo {
        SysInfo {
            version: "1.2.3".into(),
            commit: "abc1234".into(),
            os: "Arch Linux".into(),
            kernel: "7.0".into(),
            gpu: "AMD Radeon (Vulkan)".into(),
            backends: "VAAPI decode yes".into(),
        }
    }

    fn input(log: Vec<String>) -> ReportInput {
        ReportInput { description: "It froze".into(), sys: sys(), crash: None, log }
    }

    #[test]
    fn redaction_hides_home_and_user_in_paths_only() {
        let r = Redactor::new(Some("/home/nothing"), Some("nothing"));
        assert_eq!(r.apply("open /home/nothing/Videos/a.mp4 failed"), "open ~/Videos/a.mp4 failed");
        assert_eq!(r.apply("/run/media/nothing/disk/x.mp4"), "/run/media/<user>/disk/x.mp4");
        assert_eq!(r.apply("/tmp/nothing"), "/tmp/<user>");
        // Words that merely contain or equal the name are left alone.
        assert_eq!(r.apply("nothing to do; /tmp/nothingness"), "nothing to do; /tmp/nothingness");
        // Windows style, either separator.
        let w = Redactor::new(Some("C:\\Users\\Ann"), Some("Ann"));
        assert_eq!(w.apply("C:\\Users\\Ann\\clip.mp4 and C:/Users/Ann/x"), "~\\clip.mp4 and ~/x");
        assert_eq!(w.apply("D:\\Users\\Ann\\x"), "D:\\Users\\<user>\\x");
        // Nothing to hide: unchanged. A root "home" is ignored.
        assert_eq!(Redactor::new(None, None).apply("/home/x"), "/home/x");
        assert_eq!(Redactor::new(Some("/"), None).apply("/home/x"), "/home/x");
    }

    #[test]
    fn reports_hold_the_facts_the_description_and_the_log_redacted() {
        let r = Redactor::new(Some("/home/nothing"), Some("nothing"));
        let mut i =
            input(vec!["  1.000 INFO  void: opened /home/nothing/a.mp4".into(), "  2.000 WARN  void: slow".into()]);
        i.description = "Crashed while opening /home/nothing/a.mp4".into();
        let t = assemble(&i, &r);
        assert!(t.starts_with("## What happened\n\nCrashed while opening ~/a.mp4\n"), "{t}");
        for want in [
            "Void Editor: 1.2.3 (commit abc1234)",
            "OS: Arch Linux (kernel 7.0)",
            "GPU: AMD Radeon",
            "VAAPI decode yes",
        ] {
            assert!(t.contains(want), "{want}");
        }
        assert!(t.contains("## Log (last 2 lines)") && t.contains("opened ~/a.mp4"));
        assert!(!t.contains("/home/nothing"));
        // Empty description: the hint stays so the text can be edited in place.
        i.description = " ".into();
        assert!(assemble(&i, &r).contains(DESCRIPTION_HINT));
        // A crash adds its own section before the log.
        i.crash = Some("panicked at src/x.rs:1\nbacktrace".into());
        let t = assemble(&i, &r);
        assert!(t.find("## Crash").unwrap() < t.find(LOG_HEADING).unwrap());
    }

    #[test]
    fn titles_come_from_the_first_line_of_the_description() {
        let r = Redactor::default();
        let mut i = input(vec![]);
        assert_eq!(title_for(Kind::Bug, &assemble(&i, &r)), "It froze");
        i.description = String::new();
        assert_eq!(title_for(Kind::Bug, &assemble(&i, &r)), "Bug report");
        assert_eq!(title_for(Kind::Crash, &assemble(&i, &r)), "Crash report");
        i.description = "x".repeat(200);
        assert_eq!(title_for(Kind::Bug, &assemble(&i, &r)).chars().count(), 70);
    }

    #[test]
    fn percent_encoding_is_strict() {
        assert_eq!(percent_encode("a b&c=d\n~é"), "a%20b%26c%3Dd%0A~%C3%A9");
    }

    #[test]
    fn short_reports_get_their_full_link() {
        let body = assemble(&input(vec!["x".into()]), &Redactor::default());
        let l = issue_url("T", &body);
        assert!(!l.truncated && l.url.starts_with(ISSUES_NEW) && l.url.contains("?title=T&body="));
        assert!(l.url.len() <= MAX_URL);
    }

    #[test]
    fn long_logs_lose_their_oldest_lines_first() {
        let log: Vec<String> = (0..500).map(|n| format!("{n:>9} INFO  void: line number {n} of the log")).collect();
        let body = assemble(&input(log), &Redactor::default());
        let l = issue_url("Bug report", &body);
        assert!(l.truncated && l.url.len() <= MAX_URL, "{}", l.url.len());
        // Decode and look: head intact, newest line kept, oldest gone, note present.
        let decoded = percent_decode(l.url.split("&body=").nth(1).unwrap());
        assert!(decoded.starts_with("## What happened\n\nIt froze"));
        assert!(decoded.contains("line number 499") && !decoded.contains("line number 0 of"));
        assert!(decoded.contains("earlier log lines left out"));
        assert!(decoded.trim_end().ends_with("```"), "fence is closed");
        // The kept lines are the newest ones, in order, and as many as fit.
        let kept: Vec<usize> =
            decoded.lines().filter_map(|l| l.split("line number ").nth(1)?.split(' ').next()?.parse().ok()).collect();
        assert_eq!(*kept.last().unwrap(), 499);
        assert!(kept.windows(2).all(|w| w[1] == w[0] + 1));
        let one_more = issue_url_within("Bug report", &body, l.url.len() + 400);
        assert!(one_more.url.len() > l.url.len(), "a bigger limit keeps more");
    }

    #[test]
    fn text_without_a_log_is_cut_at_a_character_boundary() {
        let body = "é".repeat(5000);
        let l = issue_url_within("T", &body, 2000);
        assert!(l.truncated && l.url.len() <= 2000);
        assert!(percent_decode(l.url.split("&body=").nth(1).unwrap()).contains("cut to fit the link"));
    }

    #[test]
    fn log_lines_are_kept_in_order_and_capped() {
        // The ring is process-wide: only check what this test writes.
        {
            let mut q = ring().lock().unwrap();
            q.clear();
            for n in 0..(LOG_CAPACITY + 10) {
                if q.len() == LOG_CAPACITY {
                    q.pop_front();
                }
                q.push_back(format!("l{n}"));
            }
        }
        let last = recent_log(3);
        assert_eq!(
            last,
            vec![format!("l{}", LOG_CAPACITY + 7), format!("l{}", LOG_CAPACITY + 8), format!("l{}", LOG_CAPACITY + 9)]
        );
        assert!(recent_log(10_000).len() <= LOG_CAPACITY);
    }

    fn percent_decode(s: &str) -> String {
        let b = s.as_bytes();
        let mut out = vec![];
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%' {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
                i += 3;
            } else {
                out.push(b[i]);
                i += 1;
            }
        }
        String::from_utf8(out).unwrap()
    }
}
