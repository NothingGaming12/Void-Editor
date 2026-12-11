//! Reversed clips through the real pipeline: the background render (ffmpeg),
//! the project rewrite the workers see, and the audio mixer.
//!
//! Files are generated with the `ffmpeg` CLI; the tests are skipped without it.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use void_core::{Edge, Project, Rational, Time, TrackKind, TransitionKind};
use void_engine::reverse::{self, Part};
use void_engine::{TimelineAudio, probe_source};
use void_media::{HwAccel, VideoDecoder};

const RATE: u32 = 48_000;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn secs(s: f64) -> Time {
    Time::from_seconds(s)
}

fn ffmpeg(args: &[&str]) -> bool {
    Command::new("ffmpeg").args(["-nostdin", "-v", "error", "-y"]).args(args).status().is_ok_and(|s| s.success())
}

fn dir(test: &str) -> Dir {
    let d = std::env::temp_dir().join(format!("void-reverse-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    Dir(d)
}

/// Centre luma of every frame of a file, in decode order.
fn lumas(path: &Path) -> Vec<u8> {
    let mut dec = VideoDecoder::open(path, HwAccel::Software).unwrap();
    let mut out = vec![];
    while let Some(f) = dec.next_frame().unwrap() {
        let frame = dec.take_frame(f).unwrap();
        let (data, stride) = &frame.planes[0];
        out.push(data[(frame.height as usize / 2) * stride + frame.width as usize / 2]);
    }
    out
}

/// 3 s at 30 fps, long GOP with B-frames, frame `n` has centre luma `16 + (n % 30) * 7`.
fn numbered_clip(d: &Dir) -> Option<PathBuf> {
    let path = d.0.join("numbered.mkv");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "nullsrc=s=128x96:r=30:d=3,geq=lum='16+mod(N,30)*7':cb=128:cr=128",
        "-c:v",
        "libx264",
        "-g",
        "25",
        "-bf",
        "2",
        "-qp",
        "10",
        "-pix_fmt",
        "yuv420p",
        path.to_str()?,
    ])
    .then_some(path)
}

fn within(a: u8, b: u8, tol: i32) -> bool {
    (a as i32 - b as i32).abs() <= tol
}

#[test]
fn the_render_holds_exactly_the_used_frames_in_reverse() {
    let d = dir("video");
    let Some(path) = numbered_clip(&d) else {
        eprintln!("skipped: ffmpeg missing");
        return;
    };
    let source = lumas(&path);
    assert_eq!(source.len(), 90);

    let mut p = Project::new(Rational::new(30, 1), 128, 96);
    let s = p.add_source(probe_source(&path).unwrap());
    let clip = p.place_source(s, Time::ZERO)[0];
    // Use source frames 10..40 (1/3 s .. 1 1/3 s), reversed.
    let f = |n: i64| Time::from_frame(n, Rational::new(30, 1));
    p.trim(clip, Edge::Start, f(10), false);
    p.trim(clip, Edge::End, f(40), false);
    assert!(p.set_reverse(&[clip], true));
    let orig = p.clip(clip).unwrap().1.clone();
    assert_eq!((orig.source_in, orig.source_end()), (f(10), f(40)));

    let ready = reverse::render_all_in(&d.0.join("cache"), &p, &|| false, &|_| {}).unwrap();
    assert_eq!(ready.len(), 1);
    let r = &ready[0];
    assert_eq!((r.need.part, r.need.lo, r.need.hi), (Part::Video, f(10), f(40)));
    let render = lumas(&r.path);
    assert_eq!(render.len(), 30, "one frame per used source frame");
    for (i, got) in render.iter().enumerate() {
        let want = source[39 - i];
        assert!(within(*got, want, 3), "render frame {i}: luma {got}, source frame {} has {want}", 39 - i);
    }

    // The native reversed clip and the rewritten forward clip show the same
    // source frame at every timeline frame.
    let q = reverse::rewrite(Arc::new(p.clone()), &ready);
    assert!(q.tracks.iter().flat_map(|t| &t.clips).all(|c| !c.reverse));
    for n in 0..30 {
        let t = f(10) + f(n);
        let native = p.top_video_at(t).unwrap();
        let native_frame = native.source_time.to_frame(Rational::new(30, 1));
        assert_eq!(native_frame, 39 - n, "timeline frame {n} plays source frame {}", 39 - n);
        let hit = q.top_video_at(t).unwrap();
        assert_eq!(hit.source.path, r.path);
        let idx = hit.source_time.to_frame(Rational::new(30, 1)) as usize;
        assert!(within(render[idx], source[native_frame as usize], 3), "timeline frame {n}");
    }

    // A second request for the same range, or a sub-range, reuses the file.
    let again = reverse::render_all_in(&d.0.join("cache"), &p, &|| false, &|_| {}).unwrap();
    assert_eq!(again[0].path, r.path);
    p.trim(clip, Edge::End, f(30), false); // drops the bottom of the range: 20 frames
    let sub = reverse::render_all_in(&d.0.join("cache"), &p, &|| false, &|_| {}).unwrap();
    assert_eq!(sub[0].path, r.path, "a trimmed clip is served by the existing render");
    let q = reverse::rewrite(Arc::new(p.clone()), &sub);
    let c = q.clip(clip).unwrap().1;
    let first = q.top_video_at(c.start).unwrap();
    assert!(within(render[first.source_time.to_frame(Rational::new(30, 1)) as usize], source[39], 3));
    let last = q.top_video_at(c.end() - f(1)).unwrap();
    assert!(within(render[last.source_time.to_frame(Rational::new(30, 1)) as usize], source[20], 3));
}

/// Which frame a picture is: the centre pixel's Y, Cb and Cr each carry one
/// base-15 digit (the clip below is built that way).
fn frame_id(f: &void_media::VideoFrame) -> i64 {
    let at = |plane: usize, x: usize, y: usize| {
        let (data, stride) = &f.planes[plane];
        data[y * stride + x] as i64
    };
    let digit = |v: i64| ((v - 16 + 7) / 14).clamp(0, 14);
    let (w, h) = (f.width as usize, f.height as usize);
    let y = digit(at(0, w / 2, h / 2));
    let cb = digit(at(1, w / 4, h / 4));
    let cr = digit(at(2, w / 4, h / 4));
    y + 15 * cb + 225 * cr
}

fn ids(path: &Path) -> Vec<i64> {
    let mut dec = VideoDecoder::open(path, HwAccel::Software).unwrap();
    let mut out = vec![];
    while let Some(f) = dec.next_frame().unwrap() {
        out.push(frame_id(&dec.take_frame(f).unwrap()));
    }
    out
}

#[test]
fn long_ranges_are_exact_across_segments_and_at_time_base_ties() {
    // 300 frames at 30 fps in an MP4 whose time base is exactly one frame
    // (1/30): every `-ss` / `trim` limit sat on a tie once, and some segments
    // came out one frame early. Frame N is identified by (N % 15, N / 15 % 15, N / 225).
    let d = dir("ties");
    let path = d.0.join("ids.mp4");
    let ok = ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "nullsrc=s=128x96:r=30:d=10,format=yuv420p,geq=lum='16+mod(N,15)*14':cb='16+mod(floor(N/15),15)*14':cr='16+floor(N/225)*14'",
        "-c:v",
        "libx264",
        "-g",
        "40",
        "-bf",
        "2",
        "-qp",
        "8",
        "-pix_fmt",
        "yuv420p",
        "-video_track_timescale",
        "30",
        path.to_str().unwrap(),
    ]);
    if !ok {
        eprintln!("skipped: ffmpeg missing");
        return;
    }
    let all = ids(&path);
    assert_eq!(all, (0..300).collect::<Vec<i64>>(), "the test clip identifies its frames");
    let fps = Rational::new(30, 1);
    let f = |n: i64| Time::from_frame(n, fps);
    for (lo, hi) in [(20, 290), (1, 241), (0, 300), (97, 100)] {
        let mut p = Project::new(fps, 128, 96);
        let s = p.add_source(probe_source(&path).unwrap());
        let clip = p.place_source(s, Time::ZERO)[0];
        p.trim(clip, Edge::Start, f(lo), false);
        p.trim(clip, Edge::End, f(hi), false);
        assert!(p.set_reverse(&[clip], true));
        let cache = d.0.join(format!("cache-{lo}-{hi}"));
        let ready = reverse::render_all_in(&cache, &p, &|| false, &|_| {}).unwrap();
        let got = ids(&ready[0].path);
        let want: Vec<i64> = (lo..hi).rev().collect();
        assert_eq!(got, want, "range {lo}..{hi}");
    }
}

#[test]
fn transition_handles_are_inside_the_render() {
    let d = dir("handles");
    let Some(path) = numbered_clip(&d) else {
        eprintln!("skipped: ffmpeg missing");
        return;
    };
    let source = lumas(&path);
    let fps = Rational::new(30, 1);
    let f = |n: i64| Time::from_frame(n, fps);
    let mut p = Project::new(fps, 128, 96);
    let s = p.add_source(probe_source(&path).unwrap());
    // Two reversed shots of the same recording back to back, dissolving.
    let a = p.place_source(s, Time::ZERO)[0];
    p.trim(a, Edge::Start, f(30), false); // source 30..90 at timeline 1..3
    p.trim(a, Edge::End, f(60), false); // source 30..60 at 1..2 s
    let b = p.place_source(s, f(60))[0];
    p.trim(b, Edge::End, f(75), false);
    p.move_clips(&p.with_links(&[b]), f(0), 0, 0);
    p.set_reverse(&[a, b], true);
    assert!(!p.add_transition(b, TransitionKind::CrossDissolve, f(10), false).is_empty());
    let ready = reverse::render_all_in(&d.0.join("cache"), &p, &|| false, &|_| {}).unwrap();
    let q = reverse::rewrite(Arc::new(p.clone()), &ready);
    assert!(q.tracks.iter().flat_map(|t| &t.clips).all(|c| !c.reverse));
    // Both sub-lanes of the rewritten track, extended over the transition,
    // play frames of the right source frames (the handles are real footage).
    let track = q.tracks_of(TrackKind::Video).next().unwrap();
    let [l0, l1] = track.resolved_lanes();
    let orig_track = p.tracks_of(TrackKind::Video).next().unwrap();
    let [o0, o1] = orig_track.resolved_lanes();
    let render_of = |path: &Path| lumas(path);
    for (rewritten, native) in l0.iter().chain(&l1).zip(o0.iter().chain(&o1)) {
        let src = q.source(rewritten.source).unwrap();
        let render = render_of(&src.path);
        for n in 0..native.duration.to_frame(fps) {
            let t = native.start + f(n);
            let want_frame = p.source(native.source).unwrap().held(native.source_time(t)).to_frame(fps) as usize;
            let got_idx = src.held(rewritten.source_time(t)).to_frame(fps) as usize;
            assert!(
                within(render[got_idx], source[want_frame], 3),
                "clip {} frame {n}: render {got_idx} vs source {want_frame}",
                native.id
            );
        }
    }
}

fn write_wav(path: &Path, seconds: f64, f: impl Fn(usize) -> f32) {
    let frames = (RATE as f64 * seconds) as usize;
    let data_len = frames * 4;
    let mut b = Vec::with_capacity(44 + data_len);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len as u32).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&RATE.to_le_bytes());
    b.extend_from_slice(&(RATE * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(data_len as u32).to_le_bytes());
    for i in 0..frames {
        let v = (f(i) * i16::MAX as f32) as i16;
        b.extend_from_slice(&v.to_le_bytes());
        b.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

/// Left channel of `[from, to)`.
fn render_audio(project: &Project, from: f64, to: f64, chunk: usize) -> Vec<f32> {
    let mut audio = TimelineAudio::new(Arc::new(project.clone()), RATE);
    let mut out = vec![];
    let mut buf = vec![0f32; chunk * 2];
    let mut pos = secs(from);
    while pos < secs(to) {
        audio.render(pos, &mut buf);
        out.extend(buf.iter().step_by(2));
        pos += audio.frames_to_time(chunk);
    }
    out
}

#[test]
fn reversed_audio_plays_the_range_backwards_with_speed_and_trims() {
    let d = dir("audio");
    let wav = d.0.join("ramp.wav");
    // value = source time / 4 s: the sample says where in the source it came from.
    let ramp = |i: usize| i as f32 / (RATE as f32 * 4.0) * 0.9;
    write_wav(&wav, 4.0, ramp);
    if !ffmpeg(&["-i", wav.to_str().unwrap(), "-f", "null", "-"]) {
        return;
    }
    for (speed, keep) in [(1.0, true), (2.0, false)] {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let s = p.add_source(probe_source(&wav).unwrap());
        let clip = p.place_source(s, Time::ZERO)[0];
        // Use source 0.5..3.5 s.
        p.trim(clip, Edge::Start, secs(0.5), false);
        p.trim(clip, Edge::End, secs(3.5), false);
        if speed != 1.0 {
            assert!(p.set_speed(&[clip], void_core::Speed::from_f64(speed)));
            p.set_keep_pitch(&[clip], keep);
        }
        assert!(p.set_reverse(&[clip], true));
        let ready = reverse::render_all_in(&d.0.join(format!("cache{speed}")), &p, &|| false, &|_| {}).unwrap();
        assert_eq!(ready[0].need.part, Part::Audio(0));
        let q = reverse::rewrite(Arc::new(p.clone()), &ready);
        let c = q.clip(clip).unwrap().1.clone();
        assert!(!c.reverse);
        // A ready render is silence-free and aligned: at timeline x into the
        // clip the sample is the source's at (3.5 - speed * x).
        let (start, dur) = (c.start.as_seconds(), c.duration.as_seconds());
        let out = render_audio(&q, start, start + dur, 1024);
        for frac in [0.05, 0.25, 0.5, 0.75, 0.95] {
            let x = frac * dur;
            let got = out[(x * RATE as f64) as usize];
            let want = ramp(((3.5 - speed * x) * RATE as f64) as usize);
            assert!((got - want).abs() < 0.01, "speed {speed}, {x:.2} s in: {got} vs {want}");
        }
        // Chunking doesn't change what is heard.
        let again = render_audio(&q, start, start + dur, 333);
        let n = out.len().min(again.len());
        let worst = (0..n).map(|i| (out[i] - again[i]).abs()).fold(0.0f32, f32::max);
        assert!(worst < 1e-3, "chunk sizes differ by {worst}");
        // Until it is ready, the unrewritten (still reversed) clip is silent.
        let silent = render_audio(&p, start, start + dur, 1024);
        assert!(silent.iter().all(|s| *s == 0.0), "no render yet means silence");
    }
}

/// Regression: reversing a clip whose audio has already been played used to
/// leave it playing forwards, because the mixer kept the clip's open reader
/// (keyed by clip id) on the original file after the clip was swapped to the
/// reversed render. The reversed render must be the exact time-reverse of the
/// forward render, through the same `TimelineAudio` that played the forward one.
#[test]
fn reversing_a_clip_that_already_played_reverses_its_audio() {
    let d = dir("stale");
    let wav = d.0.join("ramp.wav");
    let ramp = |i: usize| i as f32 / (RATE as f32 * 4.0) * 0.9;
    write_wav(&wav, 4.0, ramp);
    if !ffmpeg(&["-i", wav.to_str().unwrap(), "-f", "null", "-"]) {
        return;
    }
    let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
    let s = p.add_source(probe_source(&wav).unwrap());
    let clip = p.place_source(s, Time::ZERO)[0];
    let forward_project = Arc::new(p.clone());
    let mut audio = TimelineAudio::new(forward_project, RATE);
    let play = |audio: &mut TimelineAudio, chunk: usize| {
        let mut out = vec![];
        let mut buf = vec![0f32; chunk * 2];
        let mut pos = Time::ZERO;
        while pos < secs(4.0) {
            audio.render(pos, &mut buf);
            out.extend(buf.iter().step_by(2).copied());
            pos += audio.frames_to_time(chunk);
        }
        out
    };
    let forward = play(&mut audio, 1024);
    assert!(forward[RATE as usize] > 0.1, "the forward render is the ramp");

    // Reverse it (as the editor does) and swap the rendered project into the
    // same mixer.
    assert!(p.set_reverse(&[clip], true));
    let ready = reverse::render_all_in(&d.0.join("cache"), &p, &|| false, &|_| {}).unwrap();
    let rewritten = reverse::rewrite(Arc::new(p.clone()), &ready);
    audio.set_project(rewritten.clone());
    let reversed = play(&mut audio, 1024);

    // reversed[t] == forward[end - t], with `end` the clip's length in samples.
    let len = (4.0 * RATE as f64) as usize;
    let mut worst = 0.0f32;
    for i in (0..len).step_by(97) {
        worst = worst.max((reversed[i] - forward[len - 1 - i]).abs());
    }
    assert!(worst < 2e-3, "reversed audio is not the time-reverse of the forward render (worst {worst})");
    assert!(reversed[RATE as usize / 100] > 0.8, "it starts at the end of the ramp");

    // A fresh mixer (what export builds) agrees.
    let mut fresh = TimelineAudio::new(rewritten, RATE);
    let again = play(&mut fresh, 777);
    let w2 = (0..len).step_by(89).map(|i| (again[i] - reversed[i]).abs()).fold(0.0f32, f32::max);
    assert!(w2 < 1e-3, "fresh mixer differs by {w2}");
}

/// A 120 fps recording whose video starts a little after its audio (OBS
/// files often do: the container's start is the earliest stream's). `ffmpeg`
/// seeks and times frames from the container's start, the editor from the
/// video stream's own: every pick used to shift by a frame and the piece at
/// frame 0 came out one short ("reversed render has 3008 frames, expected 3009").
#[test]
fn a_video_stream_starting_after_the_audio_keeps_every_frame() {
    let d = dir("offset");
    let path = d.0.join("late-video.mp4");
    let ok = ffmpeg(&[
        "-f",
        "lavfi",
        "-itsoffset",
        "0.010",
        "-i",
        "nullsrc=s=128x96:r=120:d=25.1,format=yuv420p,geq=lum='16+mod(N,15)*14':cb='16+mod(floor(N/15),15)*14':cr='16+floor(N/225)*14'",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000:duration=25.1",
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-c:v",
        "libx264",
        "-g",
        "120",
        "-bf",
        "2",
        "-qp",
        "8",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        path.to_str().unwrap(),
    ]);
    if !ok {
        eprintln!("skipped: ffmpeg missing");
        return;
    }
    let all = ids(&path);
    assert_eq!(all, (0..all.len() as i64).collect::<Vec<i64>>(), "the test clip identifies its frames");
    let fps = Rational::new(120, 1);
    let f = |n: i64| Time::from_frame(n, fps);
    for (lo, hi) in [(0, all.len() as i64), (500, 760)] {
        let mut p = Project::new(fps, 128, 96);
        let s = p.add_source(probe_source(&path).unwrap());
        let clip = p.place_source(s, Time::ZERO)[0];
        p.trim(clip, Edge::Start, f(lo), false);
        p.trim(clip, Edge::End, f(hi), false);
        assert!(p.set_reverse(&[clip], true));
        let cache = d.0.join(format!("cache-{lo}-{hi}"));
        let ready = reverse::render_all_in(&cache, &p, &|| false, &|_| {}).unwrap();
        let got = ids(&ready.iter().find(|r| r.need.part == Part::Video).unwrap().path);
        let want: Vec<i64> = (lo..hi).rev().collect();
        assert_eq!(got.len(), want.len(), "range {lo}..{hi}: frame count");
        assert_eq!(got, want, "range {lo}..{hi}");
    }
}

/// An OBS-style recording whose audio runs on past its last picture: the
/// source's duration is the container's (the audio's), a frame or more
/// longer than the video. Reversing the whole clip asked for a frame the
/// file doesn't have and failed at 100 % ("reversed render has 3008 frames,
/// expected 3009"). Playback and export hold the last real frame there, so
/// the render does too: its first picture is the last frame, held. Odd frame
/// counts, every common rate, a range across several pieces at 120 fps.
#[test]
fn audio_past_the_last_frame_holds_it_in_the_render() {
    let d = dir("tail");
    for (fps, frames) in [(120i64, 301i64), (60, 151), (30, 75), (24, 61)] {
        let path = d.0.join(format!("tail-{fps}.mp4"));
        let video_secs = frames as f64 / fps as f64;
        // Audio a frame and a half longer than the video (AAC adds its own padding).
        let audio_secs = video_secs + 1.5 / fps as f64;
        let ok = ffmpeg(&[
            "-f",
            "lavfi",
            "-i",
            &format!(
                "nullsrc=s=128x96:r={fps},trim=end_frame={frames},format=yuv420p,geq=lum='16+mod(N,15)*14':cb='16+mod(floor(N/15),15)*14':cr='16+floor(N/225)*14'"
            ),
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency=440:sample_rate=44100:duration={audio_secs}"),
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-c:v",
            "libx264",
            "-g",
            "120",
            "-bf",
            "2",
            "-qp",
            "8",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            path.to_str().unwrap(),
        ]);
        if !ok {
            eprintln!("skipped: ffmpeg missing");
            return;
        }
        let all = ids(&path);
        assert_eq!(all, (0..frames).collect::<Vec<i64>>(), "{fps} fps: the test clip identifies its frames");
        let rate = Rational::new(fps, 1);
        let src = probe_source(&path).unwrap();
        let whole = src.duration.to_frame(rate);
        assert!(whole > frames, "{fps} fps: the container ({whole} frames) outlasts the video ({frames})");
        let mut p = Project::new(rate, 128, 96);
        let s = p.add_source(src);
        let clip = p.place_source(s, Time::ZERO)[0];
        assert!(p.set_reverse(&[clip], true));
        let cache = d.0.join(format!("cache-{fps}"));
        let ready =
            reverse::render_all_in(&cache, &p, &|| false, &|_| {}).unwrap_or_else(|e| panic!("{fps} fps: {e:#}"));
        let got = ids(&ready.iter().find(|r| r.need.part == Part::Video).unwrap().path);
        let mut want = vec![frames - 1; (whole - frames) as usize];
        want.extend((0..frames).rev());
        assert_eq!(got, want, "{fps} fps");
    }
}
