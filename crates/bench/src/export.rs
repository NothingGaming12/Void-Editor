//! `void-bench export`: build a scripted cut-up edit from real footage, export
//! it with the real export engine, and verify the result numerically.
//!
//! ```text
//! void-bench export <dual-audio clip> <cbr clip> [--preset 1080p60|shorts|1080p120]
//!     [--codec h264|hevc] [--software] [--separate] [--fit] [--offset X]
//!     [--mute-a1] [--long] [--cancel-after SECS] [--out PATH] [--count SAMPLES]
//! ```

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use void_core::{Edge, Project, Rational, Time, TrackKind};
use void_engine::export::{self, AudioFormat, Codec, ExportSettings, Framing, Phase, Preset, RateMode};
use void_media::{HwAccel, VideoDecoder};

#[derive(Default, Clone)]
pub struct ExportOpts {
    pub preset: Option<String>,
    pub codec: Option<String>,
    pub software: bool,
    pub separate: bool,
    pub fit: bool,
    pub offset: f32,
    pub mute_a1: bool,
    pub long: bool,
    pub cancel_after: Option<f64>,
    pub out: Option<PathBuf>,
    /// Export only the audio in this format (mp3, opus, wav, flac, aac).
    pub audio_only: Option<String>,
    /// Soundtrack codec of a video (aac, mp3, opus, flac).
    pub audio_codec: Option<String>,
    /// MKV instead of MP4.
    pub mkv: bool,
    /// Constant bitrate.
    pub cbr: bool,
    /// Output size `WxH` and frame rate overriding the preset.
    pub size: Option<String>,
    /// (rate, NTSC): `--fps 60`, `--fps 29.97`, `--fps 30000/1001`.
    pub fps: Option<(i64, bool)>,
    /// Fit under this many MB (`void_engine::size_fit`).
    pub size_mb: Option<f64>,
}

/// Segments (source index, source start s, length s) of the scripted edit.
const SEGMENTS: &[(usize, f64, f64)] =
    &[(0, 30.0, 12.0), (1, 10.0, 8.0), (0, 120.0, 10.0), (1, 40.0, 6.0), (0, 200.0, 9.0)];

/// The scripted edit: alternating segments from the sources back to back
/// (cuts), audio fades at every cut, a clip gain change, and A2 at −6 dB.
pub fn build_project(files: &[PathBuf], long: bool, mute_a1: bool) -> Result<Project> {
    let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
    let srcs: Vec<_> = files.iter().map(|f| Ok(p.add_source(void_engine::probe_source(f)?))).collect::<Result<_>>()?;
    let repeats = if long { 30 } else { 1 }; // 45 s × 30 = 22.5 min
    let mut at = Time::ZERO;
    let mut first_audio = None;
    for _ in 0..repeats {
        for &(si, src_in, len) in SEGMENTS {
            let src = srcs[si % srcs.len()];
            let ids = p.place_source(src, at);
            let (src_in, len) = (Time::from_seconds(src_in), Time::from_seconds(len));
            for &id in &ids {
                for t in &mut p.tracks {
                    if let Some(c) = t.clips.iter_mut().find(|c| c.id == id) {
                        c.source_in = src_in;
                        c.duration = len;
                    }
                }
            }
            for &id in &ids[1..] {
                p.set_fade(id, Edge::Start, Time::from_seconds(0.25));
                p.set_fade(id, Edge::End, Time::from_seconds(0.25));
                first_audio.get_or_insert(id);
            }
            at += len;
        }
    }
    if let Some(id) = first_audio {
        p.set_fade(id, Edge::Start, Time::from_seconds(1.0));
        p.set_clip_gain(&[id], 3.0);
    }
    let audio: Vec<_> = p.tracks_of(TrackKind::Audio).map(|t| t.id).collect();
    if let Some(&a2) = audio.get(1) {
        p.set_track_volume(a2, -6.0);
    }
    if mute_a1 && let Some(&a1) = audio.first() {
        p.set_track_mute(a1, true);
    }
    Ok(p)
}

fn preset(name: Option<&str>) -> Preset {
    match name.unwrap_or("1080p60") {
        "shorts" => Preset::SHORTS_1080X1920,
        "1080p120" => Preset::P1080_120,
        _ => Preset::YOUTUBE_1080P60,
    }
}

/// System VRAM in use (bytes), amdgpu.
fn vram_used() -> Option<u64> {
    let dir = std::fs::read_dir("/sys/class/drm").ok()?;
    dir.flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("device/mem_info_vram_used")).ok())
        .filter_map(|s| s.trim().parse::<u64>().ok())
        .max()
}

fn peak_rss_mb() -> f64 {
    rss_mb("VmHWM")
}

/// A memory line of /proc/self/status (`VmRSS`, `VmHWM`), in MB.
fn rss_mb(key: &str) -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with(key)).map(str::to_owned))
        .and_then(|l| l.split_whitespace().nth(1).and_then(|v| v.parse::<f64>().ok()))
        .map_or(0.0, |kb| kb / 1024.0)
}

pub fn run(files: &[PathBuf], o: &ExportOpts, samples: usize) -> Result<()> {
    let project = build_project(files, o.long, o.mute_a1)?;
    let mut p = preset(o.preset.as_deref());
    if let Some((w, h)) = o.size.as_deref().and_then(|s| s.split_once('x')) {
        let (fps, ntsc) = o.fps.unwrap_or((p.fps, p.ntsc));
        p = Preset { ntsc, ..Preset::matching(w.parse()?, h.parse()?, fps) };
    } else if let Some((fps, ntsc)) = o.fps {
        p = Preset { ntsc, ..Preset::matching(p.width, p.height, fps) };
    }
    let codec = Codec::parse(o.codec.as_deref().unwrap_or("h264"));
    let audio_only =
        o.audio_only.as_deref().map(|f| AudioFormat::parse(f).context("--audio-only mp3|opus|wav|flac|aac"));
    let audio_only = audio_only.transpose()?;
    let ext = match audio_only {
        Some(f) => f.ext(),
        None if o.mkv => "mkv",
        None => "mp4",
    };
    let out = o.out.clone().unwrap_or_else(|| std::env::temp_dir().join(format!("void-export-test.{ext}")));
    // Same startup cleanup as the app: partials of killed exports go away.
    let stale = export::partial_path(&out);
    let had_stale = stale.exists();
    export::cleanup_stale();
    if had_stale {
        println!("  startup cleanup: stale partial {} -> exists: {}", stale.display(), stale.exists());
    }
    let _ = std::fs::remove_file(&out);
    let settings = ExportSettings {
        path: out.clone(),
        preset: p,
        codec,
        bitrate_kbps: p.default_kbps(codec),
        range: None,
        separate_audio: o.separate,
        framing: if o.fit { Framing::Fit } else { Framing::Crop { offset: o.offset } },
        software_fallback: true,
        force_software: o.software,
        rate_mode: if o.cbr { RateMode::Cbr } else { RateMode::Vbr },
        audio_format: audio_only.or(o.audio_codec.as_deref().and_then(AudioFormat::parse)).unwrap_or_default(),
        audio_only: audio_only.is_some(),
        size_limit: o.size_mb.map(|mb| (mb * void_engine::size_fit::MB).round() as u64),
        ..Default::default()
    };
    if let Some(plan) = export::fit_plan(&project, &settings) {
        println!("  size fit plan: {}", plan.map_or_else(|e| e.to_string(), |p| p.summary()));
    }
    let duration = project.duration().as_seconds();
    println!(
        "== export {} {} {}{} — timeline {:.1} s, {} clips",
        p.name,
        codec.label(),
        if o.software { "software " } else { "" },
        if o.separate { " separate audio" } else { "" },
        duration,
        project.tracks.iter().map(|t| t.clips.len()).sum::<usize>()
    );

    // Watch VRAM while exporting.
    let base_vram = vram_used().unwrap_or(0);
    let peak_vram = Arc::new(AtomicU64::new(base_vram));
    let stop = Arc::new(AtomicBool::new(false));
    let (pv, st) = (peak_vram.clone(), stop.clone());
    let watcher = std::thread::spawn(move || {
        while !st.load(Ordering::Relaxed) {
            if let Some(v) = vram_used() {
                pv.fetch_max(v, Ordering::Relaxed);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    });

    let started = Instant::now();
    let project = Arc::new(project);
    let job = export::start_export(project.clone(), settings.clone(), || {});
    let mut cancelled_at = None;
    // Current RSS by phase: max during audio, then at 10/50/90% of video.
    let (mut rss_audio, mut rss_video) = (0f64, [0f64; 3]);
    while !job.finished() {
        std::thread::sleep(Duration::from_millis(100));
        {
            let p = job.progress.lock();
            let rss = rss_mb("VmRSS");
            match p.phase {
                Phase::Audio => rss_audio = rss_audio.max(rss),
                Phase::Video => {
                    let f = p.frames_done as f64 / p.frames_total.max(1) as f64;
                    for (slot, at) in rss_video.iter_mut().zip([0.1, 0.5, 0.9]) {
                        if *slot == 0.0 && f >= at {
                            *slot = rss;
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(c) = o.cancel_after
            && cancelled_at.is_none()
            && started.elapsed().as_secs_f64() >= c
        {
            job.cancel();
            cancelled_at = Some(Instant::now());
        }
    }
    stop.store(true, Ordering::Relaxed);
    let _ = watcher.join();
    let elapsed = started.elapsed().as_secs_f64();
    let pr = job.progress.lock().clone();
    println!(
        "  result: {:?} in {elapsed:.1} s = {:.2}x realtime ({:.0} frames/s), encoder {}",
        pr.phase,
        duration / elapsed,
        pr.frames_done as f64 / pr.video_started.map_or(elapsed, |t| t.elapsed().as_secs_f64().min(elapsed)),
        pr.encoder
    );
    println!(
        "  memory: peak RSS {:.0} MB, VRAM +{:.0} MB (system-wide delta)",
        peak_rss_mb(),
        peak_vram.load(Ordering::Relaxed).saturating_sub(base_vram) as f64 / 1e6
    );
    println!(
        "  RSS by phase: audio max {rss_audio:.0} MB; video at 10% / 50% / 90%: {:.0} / {:.0} / {:.0} MB",
        rss_video[0], rss_video[1], rss_video[2]
    );
    let partial = export::partial_path(&out);
    if let Some(at) = cancelled_at {
        println!(
            "  cancel: {:.2} s from cancel to stopped; output exists: {}, partial exists: {}, ffmpeg children left: {}",
            at.elapsed().as_secs_f64(),
            out.exists(),
            partial.exists(),
            count_ffmpeg_children()
        );
        return Ok(());
    }
    if pr.phase != Phase::Done {
        bail!("export did not finish: {:?}", pr.phase);
    }
    if let Some(limit) = settings.size_limit {
        // The fit chose its own size and rate: report them and the real size
        // (the engine already checked frame count, decoding and the limit).
        let bytes = std::fs::metadata(&out)?.len();
        println!(
            "  size fit: {} -> {bytes} bytes = {:.1} % of the {limit}-byte limit",
            pr.fit.as_deref().unwrap_or("?"),
            bytes as f64 * 100.0 / limit as f64
        );
        return Ok(());
    }
    verify(&project, &settings, &out, samples)
}

fn count_ffmpeg_children() -> usize {
    let me = std::process::id().to_string();
    std::fs::read_dir("/proc")
        .map(|d| {
            d.flatten()
                .filter(|e| {
                    let stat = std::fs::read_to_string(e.path().join("stat")).unwrap_or_default();
                    let comm = std::fs::read_to_string(e.path().join("comm")).unwrap_or_default();
                    comm.trim() == "ffmpeg" && stat.split_whitespace().nth(3) == Some(me.as_str())
                })
                .count()
        })
        .unwrap_or(0)
}

fn ffprobe(out: &Path) -> Result<String> {
    let o = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries"])
        .arg("stream=index,codec_name,profile,width,height,r_frame_rate,bit_rate,color_range,color_space,color_primaries,color_transfer,chroma_location,channels,sample_rate,nb_frames:stream_tags=title:format=duration,bit_rate,format_name")
        .args(["-of", "compact"])
        .arg(out)
        .output()?;
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// ffmpeg's own conversion of frame `n` of `file` to RGB24 at `w`×`h`.
fn ffmpeg_rgb(file: &Path, n: i64, w: u32, h: u32, crop: Option<[f32; 4]>) -> Result<Vec<u8>> {
    let conv = "in_color_matrix=bt709:in_range=tv:flags=bilinear+accurate_rnd+full_chroma_int";
    let vf = match crop {
        // Fit: the window is larger than the source → scale to fit, pad with black.
        Some(c) if c[2] > 1.0 || c[3] > 1.0 => format!(
            "select=eq(n\\,{n}),scale={w}:{h}:force_original_aspect_ratio=decrease:{conv},pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:black,format=rgb24"
        ),
        Some(c) => format!(
            "select=eq(n\\,{n}),crop=iw*{}:ih*{}:iw*{}:ih*{},scale={w}:{h}:{conv},format=rgb24",
            c[2], c[3], c[0], c[1]
        ),
        None => format!("select=eq(n\\,{n}),scale={w}:{h}:{conv},format=rgb24"),
    };
    let o = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(file)
        .args(["-vf", &vf, "-frames:v", "1", "-f", "rawvideo", "-"])
        .output()?;
    if o.stdout.len() != (w * h * 3) as usize {
        bail!("ffmpeg gave {} bytes for frame {n} of {}", o.stdout.len(), file.display());
    }
    Ok(o.stdout)
}

/// The preview pipeline's on-screen RGB for the source frame at `st`, at `w`×`h` with `crop`.
fn preview_rgb(src: &Path, st: Time, w: u32, h: u32, crop: [f32; 4]) -> Result<Vec<u8>> {
    let (device, queue) = void_render::headless_device().context("no GPU")?;
    let mut dec = VideoDecoder::open(src, HwAccel::Software)?;
    let f = dec.seek_exact(st)?.context("seek")?;
    let vf = dec.take_frame(f)?;
    let img = crate::color::yuv_image(&vf);
    let mut r = void_render::VideoRenderer::new(&device);
    r.draw_cropped(&device, &queue, &img, w, h, crop);
    Ok(void_render::displayed_rgb(&r.read_output(&device, &queue).context("readback")?))
}

fn diff(a: &[u8], b: &[u8]) -> (f64, u8, f64, f64) {
    let (mut sum, mut max) = (0u64, 0u8);
    for (x, y) in a.iter().zip(b) {
        let d = x.abs_diff(*y);
        sum += d as u64;
        max = max.max(d);
    }
    let avg = |v: &[u8]| v.iter().map(|&x| x as f64).sum::<f64>() / v.len() as f64;
    (sum as f64 / a.len() as f64, max, avg(a), avg(b))
}

fn verify(project: &Project, s: &ExportSettings, out: &Path, samples: usize) -> Result<()> {
    let (start, end) = export::export_range(project, s);
    let fps = s.preset.rate();
    let expected = (end - start).to_frame(fps);
    let size = std::fs::metadata(out)?.len();
    println!("  file: {} ({:.1} MB)", out.display(), size as f64 / 1e6);
    for line in ffprobe(out)?.lines() {
        println!("  ffprobe: {line}");
    }
    let estimate = export::estimate_size(s, (end - start).as_seconds(), 1);
    println!(
        "  size estimate: {:.1} MB vs actual {:.1} MB ({:+.0}%)",
        estimate as f64 / 1e6,
        size as f64 / 1e6,
        (size as f64 / estimate.max(1) as f64 - 1.0) * 100.0
    );
    if s.audio_only {
        return verify_audio_only(project, s, out);
    }

    // 1. Frame count and timestamps.
    let mut dec = VideoDecoder::open(out, HwAccel::Software)?;
    let (mut n, mut bad_pts) = (0i64, 0);
    while let Some(f) = dec.next_frame()? {
        if f.time.to_frame(fps) != n {
            bad_pts += 1;
        }
        n += 1;
    }
    println!(
        "  frames: {n} exported, {expected} expected ({} timeline at {} fps) — {}; timestamp mismatches {bad_pts}",
        end - start,
        s.preset.rate_label(),
        if n == expected { "exact" } else { "MISMATCH" }
    );

    // 2. Frame comparison: export vs preview pipeline vs ffmpeg decode of the source.
    let (w, h) = (s.preset.width, s.preset.height);
    let picks: Vec<i64> =
        (0..samples.max(1)).map(|i| (expected - 1) * (2 * i as i64 + 1) / (2 * samples.max(1) as i64)).collect();
    let mut worst = (0f64, 0f64, 0f64);
    for &i in &picks {
        let t = start + Time::from_frame(i, fps);
        let Some(hit) = project.top_video_at(t) else { continue };
        let src = hit.source.path.clone();
        let v = hit.source.video.as_ref().context("video")?;
        let k = hit.source_time.to_frame(v.frame_rate);
        let window = export::framing_rect(project.width, project.height, w, h, s.framing);
        let crop = void_render::source_rect([v.width, v.height], [project.width, project.height], window);
        let exported = ffmpeg_rgb(out, i, w, h, None)?;
        let source = ffmpeg_rgb(&src, k, w, h, Some(crop).filter(|c| *c != void_render::FULL_FRAME))?;
        let preview = preview_rgb(&src, hit.source_time, w, h, crop)?;
        let (e_s, e_s_max, lvl_e, lvl_s) = diff(&exported, &source);
        let (e_p, e_p_max, _, lvl_p) = diff(&exported, &preview);
        let (p_s, _, _, _) = diff(&preview, &source);
        println!(
            "  frame {i:>5} (source {} #{k}): export vs ffmpeg-decode mean {e_s:.2} max {e_s_max} | export vs preview mean {e_p:.2} max {e_p_max} | preview vs ffmpeg {p_s:.2} | avg level export {lvl_e:.1} source {lvl_s:.1} preview {lvl_p:.1}",
            hit.source.name
        );
        worst = (worst.0.max(e_s), worst.1.max(e_p), worst.2.max((lvl_e - lvl_s).abs()));
    }
    println!(
        "  frames worst: export vs ffmpeg mean {:.2}, export vs preview mean {:.2}, brightness shift {:.2} levels",
        worst.0, worst.1, worst.2
    );

    // 3. Audio: exported AAC vs the live mixer's output for the same range.
    let info = void_media::probe(out)?;
    let streams: Vec<usize> = info.audio_streams().map(|a| a.index).collect();
    let mut reference = vec![];
    let mut audio = void_engine::TimelineAudio::new(Arc::new(project.clone()), export::AUDIO_RATE);
    let frames = ((end - start).as_seconds() * export::AUDIO_RATE as f64).round() as usize;
    reference.resize(frames * 2, 0.0);
    audio.render(start, &mut reference);
    if let Some(&stream) = streams.first().filter(|_| !s.separate_audio) {
        let mut d = void_media::AudioDecoder::open(out, Some(stream), export::AUDIO_RATE, 2)?;
        let mut got = Vec::with_capacity(reference.len());
        while let Some(c) = d.next_chunk()? {
            got.extend(c.samples);
        }
        let (lag, snr, rms_ref) = align(&reference, &got);
        println!(
            "  audio: {} samples exported vs {} expected ({:+.2} ms); best alignment lag {lag} samples = {:.2} ms; error {snr:.1} dB below signal (signal RMS {:.1} dBFS)",
            got.len() / 2,
            reference.len() / 2,
            (got.len() as f64 - reference.len() as f64) / 2.0 / export::AUDIO_RATE as f64 * 1000.0,
            lag as f64 / export::AUDIO_RATE as f64 * 1000.0,
            20.0 * rms_ref.log10()
        );
        println!(
            "  A/V offset of the output: {:.2} ms (video frames exact; audio lag above)",
            lag as f64 / export::AUDIO_RATE as f64 * 1000.0
        );
    } else {
        println!("  audio: {} streams (separate tracks)", streams.len());
    }
    Ok(())
}

/// Audio-only export: no video; the decoded file must line up with the live
/// mixer's render of the same range (lossless formats nearly exactly).
fn verify_audio_only(project: &Project, s: &ExportSettings, out: &Path) -> Result<()> {
    let (start, end) = export::export_range(project, s);
    let info = void_media::probe(out)?;
    println!("  streams: {} video, {} audio", info.video_streams().count(), info.audio_streams().count());
    let stream = info.audio_streams().next().context("no audio stream in the output")?.index;
    let frames = ((end - start).as_seconds() * export::AUDIO_RATE as f64).round() as usize;
    let mut reference = vec![0f32; frames * 2];
    void_engine::TimelineAudio::new(Arc::new(project.clone()), export::AUDIO_RATE).render(start, &mut reference);
    let mut d = void_media::AudioDecoder::open(out, Some(stream), export::AUDIO_RATE, 2)?;
    let mut got = Vec::with_capacity(reference.len());
    while let Some(c) = d.next_chunk()? {
        got.extend(c.samples);
    }
    let (lag, snr, rms_ref) = align(&reference, &got);
    println!(
        "  audio: {} samples exported vs {} expected ({:+.2} ms); best alignment lag {lag} samples = {:.2} ms; error {snr:.1} dB below signal (signal RMS {:.1} dBFS)",
        got.len() / 2,
        reference.len() / 2,
        (got.len() as f64 - reference.len() as f64) / 2.0 / export::AUDIO_RATE as f64 * 1000.0,
        lag as f64 / export::AUDIO_RATE as f64 * 1000.0,
        20.0 * rms_ref.log10()
    );
    Ok(())
}

/// Best lag (samples) of `got` against `reference` within ±50 ms, the error
/// level at that lag (dB below the reference RMS), and the reference RMS.
fn align(reference: &[f32], got: &[f32]) -> (i64, f64, f64) {
    let n = (reference.len() / 2).min(got.len() / 2);
    // Mono, on a 20 s window from 2 s in (skip the opening fade).
    let mono = |v: &[f32], i: usize| (v[2 * i] + v[2 * i + 1]) * 0.5;
    let (w0, w1) = (96_000.min(n / 4), (96_000 + 960_000).min(n));
    let rms_ref = ((w0..w1).map(|i| (mono(reference, i) as f64).powi(2)).sum::<f64>() / (w1 - w0) as f64).sqrt();
    let err_at = |lag: i64| {
        let mut e = 0f64;
        let mut c = 0usize;
        for i in w0..w1 {
            let j = i as i64 + lag;
            if j < 0 || j as usize >= n {
                continue;
            }
            e += (mono(reference, i) as f64 - mono(got, j as usize) as f64).powi(2);
            c += 1;
        }
        (e / c.max(1) as f64).sqrt()
    };
    let best = (-2400..=2400).step_by(1).min_by(|a, b| err_at(*a).total_cmp(&err_at(*b))).unwrap_or(0);
    let err = err_at(best);
    (best, 20.0 * (rms_ref / err.max(1e-12)).log10(), rms_ref)
}
