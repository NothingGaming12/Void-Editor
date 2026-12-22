//! The effect stack of a layer: blur, sharpen, film grain and chromatic
//! aberration (`void_core::fx`), run one after another on the layer's own
//! picture before it is composited.
//!
//! The compositor draws the layer (placed, cropped, keyed, graded) into
//! [`FxRenderer::layer_target`], a transparent texture as large as the
//! output; [`FxRenderer::run`] applies the stack and [`FxRenderer::draw`]
//! composites the result with the layer's opacity and transition share.
//! Working at the output's size and with lengths in canvas heights, a proxy
//! and the original look the same, and so do the preview and the export.
//!
//! Cost: a Gaussian is separable, and a wide one runs on a picture halved up
//! to three times, so its price hardly depends on the radius. Textures, the
//! uniform buffer and the bind groups are kept between frames; nothing is
//! allocated per frame once a size is set up.

use crate::{Mix, OUTPUT_FORMAT};
use void_core::{EffectChain, EffectOp};

/// Uniform rows of one pass (`Params` in `fx.wgsl`).
type Rows = [[f32; 4]; 6];
/// Distance between two passes' rows in the uniform buffer (the largest
/// `min_uniform_buffer_offset_alignment` there is).
const STRIDE: usize = 256;
/// Passes of the longest stack (three halvings, two blurs and an end pass each), and the output.
const MAX_PASSES: usize = 6 * void_core::MAX_CLIP_EFFECTS + 1;
/// Format of the intermediate pictures.
const WORK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Halvings available for wide blurs.
const LEVELS: usize = 3;
/// A blur is halved while its sigma is above this many texels.
const MAX_SIGMA: f32 = 4.0;

/// Texture slots: the layer as drawn, two full-size pictures the stack goes
/// back and forth between, a full-size scratch, then two per halving.
const LAYER: usize = 0;
const PING: usize = 1;
const PONG: usize = 2;
const SCRATCH: usize = 3;
const SLOTS: usize = 4 + 2 * LEVELS;

/// The first texture of halving `level` (1…[`LEVELS`]).
fn level_slot(level: usize) -> usize {
    4 + 2 * (level - 1)
}

struct Targets {
    size: [u32; 2],
    views: Vec<wgpu::TextureView>,
    sizes: Vec<[u32; 2]>,
    /// Bind group per (source, original) pair, made on first use.
    binds: Vec<Option<wgpu::BindGroup>>,
}

/// The passes, in the order their pipelines are stored.
#[derive(Copy, Clone)]
enum Pass {
    Down,
    Blur,
    BlurEnd,
    Sharpen,
    Grain,
    Aberration,
    Glitch,
}

const PASSES: [&str; 7] = ["fs_down", "fs_blur", "fs_blur_end", "fs_sharpen", "fs_grain", "fs_aberration", "fs_glitch"];

pub struct FxRenderer {
    layout: wgpu::BindGroupLayout,
    pipelines: Vec<wgpu::RenderPipeline>,
    out_over: wgpu::RenderPipeline,
    out_add: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    /// The rows of the frame being recorded, written in one go.
    staging: Vec<u8>,
    targets: Option<Targets>,
    /// Slot holding the finished picture of the last [`FxRenderer::run`].
    result: usize,
}

impl FxRenderer {
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("fx.wgsl"));
        let tex = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fx"),
            entries: &[
                tex(0),
                tex(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<Rows>() as u64),
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fx"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str, format: wgpu::TextureFormat, blend: Option<wgpu::BlendState>| {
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
                    targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        Self {
            pipelines: PASSES.iter().map(|entry| pipeline(entry, WORK_FORMAT, None)).collect(),
            out_over: pipeline("fs_out", OUTPUT_FORMAT, Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)),
            out_add: pipeline("fs_out", OUTPUT_FORMAT, Some(wgpu::BlendState { color: add, alpha: add })),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("fx"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            uniforms: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("fx params"),
                size: (MAX_PASSES * STRIDE) as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            staging: Vec::with_capacity(MAX_PASSES * STRIDE),
            targets: None,
            result: LAYER,
            layout,
        }
    }

    /// Where to draw the layer for an output of `size`. The caller clears it.
    pub fn layer_target(&mut self, device: &wgpu::Device, size: [u32; 2]) -> wgpu::TextureView {
        if self.targets.as_ref().is_none_or(|t| t.size != size) {
            self.targets = Some(Targets::new(device, size));
        }
        self.targets.as_ref().expect("made above").views[LAYER].clone()
    }

    /// Apply `chain` to the picture in [`FxRenderer::layer_target`]. `window`
    /// is the part of the canvas the output shows (as for [`crate::layer_rect`]).
    pub fn run(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, chain: &EffectChain, window: [f32; 4]) {
        let Some(size) = self.targets.as_ref().map(|t| t.size) else { return };
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("fx") });
        self.staging.clear();
        // Output pixels per canvas height.
        let px = size[1] as f32 / window[3];
        let mut at = LAYER;
        for op in chain.iter() {
            let to = if at == PING { PONG } else { PING };
            match *op {
                EffectOp::Blur { sigma, keep_edges } => {
                    let small = self.gaussian(device, &mut enc, at, sigma * px, window);
                    let end = [keep_edges as u32 as f32, 0.0, 0.0, 0.0];
                    self.pass(device, &mut enc, Pass::BlurEnd, small, at, to, end, window);
                }
                EffectOp::Sharpen { amount, sigma } => {
                    let small = self.gaussian(device, &mut enc, at, sigma * px, window);
                    self.pass(device, &mut enc, Pass::Sharpen, small, at, to, [amount, 0.0, 0.0, 0.0], window);
                }
                EffectOp::Grain { amount, size, mono, seed } => {
                    let a = [amount, size, mono as u32 as f32, seed as f32];
                    self.pass(device, &mut enc, Pass::Grain, at, at, to, a, window);
                }
                EffectOp::Aberration { shift, radial, angle } => {
                    let a = [shift, radial as u32 as f32, angle.cos(), angle.sin()];
                    self.pass(device, &mut enc, Pass::Aberration, at, at, to, a, window);
                }
                EffectOp::Glitch { amount, step } => {
                    // (Exact as an `f32`; a longer clip repeats the pattern.)
                    let a = [amount, (step & 0xff_ffff) as f32, 0.0, 0.0];
                    self.pass(device, &mut enc, Pass::Glitch, at, at, to, a, window);
                }
            }
            at = to;
        }
        queue.write_buffer(&self.uniforms, 0, &self.staging);
        queue.submit([enc.finish()]);
        self.result = at;
    }

    /// Composite the picture [`FxRenderer::run`] finished over `target` (any
    /// size with the output's shape) at `opacity` and with its share of a
    /// transition (`mix`, as for [`crate::VideoRenderer::render`]).
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::TextureView,
        opacity: f32,
        mix: Option<(&Mix, [f32; 4], bool)>,
    ) {
        let (mix, window, additive) = mix.map_or((&Mix::NONE, crate::FULL_FRAME, false), |(m, w, a)| (m, w, a));
        let [mix0, mix1] = mix.rows(window);
        let rows = [[opacity.clamp(0.0, 1.0), 0.0, 0.0, 0.0], [0.0; 4], window, [1.0, 0.0, 0.0, 0.0], mix0, mix1];
        self.staging.clear();
        self.push(&rows);
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("fx out") });
        let result = self.result;
        self.ensure_bind(device, result, result);
        let Some(t) = &self.targets else { return };
        let pipeline = if additive { &self.out_add } else { &self.out_over };
        let bind = t.binds[result * SLOTS + result].as_ref().expect("made above");
        record(&mut enc, pipeline, bind, 0, target, wgpu::LoadOp::Load);
        queue.write_buffer(&self.uniforms, 0, &self.staging);
        queue.submit([enc.finish()]);
    }

    /// Blur slot `from` by `sigma` output pixels; returns the slot with the
    /// result, which is smaller than the output for a wide blur.
    fn gaussian(
        &mut self,
        device: &wgpu::Device,
        enc: &mut wgpu::CommandEncoder,
        from: usize,
        mut sigma: f32,
        window: [f32; 4],
    ) -> usize {
        let mut level = 0;
        let mut at = from;
        while sigma > MAX_SIGMA && level < LEVELS {
            level += 1;
            sigma /= 2.0;
            self.pass(device, enc, Pass::Down, at, at, level_slot(level), [0.0; 4], window);
            at = level_slot(level);
        }
        let (across, down) = if level == 0 {
            (if from == PING { PONG } else { PING }, SCRATCH)
        } else {
            (level_slot(level) + 1, level_slot(level))
        };
        let [w, h] = self.targets.as_ref().expect("a layer was drawn").sizes[down];
        let sigma = sigma.max(0.05);
        let taps = (3.0 * sigma).ceil().max(1.0);
        self.pass(device, enc, Pass::Blur, at, at, across, [1.0 / w as f32, 0.0, sigma, taps], window);
        self.pass(device, enc, Pass::Blur, across, across, down, [0.0, 1.0 / h as f32, sigma, taps], window);
        down
    }

    #[allow(clippy::too_many_arguments)]
    fn pass(
        &mut self,
        device: &wgpu::Device,
        enc: &mut wgpu::CommandEncoder,
        pass: Pass,
        src: usize,
        orig: usize,
        to: usize,
        a: [f32; 4],
        window: [f32; 4],
    ) {
        self.ensure_bind(device, src, orig);
        let t = self.targets.as_ref().expect("a layer was drawn");
        let [w, h] = t.size.map(|v| v as f32);
        let aspect = (w / window[2]) / (h / window[3]);
        let offset = self.staging.len() as u32;
        let rows = [a, [0.0; 4], window, [aspect, w, h, 0.0], [0.0; 4], [0.0; 4]];
        self.push(&rows);
        let t = self.targets.as_ref().expect("a layer was drawn");
        let bind = t.binds[src * SLOTS + orig].as_ref().expect("made above");
        let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        record(enc, &self.pipelines[pass as usize], bind, offset, &t.views[to], clear);
    }

    /// Append one pass's rows, padded to [`STRIDE`].
    fn push(&mut self, rows: &Rows) {
        self.staging.extend_from_slice(bytemuck::cast_slice(rows));
        self.staging.resize(self.staging.len().next_multiple_of(STRIDE), 0);
    }

    fn ensure_bind(&mut self, device: &wgpu::Device, src: usize, orig: usize) {
        let Some(t) = &mut self.targets else { return };
        let slot = &mut t.binds[src * SLOTS + orig];
        if slot.is_some() {
            return;
        }
        *slot = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fx"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&t.views[src]) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&t.views[orig]) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.uniforms,
                        offset: 0,
                        size: wgpu::BufferSize::new(std::mem::size_of::<Rows>() as u64),
                    }),
                },
            ],
        }));
    }
}

impl Targets {
    fn new(device: &wgpu::Device, size: [u32; 2]) -> Self {
        let mut sizes = vec![size; 4];
        for level in 1..=LEVELS {
            let s = size.map(|v| v.div_ceil(1 << level).max(1));
            sizes.extend([s, s]);
        }
        let views = sizes
            .iter()
            .enumerate()
            .map(|(i, s)| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("fx"),
                        size: wgpu::Extent3d { width: s[0], height: s[1], depth_or_array_layers: 1 },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: if i == LAYER { OUTPUT_FORMAT } else { WORK_FORMAT },
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            })
            .collect();
        Self { size, views, sizes, binds: vec![None; SLOTS * SLOTS] }
    }
}

/// One full-screen pass.
fn record(
    enc: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::RenderPipeline,
    bind: &wgpu::BindGroup,
    offset: u32,
    target: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) {
    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("fx"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bind, &[offset]);
    pass.draw(0..3, 0..1);
}
