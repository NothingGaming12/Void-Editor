//! Windows (MSVC) only: delay-load `vulkan-1.dll`, as the editor does, so
//! the bench runs on a PC without a Vulkan driver. Elsewhere it prints nothing.

fn main() {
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
