//! Shapes and callouts over the composited picture.
//!
//! [`ShapeRenderer::apply`] draws [`ShapeDraw`]s (what `Clip::shape_at`
//! returns) into the project-size output the layers were composited into, as
//! analytic distance fields (`shapes.wgsl`): edges are anti-aliased by one
//! output pixel at any resolution, and the geometry is in canvas fractions
//! mapped through the same zoom/framing `window` as blur regions, so shapes
//! follow the content under a zoom or camera follow and are sized right in a
//! Shorts crop. [`crate::Compositor::compose`] decides when it runs: after
//! the shake (shapes stay steady, like text) and before the text on top.

use crate::OUTPUT_FORMAT;
use void_core::{ShapeDraw, ShapeKind};

/// Uniform block, mirrors `Params` in `shapes.wgsl`.
type Params = [[f32; 4]; 9];

pub struct ShapeRenderer {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    /// One uniform buffer per shape of the frame being built.
    uniforms: Vec<wgpu::Buffer>,
}

fn straight(c: [u8; 4]) -> [f32; 4] {
    [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, c[3] as f32 / 255.0]
}

fn kind_index(k: ShapeKind) -> f32 {
    match k {
        ShapeKind::Rectangle => 0.0,
        ShapeKind::RoundedRect => 1.0,
        ShapeKind::Ellipse => 2.0,
        ShapeKind::Line => 3.0,
        ShapeKind::Arrow => 4.0,
        ShapeKind::Highlight => 5.0,
    }
}

/// The uniform block for a shape drawn into an output of `size` pixels that
/// shows `window` of a `canvas`-pixel project.
fn params(d: &ShapeDraw, window: [f32; 4], canvas: [u32; 2], size: [u32; 2]) -> Params {
    let st = &d.style;
    let sh = st.shadow.unwrap_or_default();
    let shadow = if st.shadow.is_some() { straight(sh.color) } else { [0.0; 4] };
    [
        [d.a[0], d.a[1], d.b[0], d.b[1]],
        straight(st.fill),
        straight(st.outline),
        shadow,
        [kind_index(d.kind), st.both_ends as u32 as f32, d.reveal, d.opacity],
        [st.outline_width, st.radius, sh.dx, sh.dy],
        [sh.blur, st.dim, size[0] as f32, size[1] as f32],
        window,
        [canvas[0] as f32, canvas[1] as f32, 0.0, 0.0],
    ]
}

/// The scissor rectangle (output pixels) that holds the shape, its outline,
/// arrowheads and shadow; the whole output for a highlight box.
fn bounds(d: &ShapeDraw, window: [f32; 4], canvas: [u32; 2], size: [u32; 2]) -> Option<[u32; 4]> {
    if d.kind == ShapeKind::Highlight {
        return Some([0, 0, size[0], size[1]]);
    }
    let st = &d.style;
    let sh = st.shadow.unwrap_or_default();
    // Canvas pixels past the geometry: stroke, an arrowhead's width, shadow.
    let head = if d.kind == ShapeKind::Arrow { (st.outline_width * 3.5).max(14.0) } else { 0.0 };
    let pad = st.outline_width + head + sh.dx.abs().max(sh.dy.abs()) + sh.blur * 3.0 + 3.0;
    let [wx, wy, ww, wh] = window;
    let to_px = |p: [f32; 2]| {
        [((p[0] - wx) / ww) * size[0] as f32, ((p[1] - wy) / wh) * size[1] as f32]
    };
    let (p0, p1) = (to_px(d.a), to_px(d.b));
    let pad_px = pad * size[1] as f32 / (wh * canvas[1] as f32);
    let x0 = (p0[0].min(p1[0]) - pad_px).floor().max(0.0);
    let y0 = (p0[1].min(p1[1]) - pad_px).floor().max(0.0);
    let x1 = (p0[0].max(p1[0]) + pad_px).ceil().min(size[0] as f32);
    let y1 = (p0[1].max(p1[1]) + pad_px).ceil().min(size[1] as f32);
    (x1 > x0 && y1 > y0).then_some([x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32])
}

impl ShapeRenderer {
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("shapes.wgsl"));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shapes"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shapes"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("shapes"),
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
        Self { layout, pipeline, uniforms: vec![] }
    }

    /// Draw `shapes` (bottom first) over `output`. `window` is the part of
    /// the canvas the output shows (as for [`crate::layer_rect`]) and `canvas`
    /// the project size in pixels.
    pub fn apply(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output: &wgpu::Texture,
        window: [f32; 4],
        canvas: [u32; 2],
        shapes: &[ShapeDraw],
    ) {
        let size = [output.width(), output.height()];
        let jobs: Vec<(Params, [u32; 4])> = shapes
            .iter()
            .filter(|d| d.opacity > 0.0)
            .filter_map(|d| Some((params(d, window, canvas, size), bounds(d, window, canvas, size)?)))
            .collect();
        if jobs.is_empty() {
            return;
        }
        while self.uniforms.len() < jobs.len() {
            self.uniforms.push(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("shape params"),
                size: std::mem::size_of::<Params>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let view = output.create_view(&Default::default());
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("shapes") });
        for (i, (p, area)) in jobs.iter().enumerate() {
            let buffer = &self.uniforms[i];
            queue.write_buffer(buffer, 0, bytemuck::cast_slice(p));
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("shape"),
                layout: &self.layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }],
            });
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shape"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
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
            pass.set_bind_group(0, &bind, &[]);
            pass.set_scissor_rect(area[0], area[1], area[2], area[3]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([enc.finish()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_core::{ShapeClip, ShapeStyle};

    fn draw(kind: ShapeKind) -> ShapeDraw {
        let s = ShapeClip::new(kind);
        ShapeDraw { kind, a: s.a, b: s.b, style: s.style, opacity: 1.0, reveal: 1.0 }
    }

    #[test]
    fn bounds_hold_the_shape_with_room_for_the_stroke() {
        let d = draw(ShapeKind::Rectangle);
        let b = bounds(&d, [0.0, 0.0, 1.0, 1.0], [1920, 1080], [1920, 1080]).unwrap();
        assert!(b[0] < 672 && b[0] + b[2] > 1248, "{b:?}");
        assert!(b[1] < 378 && b[1] + b[3] > 702, "{b:?}");
    }

    #[test]
    fn a_highlight_covers_the_output_and_an_offscreen_shape_nothing() {
        let h = draw(ShapeKind::Highlight);
        assert_eq!(bounds(&h, [0.0, 0.0, 1.0, 1.0], [1920, 1080], [1280, 720]), Some([0, 0, 1280, 720]));
        let off = ShapeDraw { a: [1.5, 0.1], b: [1.8, 0.2], style: ShapeStyle::default(), ..draw(ShapeKind::Ellipse) };
        assert_eq!(bounds(&off, [0.0, 0.0, 1.0, 1.0], [1920, 1080], [1920, 1080]), None);
    }
}
