//! Embeds the git commit the binary was built from (`VOID_COMMIT`), for bug
//! reports. Falls back to "unknown" outside a git checkout. On Windows it also
//! embeds the executable's icon and version information and delay-loads
//! `vulkan-1.dll`. No network, no other build-time work.

use std::process::Command;

fn main() {
    let commit = Command::new("git")
        .args(["rev-parse", "--short=10", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=VOID_COMMIT={commit}");
    // Re-run when HEAD moves (a commit or a branch switch).
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rerun-if-changed=../../.git/logs/HEAD");
    windows_resources();
    delay_load_vulkan();
}

/// Windows (MSVC) builds with the `vulkan` feature: load `vulkan-1.dll` at
/// its first use rather than at start, so the editor starts on a PC without
/// a Vulkan driver (`void_captions::vulkan` explains the rest). Linux and
/// builds without the feature print nothing.
fn delay_load_vulkan() {
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if msvc && std::env::var_os("CARGO_FEATURE_VULKAN").is_some() {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:vulkan-1.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
}
/// The Windows executable's icon (`assets/logo/void-editor-windows.ico`,
/// hand-made: never regenerate it) and version information (name, version,
/// description), compiled with the Windows SDK's `rc.exe` through
/// `winresource`. Only when both the build host and the target are Windows:
/// Linux builds compile and run none of this.
#[cfg(windows)]
fn windows_resources() {
    const ICON: &str = "../../assets/logo/void-editor-windows.ico";
    println!("cargo:rerun-if-changed={ICON}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon(ICON)
        .set("ProductName", "Void Editor")
        .set("CompanyName", "NothingGaming12")
        .set("FileDescription", "Void Editor video editor")
        .set("InternalName", "void-editor")
        .set("OriginalFilename", "void-editor.exe")
        .set("LegalCopyright", "GPL-3.0-or-later");
    // FileVersion and ProductVersion come from CARGO_PKG_VERSION.
    if let Err(e) = res.compile() {
        // A missing resource compiler must not stop the build: the exe then
        // has the default icon, as before.
        println!("cargo:warning=no icon or version information embedded: {e}");
    }
}

#[cfg(not(windows))]
fn windows_resources() {}
