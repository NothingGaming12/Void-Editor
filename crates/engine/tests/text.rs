//! Text clips end to end: the compositor draws the rasterized picture where
//! the placement maths says, and the export (own decode/composite/encode
//! path) produces the same picture as the preview. GPU and ffmpeg tests skip
//! themselves when those aren't available.

use std::process::Command;
use std::sync::Arc;
use void_core::{Edge, Project, Rational, TextClip, Time, Transform};
use void_engine::export::{Codec, ExportSettings, Framing, Phase, Preset, start_export};
use void_engine::render_picture;
use void_render::{Compositor, FULL_FRAME, Layer, YuvImage, displayed_rgb, headless_device, native_layer_rect};

const W: u32 = 640;
const H: u32 = 360;

fn caption(text: &str) -> TextClip {
    let mut c = TextClip::new(text);
    c.style.size = 60.0;
    c.style.color = [255, 40, 40, 255];
    c.style.outline_width = 3.0;
    c.style.outline_color = [20, 20, 200, 255];
    c.style.shadow_distance = 5.0;
    c.style.box_color = [10, 120, 10, 200];
    c
}

fn project(t: Transform) -> (Project, void_core::ClipId) {
    let mut p = Project::new(Rational::new(30, 1), W, H);
    let id = p.add_text(caption("Hello, world"), Time::ZERO, Time::from_seconds(2.0), 0);
    p.set_transform(id, t);
    p.set_fade(id, Edge::Start, Time::from_seconds(0.5));
    (p, id)
}

/// The preview's picture of a project at `t`: text pictures composited over black.
fn preview_rgb(p: &Project, t: Time, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<u8> {
    preview_rgb_at(p, t, device, queue, None)
}

/// [`preview_rgb`], drawing text pictures `detail` times finer than the canvas
/// (`None`: what the player does, [`void_core::text_detail`] of the clip's scale).
fn preview_rgb_at(p: &Project, t: Time, device: &wgpu::Device, queue: &wgpu::Queue, detail: Option<f32>) -> Vec<u8> {
    let canvas = [p.width, p.height];
    let track = p.tracks_of(void_core::TrackKind::Video).next().unwrap();
    let mut comp = Compositor::new();
    let mut shown = vec![];
    if let Some(clip) = track.clip_at(t) {
        let detail = detail.unwrap_or(void_core::text_detail(clip.transform.scale));
        let pic = render_picture(clip.text.as_ref().unwrap(), canvas, detail).unwrap();
        shown.push((pic, clip.transform, clip.transform.opacity * clip.fade_opacity(t)));
    }
    let layers: Vec<Layer> = shown
        .iter()
        .map(|(pic, tr, opacity)| Layer {
            slot: 1,
            frame_id: pic.frame.id,
            image: YuvImage {
                width: pic.frame.width,
                height: pic.frame.height,
                layout: pic.frame.layout,
                planes: pic.frame.plane_refs(),
                color: pic.frame.color,
            },
            rect: native_layer_rect(pic.size, canvas, FULL_FRAME, canvas, tr),
            opacity: *opacity,
            key: None,
            crop: Default::default(),
            text: true,
            mix: None,
            vignette: None,
            grade: None,
            effects: None,
            glow: None,
            fill: None,
        })
        .collect();
    comp.draw(device, queue, &layers, W, H);
    displayed_rgb(&comp.read_output(device, queue).unwrap())
}

#[test]
fn compositor_draws_text_where_placement_says() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let t = Transform { x: 0.1, y: -0.2, scale: 1.0, opacity: 1.0 };
    let (p, id) = project(t);
    let at = Time::from_seconds(1.0); // past the fade-in
    let shown = preview_rgb(&p, at, &device, &queue);
    let clip = p.clip(id).unwrap().1;
    let pic = render_picture(clip.text.as_ref().unwrap(), [W, H], 1.0).unwrap();
    let (pw, ph) = (pic.frame.width as i32, pic.frame.height as i32);
    // The bitmap's top left lands on a whole pixel: centre ± half its size.
    let left = ((0.5 + t.x) * W as f32 - pw as f32 / 2.0).round() as i32;
    let top = ((0.5 + t.y) * H as f32 - ph as f32 / 2.0).round() as i32;
    let (data, stride) = &pic.frame.planes[0];
    let mut worst = 0u8;
    for y in 0..ph {
        for x in 0..pw {
            let (sx, sy) = (left + x, top + y);
            if sx < 0 || sy < 0 || sx >= W as i32 || sy >= H as i32 {
                continue;
            }
            let px = &data[y as usize * stride + x as usize * 4..][..4];
            // Premultiplied over black is just the colour channels.
            let got = &shown[((sy as u32 * W + sx as u32) * 3) as usize..][..3];
            for c in 0..3 {
                worst = worst.max(got[c].abs_diff(px[c]));
            }
        }
    }
    assert!(worst <= 2, "composited text differs from its bitmap by {worst} levels");
    // Outside the picture it's black.
    assert_eq!(&shown[..3], &[0, 0, 0]);
    // And the fade: at the first frame the clip is invisible, halfway it's half.
    let first = preview_rgb(&p, Time::ZERO, &device, &queue);
    assert!(first.iter().all(|&v| v == 0), "opacity 0 at the start of the fade");
    let half = preview_rgb(&p, Time::from_seconds(0.25), &device, &queue);
    let sum = |v: &[u8]| v.iter().map(|&b| b as u64).sum::<u64>() as f64;
    let ratio = sum(&half) / sum(&shown);
    assert!((ratio - 0.5).abs() < 0.03, "half-way through the fade the picture is half as bright: {ratio}");
}

/// Decode one frame of `path` at `seconds` as RGB24 (`None` without ffmpeg).
fn decode_frame(path: &std::path::Path, seconds: f64) -> Option<Vec<u8>> {
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-ss", &seconds.to_string(), "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .ok()?;
    (out.status.success() && out.stdout.len() == (W * H * 3) as usize).then_some(out.stdout)
}

#[test]
fn export_matches_the_preview() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    if Command::new("ffmpeg").arg("-version").output().is_err() {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    }
    // At its fitted size, and scaled up (drawn finer, the same in both).
    for scale in [1.0, 2.0] {
        export_matches_the_preview_at(Transform { x: -0.15, y: 0.25, scale, opacity: 0.9 }, &device, &queue);
    }
}

fn export_matches_the_preview_at(transform: Transform, device: &wgpu::Device, queue: &wgpu::Queue) {
    let (p, _) = project(transform);
    let out = std::env::temp_dir().join(format!("void-text-export-{}-{}.mp4", std::process::id(), transform.scale));
    let _ = std::fs::remove_file(&out);
    let preset = Preset::matching(W, H, 30);
    let settings = ExportSettings {
        path: out.clone(),
        preset,
        codec: Codec::H264,
        bitrate_kbps: 8000,
        range: None,
        separate_audio: false,
        framing: Framing::Fit,
        software_fallback: true,
        force_software: true,
        ..Default::default()
    };
    let job = start_export(Arc::new(p.clone()), settings, || {});
    while !job.finished() {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let phase = job.progress.lock().phase.clone();
    assert_eq!(phase, Phase::Done, "export failed");
    for at in [1.0, 1.5] {
        let t = Time::from_seconds(at);
        let want = preview_rgb(&p, t, device, queue);
        let got = decode_frame(&out, at).expect("decoded frame");
        let mean = want.iter().zip(&got).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / want.len() as f64;
        // H.264 at 8 Mbit/s plus 4:2:0 chroma: small error, nothing like a
        // misplaced or missing caption (which would be ~5+ on this frame).
        eprintln!("export vs preview at {at}s, scale {}: mean abs error {mean:.3}", transform.scale);
        // The 2x caption covers four times the area, and its sharp edges cost
        // H.264 more: measured 2.04 (the stretched picture before: 1.78; the
        // 2 px shift below: 3.27), against 1.30 at 1x.
        let limit = if transform.scale > 1.0 { 2.5 } else { 1.5 };
        assert!(mean < limit, "export vs preview at {at}s: mean abs error {mean:.2}");
        // The comparison can tell a placement error: the same preview moved by
        // two pixels is clearly further from the export.
        let shifted: Vec<u8> = (0..want.len()).map(|i| want[i.saturating_sub(6)]).collect();
        let off = shifted.iter().zip(&got).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / want.len() as f64;
        eprintln!("same, preview shifted 2 px: {off:.3}");
        assert!(off > mean * 1.5, "a 2 px shift ({off:.2}) must stand out from the match ({mean:.2})");
        let lit = got.iter().filter(|&&v| v > 40).count();
        assert!(lit > 2000, "the caption is visible in the export ({lit} bright samples)");
    }
    let _ = std::fs::remove_file(&out);
}

/// A text clip scaled up is drawn from a picture rasterized at the size it is
/// shown, so it is as sharp as text set that large: the composite matches a
/// bitmap drawn directly at that size. A canvas-size picture stretched by the
/// compositor (what both preview and export drew before) is blocky and far off.
#[test]
fn scaled_up_text_is_drawn_at_its_shown_size() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let scale = 3.0;
    let mut p = Project::new(Rational::new(30, 1), W, H);
    let mut text = caption("Ag");
    text.style.size = 30.0;
    text.style.shadow_distance = 0.0;
    let id = p.add_text(text, Time::ZERO, Time::from_seconds(2.0), 0);
    p.set_transform(id, Transform { x: 0.0, y: 0.0, scale, opacity: 1.0 });
    let at = Time::from_seconds(1.0);
    let clip = p.clip(id).unwrap().1;
    // The reference: the picture rasterized at the shown size, one picture
    // pixel per output pixel, centred like the compositor centres it.
    let pic = render_picture(clip.text.as_ref().unwrap(), [W, H], scale).unwrap();
    let (pw, ph) = (pic.frame.width as i32, pic.frame.height as i32);
    let (left, top) =
        ((W as f32 / 2.0 - pw as f32 / 2.0).round() as i32, (H as f32 / 2.0 - ph as f32 / 2.0).round() as i32);
    let (data, stride) = &pic.frame.planes[0];
    let error = |shown: &[u8]| {
        let (mut worst, mut sum, mut n) = (0u8, 0f64, 0f64);
        for y in 0..ph {
            for x in 0..pw {
                let (sx, sy) = (left + x, top + y);
                if sx < 0 || sy < 0 || sx >= W as i32 || sy >= H as i32 {
                    continue;
                }
                let px = &data[y as usize * stride + x as usize * 4..][..4];
                let got = &shown[((sy as u32 * W + sx as u32) * 3) as usize..][..3];
                for c in 0..3 {
                    worst = worst.max(got[c].abs_diff(px[c]));
                    sum += got[c].abs_diff(px[c]) as f64;
                    n += 1.0;
                }
            }
        }
        (worst, sum / n)
    };
    let sharp = error(&preview_rgb(&p, at, &device, &queue));
    let stretched = error(&preview_rgb_at(&p, at, &device, &queue, Some(1.0)));
    eprintln!("vs text set at the shown size: drawn finer {sharp:?}, stretched {stretched:?}");
    assert!(sharp.0 <= 2, "scaled-up text differs from text drawn at that size by {} levels", sharp.0);
    assert!(
        stretched.0 > 60 && stretched.1 > 4.0 * sharp.1.max(0.1),
        "the stretched picture is clearly worse: {stretched:?}"
    );
}

/// Every text clip on screen at `t`, bottom track first, unstacked with the
/// same pure function the player uses, composited over black. `unstack: false`
/// draws them where their transforms say (what both did before).
fn preview_texts_rgb(p: &Project, t: Time, unstack: bool, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<u8> {
    let canvas = [p.width, p.height];
    let mut shown = vec![];
    for track in p.tracks_of(void_core::TrackKind::Video) {
        if let Some(clip) = track.clip_at(t).filter(|c| c.is_text()) {
            let pic = render_picture(clip.text.as_ref().unwrap(), canvas, 1.0).unwrap();
            let caption = clip.text.as_ref().unwrap().caption_set != 0;
            shown.push((pic, clip.transform, caption));
        }
    }
    if unstack {
        let mut boxes: Vec<void_core::TextBox> = shown
            .iter()
            .map(|(pic, tr, caption)| void_core::TextBox { transform: *tr, size: pic.size, caption: *caption })
            .collect();
        void_core::unstack(&mut boxes, canvas);
        for (s, b) in shown.iter_mut().zip(&boxes) {
            s.1 = b.transform;
        }
    }
    let layers: Vec<Layer> = shown
        .iter()
        .enumerate()
        .map(|(i, (pic, tr, _))| Layer {
            slot: 1 + i as u64,
            frame_id: pic.frame.id,
            image: YuvImage {
                width: pic.frame.width,
                height: pic.frame.height,
                layout: pic.frame.layout,
                planes: pic.frame.plane_refs(),
                color: pic.frame.color,
            },
            rect: native_layer_rect(pic.size, canvas, FULL_FRAME, canvas, tr),
            opacity: tr.opacity,
            key: None,
            crop: Default::default(),
            text: true,
            mix: None,
            vignette: None,
            grade: None,
            effects: None,
            glow: None,
            fill: None,
        })
        .collect();
    let mut comp = Compositor::new();
    comp.draw(device, queue, &layers, W, H);
    displayed_rgb(&comp.read_output(device, queue).unwrap())
}

/// Two caption sets (one per speaker) on screen at once, at the same place:
/// the export draws the upper one just above the lower one, exactly where the
/// preview's unstacking puts it, instead of on top of it.
#[test]
fn stacked_captions_are_moved_apart_the_same_in_preview_and_export() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    if Command::new("ffmpeg").arg("-version").output().is_err() {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    }
    let mut p = Project::new(Rational::new(30, 1), W, H);
    let style = caption("").style;
    let place = Transform { y: 0.3, ..Transform::IDENTITY };
    let item = |text: &str, from: f64, to: f64| void_core::CaptionItem {
        start: Time::from_seconds(from),
        duration: Time::from_seconds(to - from),
        text: text.into(),
        words: vec![],
    };
    p.add_caption_set(&[item("Hello there", 0.0, 2.0)], &style, place).unwrap();
    p.add_caption_set(&[item("Who is it", 0.5, 2.0)], &style, place).unwrap();
    assert_eq!(p.tracks_of(void_core::TrackKind::Video).filter(|t| !t.clips.is_empty()).count(), 2);
    let out = std::env::temp_dir().join(format!("void-text-unstack-{}.mp4", std::process::id()));
    let _ = std::fs::remove_file(&out);
    let settings = ExportSettings {
        path: out.clone(),
        preset: Preset::matching(W, H, 30),
        codec: Codec::H264,
        bitrate_kbps: 8000,
        range: None,
        separate_audio: false,
        framing: Framing::Fit,
        software_fallback: true,
        force_software: true,
        ..Default::default()
    };
    let job = start_export(Arc::new(p.clone()), settings, || {});
    while !job.finished() {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(job.progress.lock().phase.clone(), Phase::Done, "export failed");
    let err = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(x, y)| x.abs_diff(*y) as f64).sum::<f64>() / a.len() as f64;
    let at = 1.0;
    let got = decode_frame(&out, at).expect("decoded frame");
    let t = Time::from_seconds(at);
    let want = preview_texts_rgb(&p, t, true, &device, &queue);
    let stacked = preview_texts_rgb(&p, t, false, &device, &queue);
    let (matched, old) = (err(&want, &got), err(&stacked, &got));
    eprintln!("export vs unstacked preview {matched:.3}, vs stacked {old:.3}");
    // Two boxed captions: twice the area of the single one above (1.30 there),
    // measured 2.33 here.
    assert!(matched < 3.0, "export vs preview: mean abs error {matched:.2}");
    assert!(old > matched * 3.0, "the export is not drawn stacked ({old:.2} vs {matched:.2})");
    // And the comparison can tell a placement error of two pixels.
    let shifted: Vec<u8> = (0..want.len()).map(|i| want[i.saturating_sub(6)]).collect();
    let off = err(&shifted, &got);
    eprintln!("same, preview shifted 2 px: {off:.3}");
    assert!(off > matched * 1.5, "a 2 px shift ({off:.2}) must stand out from the match ({matched:.2})");
    // Before the second caption starts, the first is where it was placed.
    let alone = Time::from_seconds(0.25);
    let first = decode_frame(&out, 0.25).expect("decoded frame");
    assert!(err(&preview_texts_rgb(&p, alone, false, &device, &queue), &first) < 1.5);
    let _ = std::fs::remove_file(&out);
}
