//! The Liquid Glass look on a headless GPU (skipped without one): the body of
//! a panel stays dark enough for its text over any footage, its edge bends and
//! lights what is behind it, and the colour field eases instead of jumping.

use void_render::{Behind, Glass, GlassRenderer, glass_support, headless_device};

const W: u32 = 512;
const H: u32 = 288;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    glass: GlassRenderer,
}

impl Gpu {
    fn new() -> Option<Self> {
        let (device, queue) = headless_device()?;
        let glass = GlassRenderer::try_new(&device, FORMAT).expect("the glass shaders compile");
        Some(Self { device, queue, glass })
    }

    fn texture(&self, width: u32, height: u32, usage: wgpu::TextureUsages) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage,
            view_formats: &[],
        })
    }

    /// A picture painted by `f(x, y)` (0 to 1).
    fn picture(&self, f: impl Fn(f32, f32) -> [u8; 3]) -> wgpu::TextureView {
        let t = self.texture(64, 36, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
        let data: Vec<u8> = (0..64 * 36)
            .flat_map(|i| {
                let [r, g, b] = f((i % 64) as f32 / 63.0, (i / 64) as f32 / 35.0);
                [r, g, b, 255]
            })
            .collect();
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: None };
        self.queue.write_texture(t.as_image_copy(), &data, layout, t.size());
        t.create_view(&Default::default())
    }

    fn ease(&mut self, picture: Option<&wgpu::TextureView>, k: f32) {
        let mut e = self.device.create_command_encoder(&Default::default());
        self.glass.update_field(&self.device, &self.queue, &mut e, picture, [W, H], 1.0, k, 0.0);
        self.queue.submit([e.finish()]);
    }

    /// The field with `surfaces` on it, as RGBA rows.
    fn draw(&mut self, surfaces: &[Glass]) -> Vec<[u8; 4]> {
        let t = self.texture(W, H, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let view = t.create_view(&Default::default());
        self.glass.set_surfaces(&self.device, &self.queue, surfaces);
        let mut e = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = e.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Default::default(),
                })],
                ..Default::default()
            });
            self.glass.paint_backdrop(&mut pass);
            for i in 0..surfaces.len() {
                self.glass.paint(&mut pass, i as u32, Behind::Field);
            }
        }
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (W * H * 4) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(W * 4), rows_per_image: None };
        e.copy_texture_to_buffer(t.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &buffer, layout }, t.size());
        self.queue.submit([e.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        self.device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let mapped = buffer.slice(..).get_mapped_range().expect("mapped");
        mapped.as_chunks::<4>().0.to_vec()
    }
}

/// The app's panel in short (`looks::glass::panel`).
fn panel() -> Glass {
    Glass {
        rect: [40.0, 40.0, 472.0, 248.0],
        radius: 17.0,
        power: 2.5,
        bend: 78.0,
        bend_depth: 22.0,
        blur: 9.0,
        spill: 0.22,
        lo: 0.055,
        hi: 0.23,
        rim: 0.92,
        base: [0.075, 0.095, 0.145, 0.22],
        ..Default::default()
    }
}

/// WCAG contrast of two colours.
fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
    let lum = |c: [f32; 3]| {
        let l = c.map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
        0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2]
    };
    let (a, b) = (lum(a), lum(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn rgb(p: [u8; 4]) -> [f32; 3] {
    [p[0], p[1], p[2]].map(|v| v as f32 / 255.0)
}

#[test]
fn text_reads_on_a_panel_over_any_footage() {
    let Some(mut gpu) = Gpu::new() else { return eprintln!("skipped: no GPU") };
    let footage: [(&str, [u8; 3]); 7] = [
        ("white", [255; 3]),
        ("black", [0; 3]),
        ("red", [255, 0, 0]),
        ("green", [0, 255, 0]),
        ("blue", [0, 0, 255]),
        ("yellow", [255, 255, 0]),
        ("cyan", [0, 255, 255]),
    ];
    // And over the idle field, before any video is loaded.
    for (name, colour) in footage.map(|(n, c)| (n, Some(c))).into_iter().chain([("no video", None)]) {
        let picture = colour.map(|c| gpu.picture(|_, _| c));
        gpu.ease(picture.as_ref(), 1.0);
        let px = gpu.draw(&[panel()]);
        // Everywhere text can be (12 px inside the panel).
        let worst = (52..236)
            .flat_map(|y| (52..460).map(move |x| (y * W + x) as usize))
            .map(|i| contrast(rgb(px[i]), [0.93, 0.95, 0.98]))
            .fold(f32::MAX, f32::min);
        assert!(worst >= 7.0, "{name}: contrast {worst:.2}");
    }
}

#[test]
fn the_edge_of_the_glass_is_lit_and_bends_what_is_behind() {
    let Some(mut gpu) = Gpu::new() else { return eprintln!("skipped: no GPU") };
    let picture = gpu.picture(|x, _| if x < 0.5 { [240, 60, 30] } else { [30, 80, 240] });
    gpu.ease(Some(&picture), 1.0);
    let bent = gpu.draw(&[panel()]);
    let flat = gpu.draw(&[Glass { bend: 0.0, ..panel() }]);
    let at = |x: u32, y: u32| (y * W + x) as usize;
    let luma = |p: [u8; 4]| p[0] as f32 * 0.2126 + p[1] as f32 * 0.7152 + p[2] as f32 * 0.0722;
    assert!(luma(bent[at(200, 40)]) > luma(bent[at(200, 60)]) + 40.0, "a bright rim on top");
    let moved = (43..52).filter(|y| bent[at(300, *y)] != flat[at(300, *y)]).count();
    assert!(moved >= 4, "the lens changes the edge ({moved} rows)");
    let middle: u32 = (0..3).map(|c| bent[at(256, 144)][c].abs_diff(flat[at(256, 144)][c]) as u32).sum();
    assert!(middle <= 3, "the middle is not bent");
}

/// A hard cut from black to white, at the app's rate (30 steps a second):
/// no step of the field is visible as a jump, and it does arrive.
#[test]
fn a_cut_eases_into_the_field() {
    let Some(mut gpu) = Gpu::new() else { return eprintln!("skipped: no GPU") };
    let (black, white) = (gpu.picture(|_, _| [0; 3]), gpu.picture(|_, _| [255; 3]));
    gpu.ease(Some(&black), 1.0);
    let mean = |px: &[[u8; 4]]| px.iter().map(|p| p[1] as f32).sum::<f32>() / px.len() as f32;
    let first = mean(&gpu.draw(&[]));
    let (mut last, mut worst) = (first, 0.0f32);
    for _ in 0..110 {
        gpu.ease(Some(&white), 0.055);
        let now = mean(&gpu.draw(&[]));
        worst = worst.max((now - last).abs());
        last = now;
    }
    assert!(last > first + 25.0, "it arrives: {first} to {last}");
    assert!(worst < 5.0, "largest step {worst} of 255");
}

#[test]
fn a_software_gpu_is_refused_with_a_reason() {
    let features = wgpu::TextureFormatFeatures {
        allowed_usages: wgpu::TextureUsages::all(),
        flags: wgpu::TextureFormatFeatureFlags::all(),
    };
    assert!(glass_support(wgpu::DeviceType::Cpu, features, FORMAT).is_err());
}
