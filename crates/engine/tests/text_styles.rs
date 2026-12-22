//! Animated and word-highlighted text: the preview's pictures (from
//! `Clip::text_at`, the function `Player::layers` calls) and the export (own
//! decode/composite/encode path) show the same thing at every instant. GPU and
//! ffmpeg tests skip themselves when those aren't available.

use std::process::Command;
use std::sync::Arc;
use void_core::{
    AnimKind, CaptionWord, Highlight, LoopKind, Project, Rational, TextAnim, TextClip, TextLoop, Time, TrackKind,
    Transform,
};
use void_engine::export::{Codec, ExportSettings, Framing, Phase, Preset, start_export};
use void_engine::render_picture;
use void_render::{Compositor, FULL_FRAME, Layer, YuvImage, displayed_rgb, headless_device, native_layer_rect};

const W: u32 = 640;
const H: u32 = 360;

fn secs(s: f64) -> Time {
    Time::from_seconds(s)
}

fn word(from: u32, to: u32, a: f64, b: f64) -> CaptionWord {
    CaptionWord { from, to, start: secs(a), end: secs(b) }
}

/// Two captions on one track: a highlighted one that pops in and slides out
/// (0 to 1.5 s), a typewriter-in, blur-out one (2 to 3.5 s), a boxed one that
/// glitches in and goes on glitching (4 to 5.5 s) and a boxed karaoke one whose
/// words appear as spoken while it pulses (6 to 7.5 s).
fn project() -> Project {
    let mut p = Project::new(Rational::new(30, 1), W, H);
    let mut a = TextClip::new("Hello big world");
    a.style.size = 56.0;
    a.style.bold = true;
    a.style.highlight = Highlight::Word;
    a.style.highlight_color = [255, 214, 10, 255];
    a.words = vec![word(0, 5, 0.0, 0.5), word(6, 9, 0.6, 1.0), word(10, 15, 1.0, 1.5)];
    a.anim_in = TextAnim { kind: AnimKind::Pop, seconds: 0.25, ..TextAnim::NONE };
    a.anim_out = TextAnim { kind: AnimKind::SlideUp, seconds: 0.25, ..TextAnim::NONE };
    p.add_text(a, secs(0.0), secs(1.5), 0);
    let mut b = TextClip::new("Typed then blurred");
    b.style.size = 48.0;
    b.anim_in = TextAnim { kind: AnimKind::Typewriter, seconds: 0.5, ..TextAnim::NONE };
    b.anim_out = TextAnim { kind: AnimKind::BlurIn, seconds: 0.5, ..TextAnim::NONE };
    let id = p.add_text(b, secs(2.0), secs(1.5), 0);
    p.set_transform(id, Transform { y: -0.2, ..Transform::IDENTITY });
    let mut c = TextClip::new("GLITCH TITLE");
    c.style.size = 60.0;
    c.style.box_color = [20, 30, 90, 200];
    c.anim_in = TextAnim::new(AnimKind::Glitch);
    c.emphasis = TextLoop { amount: 1.0, ..TextLoop::new(LoopKind::Glitch) };
    p.add_text(c, secs(4.0), secs(1.5), 0);
    let mut d = TextClip::new("Hello big world");
    d.style.size = 52.0;
    d.style.box_color = [0, 0, 0, 190];
    d.style.highlight = Highlight::Fill;
    d.style.highlight_color = [255, 214, 10, 255];
    d.style.word_reveal = true;
    d.words = vec![word(0, 5, 0.0, 0.5), word(6, 9, 0.5, 1.0), word(10, 15, 1.0, 1.5)];
    d.emphasis = TextLoop::new(LoopKind::Pulse);
    p.add_text(d, secs(6.0), secs(1.5), 0);
    p
}

/// The preview's picture at `t`: what `Player::layers` composites for a text clip.
fn preview_rgb(p: &Project, t: Time, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<u8> {
    let canvas = [p.width, p.height];
    let track = p.tracks_of(TrackKind::Video).next().unwrap();
    let mut layers = vec![];
    let mut keep = vec![];
    if let Some(clip) = track.clip_at(t) {
        let (text, mut tr) = clip.text_at(t).unwrap();
        let pic = render_picture(&text, canvas, 1.0).unwrap();
        tr.opacity *= clip.fade_opacity(t);
        keep.push((pic, tr, clip.text_effects(t)));
    }
    for (pic, tr, effects) in &keep {
        layers.push(Layer {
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
            opacity: tr.opacity,
            key: None,
            crop: Default::default(),
            text: true,
            mix: None,
            vignette: None,
            grade: None,
            effects: *effects,
            glow: None,
            fill: None,
        });
    }
    let mut comp = Compositor::new();
    comp.draw(device, queue, &layers, W, H);
    displayed_rgb(&comp.read_output(device, queue).unwrap())
}

fn decode_frame(path: &std::path::Path, seconds: f64) -> Option<Vec<u8>> {
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-ss", &seconds.to_string(), "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .ok()?;
    (out.status.success() && out.stdout.len() == (W * H * 3) as usize).then_some(out.stdout)
}

fn mean_diff(a: &[u8], b: &[u8]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(*y) as f64).sum::<f64>() / a.len() as f64
}

#[test]
fn animated_and_highlighted_text_exports_as_the_preview_shows_it() {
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
    let p = project();
    let out = std::env::temp_dir().join(format!("void-text-styles-{}.mp4", std::process::id()));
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

    // Pop in, first word lit, second word lit, sliding out; typewriter, blurred
    // out; glitching in, a later burst; one word shown, then two.
    let times = [0.1, 0.5, 0.8, 1.4, 2.2, 3.0, 3.2, 4.2, 5.1, 6.3, 6.8];
    let mut frames = vec![];
    for at in times {
        let want = preview_rgb(&p, secs(at), &device, &queue);
        let got = decode_frame(&out, at).expect("decoded frame");
        let mean = mean_diff(&want, &got);
        eprintln!("export vs preview at {at}s: mean abs error {mean:.3}");
        // (Split colours are all edges, which 4:2:0 softens.)
        let limit = if (4.0..5.5).contains(&at) { 3.0 } else { 1.5 };
        assert!(mean < limit, "export vs preview at {at}s: mean abs error {mean:.2}");
        assert!(got.iter().filter(|&&v| v > 40).count() > 300, "something is drawn at {at}s");
        frames.push((want, got));
    }
    // The comparison sees the animation: a frame is far from its neighbour in time.
    let (pop, rest) = (&frames[0].1, &frames[1].1);
    assert!(mean_diff(pop, rest) > 1.0, "the pop-in frame differs from the settled one");
    // The highlight moves from word to word: yellow pixels sit in different places.
    let yellow = |f: &[u8]| -> Vec<usize> {
        f.chunks(3)
            .enumerate()
            .filter(|(_, p)| p[0] > 200 && p[1] > 170 && p[2] < 90)
            .map(|(i, _)| i % W as usize)
            .collect()
    };
    let (y1, y2) = (yellow(&frames[1].1), yellow(&frames[2].1));
    assert!(y1.len() > 100 && y2.len() > 100, "a lit word in both frames ({} / {})", y1.len(), y2.len());
    let centre = |v: &[usize]| v.iter().sum::<usize>() as f64 / v.len() as f64;
    assert!(centre(&y2) > centre(&y1) + 20.0, "the lit word moved right: {} to {}", centre(&y1), centre(&y2));
    let _ = std::fs::remove_file(&out);
}

#[test]
fn preview_pictures_are_reused_when_only_the_transform_moves() {
    // Fade, pop and slides are free: every frame of them is one bitmap.
    let p = project();
    let clip = p.tracks_of(TrackKind::Video).next().unwrap().clip_at(secs(0.5)).unwrap();
    let keys: std::collections::BTreeSet<u64> =
        (0..45).map(|f| clip.text_at(Time::from_frame(f, Rational::new(30, 1))).unwrap().0.picture_key()).collect();
    // 3 words lit (the highlight picks the picture), and nothing else.
    assert_eq!(keys.len(), 3, "pop and slide add no pictures: {keys:?}");
}
