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
//!    `gio open` on Linux; on Windows the shell itself (`ShellExecuteW`, or
//!    `SHOpenFolderAndSelectItems` to show a file selected in Explorer), then
//!    `explorer.exe` (never `cmd /C start`, which reads `&`, `^` and `%` in a
//!    URL or path as syntax);
//! 3. if every one fails: a status-bar message with the URL or path, and
//!    the text copied to the clipboard (egui, then `wl-copy` / `xclip` /
//!    `xsel` on Linux; the Win32 clipboard on Windows).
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
    /// A file to show in its folder: selected in Explorer on Windows; Linux
    /// file managers get the folder (`xdg-open` has no "select").
    File(PathBuf),
}

impl Target {
    fn text(&self) -> String {
        match self {
            Target::Url(u) => u.clone(),
            Target::Folder(p) | Target::File(p) => p.display().to_string(),
        }
    }

    /// What a program that opens things is given: a file's folder for [`Target::File`].
    fn open_arg(&self) -> String {
        match self {
            Target::File(p) => p.parent().unwrap_or(p).display().to_string(),
            _ => self.text(),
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
    /// Windows: `ShellExecuteW(open)` (URLs and folders) or
    /// `SHOpenFolderAndSelectItems` (a file, selected).
    Shell,
    /// Windows: `explorer <target>` or `explorer /select,<file>`. Its exit
    /// code is 1 even when it worked, so starting it counts as success.
    Explorer,
}

impl Method {
    pub fn name(self) -> &'static str {
        match self {
            Method::Egui => "egui open_url",
            Method::XdgOpen => "xdg-open",
            Method::GioOpen => "gio open",
            Method::Shell => "the Windows shell",
            Method::Explorer => "explorer",
        }
    }

    /// The command for `target` (`None` for [`Method::Egui`] and
    /// [`Method::Shell`], which are calls, not programs).
    pub fn command(self, target: &Target) -> Option<Command> {
        let mut cmd = match self {
            Method::Egui | Method::Shell => return None,
            Method::XdgOpen => Command::new("xdg-open"),
            Method::GioOpen => {
                let mut c = Command::new("gio");
                c.arg("open");
                c
            }
            Method::Explorer => {
                let mut c = Command::new("explorer");
                explorer_args(&mut c, target);
                c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
                return Some(c);
            }
        };
        cmd.arg(target.open_arg()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        Some(cmd)
    }
}

/// `explorer`'s arguments: the target, or `/select,"<file>"` (explorer
/// parses its own command line: the quotes surround the path only).
#[cfg(windows)]
fn explorer_args(cmd: &mut Command, target: &Target) {
    use std::os::windows::process::CommandExt;
    match target {
        Target::File(p) => cmd.raw_arg(format!("/select,\"{}\"", p.display())),
        _ => cmd.arg(target.text()),
    };
}

#[cfg(not(windows))]
fn explorer_args(cmd: &mut Command, target: &Target) {
    cmd.arg(target.text());
}

/// The platform openers to try for `target`, in order.
pub fn external_methods(target: &Target) -> Vec<Method> {
    let _ = target;
    if cfg!(windows) { vec![Method::Shell, Method::Explorer] } else { vec![Method::XdgOpen, Method::GioOpen] }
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
/// still running = success; not installed or a non-zero exit = failure
/// (except `explorer`, whose exit code means nothing: started = success).
/// [`Method::Shell`] is a call and reports the shell's own answer.
fn launch(m: Method, target: &Target) -> bool {
    if m == Method::Shell {
        return shell_open(target);
    }
    let Some(mut cmd) = m.command(target) else { return false };
    let Ok(mut child) = cmd.spawn() else { return false };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) if m == Method::Explorer => return true,
            Ok(Some(status)) => return status.success(),
            Ok(None) if start.elapsed() < WAIT => std::thread::sleep(Duration::from_millis(40)),
            Ok(None) => return true,
            Err(_) => return false,
        }
    }
}

/// Clipboard programs to try on Linux, in order (Wayland first when running there).
#[cfg_attr(windows, allow(dead_code))] // Windows uses the Win32 clipboard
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

/// Open `target` through the Windows shell (no program in between, so
/// nothing parses the URL or path). Always false elsewhere.
fn shell_open(target: &Target) -> bool {
    #[cfg(windows)]
    return win::shell_open(target);
    #[cfg(not(windows))]
    {
        let _ = target;
        false
    }
}

/// Put `text` on the clipboard with a system program (egui's own clipboard
/// is compiled out); on Windows the Win32 clipboard as Unicode text (not
/// `clip.exe`, which mangles non-ASCII text). Returns whether it worked.
#[cfg(windows)]
pub fn copy_with_system(text: &str) -> bool {
    win::copy(text)
}

/// Put `text` on the clipboard with a system program (egui's own clipboard
/// is compiled out). Returns whether one worked.
#[cfg(not(windows))]
pub fn copy_with_system(text: &str) -> bool {
    use std::io::Write;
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
    let _ = void_media::guard::spawn("clipboard", "the clipboard copy", move || {
        if !copy_with_system(&text) {
            if cfg!(windows) {
                log::warn!("couldn't copy to the clipboard (another program may be holding it)");
            } else {
                log::warn!("couldn't copy to the clipboard (install wl-clipboard, xclip or xsel)");
            }
        }
    });
}

/// The message shown when nothing could open `target`.
pub fn failure_message(target: &Target, tried: &[Method], copied: bool) -> String {
    let names: Vec<&str> = tried.iter().map(|m| m.name()).collect();
    let what = match target {
        Target::Url(_) => "the link",
        Target::Folder(_) => "the folder",
        Target::File(_) => "the folder of",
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

    /// Show ile in the file manager: selected in Explorer on Windows; its
    /// folder opened elsewhere. A file that is gone opens its folder instead.
    pub fn show_file(&self, file: &Path) {
        match file.parent() {
            _ if cfg!(windows) && file.is_file() => self.open(Target::File(file.to_path_buf())),
            Some(dir) => self.open_folder(dir),
            None => {}
        }
    }

    fn open(&self, target: Target) {
        let order = methods(&target, EGUI_OPENS_URLS);
        if order.first() == Some(&Method::Egui) {
            // egui reports nothing back: trusting it is the point of the flag.
            self.ctx.open_url(egui::OpenUrl::new_tab(target.text()));
            return;
        }
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let _ = void_media::guard::spawn("opener", "the link opener", move || {
            if let Some(m) = run_chain(&target, &order, launch) {
                log::info!("opened {} with {}", target.text(), m.name());
                return;
            }
            let copied = copy_with_system(&target.text());
            let message = failure_message(&target, &order, copied);
            log::warn!("{message}");
            let _ = tx.send(message);
            ctx.request_repaint();
        });
    }

    /// A failure to show in the status bar (call every frame).
    pub fn poll(&self) -> Option<String> {
        self.rx.try_recv().ok()
    }
}

/// The Windows shell and clipboard (the only Win32 code in the app's
/// links-and-clipboard path).
#[cfg(windows)]
mod win {
    use super::Target;
    use windows_sys::Win32::Foundation::{GlobalFree, HWND};
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx};
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
    use windows_sys::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems, ShellExecuteW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE, SW_SHOWNORMAL};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// `ShellExecuteW(open)` for URLs and folders; `SHOpenFolderAndSelectItems`
    /// for a file. Runs on the opener's own short-lived thread, which gets an
    /// apartment for the shell's COM calls (what Microsoft asks of callers).
    pub(super) fn shell_open(target: &Target) -> bool {
        // SAFETY: COM init on this thread (S_FALSE if already done is fine);
        // every pointer below lives until the call that takes it returns.
        unsafe {
            let _ = CoInitializeEx(std::ptr::null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32);
            if let Target::File(p) = target {
                let path = wide(&p.display().to_string());
                let pidl = ILCreateFromPathW(path.as_ptr());
                if pidl.is_null() {
                    return false;
                }
                let hr = SHOpenFolderAndSelectItems(pidl, 0, std::ptr::null(), 0);
                ILFree(pidl);
                return hr >= 0;
            }
            let (verb, what) = (wide("open"), wide(&target.text()));
            let r = ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                what.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
            // Values above 32 mean success (the documented HINSTANCE convention).
            r as isize > 32
        }
    }

    /// Put `text` on the clipboard as `CF_UNICODETEXT`. The clipboard needs an
    /// owner window for `SetClipboardData` to stick after `EmptyClipboard`, so
    /// a message-only window serves for the moment. Another program holding
    /// the clipboard is waited out briefly.
    pub(super) fn copy(text: &str) -> bool {
        let data: Vec<u16> = wide(text);
        // SAFETY: plain Win32 calls; the global block is ours until
        // SetClipboardData takes it (freed by us only when it doesn't).
        unsafe {
            let class = wide("STATIC");
            let owner: HWND = CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            let opened = (0..10).any(|_| {
                let ok = OpenClipboard(owner) != 0;
                if !ok {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                ok
            });
            let mut done = false;
            if opened {
                EmptyClipboard();
                let bytes = data.len() * 2;
                let mem = GlobalAlloc(GMEM_MOVEABLE, bytes);
                if !mem.is_null() {
                    let dst = GlobalLock(mem) as *mut u16;
                    if !dst.is_null() {
                        std::ptr::copy_nonoverlapping(data.as_ptr(), dst, data.len());
                        GlobalUnlock(mem);
                        done = !SetClipboardData(u32::from(CF_UNICODETEXT), mem).is_null();
                    }
                    if !done {
                        GlobalFree(mem);
                    }
                }
                CloseClipboard();
            }
            if !owner.is_null() {
                DestroyWindow(owner);
            }
            done
        }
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
            assert_eq!(methods(&url(), true), vec![Method::Egui, Method::Shell, Method::Explorer]);
            assert_eq!(methods(&folder, true), vec![Method::Shell, Method::Explorer]);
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

    #[test]
    fn a_file_opens_its_folder_with_linux_openers_and_is_selected_by_explorer() {
        let t = Target::File("/home/me/My Videos/out.mp4".into());
        let cmd = Method::XdgOpen.command(&t).unwrap();
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), [std::path::Path::new("/home/me/My Videos").as_os_str()]);
        let cmd = Method::Explorer.command(&t).unwrap();
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        if cfg!(windows) {
            let shown = std::path::Path::new("/home/me/My Videos/out.mp4").display().to_string();
            assert_eq!(args, [format!("/select,\"{shown}\"")]);
        } else {
            assert_eq!(args, ["/home/me/My Videos/out.mp4"]);
        }
        assert!(Method::Shell.command(&t).is_none(), "the shell is a call, not a program");
    }

    /// Opens an Explorer window with a file selected, and a folder whose name
    /// holds `&` and `%` (which `cmd /C start` would have mangled).
    #[cfg(windows)]
    #[test]
    #[ignore = "opens Explorer windows; run by hand with --ignored"]
    fn the_windows_shell_shows_files_and_odd_folders() {
        let dir = std::env::temp_dir().join("void open & 100% test");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("export é.mp4");
        std::fs::write(&file, b"x").unwrap();
        assert!(launch(Method::Shell, &Target::File(file.clone())));
        assert!(launch(Method::Shell, &Target::Folder(dir.clone())));
        assert!(launch(Method::Explorer, &Target::File(file)), "explorer's exit code 1 is not a failure");
    }

    /// The Win32 clipboard keeps non-ASCII text intact (`clip.exe` would not).
    #[cfg(windows)]
    #[test]
    #[ignore = "overwrites the clipboard; run by hand with --ignored"]
    fn the_windows_clipboard_round_trips_unicode() {
        use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
        use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
        let text = "Kapitel 1: Größe & Café 日本 %PATH% ^";
        assert!(copy_with_system(text));
        // SAFETY: plain clipboard reads; the data handle stays owned by the clipboard.
        let got = unsafe {
            assert!((0..10).any(|_| OpenClipboard(std::ptr::null_mut()) != 0 || {
                std::thread::sleep(std::time::Duration::from_millis(20));
                false
            }));
            let h = GetClipboardData(13);
            let p = GlobalLock(h) as *const u16;
            let len = (0..).take_while(|&i| *p.add(i) != 0).count();
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            GlobalUnlock(h);
            CloseClipboard();
            s
        };
        assert_eq!(got, text);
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
