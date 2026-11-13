//! Opening links in the browser and folders in the file manager, never silently.
//!
//! **Why this exists:** eframe is built with `default-features = false` and
//! without its `links` feature, so egui's `open_url` (what `hyperlink_to`
//! sends) only logs "feature links not enabled" and nothing opens. (Its
//! `clipboard` feature is off too, so `copy_text` does nothing either.)
//! Enabling them would pull in new crates (`webbrowser`, `smithay-clipboard`).
//!
//! One [`Opener`] is shared by About, Storage, Export and the render queue:
//! 1. egui's `open_url`, only when the build can actually do it
//!    ([`EGUI_OPENS_URLS`]; egui gives no result, so it ends the chain);
//! 2. the platform openers in order ([`external_methods`]): `xdg-open`, then
//!    `gio open` on Linux; `explorer` / `cmd /C start` on Windows;
//! 3. if every one fails: a status-bar message with the URL or path, and
//!    the text copied to the clipboard (egui, then `wl-copy` / `xclip` /
//!    `xsel` on Linux).
//!
//! The external steps run on a short-lived thread (a handler may take a
//! moment), and the failure message comes back through [`Opener::poll`].

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// Whether egui's `open_url` really opens anything in this build: false
/// because eframe's `links` feature is off (see the module docs). Turn it
/// on together with that feature.
pub const EGUI_OPENS_URLS: bool = false;

/// How long to wait for an opener to exit. One still running after this
/// (some handlers stay in the foreground) counts as having opened it.
const WAIT: Duration = Duration::from_secs(3);

/// What to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Url(String),
    Folder(PathBuf),
}

impl Target {
    fn text(&self) -> String {
        match self {
            Target::Url(u) => u.clone(),
            Target::Folder(p) => p.display().to_string(),
        }
    }
}

/// One way of opening a target.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Method {
    /// `ctx.open_url` (URLs only, and only when [`EGUI_OPENS_URLS`]).
    Egui,
    XdgOpen,
    GioOpen,
    /// Windows: `explorer <folder>`.
    Explorer,
    /// Windows: `cmd /C start "" <url>`.
    Start,
}

impl Method {
    pub fn name(self) -> &'static str {
        match self {
            Method::Egui => "egui open_url",
            Method::XdgOpen => "xdg-open",
            Method::GioOpen => "gio open",
            Method::Explorer => "explorer",
            Method::Start => "start",
        }
    }

    /// The command for `target` (`None` for [`Method::Egui`]).
    pub fn command(self, target: &Target) -> Option<Command> {
        let arg = target.text();
        let mut cmd = match self {
            Method::Egui => return None,
            Method::XdgOpen => Command::new("xdg-open"),
            Method::GioOpen => {
                let mut c = Command::new("gio");
                c.arg("open");
                c
            }
            Method::Explorer => Command::new("explorer"),
            Method::Start => {
                let mut c = Command::new("cmd");
                c.args(["/C", "start", ""]);
                c
            }
        };
        cmd.arg(arg).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        Some(cmd)
    }
}

/// The platform openers to try for `target`, in order.
pub fn external_methods(target: &Target) -> Vec<Method> {
    if cfg!(windows) {
        match target {
            Target::Url(_) => vec![Method::Start, Method::Explorer],
            Target::Folder(_) => vec![Method::Explorer],
        }
    } else {
        vec![Method::XdgOpen, Method::GioOpen]
    }
}

/// The whole order for `target`: egui first for URLs when `egui_works`, then
/// [`external_methods`].
pub fn methods(target: &Target, egui_works: bool) -> Vec<Method> {
    let egui = egui_works && matches!(target, Target::Url(_));
    egui.then_some(Method::Egui).into_iter().chain(external_methods(target)).collect()
}

/// Try `methods` in order with `launch` until one reports success; returns
/// the one that worked, or `None` when all failed.
pub fn run_chain(
    target: &Target,
    methods: &[Method],
    mut launch: impl FnMut(Method, &Target) -> bool,
) -> Option<Method> {
    methods.iter().copied().find(|&m| launch(m, target))
}

/// Run `m` for real: spawned, then waited on for up to [`WAIT`]. Exit 0 or
/// still running = success; not installed or a non-zero exit = failure.
fn launch(m: Method, target: &Target) -> bool {
    let Some(mut cmd) = m.command(target) else { return false };
    let Ok(mut child) = cmd.spawn() else { return false };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if start.elapsed() < WAIT => std::thread::sleep(Duration::from_millis(40)),
            Ok(None) => return true,
            Err(_) => return false,
        }
    }
}

/// Clipboard programs to try on Linux, in order (Wayland first when running there).
pub fn clipboard_commands(wayland: bool) -> Vec<(&'static str, &'static [&'static str])> {
    let x11: [(&'static str, &'static [&'static str]); 2] =
        [("xclip", &["-selection", "clipboard"]), ("xsel", &["--clipboard", "--input"])];
    let mut list = vec![];
    if wayland {
        list.push(("wl-copy", &[][..]));
    }
    list.extend(x11);
    list
}

/// Put `text` on the clipboard with a system program (egui's own clipboard
/// is compiled out). Returns whether one worked.
pub fn copy_with_system(text: &str) -> bool {
    use std::io::Write;
    if cfg!(windows) {
        return false;
    }
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    clipboard_commands(wayland).into_iter().any(|(program, args)| {
        let Ok(mut child) =
            Command::new(program).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
        else {
            return false;
        };
        let wrote = child.stdin.take().is_some_and(|mut s| s.write_all(text.as_bytes()).is_ok());
        // wl-copy and xclip stay running to serve the selection: a live child counts.
        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return wrote && status.success(),
                Ok(None) if start.elapsed() < Duration::from_millis(500) => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Ok(None) => return wrote,
                Err(_) => return false,
            }
        }
    })
}

/// Copy `text` to the clipboard: egui (works if its clipboard feature is
/// ever on), and a system program in the background.
pub fn copy_text(ctx: &egui::Context, text: String) {
    ctx.copy_text(text.clone());
    std::thread::Builder::new()
        .name("clipboard".into())
        .spawn(move || {
            if !copy_with_system(&text) {
                log::warn!("couldn't copy to the clipboard (install wl-clipboard, xclip or xsel)");
            }
        })
        .ok();
}

/// The message shown when nothing could open `target`.
pub fn failure_message(target: &Target, tried: &[Method], copied: bool) -> String {
    let names: Vec<&str> = tried.iter().map(|m| m.name()).collect();
    let what = match target {
        Target::Url(_) => "the link",
        Target::Folder(_) => "the folder",
    };
    let tail = if copied { " It is copied to the clipboard." } else { "" };
    format!("Couldn't open {what} {} (tried {}).{tail}", target.text(), names.join(", "))
}

/// The shared opener (one per window).
pub struct Opener {
    ctx: egui::Context,
    tx: Sender<String>,
    rx: Receiver<String>,
}

impl Opener {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = channel();
        Self { ctx, tx, rx }
    }

    /// Open `url` in the browser.
    pub fn open_url(&self, url: &str) {
        self.open(Target::Url(url.to_string()));
    }

    /// Open `dir` in the file manager.
    pub fn open_folder(&self, dir: &Path) {
        if !dir.is_dir() {
            let _ = self.tx.send(format!("The folder {} doesn't exist (yet).", dir.display()));
            self.ctx.request_repaint();
            return;
        }
        self.open(Target::Folder(dir.to_path_buf()));
    }

    fn open(&self, target: Target) {
        let order = methods(&target, EGUI_OPENS_URLS);
        if order.first() == Some(&Method::Egui) {
            // egui reports nothing back: trusting it is the point of the flag.
            self.ctx.open_url(egui::OpenUrl::new_tab(target.text()));
            return;
        }
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::Builder::new()
            .name("opener".into())
            .spawn(move || {
                if let Some(m) = run_chain(&target, &order, launch) {
                    log::info!("opened {} with {}", target.text(), m.name());
                    return;
                }
                let copied = copy_with_system(&target.text());
                let message = failure_message(&target, &order, copied);
                log::warn!("{message}");
                let _ = tx.send(message);
                ctx.request_repaint();
            })
            .ok();
    }

    /// A failure to show in the status bar (call every frame).
    pub fn poll(&self) -> Option<String> {
        self.rx.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url() -> Target {
        Target::Url("https://example.org/x".into())
    }

    #[test]
    fn urls_try_egui_only_when_it_works_then_the_platform_openers_in_order() {
        let folder = Target::Folder("/tmp".into());
        if cfg!(windows) {
            assert_eq!(methods(&url(), true), vec![Method::Egui, Method::Start, Method::Explorer]);
            assert_eq!(methods(&folder, true), vec![Method::Explorer]);
        } else {
            assert_eq!(methods(&url(), true), vec![Method::Egui, Method::XdgOpen, Method::GioOpen]);
            assert_eq!(methods(&url(), false), vec![Method::XdgOpen, Method::GioOpen]);
            assert_eq!(methods(&folder, true), vec![Method::XdgOpen, Method::GioOpen], "folders never go to egui");
        }
        const { assert!(!EGUI_OPENS_URLS, "eframe's links feature is off; see the module docs") };
    }

    #[test]
    fn the_chain_stops_at_the_first_success_and_reports_total_failure() {
        let order = [Method::Egui, Method::XdgOpen, Method::GioOpen];
        let mut tried = vec![];
        let got = run_chain(&url(), &order, |m, _| {
            tried.push(m);
            m == Method::GioOpen
        });
        assert_eq!(got, Some(Method::GioOpen));
        assert_eq!(tried, order, "each one in order until one works");
        let mut tried = vec![];
        assert_eq!(
            run_chain(&url(), &order, |m, _| {
                tried.push(m);
                m == Method::XdgOpen
            }),
            Some(Method::XdgOpen)
        );
        assert_eq!(tried, [Method::Egui, Method::XdgOpen], "gio is not tried after xdg-open worked");
        assert_eq!(run_chain(&url(), &order, |_, _| false), None);
    }

    #[test]
    fn commands_pass_the_target_as_one_argument() {
        let t = Target::Folder("/home/me/My Videos".into());
        let cmd = Method::GioOpen.command(&t).unwrap();
        assert_eq!(cmd.get_program(), "gio");
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["open", "/home/me/My Videos"]);
        let cmd = Method::XdgOpen.command(&url()).unwrap();
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["https://example.org/x"]);
        assert!(Method::Egui.command(&url()).is_none());
    }

    #[test]
    fn a_missing_opener_fails_and_the_message_names_the_target() {
        // A program that doesn't exist counts as a failure, not a hang.
        let mut cmd = Command::new("void-editor-no-such-opener");
        assert!(cmd.spawn().is_err());
        let msg = failure_message(&url(), &[Method::XdgOpen, Method::GioOpen], true);
        assert!(msg.contains("https://example.org/x") && msg.contains("xdg-open, gio open"), "{msg}");
        assert!(msg.contains("copied to the clipboard"));
        let msg = failure_message(&Target::Folder("/x".into()), &[Method::XdgOpen], false);
        assert!(msg.contains("folder /x") && !msg.contains("clipboard"), "{msg}");
    }

    #[test]
    fn clipboard_programs_prefer_wayland_when_running_there() {
        let names = |w| clipboard_commands(w).into_iter().map(|(p, _)| p).collect::<Vec<_>>();
        assert_eq!(names(true), ["wl-copy", "xclip", "xsel"]);
        assert_eq!(names(false), ["xclip", "xsel"]);
    }

    /// `gio`'s exit status is honoured: opening a path that doesn't exist fails.
    #[test]
    fn a_failing_opener_is_detected() {
        if Command::new("gio").arg("--version").output().is_err() {
            return;
        }
        let t = Target::Folder("/definitely/not/a/folder/void-editor".into());
        assert!(!launch(Method::GioOpen, &t));
    }
}
