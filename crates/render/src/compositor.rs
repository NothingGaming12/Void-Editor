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

use crate::video::read_texture;
use crate::{BlurPass, BlurRenderer, OUTPUT_FORMAT, VideoRenderer, YuvImage};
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
    /// 3. the text layers above all footage, which therefore stay sharp,
    /// 4. the passes of blocks set to blur text too.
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
    ) -> bool {
        let recreated = self.ensure_output(device, width, height);
        let (under, over): (Vec<BlurPass>, Vec<BlurPass>) = blurs.iter().copied().partition(|b| !b.text);
        let split = text_on_top(layers);
        self.draw_layers(device, queue, &layers[..split], true);
        self.apply_blurs(device, queue, window, canvas, &under);
        self.draw_layers(device, queue, &layers[split..], false);
        self.apply_blurs(device, queue, window, canvas, &over);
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
        self.draw_layers(device, queue, layers, true);
        self.forget_unused(layers);
        recreated
    }

    /// Draw `layers` into the output, over what is there or (`clear`) over
    /// opaque black.
    fn draw_layers(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, layers: &[Layer], clear: bool) {
        let view = self.output.as_ref().map(|(_, v)| v.clone()).expect("output exists");
        if layers.is_empty() && clear {
            clear_black(device, queue, &view);
        }
        for (i, layer) in layers.iter().enumerate() {
            let r = self.renderers.entry(layer.slot).or_insert_with(|| VideoRenderer::new(device));
            r.render(
                device,
                queue,
                &layer.image,
                layer.frame_id,
                &view,
                layer.rect,
                layer.opacity,
                layer.key.as_ref(),
                &layer.crop,
                clear && i == 0,
            );
        }
    }

    /// Drop renderers of layers that are gone (tracks removed); keep a few spare.
    fn forget_unused(&mut self, layers: &[Layer]) {
        if self.renderers.len() > layers.len() + 4 {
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
