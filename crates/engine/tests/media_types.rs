//! Importable media types: images (with alpha), animated GIFs, audio-only
//! files (including cover art), and other video containers. The files are
//! generated with the `ffmpeg` CLI; the test is skipped without it.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use void_core::{PixelLayout, Project, Rational, Time, TrackKind, VideoKind};
use void_engine::{TimelineAudio, decode_still, probe_source};
use void_media::{HwAccel, VideoDecoder};

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ffmpeg(args: &[&str]) -> bool {
    Command::new("ffmpeg").args(["-nostdin", "-v", "error", "-y"]).args(args).status().is_ok_and(|s| s.success())
}

/// Generate the test files; `None` when ffmpeg (or an encoder) is missing.
fn media(test: &str) -> Option<Dir> {
    let dir = std::env::temp_dir().join(format!("void-media-types-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).ok()?;
    let d = Dir(dir);
    let p = |name: &str| d.0.join(name).display().to_string();
    let ok = ffmpeg(&["-f", "lavfi", "-i", "color=c=red@0.5:s=64x36,format=rgba", "-frames:v", "1", &p("alpha.png")])
        && ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=80x80", "-frames:v", "1", &p("square.jpg")])
        && ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=64x48:r=10:d=2", &p("anim.gif")])
        && ffmpeg(&["-f", "lavfi", "-i", "sine=f=440:d=2", "-ar", "48000", &p("tone.wav")])
        && ffmpeg(&["-i", &p("tone.wav"), "-c:a", "flac", &p("tone.flac")])
        && ffmpeg(&["-i", &p("tone.wav"), "-c:a", "libmp3lame", &p("tone.mp3")])
        && ffmpeg(&[
            "-i",
            &p("tone.mp3"),
            "-i",
            &p("square.jpg"),
            "-map",
            "0",
            "-map",
            "1",
            "-c",
            "copy",
            "-disposition:v",
            "attached_pic",
            &p("cover.mp3"),
        ])
        && ffmpeg(&[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=64x48:r=30:d=1",
            "-f",
            "lavfi",
            "-i",
            "sine=d=1",
            "-shortest",
            &p("clip.mkv"),
        ]);
    ok.then_some(d)
}

#[test]
fn image_and_audio_sources() {
    let Some(d) = media("sources") else {
        eprintln!("skipped: ffmpeg CLI with libmp3lame not available");
        return;
    };
    let path = |n: &str| d.0.join(n);

    // Still PNG with alpha: one RGBA frame, alpha kept.
    let png = probe_source(&path("alpha.png")).unwrap();
    let v = png.video.as_ref().unwrap();
    assert_eq!((v.kind, v.width, v.height), (VideoKind::Still, 64, 36));
    assert_eq!(png.duration, Time::from_seconds(void_engine::DEFAULT_STILL_SECONDS));
    let f = decode_still(&path("alpha.png")).unwrap();
    assert_eq!(f.layout, PixelLayout::Rgba);
    let (data, stride) = &f.planes[0];
    let px = &data[stride * 10 + 4 * 10..][..4];
    // Premultiplied: full red at half alpha is stored as (128, 0, 0, 128).
    assert!((px[0] as i32 - 128).abs() <= 1 && px[1] < 3 && px[2] < 3, "red: {px:?}");
    assert!((px[3] as i32 - 128).abs() <= 1, "half-transparent: {px:?}");

    // JPEG: a still, decoded as YUV (no alpha to keep).
    let jpg = probe_source(&path("square.jpg")).unwrap();
    assert_eq!(jpg.video.as_ref().unwrap().kind, VideoKind::Still);
    assert_ne!(decode_still(&path("square.jpg")).unwrap().layout, PixelLayout::Rgba);

    // Animated GIF: plays like video (the default accel falls back to software).
    let gif = probe_source(&path("anim.gif")).unwrap();
    assert_eq!(gif.video.as_ref().unwrap().kind, VideoKind::Animated);
    let mut dec = VideoDecoder::open(&path("anim.gif"), HwAccel::platform_default()).unwrap();
    let mut frames = 0;
    while let Some(f) = dec.next_frame().unwrap() {
        let frame = dec.take_frame(f).unwrap();
        assert_eq!(frame.layout, PixelLayout::Rgba);
        frames += 1;
    }
    assert_eq!(frames, 20);

    // Audio files are audio-only sources; cover art is not a picture stream.
    for name in ["tone.wav", "tone.flac", "tone.mp3", "cover.mp3"] {
        let s = probe_source(&path(name)).unwrap();
        assert!(s.video.is_none(), "{name} should have no video");
        assert_eq!(s.audio.len(), 1, "{name}");
    }

    // Other containers probe as ordinary video.
    let mkv = probe_source(&path("clip.mkv")).unwrap();
    assert_eq!(mkv.video.as_ref().unwrap().kind, VideoKind::Video);
    assert_eq!(mkv.audio.len(), 1);
}

#[test]
fn audio_only_and_image_clips_place_and_mix() {
    let Some(d) = media("place") else { return };
    let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
    let flac = p.add_source(probe_source(&d.0.join("tone.flac")).unwrap());
    let png = p.add_source(probe_source(&d.0.join("alpha.png")).unwrap());
    let audio_ids = p.place_source(flac, Time::ZERO);
    assert_eq!(audio_ids.len(), 1, "audio-only: one clip, no video");
    assert_eq!(p.clip(audio_ids[0]).unwrap().0.kind, TrackKind::Audio);
    let img = p.append_source(png);
    assert_eq!(img.len(), 1);
    let (_, clip) = p.clip(img[0]).unwrap();
    assert_eq!(clip.duration, Time::from_seconds(5.0));
    // A still can be stretched past its "source" length.
    let end = clip.end();
    p.trim(img[0], void_core::Edge::End, end + Time::from_seconds(60.0), false);
    assert_eq!(p.clip(img[0]).unwrap().1.duration, Time::from_seconds(65.0));
    p.trim(img[0], void_core::Edge::Start, Time::from_seconds(0.5), false);
    assert_eq!(p.clip(img[0]).unwrap().1.source_in, Time::ZERO);

    // The FLAC clip mixes (non-silent).
    let mut audio = TimelineAudio::new(Arc::new(p), 48_000);
    let mut buf = vec![0f32; 48_000];
    audio.render(Time::from_seconds(0.5), &mut buf);
    let peak = buf.iter().fold(0f32, |m, s| m.max(s.abs()));
    assert!(peak > 0.05, "peak {peak}");
}
