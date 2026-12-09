//! `void-bench glass [--count N]`: GPU and CPU cost of the glass backdrop
//! blur (docs/design-system.md 6.2) at each effects quality, for 1080p and
//! 1440p pictures, on a headless device with timestamp queries.
//!
//! Low has no blur (the cheap fake glass), so it costs nothing here; the
//! glass shapes themselves are a handful of egui rectangles (measured by the
//! in-app `--bench-play` UI numbers instead).

use anyhow::{Context, Result};
use std::time::Instant;
use void_render::{Backdrop, BackdropSpec, OUTPUT_FORMAT};

pub fn run(count: usize) -> Result<()> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .context("no GPU adapter")?;
    let timestamps = adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: if timestamps { wgpu::Features::TIMESTAMP_QUERY } else { wgpu::Features::empty() },
        ..Default::default()
    }))?;
    let info = adapter.get_info();
    println!("glass backdrop blur on {} ({:?}), {count} runs each", info.name, info.backend);
    if !timestamps {
        println!("  (no timestamp queries on this adapter: GPU time is submit-to-idle wall time)");
    }
    let period = queue.get_timestamp_period() as f64;
    let query = timestamps.then(|| {
        device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("glass"),
            ty: wgpu::QueryType::Timestamp,
            count: 2,
        })
    });
    let resolve = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 16,
        usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 16,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    println!("  {:<9} {:<7} {:>9} {:>9} {:>9} {:>12}", "picture", "quality", "GPU p50", "GPU p95", "CPU p50", "output");
    for (w, h, label) in [(1920u32, 1080u32, "1080p"), (2560, 1440, "1440p")] {
        let source = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("picture"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OUTPUT_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // A busy pattern (the content does not change the cost, but keeps it honest).
        let pixels: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                [(x * 255 / w) as u8, (y * 255 / h) as u8, ((x ^ y) & 0xff) as u8, 255]
            })
            .collect();
        queue.write_texture(
            source.as_image_copy(),
            &pixels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        let view = source.create_view(&Default::default());
        println!("  {label:<9} {:<7} {:>9} {:>9} {:>9} {:>12}", "low", "-", "-", "-", "none (fake)");
        for (name, spec) in [("medium", BackdropSpec::MEDIUM), ("high", BackdropSpec::HIGH)] {
            let mut backdrop = Backdrop::new(&device);
            let mut gpu = vec![];
            let mut cpu = vec![];
            for i in 0..count + 10 {
                let started = Instant::now();
                let mut enc = device.create_command_encoder(&Default::default());
                backdrop.encode(&device, &queue, &mut enc, &view, [w, h], spec, query.as_ref());
                if let Some(q) = &query {
                    enc.resolve_query_set(q, 0..2, &resolve, 0);
                    enc.copy_buffer_to_buffer(&resolve, 0, &read, 0, 16);
                }
                let encoded = started.elapsed();
                queue.submit([enc.finish()]);
                let submitted = Instant::now();
                let gpu_ms = if query.is_some() {
                    read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
                    device.poll(wgpu::PollType::wait_indefinitely())?;
                    let t = {
                        let data = read.slice(..).get_mapped_range()?;
                        let v: Vec<u64> = data.chunks(8).map(|c| u64::from_le_bytes(c.try_into().unwrap())).collect();
                        (v[1].saturating_sub(v[0])) as f64 * period / 1e6
                    };
                    read.unmap();
                    t
                } else {
                    device.poll(wgpu::PollType::wait_indefinitely())?;
                    submitted.elapsed().as_secs_f64() * 1000.0
                };
                if i >= 10 {
                    gpu.push(gpu_ms);
                    cpu.push(encoded.as_secs_f64() * 1000.0);
                }
            }
            gpu.sort_by(f64::total_cmp);
            cpu.sort_by(f64::total_cmp);
            let pct = |v: &[f64], p: f64| v[((v.len() - 1) as f64 * p).round() as usize];
            let [ow, oh] = backdrop.output_size().unwrap_or_default();
            println!(
                "  {label:<9} {name:<7} {:>6.3} ms {:>6.3} ms {:>6.3} ms {:>12}",
                pct(&gpu, 0.5),
                pct(&gpu, 0.95),
                pct(&cpu, 0.5),
                format!("{ow}x{oh}")
            );
        }
    }
    Ok(())
}
