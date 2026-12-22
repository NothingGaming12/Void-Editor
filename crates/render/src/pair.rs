//! Transitions that need both whole pictures at once: push, slide, zoom,
//! spin, glitch, RGB split, blur dissolve, dip to a colour and flash.
//!
//! The compositor draws each side of the cut as the whole canvas (whatever
//! window of it the output shows) into [`PairRenderer::side_targets`], then
//! [`PairRenderer::draw`] combines them in one pass (`pair.wgsl`) that works
//! in canvas positions. Cross dissolves, dips to black and wipes don't come
//! here: they only weight their pictures (`Mix`).

use crate::OUTPUT_FORMAT;

/// What the pass does with the two pictures (the numbers of `pair.wgsl`).
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum PairKind {
    /// The incoming picture pushes the other out in this direction (y down).
    Push([f32; 2]),
    /// The incoming picture moves over the other in this direction.
    Slide([f32; 2]),
    ZoomIn,
    ZoomOut,
    Spin,
    Glitch,
    RgbSplit,
    /// A cross dissolve through a blur.
    BlurDissolve,
    /// Through a colour (R'G'B', 0…1).
    Dip([f32; 3]),
    /// A flash of a colour: fast up, slower down.
    Flash([f32; 3]),
}

impl PairKind {
    fn row(self) -> (f32, [f32; 4]) {
        match self {
            Self::Push([x, y]) => (0.0, [x, y, 0.0, 0.0]),
            Self::Slide([x, y]) => (1.0, [x, y, 0.0, 0.0]),
            Self::ZoomIn => (2.0, [0.0; 4]),
            Self::ZoomOut => (3.0, [0.0; 4]),
            Self::Spin => (4.0, [0.0; 4]),
            Self::Glitch => (5.0, [0.0; 4]),
            Self::RgbSplit => (6.0, [0.0; 4]),
            Self::BlurDissolve => (7.0, [0.0; 4]),
            Self::Dip([r, g, b]) => (8.0, [r, g, b, 0.0]),
            Self::Flash([r, g, b]) => (9.0, [r, g, b, 0.0]),
        }
    }
}

/// One side of such a transition, as [`crate::Mix::pair`] carries it.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PairFx {
    pub kind: PairKind,
    /// 0…1, eased.
    pub progress: f32,
    /// Counts the changes of a time-seeded pattern since the transition began.
    pub step: u32,
    /// This layer is the incoming picture (else the outgoing one).
    pub incoming: bool,
}

impl PairFx {
    /// Widest blur of a blur dissolve, as a fraction of the canvas height.
    const MAX_SIGMA: f32 = 0.035;

    /// Gaussian applied to the combined picture, as a fraction of the canvas
    /// height (0 = none).
    pub(crate) fn sigma(&self) -> f32 {
        match self.kind {
            PairKind::BlurDissolve => Self::MAX_SIGMA * 4.0 * self.progress * (1.0 - self.progress),
            _ => 0.0,
        }
    }
}

struct Sides {
    size: [u32; 2],
    views: [wgpu::TextureView; 2],
    bind: wgpu::BindGroup,
}

pub(crate) struct PairRenderer {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    sides: Option<Sides>,
}

/// Size of a side's texture: the whole canvas at the output's pixel density
/// or a little finer (in powers of two, so a moving zoom doesn't make new
/// textures every frame), at most `limit` pixels a side.
pub(crate) fn side_size(output: [u32; 2], window: [f32; 4], limit: u32) -> [u32; 2] {
    let [w, h] = output.map(|v| v.max(1) as f32);
    let zoom = (1.0 / window[3].min(1.0)).log2().ceil().exp2();
    let height = h * zoom;
    let width = height * (w / window[2]) / (h / window[3]);
    let cap = (limit.min(4096.max(output[0]).max(output[1])) as f32 / width.max(height)).min(1.0);
    [width * cap, height * cap].map(|v| (v.round() as u32).max(1))
}

impl PairRenderer {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("pair.wgsl"));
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
            label: Some("pair"),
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
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pair"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("pair"),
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
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: OUTPUT_FORMAT,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            layout,
            pipeline,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("pair"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            params: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("pair params"),
                size: 64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            sides: None,
        }
    }

    /// The textures to draw the outgoing and the incoming picture into, each
    /// the whole canvas at `size` pixels. The caller clears them.
    pub(crate) fn side_targets(&mut self, device: &wgpu::Device, size: [u32; 2]) -> [wgpu::TextureView; 2] {
        if self.sides.as_ref().is_none_or(|s| s.size != size) {
            let views = [0, 1].map(|_| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("transition side"),
                        size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: OUTPUT_FORMAT,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            });
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("pair"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&views[0]) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&views[1]) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 3, resource: self.params.as_entire_binding() },
                ],
            });
            self.sides = Some(Sides { size, views, bind });
        }
        self.sides.as_ref().expect("made above").views.clone()
    }

    /// Combine the two sides over `target`, which shows `window` of the
    /// canvas.
    pub(crate) fn draw(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::TextureView,
        fx: &PairFx,
        window: [f32; 4],
    ) {
        let Some(sides) = &self.sides else { return };
        let (kind, extra) = fx.kind.row();
        let [w, h] = sides.size.map(|v| v as f32);
        let rows = [window, [w / h, w, h, kind], [fx.progress, fx.step as f32, 0.0, 0.0], extra];
        queue.write_buffer(&self.params, 0, bytemuck::cast_slice(&rows));
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("pair") });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("pair"),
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
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &sides.bind, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([enc.finish()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_side_holds_the_whole_canvas_at_the_outputs_density() {
        let full = [0.0, 0.0, 1.0, 1.0];
        assert_eq!(side_size([1920, 1080], full, 16384), [1920, 1080]);
        // A 1.5x zoom rounds up to twice the pixels, a 4x zoom stops at the cap.
        assert_eq!(side_size([1920, 1080], [0.1, 0.1, 1.0 / 1.5, 1.0 / 1.5], 16384), [3840, 2160]);
        assert_eq!(side_size([1920, 1080], [0.3, 0.3, 0.25, 0.25], 16384), [4096, 2304]);
        // An upright crop of a wide canvas: the canvas keeps its shape.
        let crop = 9.0 / 16.0 * 9.0 / 16.0;
        assert_eq!(side_size([1080, 1920], [0.3, 0.0, crop, 1.0], 16384), [3413, 1920]);
        // Never above what the GPU can hold, never empty.
        assert_eq!(side_size([1920, 1080], [0.3, 0.3, 0.25, 0.25], 2048), [2048, 1152]);
        assert_eq!(side_size([1, 1], full, 16384), [1, 1]);
    }
}
