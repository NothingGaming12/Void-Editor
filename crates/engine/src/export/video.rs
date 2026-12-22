//! Export video: per-track layer decoding, compositing a frame (the
//! preview's compositor), reading a frame back, and piping NV12 frames to the
//! encoder.

use super::{ExportProgress, ExportSettings, Framing, framing_rect};
use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::process::Child;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::{Duration, Instant};
use void_core::{Project, Rational, SourceId, Time, TrackKind};
use void_media::backend as hw;
use void_media::{HwAccel, VideoDecoder, VideoFrame};
use void_render::{Compositor, Layer, Nv12Converter, YuvImage};

/// Output frames each layer worker may decode ahead of the compositor.
const LAYER_QUEUE: usize = 8;

/// What a layer worker sends per output frame: the track's frame at that time,
/// `None` in a gap.
type LayerFrame = Result<Option<Arc<VideoFrame>>>;

/// Decodes one video track's original source frames in timeline order, one
/// decoder per source (so layers showing the same recording at different times
/// don't fight over one decoder: every track has its own).
#[derive(Default)]
struct LayerFrames {
    decoders: HashMap<SourceId, (VideoDecoder, Option<Arc<VideoFrame>>)>,
    /// Still images, decoded once.
    stills: HashMap<SourceId, Arc<VideoFrame>>,
}

impl LayerFrames {
    /// The frame shown at `source_time`, decoding forward (or seeking) to it.
    fn frame(&mut self, source: &void_core::Source, source_time: Time) -> Result<Option<Arc<VideoFrame>>> {
        if is_still(source) {
            if let std::collections::hash_map::Entry::Vacant(e) = self.stills.entry(source.id) {
                e.insert(Arc::new(crate::decode_still(&source.path)?));
            }
            return Ok(self.stills.get(&source.id).cloned());
        }
        let (dec, last) = match self.decoders.entry(source.id) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                // Software decode for H.264 (faster than VAAPI on this hardware at
                // any bitrate); the chosen hardware backend for HEVC/AV1.
                let accel = match source.video.as_ref().map(|v| v.codec.as_str()) {
                    Some("h264") => HwAccel::Software,
                    _ => hw::decode_accel(),
                };
                e.insert((VideoDecoder::open(&source.path, accel)?, None))
            }
        };
        if dec.current_covers(source_time) && last.is_some() {
            return Ok(last.clone());
        }
        // A reversed render is all-intra: decode forward over a few frames
        // rather than flush the decoder's threads with a seek for each.
        let intra_step = crate::reverse::is_synthetic(source.id) && dec.is_just_ahead(source_time, 6);
        if !intra_step && !dec.can_decode_forward_to(source_time, Time::from_seconds(3.0)) {
            dec.seek_keyframe(source_time)?;
        }
        while let Some(f) = dec.next_frame()? {
            if dec.current_covers(source_time) || f.time > source_time {
                *last = Some(Arc::new(dec.take_frame(f)?));
                break;
            }
        }
        Ok(last.clone())
    }
}

fn is_still(source: &void_core::Source) -> bool {
    source.video.as_ref().is_some_and(|v| v.kind == void_core::VideoKind::Still)
}

/// The frame of `clips` at `t`: what a layer worker sends per output frame.
/// `held`: a clip extended over a transition holds its edge frame where its
/// file has no more media (as the preview does).
fn layer_item(project: &Project, clips: &[void_core::Clip], frames: &mut LayerFrames, t: Time) -> LayerFrame {
    match crate::transitions::clip_at(clips, t).and_then(|c| Some((c, project.source(c.source)?))) {
        Some((clip, src)) => frames.frame(src, src.held(clip.source_time(t))),
        None => Ok(None),
    }
}

/// Layer worker: sends the frame of `clips` (a track, or one sub-lane of a
/// track with transitions) for each of the `total` output frames, in order,
/// into a bounded queue. Stops after an error, on cancel, or when the
/// compositor hangs up.
fn decode_layer(
    project: &Project,
    clips: &[void_core::Clip],
    start: Time,
    total: u64,
    fps: Rational,
    tx: SyncSender<LayerFrame>,
    cancel: &AtomicBool,
) {
    let mut frames = LayerFrames::default();
    for i in 0..total {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let t = start + Time::from_frame(i as i64, fps);
        let item = layer_item(project, clips, &mut frames, t);
        let failed = item.is_err();
        if tx.send(item).is_err() || failed {
            return;
        }
    }
}

/// What stays the same for every frame composited at one output size: the
/// tracks (bottom to top, empty ones left out) with their resolved lanes, and
/// how the canvas sits in the output.
struct FrameSetup<'a> {
    project: &'a Project,
    tracks: Vec<&'a void_core::Track>,
    /// Per track, the two sub-lanes of `Track::resolved_lanes`.
    lanes: Vec<[Vec<void_core::Clip>; 2]>,
    canvas: [u32; 2],
    size: [u32; 2],
    /// The canvas framed into the output, before any zoom.
    window: [f32; 4],
    /// Blurred picture in the bars of a fitted frame (`ExportSettings::fit_blur`).
    bars: Option<void_core::BlurFill>,
    /// Output pixels per canvas pixel: text is drawn at this scale, so it's as
    /// sharp as the output allows (not an upscaled preview-size bitmap).
    text_scale: f32,
}

impl<'a> FrameSetup<'a> {
    fn new(project: &'a Project, w: u32, h: u32, framing: Framing, bars: Option<void_core::BlurFill>) -> Self {
        let window = framing_rect(project.width, project.height, w, h, framing);
        let tracks: Vec<&void_core::Track> =
            project.tracks_of(TrackKind::Video).filter(|tr| !tr.clips.is_empty()).collect();
        let lanes = tracks.iter().map(|tr| tr.resolved_lanes()).collect();
        Self {
            project,
            tracks,
            lanes,
            canvas: [project.width, project.height],
            size: [w, h],
            window,
            bars: bars.filter(|_| framing == Framing::Fit),
            text_scale: w as f32 / (window[2] * project.width as f32),
        }
    }

    /// Sub-lanes a track needs frames for (two with transitions).
    fn subs(&self, track: usize) -> usize {
        1 + self.tracks[track].has_transitions() as usize
    }
}

/// Composite the frame at timeline time `t` into `renderer`'s output: every
/// layer bottom to top, the zoom window, the blur lane and text, exactly as
/// the preview orders them. `frame_of(track, sub)` supplies each sub-lane's
/// source frame at `t`; it is called for every track and sub-lane, in order,
/// every time (the export's decoder queues rely on that).
fn composite_frame(
    setup: &FrameSetup,
    t: Time,
    texts: &mut crate::PictureCache,
    renderer: &mut Compositor,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    frame_of: &mut dyn FnMut(usize, usize) -> LayerFrame,
) -> Result<()> {
    let FrameSetup { project, canvas, size: [w, h], .. } = *setup;
    // The zoom lane: the composited picture is seen through a smaller
    // window of the canvas (same function as the preview). Text is drawn
    // at the nearest whole multiple of the zoom so it stays sharp.
    let view = project.zoom_view_at(t);
    let window = void_render::zoom_window(setup.window, view);
    let text_scale = setup.text_scale * view.map_or(1.0, |v| (1.0 / v[2]).round().max(1.0));
    // (slot, clip, transform, picture, size of a text picture in canvas pixels, opacity, transition share)
    let mut shown = Vec::with_capacity(setup.tracks.len());
    for (ti, (track, lanes)) in setup.tracks.iter().zip(&setup.lanes).enumerate() {
        let mut frames = [None, None];
        for (sub, frame) in frames.iter_mut().enumerate().take(setup.subs(ti)) {
            *frame = frame_of(ti, sub)?;
        }
        if let Some(clip) = track.clip_at(t)
            && let Some(text) = crate::text_of(clip)
        {
            // The animation presets and the word highlight at this frame
            // (the same `text_at` as the preview).
            let (text, transform) = clip.text_at(t).unwrap_or((std::borrow::Cow::Borrowed(text), clip.transform));
            // Scaled-up text is drawn finer (the clip's own scale, as the preview does).
            let scale = if project.outside_zoom(clip, t) { setup.text_scale } else { text_scale };
            let scale = scale * void_core::text_detail(clip.transform.scale);
            if let Some(p) = texts.get(&text, canvas, scale) {
                let opacity = transform.opacity * clip.fade_opacity(t);
                shown.push((
                    crate::text_layers::TEXT_SLOT_BASE + track.id as u64,
                    clip,
                    transform,
                    p.frame.clone(),
                    Some(p.size),
                    opacity,
                    None,
                ));
            }
            continue;
        }
        // One clip, or the two sides of a transition with their weights.
        for part in crate::transitions::parts(track, lanes, t, canvas) {
            if let Some(frame) = frames[part.sub].clone() {
                let slot = crate::transitions::slot(track.id, part.sub);
                shown.push((
                    slot,
                    part.clip,
                    part.clip.transform,
                    frame,
                    None,
                    part.clip.transform.opacity * part.clip.fade_opacity(t),
                    part.mix,
                ));
            }
        }
    }
    // Two texts on screen at once never draw on top of each other (the same
    // function as the preview).
    crate::text_layers::unstack_layers(
        &mut shown,
        canvas,
        |(_, clip, transform, _, native, ..)| {
            Some(void_core::TextBox { transform: *transform, size: (*native)?, caption: clip.is_caption() })
        },
        |l, y| l.2.y = y,
    );
    let layers: Vec<Layer> = shown
        .iter()
        .map(|(slot, clip, transform, vf, native, opacity, mix)| Layer {
            slot: *slot,
            frame_id: vf.id,
            image: YuvImage {
                width: vf.width,
                height: vf.height,
                layout: vf.layout,
                planes: vf.plane_refs(),
                color: vf.color,
            },
            // Fitted into the project canvas (text: drawn at its own
            // size), transformed, then the canvas framed into the
            // output (same as the preview).
            rect: match native {
                Some(size) => {
                    // Captions stay where they are under a zoom.
                    let window = if project.outside_zoom(clip, t) { setup.window } else { window };
                    void_render::native_layer_rect(*size, canvas, window, [w, h], transform)
                }
                None => void_render::layer_rect([vf.width, vf.height], canvas, window, transform),
            },
            opacity: *opacity,
            key: if native.is_some() { None } else { clip.chroma_key },
            crop: if native.is_some() { void_core::Crop::NONE } else { clip.crop },
            text: native.is_some(),
            mix: *mix,
            vignette: if native.is_some() { None } else { clip.drawn_vignette() },
            glow: if native.is_some() { None } else { clip.drawn_glow() },
            fill: if native.is_some() {
                None
            } else {
                void_render::layer_fill(clip.blur_fill.as_ref(), [vf.width, vf.height], canvas, window, &clip.crop)
            },
            grade: if native.is_some() { None } else { crate::grade_of(&project.luts, clip) },
            effects: if native.is_some() { clip.text_effects(t) } else { clip.effect_chain(t, project.frame_rate) },
        })
        .collect();
    // The blur lane: every block under this frame, in lane order,
    // through the same window as the layers (regions follow the
    // content under a zoom). `compose` orders layers, blur and text
    // exactly as the preview does.
    let blurs = void_render::BlurPass::of_blocks(project.blurs_at(t));
    // The shake lane moves the picture under the text on top (same
    // function and frame time as the preview).
    let shake = project.shake_view_at(t, w as f32 / h.max(1) as f32);
    // Shapes and callouts: after the shake, under the text on top (same
    // function and frame time as the preview).
    let shapes = project.shapes_at(t);
    renderer.compose_all(device, queue, &layers, &blurs, window, canvas, w, h, shake, setup.bars, &shapes);
    Ok(())
}

/// One composited frame, read back: tightly packed opaque RGBA, `width` ×
/// `height`.
pub struct FrameImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl FrameImage {
    /// Write as an 8-bit RGB PNG (the picture is opaque, so no alpha channel).
    pub fn write_png(&self, path: &Path) -> Result<()> {
        let file = std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), self.width, self.height);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let rgb: Vec<u8> = self.rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        let mut w = enc.write_header().context("writing the PNG header")?;
        w.write_image_data(&rgb).context("writing the PNG")?;
        w.finish().context("finishing the PNG")?;
        Ok(())
    }
}

/// Render the frame at timeline time `t` exactly as export would (same
/// compositor, framing, transitions, zoom, blur and text; originals, never
/// proxies) at `width` × `height`, and read it back. Used by Frame to PNG and
/// Freeze frame; runs on the calling thread, decoding the few frames it needs.
pub fn render_frame(project: &Project, t: Time, width: u32, height: u32, framing: Framing) -> Result<FrameImage> {
    render_frame_with(project, t, width, height, framing, None)
}

/// [`render_frame`] with `bars`: the blurred background of a fitted frame
/// (see [`ExportSettings::fit_blur`]).
pub fn render_frame_with(
    project: &Project,
    t: Time,
    width: u32,
    height: u32,
    framing: Framing,
    bars: Option<void_core::BlurFill>,
) -> Result<FrameImage> {
    let (device, queue) = void_render::headless_device().context("no GPU adapter")?;
    let setup = FrameSetup::new(project, width, height, framing, bars);
    let mut renderer = Compositor::new();
    let mut texts = crate::PictureCache::default();
    // One decoder set per (track, sub-lane), as the export's layer workers have.
    let mut decoders: Vec<[LayerFrames; 2]> = setup.tracks.iter().map(|_| Default::default()).collect();
    composite_frame(&setup, t, &mut texts, &mut renderer, &device, &queue, &mut |ti, sub| {
        layer_item(project, &setup.lanes[ti][sub], &mut decoders[ti][sub], t)
    })?;
    let rgba = renderer.read_output(&device, &queue).context("reading the frame back")?;
    Ok(FrameImage { width, height, rgba })
}

/// Renders the video frames and pipes them to the encoder. Each video track
/// decodes on its own worker thread ([`decode_layer`]) a few frames ahead; this
/// thread composites the layers bottom to top (same as the preview), converts
/// to NV12 and writes. Decoding is per track in timeline order either way, so
/// the output is identical to decoding the layers one after another.
#[allow(clippy::too_many_arguments)]
pub(super) fn encode_video(
    project: &Project,
    s: &ExportSettings,
    start: Time,
    total: u64,
    child: &mut Child,
    progress: &Mutex<ExportProgress>,
    cancel: &AtomicBool,
    notify: &dyn Fn(),
) -> Result<()> {
    let (device, queue) = void_render::headless_device().context("no GPU adapter for export")?;
    let mut renderer = Compositor::new();
    let mut conv = Nv12Converter::new(&device);
    let mut nv12 = Vec::new();
    let stdin = child.stdin.as_mut().context("encoder stdin")?;
    let fps = s.preset.rate();
    let setup = FrameSetup::new(project, s.preset.width, s.preset.height, s.framing, s.fit_blur);
    let mut texts = crate::PictureCache::default();
    let mut last_notify = Instant::now();
    std::thread::scope(|scope| {
        // One worker per track; a track with transitions has two sub-lanes
        // (`Track::resolved_lanes`, the same split the preview's workers
        // use), so both pictures of a transition are decoded.
        let mut workers = Vec::new();
        for (ti, (&track, lanes)) in setup.tracks.iter().zip(&setup.lanes).enumerate() {
            let mut subs = Vec::new();
            for (sub, clips) in lanes.iter().enumerate().take(setup.subs(ti)) {
                let (tx, rx) = sync_channel(LAYER_QUEUE);
                std::thread::Builder::new()
                    .name(format!("export-layer-{}-{sub}", track.id))
                    .spawn_scoped(scope, move || decode_layer(project, clips, start, total, fps, tx, &*cancel))
                    .context("starting a layer decoder")?;
                subs.push(rx);
            }
            workers.push(subs);
        }
        // Returning (error or done) drops the receivers, which stops the workers
        // at their next send; the scope then joins them.
        for i in 0..total {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            let t = start + Time::from_frame(i as i64, fps);
            composite_frame(&setup, t, &mut texts, &mut renderer, &device, &queue, &mut |ti, sub| {
                workers[ti][sub].recv().map_err(|_| anyhow::anyhow!("a layer decoder stopped"))?
            })?;
            conv.convert(&device, &queue, renderer.output_texture().context("render output")?, &mut nv12);
            stdin.write_all(&nv12).context("the encoder stopped accepting frames")?;
            progress.lock().frames_done = i + 1;
            if last_notify.elapsed() >= Duration::from_millis(100) {
                notify();
                last_notify = Instant::now();
            }
        }
        Ok(())
    })
}
