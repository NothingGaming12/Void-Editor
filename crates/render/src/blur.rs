//! Blur and mosaic regions over the composited picture.
//!
//! [`BlurRenderer::apply`] runs on the composited layers
//! ([`crate::Compositor::compose`] decides when: before the text on top of
//! the picture, or after it for passes that blur text too), in the same
//! project-size output the layers drew into, so preview and export share it. Each region costs two
//! scissored passes (Gaussian) or a copy and one pass (mosaic), only over the
//! region's own pixels (padded by the blur radius).

use crate::OUTPUT_FORMAT;

/// One region to blur, in canvas fractions.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct BlurPass {
    /// `[x, y, w, h]` of the region.
    pub rect: [f32; 4],
    pub ellipse: bool,
    /// Pixelate instead of a Gaussian blur.
    pub mosaic: bool,
    /// Fill with opaque black instead (no taps; `mosaic` and `strength` are ignored).
    pub black: bool,
    /// 0…1: blur radius or mosaic cell size.
    pub strength: f32,
    /// Also blur text drawn on top of the picture (the block's `blur_text`):
    /// the pass runs after the text is composited rather than before.
    pub text: bool,
}

impl BlurPass {
    /// The passes of one blur block, one per region.
    pub fn of_block(block: &void_core::BlurBlock) -> Vec<BlurPass> {
        Self::of_blocks([block])
    }

    /// The passes of blur blocks, in the order given (lane order:
    /// `Project::blurs_at`), one per region.
    pub fn of_blocks<'a>(blocks: impl IntoIterator<Item = &'a void_core::BlurBlock>) -> Vec<BlurPass> {
        blocks
            .into_iter()
            .flat_map(|block| {
                block.regions.iter().map(move |r| BlurPass {
                    rect: r.rect,
                    ellipse: r.shape == void_core::BlurShape::Ellipse,
                    mosaic: block.kind == void_core::BlurKind::Mosaic,
                    black: block.kind == void_core::BlurKind::BlackBox,
                    strength: block.strength,
                    text: block.blur_text,
                })
            })
            .collect()
    }
}

/// Gaussian sigma as a fraction of the canvas height: `MIN + strength × SPAN`.
const SIGMA_MIN: f32 = 0.002;
const SIGMA_SPAN: f32 = 0.03;
/// Mosaic cell size as a fraction of the canvas height.
const CELL_MIN: f32 = 0.004;
const CELL_SPAN: f32 = 0.056;
/// Most taps on each side of a blur pixel (wider blurs space them out).
const MAX_TAPS: f32 = 32.0;

/// Uniform block, mirrors `Params` in `blur.wgsl`.
type Params = [[f32; 4]; 5];

struct Scratch {
    size: [u32; 2],
    /// Horizontal pass result.
    blurred: (wgpu::Texture, wgpu::TextureView),
    /// Copy of the output (mosaic source).
    copy: (wgpu::Texture, wgpu::TextureView),
}

pub struct BlurRenderer {
    layout: wgpu::BindGroupLayout,
    horizontal: wgpu::RenderPipeline,
    vertical: wgpu::RenderPipeline,
    mosaic: wgpu::RenderPipeline,
    fill: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    /// One uniform buffer per pass of the frame being built.
    uniforms: Vec<wgpu::Buffer>,
    scratch: Option<Scratch>,
}

impl BlurRenderer {
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("blur.wgsl"));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("blur"),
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
            label: Some("blur"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str, blend: Option<wgpu::BlendState>| {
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
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let over = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        // Clamped edges: a blur at the frame's border repeats the border pixels.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("blur"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            horizontal: pipeline("fs_h", None),
            vertical: pipeline("fs_v", over),
            mosaic: pipeline("fs_mosaic", over),
            fill: pipeline("fs_fill", over),
            layout,
            sampler,
            uniforms: vec![],
            scratch: None,
        }
    }

    /// Blur `passes` (in order, each seeing the result of the one before)
    /// into `output`, a texture of [`OUTPUT_FORMAT`] that the layers were
    /// composited into. `window` is the part of the canvas the output shows
    /// (as for [`crate::layer_rect`]) and `canvas` the project size in pixels.
    pub fn apply(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output: &wgpu::Texture,
        window: [f32; 4],
        canvas: [u32; 2],
        passes: &[BlurPass],
    ) {
        let size = [output.width(), output.height()];
        let jobs: Vec<Job> = passes.iter().filter_map(|p| Job::new(p, window, canvas, size)).collect();
        if jobs.is_empty() {
            return;
        }
        self.ensure_scratch(device, size);
        let needed = jobs.iter().map(|j| if j.mosaic || j.black { 1 } else { 2 }).sum::<usize>();
        while self.uniforms.len() < needed {
            self.uniforms.push(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("blur params"),
                size: std::mem::size_of::<Params>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let scratch = self.scratch.as_ref().expect("scratch exists");
        let out_view = output.create_view(&Default::default());
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("blur") });
        let mut next = 0;
        for job in &jobs {
            let mut run = |enc: &mut wgpu::CommandEncoder,
                           pipeline: &wgpu::RenderPipeline,
                           input: &wgpu::TextureView,
                           target: &wgpu::TextureView,
                           params: Params,
                           area: [u32; 4]| {
                let buffer = &self.uniforms[next];
                next += 1;
                queue.write_buffer(buffer, 0, bytemuck::cast_slice(&params));
                let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("blur"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(input) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                        wgpu::BindGroupEntry { binding: 2, resource: buffer.as_entire_binding() },
                    ],
                });
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("blur"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &bind, &[]);
                pass.set_scissor_rect(area[0], area[1], area[2], area[3]);
                pass.draw(0..3, 0..1);
            };
            if job.black {
                // A fill reads nothing; any bound texture will do.
                run(&mut enc, &self.fill, &scratch.copy.1, &out_view, job.params([0.0, 0.0]), job.area);
            } else if job.mosaic {
                // The pass reads what it overwrites, so read a copy of the region.
                let [x, y, w, h] = job.padded;
                enc.copy_texture_to_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: output,
                        mip_level: 0,
                        origin: wgpu::Origin3d { x, y, z: 0 },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyTextureInfo {
                        texture: &scratch.copy.0,
                        mip_level: 0,
                        origin: wgpu::Origin3d { x, y, z: 0 },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                );
                run(&mut enc, &self.mosaic, &scratch.copy.1, &out_view, job.params([0.0, 0.0]), job.area);
            } else {
                let texel = [1.0 / size[0] as f32, 1.0 / size[1] as f32];
                run(&mut enc, &self.horizontal, &out_view, &scratch.blurred.1, job.params([texel[0], 0.0]), job.padded);
                run(&mut enc, &self.vertical, &scratch.blurred.1, &out_view, job.params([0.0, texel[1]]), job.area);
            }
        }
        queue.submit([enc.finish()]);
    }

    fn ensure_scratch(&mut self, device: &wgpu::Device, size: [u32; 2]) {
        if self.scratch.as_ref().is_some_and(|s| s.size == size) {
            return;
        }
        let make = |label: &str, usage: wgpu::TextureUsages| {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: OUTPUT_FORMAT,
                usage,
                view_formats: &[],
            });
            let view = tex.create_view(&Default::default());
            (tex, view)
        };
        self.scratch = Some(Scratch {
            size,
            blurred: make(
                "blur scratch",
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            ),
            copy: make("mosaic copy", wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING),
        });
    }
}

/// A region resolved to output pixels.
struct Job {
    rect_uv: [f32; 4],
    ellipse: bool,
    mosaic: bool,
    black: bool,
    /// Gaussian: sigma and tap spacing in output pixels, taps per side.
    sigma: f32,
    spacing: f32,
    taps: f32,
    size: [u32; 2],
    window: [f32; 4],
    canvas: [u32; 2],
    /// Mosaic cell size in canvas pixels.
    cell: f32,
    /// Pixels the region covers (with a pixel of margin for the edge).
    area: [u32; 4],
    /// `area` extended by the blur radius vertically (the horizontal pass), or
    /// by a mosaic cell on every side (the pixels the cells are read from).
    padded: [u32; 4],
}

impl Job {
    fn new(p: &BlurPass, window: [f32; 4], canvas: [u32; 2], size: [u32; 2]) -> Option<Job> {
        let [wx, wy, ww, wh] = window;
        let rect_uv = [(p.rect[0] - wx) / ww, (p.rect[1] - wy) / wh, p.rect[2] / ww, p.rect[3] / wh];
        let strength = p.strength.clamp(0.0, 1.0);
        // Pixels per canvas height in the output.
        let scale = size[1] as f32 / wh;
        let sigma = ((SIGMA_MIN + strength * SIGMA_SPAN) * scale).max(0.5);
        let radius = (3.0 * sigma).ceil();
        let spacing = (radius / MAX_TAPS).ceil().max(1.0);
        let taps = (radius / spacing).ceil();
        let cell = ((CELL_MIN + strength * CELL_SPAN) * canvas[1] as f32).max(2.0);
        // A mosaic cell on the region's border reads from its centre, up to a cell away.
        let cell_px = (cell * scale / canvas[1] as f32).ceil() + 1.0;
        let (pad_x, pad_y) = if p.mosaic { (cell_px, cell_px) } else { (0.0, radius) };
        let bounds = |pad_x: f32, pad_y: f32| -> Option<[u32; 4]> {
            let x0 = (rect_uv[0] * size[0] as f32 - 1.0 - pad_x).floor().max(0.0);
            let y0 = (rect_uv[1] * size[1] as f32 - 1.0 - pad_y).floor().max(0.0);
            let x1 = ((rect_uv[0] + rect_uv[2]) * size[0] as f32 + 1.0 + pad_x).ceil().min(size[0] as f32);
            let y1 = ((rect_uv[1] + rect_uv[3]) * size[1] as f32 + 1.0 + pad_y).ceil().min(size[1] as f32);
            (x1 > x0 && y1 > y0).then_some([x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32])
        };
        Some(Job {
            rect_uv,
            ellipse: p.ellipse,
            mosaic: p.mosaic,
            black: p.black,
            sigma,
            spacing,
            taps,
            size,
            window,
            canvas,
            cell,
            area: bounds(0.0, 0.0)?,
            padded: bounds(pad_x, pad_y)?,
        })
    }

    fn params(&self, dir: [f32; 2]) -> Params {
        [
            self.rect_uv,
            [dir[0], dir[1], self.sigma, self.spacing],
            [self.taps, self.ellipse as u32 as f32, self.size[0] as f32, self.size[1] as f32],
            self.window,
            [self.canvas[0] as f32, self.canvas[1] as f32, self.cell, 0.0],
        ]
    }
}
