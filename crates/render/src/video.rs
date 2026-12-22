//! Upload a YUV frame and convert it to an RGB output texture.

use crate::{ColorSpaceExt, OUTPUT_FORMAT};
use std::sync::Arc;
use void_core::lut::Cube;
use void_core::{ChromaKey, ColorGrade, ColorSpace, Crop, PixelLayout, Transform, Vignette};
use wgpu::util::DeviceExt;

/// A borrowed 8-bit image in CPU memory (4:2:0 YUV, or RGBA).
#[derive(Copy, Clone)]
pub struct YuvImage<'a> {
    pub width: u32,
    pub height: u32,
    pub layout: PixelLayout,
    /// `(data, stride)` per plane: 2 planes for NV12, 3 for YUV420P, 1 for RGBA.
    pub planes: [(&'a [u8], usize); 3],
    pub color: ColorSpace,
}

struct Planes {
    views: [wgpu::TextureView; 3],
    /// `VideoRenderer::lut_gen` the bind group was made for.
    lut_gen: u64,
    width: u32,
    height: u32,
    layout: PixelLayout,
    y: wgpu::Texture,
    u: wgpu::Texture,
    v: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

/// The uniform block: one `vec4` per row (see `yuv.wgsl`'s `Params`).
type ParamRows = [[f32; 4]; 18];
/// Rows read back by [`uses_extras`].
const VIGNETTE_ROW: usize = 10;
const LUT_MIN_ROW: usize = 14;

/// A clip's colour correction as the renderer wants it: the sliders and the
/// LUT's samples (shared, parsed once; see `void_core::lut::load_cached`).
#[derive(Clone, Debug)]
pub struct Grade {
    pub params: ColorGrade,
    pub lut: Option<Arc<Cube>>,
}

impl Grade {
    /// The LUT, when it changes anything.
    fn active_lut(&self) -> Option<&Arc<Cube>> {
        self.lut.as_ref().filter(|_| self.params.has_lut())
    }

    /// Whether the shader has anything to do for this grade.
    pub fn is_active(&self) -> bool {
        !self.params.sliders_neutral() || self.active_lut().is_some()
    }
}

/// Half-precision bits of `v` (round to nearest, ties up), for the LUT texture.
fn f16_bits(v: f32) -> u16 {
    let v = if v.is_finite() { v.clamp(-65000.0, 65000.0) } else { 0.0 };
    let b = v.to_bits();
    let sign = ((b >> 16) & 0x8000) as u16;
    let e = ((b >> 23) & 0xff) as i32 - 127 + 15;
    let man = b & 0x7f_ffff;
    if e >= 31 {
        return sign | 0x7bff;
    }
    if e <= 0 {
        if e < -10 {
            return sign;
        }
        let m = man | 0x80_0000;
        let shift = (14 - e) as u32;
        return sign | ((m >> shift) + ((m >> (shift - 1)) & 1)) as u16;
    }
    let h = ((e as u32) << 10 | man >> 13) + ((man >> 12) & 1);
    sign | h as u16
}

/// A layer's share of a transition: the weight its picture gets at each
/// output pixel. The two layers of a transition are drawn with weights that
/// add up to the blended picture (see [`crate::Compositor`]).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Mix {
    /// Constant weight (cross dissolve: `1 − p` and `p`).
    pub weight: f32,
    /// Colour multiplier with the alpha kept (dip to black).
    pub dim: f32,
    /// Wipe mask in canvas space: weight × `smoothstep(0, 1, x·a + y·b + c)`
    /// for `[a, b, c]`, with (x, y) the normalised canvas position.
    pub wipe: Option<[f32; 3]>,
    /// A transition that combines both whole pictures instead; the weights
    /// above are then unused.
    pub pair: Option<crate::PairFx>,
}

impl Mix {
    /// Draws the layer unchanged.
    pub const NONE: Mix = Mix { weight: 1.0, dim: 1.0, wipe: None, pair: None };

    /// The mask as the shader wants it: over the output's 0..1 coordinates
    /// when the output shows the canvas `window`.
    pub(crate) fn rows(&self, window: [f32; 4]) -> [[f32; 4]; 2] {
        let wipe = self
            .wipe
            .map_or([0.0; 4], |[a, b, c]| [a * window[2], b * window[3], a * window[0] + b * window[1] + c, 0.0]);
        [[self.weight, self.dim, if self.wipe.is_some() { 1.0 } else { 0.0 }, 0.0], wipe]
    }
}

/// Width of a wipe's soft edge, in canvas pixels.
pub const WIPE_FEATHER_PX: f32 = 8.0;

/// The [`Mix`] of one side of a transition of `kind` at `progress` (0..1):
/// the `incoming` clip's picture or the outgoing one's. `None` means that
/// side isn't visible at all and needn't be drawn. Preview and export both
/// get their weights here.
///
/// - Cross dissolve: `1 − p` and `p`.
/// - Dip to black: the outgoing picture darkens to black over the first
///   half, the incoming one brightens from black over the second (each keeps
///   its alpha, so an overlay dips to a black shape, not to transparent).
/// - Wipes: an edge with a [`WIPE_FEATHER_PX`] soft band crosses the canvas
///   in the wipe's direction, the incoming picture behind it. The band is
///   wholly off the canvas at 0 and 1.
/// - The rest combine both pictures in one pass ([`PairFx`]).
/// - One this build doesn't know is a cut in the middle.
pub fn transition_mix(kind: void_core::TransitionKind, progress: f32, incoming: bool, canvas: [u32; 2]) -> Option<Mix> {
    let transition =
        void_core::Transition { id: 0, kind, duration: void_core::Time::from_seconds(1.0), look: Default::default() };
    transition_mix_of(&transition, progress, incoming, canvas)
}

/// How often the pattern of a glitch changes, per second.
const GLITCH_HZ: f64 = 15.0;

/// [`transition_mix`] with the transition's options (pace, colour, softness).
/// `progress` is the even one.
pub fn transition_mix_of(
    transition: &void_core::Transition,
    progress: f32,
    incoming: bool,
    canvas: [u32; 2],
) -> Option<Mix> {
    use crate::PairKind as P;
    use void_core::TransitionKind as K;
    let kind = transition.kind;
    let even = progress.clamp(0.0, 1.0);
    let p = if kind.has_ease() { transition.ease().apply(even) } else { even };
    // A soft edge of up to the whole way across, never thinner than a pixel.
    let feather =
        transition.look.softness.map(|s| (s as f32 / 100.0).max(1.0 / canvas[0].min(canvas[1]).max(1) as f32));
    let color = transition.color().map(|v| v as f32 / 255.0);
    let pair = |kind| {
        let step = (even as f64 * transition.duration.as_seconds() * GLITCH_HZ) as u32;
        Some(Mix { pair: Some(crate::PairFx { kind, progress: p, step, incoming }), ..Mix::NONE })
    };
    let direction = kind.direction().unwrap_or([1.0, 0.0]);
    match kind {
        K::CrossDissolve => {
            let weight = if incoming { p } else { 1.0 - p };
            (weight > 0.0).then_some(Mix { weight, ..Mix::NONE })
        }
        K::DipToBlack => {
            let dim = if incoming { 2.0 * p - 1.0 } else { 1.0 - 2.0 * p };
            // Exactly one side is drawn at any time (the incoming one from the middle).
            (if incoming { p >= 0.5 } else { p < 0.5 }).then_some(Mix { dim: dim.max(0.0), ..Mix::NONE })
        }
        K::WipeLeft | K::WipeRight | K::WipeUp | K::WipeDown => {
            let d = kind.direction().unwrap_or([1.0, 0.0]);
            let horizontal = d[0] != 0.0;
            let size = if horizontal { canvas[0] } else { canvas[1] }.max(1) as f32;
            let f = feather.unwrap_or(WIPE_FEATHER_PX / size);
            // Position along the direction of travel: s = x·d0 + y·d1 + s0, 0..1.
            let s0 = if d[0] + d[1] < 0.0 { 1.0 } else { 0.0 };
            let edge = p * (1.0 + f) - f / 2.0;
            // Incoming where s is behind the edge.
            let sign = if incoming { -1.0 } else { 1.0 };
            let wipe = [sign * d[0] / f, sign * d[1] / f, sign * (s0 - edge) / f + 0.5];
            Some(Mix { wipe: Some(wipe), ..Mix::NONE })
        }
        K::PushLeft | K::PushRight | K::PushUp | K::PushDown => pair(P::Push(direction)),
        K::SlideLeft | K::SlideRight | K::SlideUp | K::SlideDown => pair(P::Slide(direction)),
        K::ZoomIn => pair(P::ZoomIn),
        K::ZoomOut => pair(P::ZoomOut),
        K::Spin => pair(P::Spin),
        K::Glitch => pair(P::Glitch),
        K::RgbSplit => pair(P::RgbSplit),
        K::BlurDissolve => pair(P::BlurDissolve),
        K::DipToColor => pair(P::Dip(color)),
        K::Flash => pair(P::Flash(color)),
        K::Unknown(_) => (incoming == (even >= 0.5)).then_some(Mix::NONE),
    }
}

/// Converts uploaded YUV frames into an sRGB output texture at the frame's size.
pub struct VideoRenderer {
    layout: wgpu::BindGroupLayout,
    /// The pipelines per kind of layer ([`pipeline_set`]), each for NV12,
    /// planar and RGBA pictures; all but the plain ones are built on first use.
    pipelines: [Option<[wgpu::RenderPipeline; 3]>; 4],
    shader: wgpu::ShaderModule,
    pipeline_layout: wgpu::PipelineLayout,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    /// What the uniform buffer holds now.
    params_rows: Option<ParamRows>,
    /// The LUT texture in use (the cube it was made from keeps its address
    /// from being reused), and a counter that changes with it.
    lut: Option<(Arc<Cube>, wgpu::TextureView)>,
    lut_gen: u64,
    /// A 1×1×1 stand-in bound while there is no LUT.
    no_lut: wgpu::TextureView,
    /// Plane textures for recently seen frame sizes (proxy + original), newest first.
    planes: Vec<Planes>,
    /// `frame_id` of the picture in `planes[0]` (0 = unknown, always upload).
    uploaded: u64,
    output: Option<(wgpu::Texture, wgpu::TextureView)>,
}

impl VideoRenderer {
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("yuv.wgsl"));
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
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
            label: Some("yuv"),
            entries: &[
                tex_entry(0),
                tex_entry(1),
                tex_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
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
            label: Some("yuv"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("yuv"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("yuv params"),
            contents: bytemuck::cast_slice(&params_for(
                ColorSpace::default(),
                1,
                1,
                FULL_FRAME,
                1.0,
                None,
                &Crop::NONE,
                &Mix::NONE,
                FULL_FRAME,
                None,
                None,
            )),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let no_lut = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("no lut"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let mut renderer = Self {
            lut: None,
            lut_gen: 0,
            no_lut,
            pipelines: [const { None }; 4],
            shader,
            pipeline_layout,
            layout,
            sampler,
            params,
            params_rows: None,
            planes: Vec::new(),
            uploaded: 0,
            output: None,
        };
        renderer.prepare(device, pipeline_set(false, false));
        renderer
    }

    /// The RGB output texture, once a frame has been rendered.
    pub fn output_texture(&self) -> Option<&wgpu::Texture> {
        self.output.as_ref().map(|(t, _)| t)
    }

    /// The RGB output texture view, once a frame has been rendered.
    pub fn output_view(&self) -> Option<&wgpu::TextureView> {
        self.output.as_ref().map(|(_, v)| v)
    }

    pub fn output_size(&self) -> Option<[u32; 2]> {
        self.output.as_ref().map(|(t, _)| [t.width(), t.height()])
    }

    /// Upload `img` and convert it into an output texture of the same size.
    /// Returns `true` if the output texture was (re)created and must be
    /// re-registered with the UI.
    pub fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, img: &YuvImage) -> bool {
        self.draw_into(device, queue, img, img.width, img.height)
    }

    /// Upload `img` and convert it into a `out_w`×`out_h` output (scaling on
    /// the GPU). With a fixed output size, switching between proxy and
    /// original frames never recreates the output texture or plane textures
    /// (both sizes stay allocated), so the swap costs nothing.
    pub fn draw_into(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        img: &YuvImage,
        out_w: u32,
        out_h: u32,
    ) -> bool {
        self.draw_cropped(device, queue, img, out_w, out_h, FULL_FRAME)
    }

    /// Like [`Self::draw_into`], showing only the `crop` rectangle of the
    /// source (normalised x, y, w, h), scaled to fill the output.
    pub fn draw_cropped(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        img: &YuvImage,
        out_w: u32,
        out_h: u32,
        crop: [f32; 4],
    ) -> bool {
        let recreated = self.ensure_output(device, out_w, out_h);
        let view = self.output.as_ref().map(|(_, v)| v.clone()).expect("output exists");
        self.render(device, queue, img, 0, &view, crop, 1.0, None, &Crop::NONE, None, None, true, None);
        recreated
    }

    /// Upload `img` and draw it into `target` (any [`OUTPUT_FORMAT`] texture
    /// view): `crop` maps the target to source coordinates (see
    /// [`source_rect`]; outside the source is transparent), blended over what's
    /// there with premultiplied alpha at `opacity`, keyed by `key` and with
    /// the clip's `edges` cut off (anti-aliased over one output pixel; an
    /// uncut side keeps the frame's hard edge). `clear` first fills the
    /// target with opaque black (the bottom layer). A non-zero `frame_id`
    /// equal to the last one drawn skips the upload (the picture is already
    /// on the GPU). `mix` = the layer's share of a transition and the canvas
    /// window the target shows: drawn additively (`clear` then clears to
    /// transparent), for summing the two sides in a scratch target.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        img: &YuvImage,
        frame_id: u64,
        target: &wgpu::TextureView,
        crop: [f32; 4],
        opacity: f32,
        key: Option<&ChromaKey>,
        edges: &Crop,
        vignette: Option<&Vignette>,
        grade: Option<&Grade>,
        clear: bool,
        mix: Option<(&Mix, [f32; 4], bool)>,
    ) {
        let (mix, window, additive) = mix.map_or((&Mix::NONE, FULL_FRAME, false), |(m, w, a)| (m, w, a));
        let rows =
            params_for(img.color, img.width, img.height, crop, opacity, key, edges, mix, window, vignette, grade);
        if self.params_rows != Some(rows) {
            queue.write_buffer(&self.params, 0, bytemuck::cast_slice(&rows));
            self.params_rows = Some(rows);
        }
        // The LUT texture, made when the clip's LUT changes.
        let wanted = grade.and_then(Grade::active_lut);
        let same = match (&self.lut, wanted) {
            (None, None) => true,
            (Some((have, _)), Some(want)) => Arc::ptr_eq(have, want),
            _ => false,
        };
        if !same {
            self.lut = wanted.map(|cube| (cube.clone(), lut_texture(device, queue, cube)));
            self.lut_gen += 1;
        }
        match self.planes.iter().position(|p| p.width == img.width && p.height == img.height && p.layout == img.layout)
        {
            Some(0) => {}
            Some(i) => {
                let p = self.planes.remove(i);
                self.planes.insert(0, p);
                self.uploaded = 0;
            }
            None => {
                let p = self.create_planes(device, img);
                self.planes.insert(0, p);
                self.planes.truncate(2);
                self.uploaded = 0;
            }
        }
        let set = pipeline_set(additive, uses_extras(&rows));
        self.prepare(device, set);
        if self.planes[0].lut_gen != self.lut_gen {
            let lut_view = self.lut.as_ref().map_or(&self.no_lut, |(_, v)| v);
            let group = self.make_bind_group(device, &self.planes[0].views, lut_view);
            self.planes[0].bind_group = group;
            self.planes[0].lut_gen = self.lut_gen;
        }
        let planes = &self.planes[0];

        let (cw, ch) = (img.width.div_ceil(2), img.height.div_ceil(2));
        let fresh = frame_id == 0 || frame_id != self.uploaded;
        self.uploaded = frame_id;
        if fresh {
            match img.layout {
                PixelLayout::Nv12 => {
                    upload(queue, &planes.y, img.planes[0], img.width, img.height, 1);
                    upload(queue, &planes.u, img.planes[1], cw, ch, 2);
                }
                PixelLayout::Yuv420p => {
                    upload(queue, &planes.y, img.planes[0], img.width, img.height, 1);
                    upload(queue, &planes.u, img.planes[1], cw, ch, 1);
                    upload(queue, &planes.v, img.planes[2], cw, ch, 1);
                }
                PixelLayout::Rgba => upload(queue, &planes.y, img.planes[0], img.width, img.height, 4),
            }
        }

        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("yuv") });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("yuv"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: match (clear, additive) {
                            (true, true) => wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            (true, false) => wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            (false, _) => wgpu::LoadOp::Load,
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let [nv12, planar, rgba] = self.pipelines[set].as_ref().expect("prepared above");
            pass.set_pipeline(match img.layout {
                PixelLayout::Nv12 => nv12,
                PixelLayout::Yuv420p => planar,
                PixelLayout::Rgba => rgba,
            });
            pass.set_bind_group(0, &planes.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([enc.finish()]);
    }

    /// Build the additive pipelines (used for the two sides of a
    /// transition) ahead of their first use.
    pub fn prepare_additive(&mut self, device: &wgpu::Device) {
        self.prepare(device, pipeline_set(true, false));
    }

    /// Build the pipelines of the later vignette and colour options ahead of
    /// their first use.
    pub fn prepare_extras(&mut self, device: &wgpu::Device) {
        self.prepare(device, pipeline_set(false, true));
        self.prepare(device, pipeline_set(true, true));
    }

    fn prepare(&mut self, device: &wgpu::Device, set: usize) {
        if self.pipelines[set].is_some() {
            return;
        }
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let blend = if set & 1 == 1 {
            wgpu::BlendState { color: add, alpha: add }
        } else {
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING
        };
        self.pipelines[set] = Some(
            ["fs_nv12", "fs_planar", "fs_rgba"]
                .map(|entry| make_pipeline(device, &self.shader, &self.pipeline_layout, entry, blend, set & 2 == 2)),
        );
    }

    /// Fill the output with black (video content in timeline gaps). Returns
    /// `true` if the output texture was (re)created.
    pub fn draw_black(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, width: u32, height: u32) -> bool {
        let recreated = self.ensure_output(device, width, height);
        let (_, view) = self.output.as_ref().unwrap();
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("black") });
        enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("black"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        queue.submit([enc.finish()]);
        recreated
    }

    fn ensure_output(&mut self, device: &wgpu::Device, width: u32, height: u32) -> bool {
        if self.output_size() == Some([width, height]) {
            return false;
        }
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("video output"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OUTPUT_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        self.output = Some((tex, view));
        true
    }

    fn make_bind_group(
        &self,
        device: &wgpu::Device,
        views: &[wgpu::TextureView; 3],
        lut: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("yuv"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&views[0]) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&views[1]) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&views[2]) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 4, resource: self.params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(lut) },
            ],
        })
    }

    fn create_planes(&self, device: &wgpu::Device, img: &YuvImage) -> Planes {
        let (cw, ch) = (img.width.div_ceil(2), img.height.div_ceil(2));
        let tex = |label, w, h, format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let y = match img.layout {
            PixelLayout::Rgba => tex("rgba", img.width, img.height, wgpu::TextureFormat::Rgba8Unorm),
            _ => tex("y", img.width, img.height, wgpu::TextureFormat::R8Unorm),
        };
        let (u, v) = match img.layout {
            PixelLayout::Nv12 => {
                (tex("uv", cw, ch, wgpu::TextureFormat::Rg8Unorm), tex("unused", 1, 1, wgpu::TextureFormat::R8Unorm))
            }
            PixelLayout::Yuv420p => {
                (tex("u", cw, ch, wgpu::TextureFormat::R8Unorm), tex("v", cw, ch, wgpu::TextureFormat::R8Unorm))
            }
            PixelLayout::Rgba => {
                (tex("unused", 1, 1, wgpu::TextureFormat::R8Unorm), tex("unused", 1, 1, wgpu::TextureFormat::R8Unorm))
            }
        };
        let views = [&y, &u, &v].map(|t| t.create_view(&Default::default()));
        let lut_view = self.lut.as_ref().map_or(&self.no_lut, |(_, v)| v);
        let bind_group = self.make_bind_group(device, &views, lut_view);
        Planes {
            views,
            lut_gen: self.lut_gen,
            width: img.width,
            height: img.height,
            layout: img.layout,
            y,
            u,
            v,
            bind_group,
        }
    }
}

/// Which pipelines draw a layer: `additive` for the two sides of a transition
/// (summed into a scratch texture), `extras` for a layer with a later vignette
/// or colour option (`EXTRAS` in the shader).
fn pipeline_set(additive: bool, extras: bool) -> usize {
    additive as usize | (extras as usize) << 1
}

/// Whether a layer needs the `EXTRAS` pipelines.
fn uses_extras(rows: &ParamRows) -> bool {
    rows[VIGNETTE_ROW][2] > 1.5 || rows[LUT_MIN_ROW][3] > 0.5
}

fn make_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    entry: &str,
    blend: wgpu::BlendState,
    extras: bool,
) -> wgpu::RenderPipeline {
    let constants = [("EXTRAS", if extras { 1.0 } else { 0.0 })];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(entry),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() },
            // Premultiplied alpha: layers composite over what's below.
            targets: &[Some(wgpu::ColorTargetState {
                format: OUTPUT_FORMAT,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// The full source frame (no crop).
pub const FULL_FRAME: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// The window to draw the canvas through when a zoom is active: `view` (a
/// normalised rectangle of the canvas, `void_core::ZoomBlock::view`) seen
/// through `window` (the base window: [`FULL_FRAME`] in the preview, the
/// export framing otherwise). Layers drawn through the result are sampled
/// straight from their sources, so a zoom stays as sharp as the footage
/// allows, and the preview and export get identical results from this one function.
pub fn zoom_window(window: [f32; 4], view: Option<[f32; 4]>) -> [f32; 4] {
    match view {
        None => window,
        Some(v) => [window[0] + v[0] * window[2], window[1] + v[1] * window[3], v[2] * window[2], v[3] * window[3]],
    }
}

/// Where a `src`-sized frame sits in a `canvas`-sized frame when fitted
/// whole and centred (letterboxed), as a normalised canvas rectangle.
pub fn fit_rect(src: [u32; 2], canvas: [u32; 2]) -> [f32; 4] {
    let src_ar = src[0] as f64 / src[1].max(1) as f64;
    let canvas_ar = canvas[0] as f64 / canvas[1].max(1) as f64;
    if (src_ar - canvas_ar).abs() < 1e-3 {
        FULL_FRAME
    } else if src_ar > canvas_ar {
        let h = (canvas_ar / src_ar) as f32;
        [0.0, (1.0 - h) / 2.0, 1.0, h]
    } else {
        let w = (src_ar / canvas_ar) as f32;
        [(1.0 - w) / 2.0, 0.0, w, 1.0]
    }
}

/// The shader's source rectangle (see [`VideoRenderer::draw_cropped`]) for a
/// source fitted into the project canvas, viewed through `window` (a
/// normalised rectangle of the canvas: [`FULL_FRAME`] for the preview, the
/// export framing for other output shapes). Preview and export both use this,
/// so a source with another aspect ratio (a square PNG, a vertical clip) is
/// letterboxed identically in both.
pub fn source_rect(src: [u32; 2], canvas: [u32; 2], window: [f32; 4]) -> [f32; 4] {
    layer_rect(src, canvas, window, &Transform::IDENTITY)
}

/// Where a layer sits in the canvas: fitted ([`fit_rect`]), then scaled about
/// its centre and moved by the clip's transform (normalised canvas rect).
pub fn placed_rect(src: [u32; 2], canvas: [u32; 2], t: &Transform) -> [f32; 4] {
    let r = fit_rect(src, canvas);
    let (w, h) = (r[2] * t.scale, r[3] * t.scale);
    let (cx, cy) = (r[0] + r[2] / 2.0 + t.x, r[1] + r[3] / 2.0 + t.y);
    [cx - w / 2.0, cy - h / 2.0, w, h]
}

/// [`source_rect`] for a transformed layer: the shader rectangle that draws
/// the source at [`placed_rect`] when viewing the canvas through `window`.
/// Where a clip's blurred-background copy is drawn (a shader rectangle, as
/// [`layer_rect`]): the clip's visible (cropped) picture scaled about the
/// canvas centre until it covers the canvas, times `fill.zoom`. It ignores
/// the clip's transform (the background fills the frame whatever the clip
/// does), and doesn't depend on the output's `window` except for the
/// mapping into it.
pub fn fill_rect(
    src: [u32; 2],
    canvas: [u32; 2],
    window: [f32; 4],
    crop: &Crop,
    fill: &void_core::BlurFill,
) -> [f32; 4] {
    let p = fit_rect(src, canvas);
    let e = crop.clamped();
    let v =
        [p[0] + e.left * p[2], p[1] + e.top * p[3], p[2] * (1.0 - e.left - e.right), p[3] * (1.0 - e.top - e.bottom)];
    let k = (1.0 / v[2]).max(1.0 / v[3]) * fill.clamped().zoom;
    let (vcx, vcy) = (v[0] + v[2] / 2.0, v[1] + v[3] / 2.0);
    shader_rect(window, [0.5 + k * (p[0] - vcx), 0.5 + k * (p[1] - vcy), k * p[2], k * p[3]])
}

/// The [`crate::LayerFill`] of a clip with a blurred background, or `None`.
pub fn layer_fill(
    fill: Option<&void_core::BlurFill>,
    src: [u32; 2],
    canvas: [u32; 2],
    window: [f32; 4],
    crop: &Crop,
) -> Option<crate::LayerFill> {
    let fill = fill?.clamped();
    Some(crate::LayerFill { rect: fill_rect(src, canvas, window, crop, &fill), strength: fill.strength, dim: fill.dim })
}

pub fn layer_rect(src: [u32; 2], canvas: [u32; 2], window: [f32; 4], t: &Transform) -> [f32; 4] {
    shader_rect(window, placed_rect(src, canvas, t))
}

/// Where a layer drawn at its own size sits in the canvas (text): `size` is
/// in canvas pixels (not fitted), centred on the canvas, then scaled about
/// its centre and moved by the transform (normalised canvas rect).
pub fn native_rect(size: [f32; 2], canvas: [u32; 2], t: &Transform) -> [f32; 4] {
    let (w, h) = (size[0] / canvas[0].max(1) as f32 * t.scale, size[1] / canvas[1].max(1) as f32 * t.scale);
    let (cx, cy) = (0.5 + t.x, 0.5 + t.y);
    [cx - w / 2.0, cy - h / 2.0, w, h]
}

/// [`layer_rect`] for a layer drawn at its own size ([`native_rect`]),
/// seen through `window` in an `output`-sized frame. The layer's top left is
/// snapped to a whole output pixel, so unscaled text (one bitmap pixel per
/// output pixel) stays crisp instead of being smeared by half-pixel sampling.
pub fn native_layer_rect(
    size: [f32; 2],
    canvas: [u32; 2],
    window: [f32; 4],
    output: [u32; 2],
    t: &Transform,
) -> [f32; 4] {
    let mut r = native_rect(size, canvas, t);
    for axis in 0..2 {
        let px = output[axis] as f32 / window[2 + axis];
        let at = (r[axis] - window[axis]) * px;
        r[axis] += (at.round() - at) / px;
    }
    shader_rect(window, r)
}

/// The shader rectangle that draws a layer placed at `r` when viewing the
/// canvas through `window` (both normalised canvas rectangles).
fn shader_rect(window: [f32; 4], r: [f32; 4]) -> [f32; 4] {
    [(window[0] - r[0]) / r[2], (window[1] - r[1]) / r[3], window[2] / r[2], window[3] / r[3]]
}

/// Shader uniform: 3 matrix rows, chroma offset (normalised to texture
/// coords) plus opacity, the source crop rectangle, the chroma key and the
/// visible source bounds ([`crop_bounds`]), and the transition share.
#[allow(clippy::too_many_arguments)]
fn params_for(
    color: ColorSpace,
    width: u32,
    height: u32,
    crop: [f32; 4],
    opacity: f32,
    key: Option<&ChromaKey>,
    edges: &Crop,
    mix: &Mix,
    window: [f32; 4],
    vignette: Option<&Vignette>,
    grade: Option<&Grade>,
) -> ParamRows {
    let [mix0, mix1] = mix.rows(window);
    let grade_rows = grade_rows(grade);
    let [r, g, b] = color.yuv_to_rgb_rows();
    let [ox, oy] = color.chroma_offset_px();
    let (key_color, key_params) = match key {
        Some(k) => {
            let c = k.color.map(|v| v as f32 / 255.0);
            ([c[0], c[1], c[2], 1.0], [k.tolerance, k.softness, k.spill, 0.0])
        }
        None => ([0.0; 4], [0.0; 4]),
    };
    [
        r,
        g,
        b,
        [ox / width as f32, oy / height as f32, opacity.clamp(0.0, 1.0), width as f32 / height as f32],
        crop,
        key_color,
        key_params,
        crop_bounds(edges),
        mix0,
        mix1,
        vignette.map_or([0.0; 4], |v| [v.amount, v.softness, if v.is_plain() { 1.0 } else { 2.0 }, v.roundness]),
        grade_rows[0],
        grade_rows[1],
        grade_rows[2],
        grade_rows[3],
        grade_rows[4],
        vignette.map_or([0.0; 4], |v| {
            let [r, g, b] = v.color.map(|c| c as f32 / 255.0);
            [r, g, b, v.size]
        }),
        grade_rows[5],
    ]
}

/// The six uniform rows of a clip's grade (all zero = off).
fn grade_rows(grade: Option<&Grade>) -> [[f32; 4]; 6] {
    let Some(g) = grade else { return [[0.0; 4]; 6] };
    let p = &g.params;
    let sliders = !p.sliders_neutral();
    let (mut lut_on, mut size) = (0.0, 1.0);
    let (mut dmin, mut dscale) = ([0.0; 4], [1.0, 1.0, 1.0, 0.0]);
    if let Some(c) = g.active_lut() {
        lut_on = 1.0;
        size = c.size as f32;
        dmin = [c.domain_min[0], c.domain_min[1], c.domain_min[2], 0.0];
        let inv = |i: usize| 1.0 / (c.domain_max[i] - c.domain_min[i]);
        dscale = [inv(0), inv(1), inv(2), 0.0];
    }
    dmin[3] = if p.has_tone() { 1.0 } else { 0.0 };
    dscale[3] = if p.mono { 1.0 } else { 0.0 };
    let hue = p.hue.to_radians();
    [
        [p.exposure, p.contrast, p.saturation, p.vibrance],
        [p.temperature, p.tint, p.highlights, p.shadows],
        [p.lut.map_or(0.0, |l| l.intensity), lut_on, if sliders { 1.0 } else { 0.0 }, size],
        dmin,
        dscale,
        [0.5 * p.brightness, (-p.gamma).exp2(), hue.cos(), hue.sin()],
    ]
}

/// The LUT as a 3D texture (RGBA half floats, red fastest).
fn lut_texture(device: &wgpu::Device, queue: &wgpu::Queue, cube: &Cube) -> wgpu::TextureView {
    let n = cube.size as u32;
    let mut bytes = Vec::with_capacity(cube.data.len() * 8);
    for c in &cube.data {
        for v in [c[0], c[1], c[2], 1.0] {
            bytes.extend_from_slice(&f16_bits(v).to_le_bytes());
        }
    }
    device
        .create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("lut"),
                size: wgpu::Extent3d { width: n, height: n, depth_or_array_layers: n },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &bytes,
        )
        .create_view(&Default::default())
}

/// What the vignette leaves of a pixel's colour (the shader's `vignetted`,
/// for tests; a black vignette with no size or roundness set): `suv` in
/// source texture coordinates, `bounds` from [`crop_bounds`].
pub fn vignette_factor(v: &Vignette, suv: [f32; 2], bounds: [f32; 4]) -> f32 {
    let lo = [bounds[0].max(0.0), bounds[1].max(0.0)];
    let hi = [bounds[2].min(1.0), bounds[3].min(1.0)];
    let half = [((hi[0] - lo[0]) * 0.5).max(1e-4), ((hi[1] - lo[1]) * 0.5).max(1e-4)];
    let d = (((suv[0] - (lo[0] + hi[0]) * 0.5) / half[0]).powi(2)
        + ((suv[1] - (lo[1] + hi[1]) * 0.5) / half[1]).powi(2))
    .sqrt();
    let outer = std::f32::consts::SQRT_2;
    let inner = outer * (1.0 - v.softness.max(0.02));
    let x = ((d - inner) / (outer - inner)).clamp(0.0, 1.0);
    1.0 - v.amount * x * x * (3.0 - 2.0 * x)
}

/// The part of the source a cropped clip shows, as source texture
/// coordinates (min x, min y, max x, max y). A side that isn't cut gets a
/// bound far outside the frame, so the shader's edge anti-aliasing leaves it
/// alone and an uncropped clip renders exactly as before.
pub fn crop_bounds(edges: &Crop) -> [f32; 4] {
    let e = edges.clamped();
    let lo = |cut: f32| if cut > 0.0 { cut } else { -1.0 };
    let hi = |cut: f32| if cut > 0.0 { 1.0 - cut } else { 2.0 };
    [lo(e.left), lo(e.top), hi(e.right), hi(e.bottom)]
}

fn upload(queue: &wgpu::Queue, tex: &wgpu::Texture, (data, stride): (&[u8], usize), w: u32, h: u32, bpp: u32) {
    let needed = stride * (h as usize - 1) + (w * bpp) as usize;
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &data[..needed],
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride as u32), rows_per_image: Some(h) },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
}

impl VideoRenderer {
    /// Read the output texture back as tightly packed RGBA8 (the raw stored
    /// bytes). Slow; for tests, benchmarks and (later) export.
    pub fn read_output(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Vec<u8>> {
        read_texture(device, queue, &self.output.as_ref()?.0)
    }
}

/// Read an [`crate::OUTPUT_FORMAT`] texture back as tightly packed RGBA8.
pub(crate) fn read_texture(device: &wgpu::Device, queue: &wgpu::Queue, tex: &wgpu::Texture) -> Option<Vec<u8>> {
    let (w, h) = (tex.width(), tex.height());
    let row = w * 4;
    let padded = row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: (padded * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(h) },
        },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    queue.submit([enc.finish()]);
    let slice = buf.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
    let data = slice.get_mapped_range().ok()?;
    let mut out = Vec::with_capacity((row * h) as usize);
    for y in 0..h as usize {
        out.extend_from_slice(&data[y * padded as usize..][..row as usize]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_rects() {
        // Same aspect: the whole source fills the window.
        assert_eq!(source_rect([1280, 720], [1920, 1080], FULL_FRAME), FULL_FRAME);
        // Square image in 16:9: pillarboxed, centred.
        let r = source_rect([1000, 1000], [1920, 1080], FULL_FRAME);
        let w = 1080.0 / 1920.0;
        assert!((r[2] - 1.0 / w).abs() < 1e-5 && (r[0] + (1.0 - w) / 2.0 / w).abs() < 1e-5, "{r:?}");
        assert_eq!(r[1], 0.0);
        // Output uv 0.5 maps to source uv 0.5 (centred).
        assert!((r[0] + 0.5 * r[2] - 0.5).abs() < 1e-5);
        // A window equal to the fitted rectangle shows exactly the source.
        let fit = fit_rect([1000, 1000], [1920, 1080]);
        let s = source_rect([1000, 1000], [1920, 1080], fit);
        assert!(s.iter().zip(FULL_FRAME).all(|(a, b)| (a - b).abs() < 1e-5), "{s:?}");
    }

    #[test]
    fn native_layers_are_one_to_one_and_pixel_aligned() {
        let canvas = [1920, 1080];
        let t = Transform { x: 0.013, y: -0.021, scale: 1.0, opacity: 1.0 };
        // A 301×77 bitmap in a 1920×1080 output: the shader rect puts its top left on
        // a whole output pixel.
        let s = native_layer_rect([301.0, 77.0], canvas, FULL_FRAME, canvas, &t);
        let (left, top) = (-s[0] / s[2] * 1920.0, -s[1] / s[3] * 1080.0);
        assert!((left - left.round()).abs() < 1e-3 && (top - top.round()).abs() < 1e-3, "{left} {top}");
        // One output pixel moves one texel.
        let step = 1.0 / 1920.0 * s[2] * 301.0;
        assert!((step - 1.0).abs() < 1e-3, "{step}");
        // Identity transform centres it.
        let c = native_rect([400.0, 100.0], canvas, &Transform::IDENTITY);
        assert!((c[0] + c[2] / 2.0 - 0.5).abs() < 1e-6 && (c[1] + c[3] / 2.0 - 0.5).abs() < 1e-6);
        // Scaling about the centre doubles the size.
        let d = native_rect([400.0, 100.0], canvas, &Transform { scale: 2.0, ..Transform::IDENTITY });
        assert!((d[2] - 2.0 * c[2]).abs() < 1e-6);
    }

    #[test]
    fn transformed_layers() {
        let t = Transform { x: 0.25, y: -0.25, scale: 0.5, opacity: 1.0 };
        // Same aspect: half size, centre moved to (0.75, 0.25).
        let r = placed_rect([1920, 1080], [1920, 1080], &t);
        let want = [0.5, 0.0, 0.5, 0.5];
        assert!(r.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{r:?}");
        // Shader rect: output uv (0.75, 0.25) samples the source centre.
        let s = layer_rect([1920, 1080], [1920, 1080], FULL_FRAME, &t);
        assert!((s[0] + 0.75 * s[2] - 0.5).abs() < 1e-6 && (s[1] + 0.25 * s[3] - 0.5).abs() < 1e-6, "{s:?}");
        // Identity matches the untransformed placement.
        assert_eq!(
            layer_rect([800, 600], [1920, 1080], FULL_FRAME, &Transform::IDENTITY),
            source_rect([800, 600], [1920, 1080], FULL_FRAME)
        );
    }
}
