//! Tells the linker where Rubber Band lives on Windows.
//!
//! On Linux `librubberband` comes from the system library path, so this script
//! prints nothing and the link line is unchanged. On Windows there is no system
//! library path for it: `RUBBERBAND_DIR` names a prefix that holds
//! `lib\rubberband.lib` (and `bin\rubberband*.dll` for run time), for example
//! vcpkg's `C:\vcpkg\installed\x64-windows`. Without it the link fails with
//! LNK1181 "cannot open input file 'rubberband.lib'".

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=RUBBERBAND_DIR");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let Some(dir) = std::env::var_os("RUBBERBAND_DIR").map(PathBuf::from) else {
        println!(
            "cargo:warning=RUBBERBAND_DIR is not set; linking rubberband.lib will fail unless it is on LIB \
             (see docs/windows-port.md, setup step 9)"
        );
        return;
    };
    // vcpkg layout first, then a flat folder holding the .lib itself.
    for lib in [dir.join("lib"), dir.clone()] {
        if lib.join("rubberband.lib").is_file() {
            println!("cargo:rustc-link-search=native={}", lib.display());
            println!("cargo:rustc-link-lib=dylib=rubberband");
            return;
        }
    }
    println!("cargo:warning=RUBBERBAND_DIR={} has no lib\\rubberband.lib; check the vcpkg install", dir.display());
}
