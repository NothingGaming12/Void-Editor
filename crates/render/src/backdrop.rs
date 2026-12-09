//! The blurred backdrop behind glass UI surfaces (docs/design-system.md,
//! section 6.2).
//!
//! **UI only, read-only on the picture:** [`Backdrop`] samples a texture the
//! caller hands it (the preview's [`crate::Compositor::output_view`]) and
//! writes only its own small textures. It is not part of
//! [`crate::Compositor::compose_all`] and the export never runs it, so the
//! preview/export WYSIWYG path is untouched.
//!
//! The blur is dual Kawase: `down` passes each halve the size with a 5-tap
//! filter, then `up` passes each double it with an 8-tap tent; the last up
//! pass also applies a saturation boost. With `down = 3, up = 1` the output
//! is a quarter of the picture's size and the blur radius is about 16 px
//! of the picture; `down = 4, up = 2` doubles the radius at the same output
//! size. All passes together touch well under half the source's pixels.

use crate::OUTPUT_FORMAT;

/// Most halving passes (1/32 of the size).
pub const MAX_DOWN: u32 = 5;

/// How to blur: see the module docs.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct BackdropSpec {
    /// Halving passes from the picture's size.
    pub down: u32,
    /// Doubling passes back up (output = `2^(down - up)` times smaller).
    pub up: u32,
    /// Colour saturation of the blurred picture (1 = unchanged).
    pub saturation: f32,
}

impl BackdropSpec {
    /// Effects quality Medium (docs/design-system.md 6.1): radius about 32 px
    /// of the picture, output a quarter of its size.
    pub const MEDIUM: BackdropSpec = BackdropSpec { down: 4, up: 2, saturation: 1.15 };
    /// Effects quality High: radius about 64 px, output a quarter of the size.
    pub const HIGH: BackdropSpec = BackdropSpec { down: 5, up: 3, saturation: 1.2 };
}

/// Uniforms, mirrors `Params` in `backdrop.wgsl`.
type Params = [f32; 4];

/// The scratch chain: level `i` is the source size halved `i + 1` times.
struct Chain {
    source: [u32; 2],
    levels: Vec<(wgpu::Texture, wgpu::TextureView)>,
}

/// The backdrop blur and its textures (one per window; lives with the
/// preview's compositor).
pub struct Backdrop {
    layout: wgpu::BindGroupLayout,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    uniforms: Vec<wgpu::Buffer>,
    chain: Option<Chain>,
    /// The level the last render finished in.
    output: Option<usize>,
}

/// Level size: `size` halved `level + 1` times (at least 1 px).
fn level_size(size: [u32; 2], level: usize) -> [u32; 2] {
    let mut s = size;
    for _ in 0..=level {
        s = [s[0].div_ceil(2).max(1), s[1].div_ceil(2).max(1)];
    }
    s
}

impl Backdrop {
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("backdrop.wgsl"));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("backdrop"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("backdrop"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: OUTPUT_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        // Clamped edges: the blur at the picture's border repeats the border.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("backdrop"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniforms = (0..2 * MAX_DOWN)
            .map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("backdrop params"),
                    size: std::mem::size_of::<Params>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .collect();
        Self { down: pipeline("fs_down"), up: pipeline("fs_up"), layout, sampler, uniforms, chain: None, output: None }
    }

    /// (Re)allocate the chain for a source of `size`; true when it was recreated.
    fn ensure_chain(&mut self, device: &wgpu::Device, size: [u32; 2]) -> bool {
        if self.chain.as_ref().is_some_and(|c| c.source == size) {
            return false;
        }
        let levels = (0..MAX_DOWN as usize)
            .map(|level| {
                let [w, h] = level_size(size, level);
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("backdrop level"),
                    size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: OUTPUT_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                });
                let view = texture.create_view(&Default::default());
                (texture, view)
            })
            .collect();
        self.chain = Some(Chain { source: size, levels });
        true
    }

    /// Blur `source` (a view of a texture `size` pixels large, sampled
    /// linearly) per `spec` and submit. Returns true when the output texture
    /// is new (register it with the UI again).
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        source: &wgpu::TextureView,
        size: [u32; 2],
        spec: BackdropSpec,
    ) -> bool {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("backdrop") });
        let recreated = self.encode(device, queue, &mut encoder, source, size, spec, None);
        queue.submit([encoder.finish()]);
        recreated
    }

    /// [`Backdrop::render`] into `encoder` without submitting. With
    /// `timestamps`, query 0 is written at the start of the first pass and
    /// query 1 at the end of the last (benchmarks; needs
    /// `wgpu::Features::TIMESTAMP_QUERY`).
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::TextureView,
        size: [u32; 2],
        spec: BackdropSpec,
        timestamps: Option<&wgpu::QuerySet>,
    ) -> bool {
        let down = spec.down.clamp(1, MAX_DOWN) as usize;
        let up = (spec.up as usize).min(down - 1);
        let recreated = self.ensure_chain(device, size);
        let chain = self.chain.as_ref().expect("chain allocated");
        // (pipeline, input view, input size, target level, saturation)
        let mut passes: Vec<(&wgpu::RenderPipeline, &wgpu::TextureView, [u32; 2], usize, f32)> = vec![];
        for level in 0..down {
            let (input, input_size) =
                if level == 0 { (source, size) } else { (&chain.levels[level - 1].1, level_size(size, level - 1)) };
            passes.push((&self.down, input, input_size, level, 1.0));
        }
        for i in 0..up {
            let from = down - 1 - i;
            let saturation = if i + 1 == up { spec.saturation } else { 1.0 };
            passes.push((&self.up, &chain.levels[from].1, level_size(size, from), from - 1, saturation));
        }
        let n = passes.len();
        for (i, (pipeline, input, input_size, target, saturation)) in passes.into_iter().enumerate() {
            let buffer = &self.uniforms[i];
            let params: Params = [0.5 / input_size[0] as f32, 0.5 / input_size[1] as f32, saturation, 0.0];
            queue.write_buffer(buffer, 0, bytemuck::cast_slice(&params));
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("backdrop"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(input) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: buffer.as_entire_binding() },
                ],
            });
            // Only the first and last passes write (wgpu refuses a write with neither index).
            let timestamp_writes =
                timestamps.filter(|_| i == 0 || i + 1 == n).map(|query_set| wgpu::RenderPassTimestampWrites {
                    query_set,
                    beginning_of_pass_write_index: (i == 0).then_some(0),
                    end_of_pass_write_index: (i + 1 == n).then_some(1),
                });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("backdrop"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &chain.levels[target].1,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        let output = down - 1 - up;
        let changed = recreated || self.output != Some(output);
        self.output = Some(output);
        changed
    }

    /// The blurred picture of the last render.
    pub fn output_texture(&self) -> Option<&wgpu::Texture> {
        Some(&self.chain.as_ref()?.levels[self.output?].0)
    }

    pub fn output_view(&self) -> Option<&wgpu::TextureView> {
        Some(&self.chain.as_ref()?.levels[self.output?].1)
    }

    pub fn output_size(&self) -> Option<[u32; 2]> {
        let t = self.output_texture()?;
        Some([t.width(), t.height()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) -> Vec<u8> {
        let (w, h) = (texture.width(), texture.height());
        let row = (w * 4).div_ceil(256) * 256;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = buffer.slice(..).get_mapped_range().expect("mapped").to_vec();
        (0..h).flat_map(|y| data[(y * row) as usize..(y * row + w * 4) as usize].to_vec()).collect()
    }

    /// A white square on black, blurred: a quarter-size output, the energy
    /// kept, the edge spread over many pixels (no hard step), grey stays grey.
    #[test]
    fn blurs_to_a_quarter_size_and_keeps_the_picture() {
        let Some((device, queue)) = crate::headless_device() else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        let (w, h) = (320u32, 180u32);
        let src = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OUTPUT_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let inside = (120..200).contains(&x) && (50..130).contains(&y);
                let v = if inside { 200 } else { 0 };
                pixels[i..i + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        queue.write_texture(
            src.as_image_copy(),
            &pixels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        let view = src.create_view(&Default::default());
        let mut b = Backdrop::new(&device);
        let mean = |px: &[u8]| px.chunks(4).map(|p| p[0] as f64).sum::<f64>() / (px.len() / 4) as f64;
        let src_mean = mean(&pixels);
        let mut steps = vec![];
        for (down, up) in [(3, 1), (4, 2)] {
            let recreated = b.render(&device, &queue, &view, [w, h], BackdropSpec { down, up, saturation: 1.3 });
            assert_eq!(b.output_size(), Some([w / 4, h / 4]), "{down}/{up}: a quarter of the size");
            let out = read(&device, &queue, b.output_texture().unwrap());
            let m = mean(&out);
            assert!((m - src_mean).abs() < src_mean * 0.12, "{down}/{up}: mean {m} vs {src_mean}");
            assert!(out.chunks(4).all(|p| p[0] == p[1] && p[1] == p[2]), "grey stays grey under saturation");
            // Largest step between horizontal neighbours along the middle row.
            let ow = w / 4;
            let row = (h / 8) * ow;
            let step = (0..ow - 1)
                .map(|x| (out[((row + x) * 4) as usize] as i32 - out[((row + x + 1) * 4) as usize] as i32).abs())
                .max()
                .unwrap();
            steps.push(step);
            if down == 3 {
                assert!(recreated, "first render allocates");
            }
        }
        assert!(steps[0] < 60, "edge spread out: {steps:?}");
        assert!(steps[1] < steps[0], "the wider blur is smoother: {steps:?}");
    }
}
