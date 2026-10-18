//! Native file dialogs with fallbacks for setups without an XDG portal.
//!
//! Order: the XDG desktop portal (via `rfd`) when a portal is on the session
//! bus; otherwise `zenity` (GTK) or `kdialog`. If none is available the
//! caller's path field is the fallback (dialogs return `None`).

use std::path::PathBuf;
use std::process::Command;

/// Is an XDG desktop portal on the session bus? (Plain runit/seatd setups often lack one.)
fn portal_available() -> bool {
    Command::new("dbus-send")
        .args([
            "--session",
            "--print-reply",
            "--dest=org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus.NameHasOwner",
            "string:org.freedesktop.portal.Desktop",
        ])
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("boolean true"))
}

fn has(tool: &str) -> bool {
    Command::new("which").arg(tool).output().is_ok_and(|o| o.status.success())
}

/// Ask for a file to save to.
pub fn save_file(title: &str, default: &std::path::Path) -> Option<PathBuf> {
    if portal_available() {
        let mut d = rfd::FileDialog::new().set_title(title);
        if let Some(dir) = default.parent() {
            d = d.set_directory(dir);
        }
        if let Some(name) = default.file_name() {
            d = d.set_file_name(name.to_string_lossy());
        }
        return d.save_file();
    }
    let default = default.display().to_string();
    if has("zenity") {
        return run(Command::new("zenity").args([
            "--file-selection",
            "--save",
            "--title",
            title,
            "--filename",
            &default,
        ]));
    }
    if has("kdialog") {
        return run(Command::new("kdialog").args(["--title", title, "--getsavefilename", &default]));
    }
    None
}

/// Ask for media files to open.
pub fn open_files(title: &str) -> Vec<PathBuf> {
    if portal_available() {
        return rfd::FileDialog::new()
            .set_title(title)
            .add_filter("Video", &["mp4", "mkv", "mov", "webm", "avi", "m4v"])
            .add_filter("All files", &["*"])
            .pick_files()
            .unwrap_or_default();
    }
    let out = if has("zenity") {
        Command::new("zenity")
            .args(["--file-selection", "--multiple", "--separator=\n", "--title", title])
            .output()
            .ok()
    } else if has("kdialog") {
        Command::new("kdialog")
            .args(["--title", title, "--getopenfilename", ".", "--multiple", "--separate-output"])
            .output()
            .ok()
    } else {
        None
    };
    out.filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect())
        .unwrap_or_default()
}

fn run(cmd: &mut Command) -> Option<PathBuf> {
    let o = cmd.output().ok()?;
    let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (o.status.success() && !s.is_empty()).then(|| PathBuf::from(s))
}
