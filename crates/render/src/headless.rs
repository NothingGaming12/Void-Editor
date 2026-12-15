//! Helpers for rendering without a window: tests, benchmarks, (later) export.

use crate::OUTPUT_FORMAT;

/// Create a wgpu device with no surface. `None` if no adapter is available.
pub fn headless_device() -> Option<(wgpu::Device, wgpu::Queue)> {
    #[allow(unused_mut)] // changed on Windows only
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    #[cfg(windows)]
    {
        desc.backends = windows_backends();
    }
    let instance = wgpu::Instance::new(desc);
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .ok()?;
    pollster::block_on(adapter.request_device(&Default::default())).ok()
}

/// The wgpu backends of [`headless_device`] (export, tests) on Windows:
/// Vulkan and DX12 (`WGPU_BACKEND` overrides, as before).
///
/// wgpu's default also starts the OpenGL backend, which loads the GPU's
/// OpenGL driver into the process only to list one more adapter that is never
/// chosen (Vulkan or DX12 always wins). One driver fewer to tear down at exit:
/// a hardening against the rare 0xc0000409 exit aborts seen in test
/// processes, whose cause is not proven (W7 in docs/windows-port.md). The
/// editor's window keeps eframe's backends (see `main.rs`). Linux keeps
/// wgpu's default, unchanged.
#[cfg(windows)]
pub fn windows_backends() -> wgpu::Backends {
    wgpu::Backends::from_env().unwrap_or(wgpu::Backends::VULKAN | wgpu::Backends::DX12)
}

/// What egui will put on screen for raw RGBA bytes read back from the output
/// texture, as packed RGB.
///
/// egui-wgpu treats every texture sample as *gamma-encoded* and writes it to a
/// gamma framebuffer unchanged. A sample from an `*Srgb` texture is linearised
/// by the hardware first, so egui would show the linear value as if it were
/// gamma (too dark). This function models that so tests catch it.
pub fn displayed_rgb(raw_rgba: &[u8]) -> Vec<u8> {
    let srgb = OUTPUT_FORMAT.is_srgb();
    raw_rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|px| {
            let f = |c: u8| -> u8 {
                if !srgb {
                    return c;
                }
                let c = c as f32 / 255.0;
                let lin = if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
                (lin * 255.0).round() as u8
            };
            [f(px[0]), f(px[1]), f(px[2])]
        })
        .collect()
}
