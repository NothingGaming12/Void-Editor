//! Helpers for rendering without a window: tests, benchmarks, (later) export.

use crate::OUTPUT_FORMAT;

/// Create a wgpu device with no surface. `None` if no adapter is available.
pub fn headless_device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .ok()?;
    pollster::block_on(adapter.request_device(&Default::default())).ok()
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
