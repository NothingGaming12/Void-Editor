//! `void-bench glass`: what the Liquid Glass look costs the GPU per frame, by
//! timestamp queries, at 1080p and 1440p (no file, no window).

use anyhow::{Context, Result};
use void_render::{Behind, Glass, GlassRenderer};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
/// Measured passes: the field, the main window's surfaces, the copy's blur
/// behind an open dialog, and that dialog.
const STEPS: u32 = 4;
const ROUNDS: usize = 400;

pub fn run() -> Result<()> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .context("no GPU")?;
    let need = wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
    let (device, queue) = pollster::block_on(
        adapter.request_device(&wgpu::DeviceDescriptor { required_features: need, ..Default::default() }),
    )
    .context("the GPU has no timestamp queries")?;
    println!("{} ({:?}), median / p95 of {ROUNDS} frames, ms", adapter.get_info().name, adapter.get_info().backend);
    for size in [[1920u32, 1080], [2560, 1440]] {
        measure(&device, &queue, size)?;
    }
    Ok(())
}

/// The surfaces of a busy main window: six panels, 40 controls, 90 clips.
fn main_window([w, h]: [f32; 2]) -> Vec<Glass> {
    let panel = Glass {
        radius: 17.0,
        power: 2.5,
        bend: 78.0,
        bend_depth: 22.0,
        outer: 7.0,
        outer_depth: 4.0,
        dispersion: 0.17,
        blur: 9.0,
        spill: 0.22,
        lo: 0.055,
        hi: 0.23,
        rim: 0.92,
        shadow: 0.4,
        shadow_soft: 16.0,
        shadow_y: 5.0,
        ..Default::default()
    };
    let mid = h - 390.0;
    let mut all: Vec<Glass> = [
        [9.0, 9.0, w - 9.0, 49.0],
        [9.0, 58.0, 258.0, mid],
        [w - 303.0, 58.0, w - 9.0, mid],
        [9.0, mid + 9.0, w - 9.0, mid + 51.0],
        [9.0, mid + 60.0, w - 9.0, h - 38.0],
        [9.0, h - 31.0, w - 9.0, h - 7.0],
    ]
    .map(|rect| Glass { rect, ..panel })
    .to_vec();
    for i in 0..40 {
        let (x, y) = (20.0 + (i % 10) as f32 * 90.0, 80.0 + (i / 10) as f32 * 32.0);
        let small = Glass { radius: 13.0, bend: 9.0, bend_depth: 8.0, blur: 4.0, hi: 0.33, shadow_soft: 3.5, ..panel };
        all.push(Glass { rect: [x, y, x + 80.0, y + 26.0], ..small });
    }
    for i in 0..90 {
        let (x, y) = (150.0 + (i % 18) as f32 * 95.0, mid + 90.0 + (i / 18) as f32 * 52.0);
        let light = Glass { kind: Glass::OVERLAY, radius: 6.0, rim: 0.4, inner_glow: 0.1, ..Default::default() };
        all.push(Glass { rect: [x, y, x + 90.0, y + 48.0], ..light });
    }
    all
}

fn measure(device: &wgpu::Device, queue: &wgpu::Queue, size: [u32; 2]) -> Result<()> {
    let mut glass = GlassRenderer::try_new(device, FORMAT).map_err(anyhow::Error::msg)?;
    let texture = |[width, height]: [u32; 2]| {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let t = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage,
            view_formats: &[],
        });
        t.create_view(&Default::default())
    };
    let (window, picture) = (texture(size), texture([1920, 1080]));
    let mut surfaces = main_window(size.map(|s| s as f32));
    let window_count = surfaces.len();
    let (cx, cy) = (size[0] as f32 / 2.0, size[1] as f32 / 2.0);
    let dialog = [cx - 450.0, cy - 315.0, cx + 450.0, cy + 315.0];
    surfaces.push(Glass { rect: dialog, radius: 20.0, bend: 34.0, bend_depth: 20.0, blur: 26.0, ..surfaces[0] });

    let queries = device.create_query_set(&wgpu::QuerySetDescriptor {
        label: None,
        ty: wgpu::QueryType::Timestamp,
        count: STEPS + 1,
    });
    let bytes = (STEPS as u64 + 1) * 8;
    let buffer = |usage| {
        device.create_buffer(&wgpu::BufferDescriptor { label: None, size: bytes, usage, mapped_at_creation: false })
    };
    let resolved = buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC);
    let read = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
    let mut times = vec![Vec::new(); STEPS as usize];
    for round in 0..ROUNDS + 50 {
        let mut e = device.create_command_encoder(&Default::default());
        glass.set_surfaces(device, queue, &surfaces);
        glass.interface_target(device, size);
        e.write_timestamp(&queries, 0);
        glass.update_field(device, queue, &mut e, Some(&picture), size, 1.0, 0.05, round as f32 * 0.01);
        e.write_timestamp(&queries, 1);
        draw(&mut e, &window, |pass| {
            glass.paint_backdrop(pass);
            (0..window_count).for_each(|i| glass.paint(pass, i as u32, Behind::Field));
        });
        e.write_timestamp(&queries, 2);
        glass.blur_interface(&mut e);
        e.write_timestamp(&queries, 3);
        draw(&mut e, &window, |pass| glass.paint(pass, window_count as u32, Behind::Interface));
        e.write_timestamp(&queries, 4);
        e.resolve_query_set(&queries, 0..STEPS + 1, &resolved, 0);
        e.copy_buffer_to_buffer(&resolved, 0, &read, 0, bytes);
        queue.submit([e.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely())?;
        {
            let mapped = read.slice(..).get_mapped_range()?;
            let t: Vec<u64> = mapped.as_chunks::<8>().0.iter().map(|b| u64::from_le_bytes(*b)).collect();
            // The first frames wake the GPU up.
            if round >= 50 {
                for (i, list) in times.iter_mut().enumerate() {
                    list.push(t[i + 1].saturating_sub(t[i]) as f64 * queue.get_timestamp_period() as f64 / 1e6);
                }
            }
        }
        read.unmap();
    }
    println!("{}x{}", size[0], size[1]);
    let names = ["colour field and its blur (30 times a second at most)", "backdrop, 6 panels, 40 controls, 90 clips"];
    let names = names.into_iter().chain(["dialog open: blur of the window's copy", "dialog open: the dialog"]);
    for (name, list) in names.zip(&mut times) {
        list.sort_by(f64::total_cmp);
        println!("  {:.3} / {:.3}  {name}", list[list.len() / 2], list[list.len() * 95 / 100]);
    }
    Ok(())
}

fn draw(e: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, f: impl FnOnce(&mut wgpu::RenderPass<'_>)) {
    let mut pass = e.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
        })],
        ..Default::default()
    });
    f(&mut pass);
}
