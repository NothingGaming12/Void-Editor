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
type Params = [[f32; 4]; 8];

/// Glow sigma as a fraction of the canvas height: `MIN + radius × SPAN`.
const GLOW_SIGMA_MIN: f32 = 0.004;
const GLOW_SIGMA_SPAN: f32 = 0.05;
/// Most taps on each side of a glow pixel (at half resolution).
const GLOW_MAX_TAPS: f32 = 48.0;

/// Glow sigma in pixels of the half-size glow texture, for `radius` (0…1),
/// an output `height` pixels high that shows `window_h` of the canvas.
pub fn glow_sigma(radius: f32, height: u32, window_h: f32) -> f32 {
    let half = height.div_ceil(2) as f32;
    ((GLOW_SIGMA_MIN + radius.clamp(0.0, 1.0) * GLOW_SIGMA_SPAN) * half / window_h).max(0.5)
}

/// Fill sigma as a fraction of the canvas height: `MIN + strength × SPAN`
/// (measured on the quarter-size texture the background is blurred in).
const FILL_SIGMA_MIN: f32 = 0.006;
const FILL_SIGMA_SPAN: f32 = 0.06;
/// Most taps on each side of a fill pixel.
const FILL_MAX_TAPS: f32 = 48.0;

/// A clip's blurred background: where the clip's own picture is drawn to
/// make it (a rectangle that covers the frame, see [`crate::fill_rect`]) and
/// how it is blurred and darkened.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct LayerFill {
    /// Shader rectangle of the scaled-to-fill copy (as `Layer::rect`).
    pub rect: [f32; 4],
    /// Blur strength, 0…1.
    pub strength: f32,
    /// Darkening, 0…1.
    pub dim: f32,
}

/// Fill sigma in pixels of a texture `height` pixels high, for an output
/// that shows `window_h` of the canvas.
pub fn fill_sigma(strength: f32, height: u32, window_h: f32) -> f32 {
    ((FILL_SIGMA_MIN + strength.clamp(0.0, 1.0) * FILL_SIGMA_SPAN) * height as f32 / window_h).max(0.5)
}

/// The half-size textures a glow is built in (the fill uses the same pair
/// at a quarter of the size).
struct GlowScratch {
    size: [u32; 2],
    /// The layer's picture, then the finished bloom.
    a: (wgpu::Texture, wgpu::TextureView),
    /// The horizontal pass.
    b: (wgpu::Texture, wgpu::TextureView),
}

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
    glow_h: wgpu::RenderPipeline,
    glow_v: wgpu::RenderPipeline,
    glow_add: wgpu::RenderPipeline,
    glow_scratch: Option<GlowScratch>,
    fill_scratch: Option<GlowScratch>,
    fill_over: wgpu::RenderPipeline,
    fill_add: wgpu::RenderPipeline,
    fill_cover: wgpu::RenderPipeline,
    fill_bars: wgpu::RenderPipeline,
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
        let pipeline_masked = |entry: &str, blend: Option<wgpu::BlendState>, write_mask: wgpu::ColorWrites| {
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
                    targets: &[Some(wgpu::ColorTargetState { format: OUTPUT_FORMAT, blend, write_mask })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let pipeline =
            |entry: &str, blend: Option<wgpu::BlendState>| pipeline_masked(entry, blend, wgpu::ColorWrites::ALL);
        let over = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        // Glow light is added to the colour; the alpha stays (opaque output,
        // or a transition side's share in its scratch texture).
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let add = Some(wgpu::BlendState { color: add, alpha: wgpu::BlendComponent::REPLACE });
        // Clamped edges: a blur at the frame's border repeats the border pixels.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("blur"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let additive = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        Self {
            fill_over: pipeline("fs_bg", over),
            fill_add: pipeline("fs_bg", Some(wgpu::BlendState { color: additive, alpha: additive })),
            fill_cover: pipeline("fs_bg_cover", None),
            fill_bars: pipeline("fs_bg_bars", over),
            fill_scratch: None,
            horizontal: pipeline("fs_h", None),
            vertical: pipeline("fs_v", over),
            mosaic: pipeline("fs_mosaic", over),
            fill: pipeline("fs_fill", over),
            glow_h: pipeline("fs_glow_h", None),
            glow_v: pipeline("fs_glow_v", None),
            glow_add: pipeline_masked("fs_glow_add", add, wgpu::ColorWrites::COLOR),
            glow_scratch: None,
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

    /// The half-size texture a glowing layer is drawn into for
    /// [`BlurRenderer::glow`], for an output of `size`, cleared to
    /// transparent.
    pub fn glow_source(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, size: [u32; 2]) -> wgpu::TextureView {
        let half = [size[0].div_ceil(2), size[1].div_ceil(2)];
        if self.glow_scratch.as_ref().is_none_or(|g| g.size != half) {
            self.glow_scratch = Some(make_scratch(device, half, "glow"));
        }
        let view = self.glow_scratch.as_ref().expect("glow scratch exists").a.1.clone();
        clear_transparent(device, queue, &view);
        view
    }

    /// The quarter-size texture a clip's background copy is drawn into for
    /// [`BlurRenderer::fill`], for an output of `size`, cleared to transparent.
    pub fn fill_source(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, size: [u32; 2]) -> wgpu::TextureView {
        let quarter = [size[0].div_ceil(4), size[1].div_ceil(4)];
        if self.fill_scratch.as_ref().is_none_or(|g| g.size != quarter) {
            self.fill_scratch = Some(make_scratch(device, quarter, "fill"));
        }
        let view = self.fill_scratch.as_ref().expect("fill scratch exists").a.1.clone();
        clear_transparent(device, queue, &view);
        view
    }

    /// Blur the picture drawn into [`BlurRenderer::fill_source`] (horizontal,
    /// then vertical, at a quarter of the size) and lay it over `target` (the
    /// output, or a transition's scratch texture of `size`) times `opacity`
    /// and the darkening. `mix` is the layer's transition share (as for
    /// [`crate::VideoRenderer::render`]); `additive` draws into a transition
    /// pair, where the layer itself is added on top, so the background is
    /// left out of `hole` (the layer's visible rectangle in output UV, where
    /// the layer replaces it). `window_h` is the height of the canvas window the output shows.
    #[allow(clippy::too_many_arguments)]
    pub fn fill(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::TextureView,
        fill: &LayerFill,
        opacity: f32,
        mix: Option<(&crate::Mix, [f32; 4], bool)>,
        hole: [f32; 4],
        window_h: f32,
    ) {
        self.ensure_uniforms(device, 3);
        let Some(scratch) = &self.fill_scratch else { return };
        let quarter = scratch.size;
        let sigma = fill_sigma(fill.strength, quarter[1], window_h);
        let radius = (3.0 * sigma).ceil();
        let spacing = (radius / FILL_MAX_TAPS).ceil().max(1.0);
        let taps = (radius / spacing).ceil();
        let (mix, window, additive) = mix.map_or((&crate::Mix::NONE, crate::FULL_FRAME, false), |(m, w, a)| (m, w, a));
        let [mix0, mix1] = mix.rows(window);
        let blur_params = |dir: [f32; 2]| -> Params {
            [
                [0.0, 0.0, 1.0, 1.0],
                [dir[0], dir[1], sigma, spacing],
                [taps, 0.0, quarter[0] as f32, quarter[1] as f32],
                crate::FULL_FRAME,
                [0.0; 4],
                [0.0; 4],
                [0.0; 4],
                [0.0; 4],
            ]
        };
        let over_params: Params = [
            [0.0, 0.0, 1.0, 1.0],
            [0.0; 4],
            [0.0, 0.0, quarter[0] as f32, quarter[1] as f32],
            crate::FULL_FRAME,
            [hole[0], hole[1], hole[2], hole[3]],
            [1.0 - fill.dim.clamp(0.0, 1.0), opacity, 0.0, 0.0],
            [mix0[0], mix0[1], mix0[2], additive as u32 as f32],
            mix1,
        ];
        let texel = [1.0 / quarter[0] as f32, 1.0 / quarter[1] as f32];
        let composite = if additive { &self.fill_add } else { &self.fill_over };
        let steps: [(&wgpu::RenderPipeline, &wgpu::TextureView, &wgpu::TextureView, Params); 3] = [
            (&self.horizontal, &scratch.a.1, &scratch.b.1, blur_params([texel[0], 0.0])),
            (&self.glow_v, &scratch.b.1, &scratch.a.1, blur_params([0.0, texel[1]])),
            (composite, &scratch.a.1, target, over_params),
        ];
        self.run_steps(device, queue, "fill", steps);
    }

    /// Fill the bars around a canvas that doesn't cover `output` (a Shorts
    /// "fit" export) with a blurred, scaled-to-fill copy of the finished
    /// picture. `canvas_uv` is the canvas's rectangle in the output's UV
    /// space; `window_h` is the canvas height the output shows (as for
    /// [`BlurRenderer::apply`]).
    pub fn fill_bars(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output: &wgpu::Texture,
        canvas_uv: [f32; 4],
        fill: &void_core::BlurFill,
        window_h: f32,
    ) {
        let size = [output.width(), output.height()];
        self.ensure_uniforms(device, 4);
        self.ensure_scratch(device, size);
        let quarter = [size[0].div_ceil(4), size[1].div_ceil(4)];
        if self.fill_scratch.as_ref().is_none_or(|g| g.size != quarter) {
            self.fill_scratch = Some(make_scratch(device, quarter, "fill"));
        }
        let copy = self.scratch.as_ref().expect("scratch exists");
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("fill copy") });
        enc.copy_texture_to_texture(
            output.as_image_copy(),
            copy.copy.0.as_image_copy(),
            wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        let scratch = self.fill_scratch.as_ref().expect("fill scratch exists");
        let out_view = output.create_view(&Default::default());
        let sigma = fill_sigma(fill.strength, quarter[1], window_h);
        let radius = (3.0 * sigma).ceil();
        let spacing = (radius / FILL_MAX_TAPS).ceil().max(1.0);
        let taps = (radius / spacing).ceil();
        // The canvas picture scaled about the output's centre until it covers it.
        let cover = (1.0 / canvas_uv[2]).max(1.0 / canvas_uv[3]) * fill.zoom.max(1.0);
        let cover_params: Params = [
            canvas_uv,
            [0.0; 4],
            [0.0, 0.0, quarter[0] as f32, quarter[1] as f32],
            crate::FULL_FRAME,
            [0.0, 0.0, cover, 0.0],
            [0.0; 4],
            [0.0; 4],
            [0.0; 4],
        ];
        let blur_params = |dir: [f32; 2]| -> Params {
            [
                [0.0, 0.0, 1.0, 1.0],
                [dir[0], dir[1], sigma, spacing],
                [taps, 0.0, quarter[0] as f32, quarter[1] as f32],
                crate::FULL_FRAME,
                [0.0; 4],
                [0.0; 4],
                [0.0; 4],
                [0.0; 4],
            ]
        };
        let bars_params: Params = [
            canvas_uv,
            [0.0; 4],
            [0.0, 0.0, size[0] as f32, size[1] as f32],
            crate::FULL_FRAME,
            [0.0; 4],
            [1.0 - fill.dim.clamp(0.0, 1.0), 1.0, 0.0, 0.0],
            [0.0; 4],
            [0.0; 4],
        ];
        let texel = [1.0 / quarter[0] as f32, 1.0 / quarter[1] as f32];
        let steps: [(&wgpu::RenderPipeline, &wgpu::TextureView, &wgpu::TextureView, Params); 4] = [
            (&self.fill_cover, &copy.copy.1, &scratch.a.1, cover_params),
            (&self.horizontal, &scratch.a.1, &scratch.b.1, blur_params([texel[0], 0.0])),
            (&self.glow_v, &scratch.b.1, &scratch.a.1, blur_params([0.0, texel[1]])),
            (&self.fill_bars, &scratch.a.1, &out_view, bars_params),
        ];
        self.run_steps(device, queue, "fill bars", steps);
    }

    /// At least `n` uniform buffers exist.
    fn ensure_uniforms(&mut self, device: &wgpu::Device, n: usize) {
        while self.uniforms.len() < n {
            self.uniforms.push(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("blur params"),
                size: std::mem::size_of::<Params>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
    }

    /// Run full-screen passes `(pipeline, input, target, params)` in order.
    fn run_steps<const N: usize>(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        label: &str,
        steps: [(&wgpu::RenderPipeline, &wgpu::TextureView, &wgpu::TextureView, Params); N],
    ) {
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) });
        for (n, (pipeline, input, output, params)) in steps.into_iter().enumerate() {
            let buffer = &self.uniforms[n];
            queue.write_buffer(buffer, 0, bytemuck::cast_slice(&params));
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(input) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: buffer.as_entire_binding() },
                ],
            });
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: output,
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
            pass.draw(0..3, 0..1);
        }
        queue.submit([enc.finish()]);
    }

    /// Add the bloom of the picture drawn into [`BlurRenderer::glow_source`]
    /// over `target` (the output, or a transition's scratch texture, of
    /// `size`): bright pass and horizontal blur, vertical blur (both at half
    /// size), then the result times `glow.amount` added to the colour.
    /// `window_h` is the height of the canvas window the output shows, so
    /// the radius follows the content under a zoom.
    pub fn glow(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::TextureView,
        glow: &void_core::Glow,
        size: [u32; 2],
        window_h: f32,
    ) {
        let Some(scratch) = &self.glow_scratch else { return };
        let half = scratch.size;
        let sigma = glow_sigma(glow.radius, size[1], window_h);
        let radius = (3.0 * sigma).ceil();
        let spacing = (radius / GLOW_MAX_TAPS).ceil().max(1.0);
        let taps = (radius / spacing).ceil();
        while self.uniforms.len() < 3 {
            self.uniforms.push(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("blur params"),
                size: std::mem::size_of::<Params>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let params = |dir: [f32; 2]| -> Params {
            [
                [0.0, 0.0, 1.0, 1.0],
                [dir[0], dir[1], sigma, spacing],
                [taps, 0.0, half[0] as f32, half[1] as f32],
                crate::FULL_FRAME,
                glow.tint.map_or([0.0; 4], |t| {
                    let [r, g, b] = t.map(|v| v as f32 / 255.0);
                    [r, g, b, 1.0]
                }),
                [glow.threshold, glow.amount, 0.0, 0.0],
                [0.0; 4],
                [0.0; 4],
            ]
        };
        let texel = [1.0 / half[0] as f32, 1.0 / half[1] as f32];
        let steps: [(&wgpu::RenderPipeline, &wgpu::TextureView, &wgpu::TextureView, Params); 3] = [
            (&self.glow_h, &scratch.a.1, &scratch.b.1, params([texel[0], 0.0])),
            (&self.glow_v, &scratch.b.1, &scratch.a.1, params([0.0, texel[1]])),
            (&self.glow_add, &scratch.a.1, target, params([0.0, 0.0])),
        ];
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("glow") });
        for (n, (pipeline, input, output, params)) in steps.into_iter().enumerate() {
            let buffer = &self.uniforms[n];
            queue.write_buffer(buffer, 0, bytemuck::cast_slice(&params));
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("glow"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(input) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: buffer.as_entire_binding() },
                ],
            });
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("glow"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: output,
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
            pass.draw(0..3, 0..1);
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
            [0.0; 4],
            [0.0; 4],
            [0.0; 4],
        ]
    }
}

/// The pair of textures a glow or fill is built in, `size` pixels.
fn make_scratch(device: &wgpu::Device, size: [u32; 2], label: &str) -> GlowScratch {
    let make = |suffix: &str| {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(&format!("{label} {suffix}")),
            size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OUTPUT_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        (tex, view)
    };
    GlowScratch { size, a: make("a"), b: make("b") }
}

fn clear_transparent(device: &wgpu::Device, queue: &wgpu::Queue, view: &wgpu::TextureView) {
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("scratch clear") });
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("scratch clear"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    queue.submit([enc.finish()]);
}
