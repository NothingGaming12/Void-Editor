//! Embeds the git commit the binary was built from (`VOID_COMMIT`), for bug
//! reports. Falls back to "unknown" outside a git checkout. No network, no
//! other build-time work.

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
    // TODO(windows port): embed assets/logo/void-editor-windows.ico as the
    // executable's icon when CARGO_CFG_TARGET_OS is "windows" (needs a
    // resource compiler crate such as `embed-resource`; see
    // assets/logo/README.md). The .ico is hand-made: never regenerate it.
}
