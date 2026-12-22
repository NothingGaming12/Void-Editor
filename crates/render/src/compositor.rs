//! Layered frame composition, shared by the preview and export.
//!
//! Layers (one per visible video track, bottom to top) are drawn into one
//! project-size output: the first clears to opaque black, each one blends
//! over the result with premultiplied alpha at its opacity, placed by its
//! shader rectangle ([`crate::layer_rect`]). Each layer slot (a track) keeps
//! its own [`VideoRenderer`], so its plane textures persist between frames.
//!
//! [`Compositor::compose`] is the one place that orders layers and blur
//! regions (preview and export both call it): footage and overlays, then the
//! blur passes, then the text on top of the picture, then the passes that
//! blur text too.
//!
//! A layer with a [`LayerFill`] is drawn over a blurred, scaled-to-fill copy
//! of itself (made at a quarter of the size, so it costs about a glow).
//!
//! A transition draws two layers of one track at once (the outgoing and the
//! incoming clip, each with its own placement, crop and key). Drawing them
//! one over the other would let the layers below show through mid-blend, so
//! a pair is first summed, each side times its [`Mix`] weight, into a
//! transparent scratch texture, and that one blended picture is composited
//! over the layers below: exactly `(1 − p)·A + p·B`, wherever each of them is.

use crate::video::read_texture;
use crate::{
    BlurPass, BlurRenderer, FULL_FRAME, FxRenderer, LayerFill, Mix, OUTPUT_FORMAT, PairFx, PairRenderer, ShakeRenderer,
    ShapeRenderer, VideoRenderer, YuvImage,
};
use std::collections::HashMap;

/// One picture to composite.
pub struct Layer<'a> {
    /// Stable id of the layer's source of frames (the track id): keeps the
    /// same GPU textures across frames.
    pub slot: u64,
    pub image: YuvImage<'a>,
    /// Unique id of the picture (`VideoFrame::id`; 0 = always upload): an
    /// unchanged layer isn't uploaded again.
    pub frame_id: u64,
    /// Shader source rectangle for the output ([`crate::layer_rect`]).
    pub rect: [f32; 4],
    pub opacity: f32,
    /// Chroma key (green screen) applied to this layer.
    pub key: Option<void_core::ChromaKey>,
    /// Edges of the clip's picture cut off ([`void_core::Crop::NONE`] for none).
    pub crop: void_core::Crop,
    /// A text clip's picture: blur regions leave it sharp when it is on top
    /// of the picture (see [`Compositor::compose`]).
    pub text: bool,
    /// One side of a transition: a group id (the same on both sides, e.g.
    /// the track id) and this side's weight ([`crate::transition_mix`]).
    /// Two consecutive layers of one group are blended as a pair.
    pub mix: Option<(u64, Mix)>,
    /// The clip's vignette (in the layer shader).
    pub vignette: Option<void_core::Vignette>,
    /// The clip's colour grade (in the layer shader).
    pub grade: Option<crate::Grade>,
    /// The clip's glow: a bloom of its bright parts added over it
    /// ([`BlurRenderer::glow`]).
    pub glow: Option<void_core::Glow>,
    /// The clip's blurred background, drawn under it (see
    /// [`Compositor::fill_layer`]).
    pub fill: Option<LayerFill>,
    /// The clip's effect stack at this frame, applied to its own picture
    /// before it is composited ([`crate::FxRenderer`]).
    pub effects: Option<void_core::EffectChain>,
}

impl<'a> Layer<'a> {
    /// The layer's picture alone: same placement, crop, key and grade, no
    /// opacity, transition share, glow, background or effects.
    fn plain(&self) -> Layer<'a> {
        Layer {
            slot: self.slot,
            image: self.image,
            frame_id: self.frame_id,
            rect: self.rect,
            opacity: 1.0,
            key: self.key,
            crop: self.crop,
            text: false,
            mix: None,
            vignette: self.vignette,
            grade: self.grade.clone(),
            glow: None,
            fill: None,
            effects: None,
        }
    }
}

/// Index of the first of the text layers on top of the picture (no footage
/// above them): those are drawn after the blur.
fn text_on_top(layers: &[Layer]) -> usize {
    layers.iter().rposition(|l| !l.text).map_or(0, |i| i + 1)
}

#[derive(Default)]
pub struct Compositor {
    renderers: HashMap<u64, VideoRenderer>,
    output: Option<(wgpu::Texture, wgpu::TextureView)>,
    blur: Option<BlurRenderer>,
    /// The shake pass (created on the first shaken frame).
    shake: Option<ShakeRenderer>,
    /// The shape pass (created on the first frame with a shape).
    shapes: Option<ShapeRenderer>,
    /// Where the two sides of a transition are summed, and the pass that
    /// draws the sum over the output (created on the first transition).
    pair: Option<PairBlend>,
    /// The effect stacks (created on the first clip with effects).
    fx: Option<FxRenderer>,
    /// Transitions that need both pictures at once (created on the first).
    pair_fx: Option<PairRenderer>,
}

struct PairBlend {
    scratch: wgpu::Texture,
    view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
}

impl PairBlend {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let scratch = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("transition pair"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OUTPUT_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = scratch.create_view(&Default::default());
        let shader = device.create_shader_module(wgpu::include_wgsl!("blit.wgsl"));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("blit"),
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
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor { label: Some("blit"), ..Default::default() });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("blit"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("blit"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("blit"),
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
        Self { scratch, view, bind_group, pipeline }
    }

    /// Composite the scratch picture over `target`.
    fn blit(&self, device: &wgpu::Device, queue: &wgpu::Queue, target: &wgpu::TextureView) {
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("blit") });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("blit"),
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
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([enc.finish()]);
    }
}

impl Compositor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Composite `layers` (bottom first) and the blur regions `blurs` (in
    /// lane order) into a `width`×`height` output:
    ///
    /// 1. the layers up to the topmost footage or overlay layer,
    /// 2. the blur passes that leave text alone (the default),
    /// 3. the shake (`shake`, the picture moved as one; see
    ///    [`ShakeRenderer`]),
    /// 4. the shapes and callouts (`shapes`, bottom track first; see
    ///    [`ShapeRenderer`]), steady like the text,
    /// 5. the text layers above all footage, which therefore stay sharp and
    ///    steady,
    /// 6. the passes of blocks set to blur text too.
    ///
    /// Text *under* an overlay is part of the picture the overlay covers and
    /// is blurred with it (stacking order is never changed). `window` and
    /// `canvas` are as for [`BlurRenderer::apply`]. Returns `true` if the
    /// output texture was (re)created and must be re-registered with the UI.
    #[allow(clippy::too_many_arguments)]
    pub fn compose(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layers: &[Layer],
        blurs: &[BlurPass],
        window: [f32; 4],
        canvas: [u32; 2],
        width: u32,
        height: u32,
        shake: Option<void_core::ShakeView>,
    ) -> bool {
        self.compose_framed(device, queue, layers, blurs, window, canvas, width, height, shake, None)
    }

    /// [`Compositor::compose`], and with `bars` the output area outside the
    /// canvas (a Shorts "fit" export: `window` reaches beyond the canvas) is
    /// filled with a blurred, scaled-to-fill copy of the finished picture
    /// instead of staying black.
    #[allow(clippy::too_many_arguments)]
    pub fn compose_framed(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layers: &[Layer],
        blurs: &[BlurPass],
        window: [f32; 4],
        canvas: [u32; 2],
        width: u32,
        height: u32,
        shake: Option<void_core::ShakeView>,
        bars: Option<void_core::BlurFill>,
    ) -> bool {
        self.compose_all(device, queue, layers, blurs, window, canvas, width, height, shake, bars, &[])
    }

    /// [`Compositor::compose_framed`] with the shapes and callouts too: the
    /// one entry point the preview and the export call.
    #[allow(clippy::too_many_arguments)]
    pub fn compose_all(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layers: &[Layer],
        blurs: &[BlurPass],
        window: [f32; 4],
        canvas: [u32; 2],
        width: u32,
        height: u32,
        shake: Option<void_core::ShakeView>,
        bars: Option<void_core::BlurFill>,
        shapes: &[void_core::ShapeDraw],
    ) -> bool {
        let recreated = self.ensure_output(device, width, height);
        let (under, over): (Vec<BlurPass>, Vec<BlurPass>) = blurs.iter().copied().partition(|b| !b.text);
        let split = text_on_top(layers);
        self.draw_layers(device, queue, &layers[..split], window, true);
        self.apply_blurs(device, queue, window, canvas, &under);
        if let (Some(view), Some((output, _))) = (shake, &self.output) {
            self.shake.get_or_insert_with(|| ShakeRenderer::new(device)).apply(device, queue, output, &view);
        }
        if let (false, Some((output, _))) = (shapes.is_empty(), &self.output) {
            self.shapes
                .get_or_insert_with(|| ShapeRenderer::new(device))
                .apply(device, queue, output, window, canvas, shapes);
        }
        self.draw_layers(device, queue, &layers[split..], window, false);
        self.apply_blurs(device, queue, window, canvas, &over);
        // The canvas's rectangle in the output; it covers it unless the
        // framing left bars.
        let canvas_uv = [-window[0] / window[2], -window[1] / window[3], 1.0 / window[2], 1.0 / window[3]];
        if let (Some(fill), Some((output, _))) = (bars, &self.output)
            && (canvas_uv[2] < 0.999 || canvas_uv[3] < 0.999)
        {
            self.blur.get_or_insert_with(|| BlurRenderer::new(device)).fill_bars(
                device,
                queue,
                output,
                canvas_uv,
                &fill.clamped(),
                window[3],
            );
        }
        self.forget_unused(layers);
        recreated
    }

    /// Composite `layers` (bottom first) into a `width`×`height` output, with
    /// no blur. Returns `true` if the output texture was (re)created and must
    /// be re-registered with the UI.
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layers: &[Layer],
        width: u32,
        height: u32,
    ) -> bool {
        let recreated = self.ensure_output(device, width, height);
        self.draw_layers(device, queue, layers, FULL_FRAME, true);
        self.forget_unused(layers);
        recreated
    }

    /// Draw `layers` into the output, over what is there or (`clear`) over
    /// opaque black. `window` is the part of the canvas the output shows
    /// (wipe masks are in canvas space).
    fn draw_layers(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layers: &[Layer],
        window: [f32; 4],
        clear: bool,
    ) {
        let (output, view) = self.output.as_ref().map(|(t, v)| (t.clone(), v.clone())).expect("output exists");
        if clear && (layers.is_empty() || layers.first().is_some_and(|l| l.mix.is_some())) {
            clear_black(device, queue, &view);
        }
        let mut i = 0;
        while i < layers.len() {
            let layer = &layers[i];
            let partner = layers.get(i + 1).filter(|n| match (layer.mix, n.mix) {
                (Some((a, _)), Some((b, _))) => a == b,
                _ => false,
            });
            if let Some(fx) = layer.mix.and_then(|(_, m)| m.pair) {
                self.draw_pair(device, queue, &layers[i..=i + partner.is_some() as usize], &view, &fx, &output, window);
                i += 1 + partner.is_some() as usize;
                continue;
            }
            let Some(partner) = partner else {
                // An ordinary layer, or one side of a transition on its own
                // (the other has no picture): weighted straight over the output.
                let mix = layer.mix.as_ref().map(|(_, m)| (m, window, false));
                let mut clear_here = clear && i == 0 && layer.mix.is_none();
                if layer.fill.is_some() {
                    if clear_here {
                        clear_black(device, queue, &view);
                        clear_here = false;
                    }
                    self.fill_layer(device, queue, layer, &view, [output.width(), output.height()], window, mix);
                }
                self.draw_layer(
                    device,
                    queue,
                    layer,
                    &view,
                    clear_here,
                    mix,
                    [output.width(), output.height()],
                    window,
                );
                i += 1;
                continue;
            };
            if self.pair.as_ref().is_none_or(|p| p.scratch.size() != output.size()) {
                self.pair = Some(PairBlend::new(device, output.width(), output.height()));
            }
            let scratch = self.pair.as_ref().map(|p| p.view.clone()).expect("pair exists");
            for (n, side) in [layer, partner].into_iter().enumerate() {
                let mix = side.mix.as_ref().map(|(_, m)| (m, window, true));
                let mut clear_here = n == 0;
                if side.fill.is_some() {
                    if clear_here {
                        clear_transparent(device, queue, &scratch);
                        clear_here = false;
                    }
                    self.fill_layer(device, queue, side, &scratch, [output.width(), output.height()], window, mix);
                }
                let size = [output.width(), output.height()];
                self.draw_layer(device, queue, side, &scratch, clear_here, mix, size, window);
            }
            self.pair.as_ref().expect("pair exists").blit(device, queue, &view);
            i += 2;
        }
    }

    /// Draw the one or two `sides` of a transition that combines whole
    /// pictures ([`PairRenderer`]) over `target`, a view of `output`.
    #[allow(clippy::too_many_arguments)]
    fn draw_pair(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        sides: &[Layer],
        target: &wgpu::TextureView,
        fx: &PairFx,
        output: &wgpu::Texture,
        window: [f32; 4],
    ) {
        let out = [output.width(), output.height()];
        let size = crate::pair::side_size(out, window, device.limits().max_texture_dimension_2d);
        let targets = self.pair_fx.get_or_insert_with(|| PairRenderer::new(device)).side_targets(device, size);
        for t in &targets {
            clear_transparent(device, queue, t);
        }
        // Every side is drawn as the whole canvas, whatever part is shown.
        let whole = |r: [f32; 4]| {
            let size = [r[2] / window[2], r[3] / window[3]];
            [r[0] - window[0] * size[0], r[1] - window[1] * size[1], size[0], size[1]]
        };
        for side in sides {
            let Some(at) = side.mix.and_then(|(_, m)| m.pair).map(|p| p.incoming as usize) else { continue };
            let fill = side.fill.map(|f| crate::LayerFill { rect: whole(f.rect), ..f });
            let layer = Layer {
                rect: whole(side.rect),
                opacity: side.opacity,
                fill,
                glow: side.glow,
                effects: side.effects,
                ..side.plain()
            };
            self.fill_layer(device, queue, &layer, &targets[at], size, FULL_FRAME, None);
            self.draw_layer(device, queue, &layer, &targets[at], false, None, size, FULL_FRAME);
        }
        let pair = self.pair_fx.as_ref().expect("made above");
        let sigma = fx.sigma();
        if sigma <= 0.0 {
            return pair.draw(device, queue, target, fx, window);
        }
        let blend = self.fx.get_or_insert_with(|| FxRenderer::new(device));
        let mixed = blend.layer_target(device, out);
        clear_transparent(device, queue, &mixed);
        pair.draw(device, queue, &mixed, fx, window);
        let mut chain = void_core::EffectChain::default();
        chain.push(void_core::EffectOp::Blur { sigma, keep_edges: false });
        blend.run(device, queue, &chain, window);
        blend.draw(device, queue, target, 1.0, None);
    }

    /// Draw one layer (its picture with any effects, then its glow) over
    /// `target`, which is `size` pixels and shows `window` of the canvas.
    #[allow(clippy::too_many_arguments)]
    fn draw_layer(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layer: &Layer,
        target: &wgpu::TextureView,
        clear: bool,
        mix: Option<(&Mix, [f32; 4], bool)>,
        size: [u32; 2],
        window: [f32; 4],
    ) {
        let Some(chain) = &layer.effects else {
            self.render_layer(device, queue, layer, target, clear, mix);
            self.glow_layer(device, queue, layer, target, size, window);
            return;
        };
        if clear {
            match mix {
                Some((_, _, true)) => clear_transparent(device, queue, target),
                _ => clear_black(device, queue, target),
            }
        }
        let source = self.fx.get_or_insert_with(|| FxRenderer::new(device)).layer_target(device, size);
        clear_transparent(device, queue, &source);
        self.render_layer(device, queue, &layer.plain(), &source, false, None);
        let fx = self.fx.as_mut().expect("made above");
        fx.run(device, queue, chain, window);
        fx.draw(device, queue, target, layer.opacity, mix);
        // The glow blooms from the finished picture.
        let Some(glow) = layer.glow.filter(|g| g.amount > 0.0) else { return };
        let blur = self.blur.get_or_insert_with(|| BlurRenderer::new(device));
        let source = blur.glow_source(device, queue, size);
        fx.draw(device, queue, &source, layer.opacity, mix.map(|(m, w, _)| (m, w, false)));
        blur.glow(device, queue, target, &glow, size, window[3]);
    }

    /// Build the effect pipelines ahead of their first use (a one-off of some
    /// milliseconds that would otherwise land in a playing frame).
    /// `slots` are the layers that may use them.
    pub fn prepare_effects(&mut self, device: &wgpu::Device, slots: &[u64]) {
        self.fx.get_or_insert_with(|| FxRenderer::new(device));
        for slot in slots {
            self.renderers.entry(*slot).or_insert_with(|| VideoRenderer::new(device)).prepare_extras(device);
        }
    }

    fn render_layer(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layer: &Layer,
        target: &wgpu::TextureView,
        clear: bool,
        mix: Option<(&Mix, [f32; 4], bool)>,
    ) {
        let r = self.renderers.entry(layer.slot).or_insert_with(|| VideoRenderer::new(device));
        r.render(
            device,
            queue,
            &layer.image,
            layer.frame_id,
            target,
            layer.rect,
            layer.opacity,
            layer.key.as_ref(),
            &layer.crop,
            layer.vignette.as_ref(),
            layer.grade.as_ref(),
            clear,
            mix,
        );
    }

    /// A layer's blurred background, laid over `target` (`size` pixels)
    /// before the layer itself: the layer drawn again, scaled to cover the
    /// frame, into a quarter-size texture (no crop change, key and grade as
    /// the layer has them, no vignette, opacity or transition share), blurred
    /// there, and composited at the layer's opacity and transition share.
    #[allow(clippy::too_many_arguments)]
    fn fill_layer(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layer: &Layer,
        target: &wgpu::TextureView,
        size: [u32; 2],
        window: [f32; 4],
        mix: Option<(&Mix, [f32; 4], bool)>,
    ) {
        let Some(fill) = layer.fill else { return };
        let blur = self.blur.get_or_insert_with(|| BlurRenderer::new(device));
        let source = blur.fill_source(device, queue, size);
        let copy = Layer { rect: fill.rect, vignette: None, ..layer.plain() };
        self.render_layer(device, queue, &copy, &source, false, None);
        // The layer's visible rectangle in output UV: its source rectangle
        // (`layer.rect` maps output UV to source UV) cut by the crop.
        let e = layer.crop.clamped();
        let r = layer.rect;
        let hole = [
            (e.left - r[0]) / r[2],
            (e.top - r[1]) / r[3],
            (1.0 - e.right - r[0]) / r[2],
            (1.0 - e.bottom - r[1]) / r[3],
        ];
        self.blur.as_mut().expect("blur renderer exists").fill(
            device,
            queue,
            target,
            &fill,
            layer.opacity,
            mix,
            hole,
            window[3],
        );
    }

    /// A layer's glow: the layer drawn again (same placement, crop, key,
    /// vignette and transition share) into the half-size glow texture, and
    /// its bloom added over `target`, which is `size` pixels.
    fn glow_layer(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layer: &Layer,
        target: &wgpu::TextureView,
        size: [u32; 2],
        window: [f32; 4],
    ) {
        let Some(glow) = layer.glow.filter(|g| g.amount > 0.0) else { return };
        let blur = self.blur.get_or_insert_with(|| BlurRenderer::new(device));
        let source = blur.glow_source(device, queue, size);
        let mix = layer.mix.as_ref().map(|(_, m)| (m, window, false));
        self.render_layer(device, queue, layer, &source, false, mix);
        self.blur.as_mut().expect("blur renderer exists").glow(device, queue, target, &glow, size, window[3]);
    }

    /// Get ready to blend transitions on these layer slots (the two
    /// sub-lanes of each track that has transitions): their renderers, the
    /// additive pipelines and the scratch texture are created now, so the
    /// first transition during playback doesn't pay for building them (a
    /// one-off of several milliseconds, enough to skip a frame). Cheap to
    /// call again; does nothing once ready. Needs an output (after a draw).
    pub fn prepare_pairs(&mut self, device: &wgpu::Device, slots: &[u64]) {
        let Some(size) = self.output.as_ref().map(|(t, _)| t.size()) else { return };
        if slots.is_empty() {
            return;
        }
        for slot in slots {
            self.renderers.entry(*slot).or_insert_with(|| VideoRenderer::new(device)).prepare_additive(device);
        }
        if self.pair.as_ref().is_none_or(|p| p.scratch.size() != size) {
            self.pair = Some(PairBlend::new(device, size.width, size.height));
        }
        self.pair_fx.get_or_insert_with(|| PairRenderer::new(device));
        self.fx.get_or_insert_with(|| FxRenderer::new(device));
    }

    /// Drop renderers of layers that are gone (tracks removed); keep a few spare.
    fn forget_unused(&mut self, layers: &[Layer]) {
        // (Up to two per track, for the tracks with transitions, plus spares.)
        if self.renderers.len() > 2 * layers.len() + 4 {
            let live: Vec<u64> = layers.iter().map(|l| l.slot).collect();
            self.renderers.retain(|slot, _| live.contains(slot));
        }
    }

    /// Blur regions of the picture composited so far, in order: see
    /// [`BlurRenderer::apply`] for `window` and `canvas`.
    pub fn apply_blurs(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        window: [f32; 4],
        canvas: [u32; 2],
        passes: &[BlurPass],
    ) {
        if passes.is_empty() {
            return;
        }
        let Some((output, _)) = &self.output else { return };
        self.blur.get_or_insert_with(|| BlurRenderer::new(device)).apply(device, queue, output, window, canvas, passes);
    }

    pub fn output_texture(&self) -> Option<&wgpu::Texture> {
        self.output.as_ref().map(|(t, _)| t)
    }

    pub fn output_view(&self) -> Option<&wgpu::TextureView> {
        self.output.as_ref().map(|(_, v)| v)
    }

    pub fn output_size(&self) -> Option<[u32; 2]> {
        self.output.as_ref().map(|(t, _)| [t.width(), t.height()])
    }

    /// Read the output back as tightly packed RGBA8 (tests, benches).
    pub fn read_output(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Vec<u8>> {
        read_texture(device, queue, self.output_texture()?)
    }

    fn ensure_output(&mut self, device: &wgpu::Device, width: u32, height: u32) -> bool {
        if self.output_size() == Some([width, height]) {
            return false;
        }
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("composite"),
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
}

fn clear_black(device: &wgpu::Device, queue: &wgpu::Queue, view: &wgpu::TextureView) {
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
}

fn clear_transparent(device: &wgpu::Device, queue: &wgpu::Queue, view: &wgpu::TextureView) {
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("clear") });
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("clear"),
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
