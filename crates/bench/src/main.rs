//! Benchmarks for the decode path, run against real footage.
//!
//! ```text
//! void-bench probe  <files...>
//! void-bench decode <file> [--sw] [--download] [--seconds N]
//! void-bench seek   <file> [--sw] [--download] [--count N]
//! void-bench color  <file> [--sw] [--frame N] [--ref ORIGINAL]   (--ref: check a proxy)
//! void-bench proxy  <files...>   generate proxies (fresh), report speed and frame counts
//! void-bench mix    <file> [--count N]   offline mix of N stacked copies (export path)
//! void-bench export <clip> <clip> [...]   scripted edit → export → verify (see export.rs)
//! void-bench project <clip> <clip> [--long]   save/load timing, round trip, export identity
//! void-bench project-writeloop <file.void> / project-check <file.void>   (kill -9 tests)
//! void-bench layers <clip> <clip> <clip> --count 3 --out DIR   write layers1..N.void (overlay benches)
//! void-bench speed <clip> --out DIR                   write speed-*.void (one clip per speed, and a mixed edit)
//! void-bench timeline <clips...> [image] --out DIR    write timeline-showcase.void and timeline-long.void (timeline look and draw cost)
//! void-bench all    <files...>
//! void-bench export-project <file.void|clip> [--out FILE] [--sw] [--codec h264|hevc|av1] [--software] [--cbr] [--kbps N]
//!                                         (--sw: decode on the CPU; --software: encode on the CPU)
//! void-bench frames <file.void...> [--count N] [--at S,S] [--size WxH] [--dump DIR]   hash (and save) composited frames
//! void-bench decode-compare <files...> [--seconds N] [--count N]   hardware vs software frames (0 s: whole file)
//! ```

// Windows: whisper's Vulkan loader is delay-loaded; a PC without one still runs.
void_captions::vulkan_delay_load_hook!();

mod captions;
mod color;
mod compare;
mod export;
mod frames;
mod glass;
mod project;
mod timeline;

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use void_core::Time;
use void_media::{HwAccel, MediaInfo, StreamInfo, VideoDecoder};

struct Opts {
    accel: HwAccel,
    download: bool,
    seconds: f64,
    count: usize,
    frame: i64,
    reference: Option<PathBuf>,
    files: Vec<PathBuf>,
    export: export::ExportOpts,
    model: String,
    language: String,
    track: Option<String>,
    cpu: bool,
    dump: Option<PathBuf>,
    at: Vec<f64>,
}

fn main() -> Result<()> {
    // Windows: ffmpeg children die with the bench too.
    void_media::process::init();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let mut args = std::env::args().skip(1);
    let cmd = args.next().unwrap_or_default();
    let mut opts = Opts {
        accel: HwAccel::platform_default(),
        download: false,
        seconds: 20.0,
        count: 100,
        frame: 300,
        reference: None,
        files: vec![],
        export: Default::default(),
        model: "small".into(),
        language: "auto".into(),
        track: None,
        cpu: false,
        dump: None,
        at: vec![],
    };
    while let Some(a) = args.next() {
        match a.as_str() {
            "--sw" => opts.accel = HwAccel::Software,
            "--download" => opts.download = true,
            "--seconds" => opts.seconds = args.next().context("--seconds N")?.parse()?,
            "--count" => opts.count = args.next().context("--count N")?.parse()?,
            "--ref" => opts.reference = Some(args.next().context("--ref FILE")?.into()),
            "--preset" => opts.export.preset = args.next(),
            "--codec" => opts.export.codec = args.next(),
            "--software" => opts.export.software = true,
            "--separate" => opts.export.separate = true,
            "--fit" => opts.export.fit = true,
            "--offset" => opts.export.offset = args.next().context("--offset X")?.parse()?,
            "--mute-a1" => opts.export.mute_a1 = true,
            "--long" => opts.export.long = true,
            "--cancel-after" => opts.export.cancel_after = Some(args.next().context("--cancel-after S")?.parse()?),
            "--audio-only" => opts.export.audio_only = args.next(),
            "--audio-codec" => opts.export.audio_codec = args.next(),
            "--mkv" => opts.export.mkv = true,
            "--cbr" => opts.export.cbr = true,
            "--kbps" => opts.export.kbps = Some(args.next().context("--kbps N")?.parse()?),
            "--size-mb" => opts.export.size_mb = Some(args.next().context("--size-mb MB")?.parse()?),
            "--size" => opts.export.size = args.next(),
            "--fps" => {
                let v = args.next().context("--fps N")?;
                opts.export.fps = Some(void_engine::export::parse_rate(&v).context("--fps 60 | 29.97 | 30000/1001")?);
            }
            "--out" => opts.export.out = Some(args.next().context("--out PATH")?.into()),
            "--model" => opts.model = args.next().context("--model ID")?,
            "--language" => opts.language = args.next().context("--language CODE")?,
            "--track" => opts.track = args.next(),
            "--cpu" => opts.cpu = true,
            "--dump" => opts.dump = Some(args.next().context("--dump DIR")?.into()),
            "--at" => {
                let list = args.next().context("--at S,S,...")?;
                opts.at = list.split(',').map(|s| s.trim().parse()).collect::<Result<_, _>>()?;
            }
            "--frame" => opts.frame = args.next().context("--frame N")?.parse()?,
            _ => opts.files.push(a.into()),
        }
    }
    if cmd == "glass" {
        return glass::run();
    }
    if opts.files.is_empty() {
        bail!("usage: void-bench <probe|decode|seek|all> <files...> [--sw] [--download] [--seconds N] [--count N]");
    }

    match cmd.as_str() {
        "project" => return project::run(&opts.files, &opts.export),
        "frames" => {
            let size = opts.export.size.as_deref();
            return frames::run(&opts.files, opts.count.min(200), &opts.at, size, opts.dump.as_deref());
        }
        "project-writeloop" => return project::write_loop(&opts.files[0]),
        "project-check" => return project::check(&opts.files[0]),
        "export-project" => {
            // `--sw`: decode on the CPU (the default is the platform's
            // hardware decoder, as the editor's Auto; export decodes H.264 on
            // the CPU either way).
            if opts.accel == HwAccel::Software {
                use void_media::backend::{Backend, Choice, configure};
                configure(Choice::Prefer(Backend::Software), Choice::Auto);
            }
            let out = opts.export.out.clone().unwrap_or_else(|| std::env::temp_dir().join("void-export-project.mp4"));
            return project::export_project(&opts.files[0], &out, &opts.export);
        }
        "speed" => {
            let out = opts.export.out.clone().unwrap_or_else(|| std::env::temp_dir().join("void-speed"));
            return project::speed(&opts.files[0], &out);
        }
        "ramps" => {
            let out = opts.export.out.clone().unwrap_or_else(|| std::env::temp_dir().join("void-ramps"));
            return project::ramps(&opts.files[0], &out);
        }
        "text" => {
            let out = opts.export.out.clone().unwrap_or_else(|| std::env::temp_dir().join("void-text"));
            return project::text(&opts.files[0], &out);
        }
        "zoom" => {
            let out = opts.export.out.clone().unwrap_or_else(|| std::env::temp_dir().join("void-zoom"));
            return project::zoom(&opts.files[0], &out);
        }
        "effects" => {
            let out = opts.export.out.clone().unwrap_or_else(|| std::env::temp_dir().join("void-effects"));
            return project::effects(&opts.files[0], &out);
        }
        "fx" => {
            let out = opts.export.out.clone().unwrap_or_else(|| std::env::temp_dir().join("void-fx"));
            return project::fx(&opts.files[0], &out);
        }
        "transitions" => {
            let out = opts.export.out.clone().unwrap_or_else(|| std::env::temp_dir().join("void-transitions"));
            return project::transitions(&opts.files, &out);
        }
        "color" => {
            let out = opts.export.out.clone().unwrap_or_else(|| std::env::temp_dir().join("void-color"));
            return project::color(&opts.files[0], &out);
        }
        "fill" => {
            let out = opts.export.out.clone().unwrap_or_else(|| std::env::temp_dir().join("void-fill"));
            return project::fill(&opts.files[0], &out);
        }
        "shapes" => {
            let out = opts.export.out.clone().unwrap_or_else(|| std::env::temp_dir().join("void-shapes"));
            return project::shapes(&opts.files[0], &out);
        }
        "crop" => {
            let out = opts.export.out.clone().unwrap_or_else(|| std::env::temp_dir().join("void-crop"));
            return project::crop(&opts.files[0], &out);
        }
        "reverse" => {
            let out = opts.export.out.clone().unwrap_or_else(|| std::env::temp_dir().join("void-reverse"));
            return project::reverse(&opts.files, &out);
        }
        "captions-model" => return captions::download(&opts.files[0].to_string_lossy()),
        "captions" => {
            let out = opts.export.out.clone().unwrap_or_else(|| std::env::temp_dir().join("void-captions"));
            return captions::project(&opts.files[0], &out);
        }
        "captions-run" => {
            return captions::run(
                &opts.files[0],
                opts.track.as_deref(),
                &opts.model,
                &opts.language,
                opts.cpu,
                opts.export.out.as_deref(),
                opts.dump.as_deref(),
            );
        }
        "reverse-prepare" => return project::reverse_prepare(&opts.files[0]),
        "reverse-build" => return project::reverse_build(&opts.files, opts.seconds.max(1.0)),
        "timeline" => {
            let out = opts.export.out.clone().unwrap_or_else(|| std::env::temp_dir().join("void-timeline"));
            return timeline::run(&opts.files, &out);
        }
        "layers" => {
            let out = opts.export.out.clone().unwrap_or_else(|| std::env::temp_dir().join("void-layers"));
            return project::layers(&opts.files, opts.count.min(4), &out);
        }
        _ => {}
    }
    if cmd == "export" {
        return export::run(&opts.files, &opts.export, opts.count.min(12));
    }
    for file in &opts.files {
        println!("== {}", file.display());
        match cmd.as_str() {
            "probe" => print_probe(&void_media::probe(file)?),
            "decode" => bench_decode(file, opts.accel, opts.download, opts.seconds)?,
            "seek" => bench_seek(file, opts.accel, opts.download, opts.count)?,
            "proxy" => bench_proxy(file)?,
            "mix" => bench_mix(file, opts.count)?,
            "color" => color::bench_color(file, opts.frame, opts.accel, opts.reference.as_deref())?,
            "decode-compare" => compare::run(file, opts.seconds, opts.count)?,
            "all" => {
                print_probe(&void_media::probe(file)?);
                for accel in [HwAccel::platform_default(), HwAccel::Software] {
                    for download in [false, true] {
                        bench_decode(file, accel, download, opts.seconds)?;
                    }
                }
                for accel in [HwAccel::platform_default(), HwAccel::Software] {
                    bench_seek(file, accel, true, opts.count)?;
                }
            }
            _ => bail!("unknown command {cmd:?}"),
        }
        println!();
    }
    Ok(())
}

fn print_probe(info: &MediaInfo) {
    println!("duration {}", info.duration);
    for s in &info.streams {
        match s {
            StreamInfo::Video(v) => println!(
                "  #{} video {} {}x{} @ {} fps, {}, ~{} frames, tb {}\n     color: matrix {} range {} transfer {} primaries {} chroma {}",
                v.index,
                v.codec,
                v.width,
                v.height,
                v.frame_rate,
                v.pixel_format,
                v.frame_count,
                v.time_base,
                v.color.matrix,
                v.color.range,
                v.color.transfer,
                v.color.primaries,
                v.color.chroma_location
            ),
            StreamInfo::Audio(a) => println!(
                "  #{} audio {} {} Hz, {} ch{}",
                a.index,
                a.codec,
                a.sample_rate,
                a.channels,
                a.title.as_deref().map(|t| format!(", \"{t}\"")).unwrap_or_default()
            ),
        }
    }
}

fn label(dec: &VideoDecoder, download: bool) -> String {
    let accel = match dec.accel() {
        HwAccel::Software => "sw",
        _ => "hw",
    };
    if download { format!("{accel}+download") } else { accel.to_string() }
}

/// Sequential decode throughput.
fn bench_decode(file: &Path, accel: HwAccel, download: bool, seconds: f64) -> Result<()> {
    let mut dec = VideoDecoder::open(file, accel)?;
    let limit = Time::from_seconds(seconds);
    let start = Instant::now();
    let mut frames = 0u64;
    // Per-window throughput, to spot degradation over the file.
    let window = Time::from_seconds(30.0);
    let (mut win_start, mut win_frames, mut win_media) = (Instant::now(), 0u64, Time::ZERO);
    while let Some(f) = dec.next_frame()? {
        if download {
            dec.download()?;
        }
        frames += 1;
        win_frames += 1;
        if f.time - win_media >= window {
            let el = win_start.elapsed().as_secs_f64();
            println!(
                "    media {:>7} .. {:>7}: {:>6.0} fps",
                win_media.to_string(),
                f.time.to_string(),
                win_frames as f64 / el
            );
            (win_start, win_frames, win_media) = (Instant::now(), 0, f.time);
        }
        if f.time >= limit {
            break;
        }
    }
    let el = start.elapsed().as_secs_f64();
    println!(
        "  decode {:<12} {frames:>5} frames in {el:>6.2}s = {:>6.0} fps  ({:.2} ms/frame)",
        label(&dec, download),
        frames as f64 / el,
        el * 1000.0 / frames as f64
    );
    Ok(())
}

/// Frame-accurate random seeks plus a simulated playhead drag.
fn bench_seek(file: &Path, accel: HwAccel, download: bool, count: usize) -> Result<()> {
    let info = void_media::probe(file)?;
    let mut dec = VideoDecoder::open(file, accel)?;
    let fps = dec.frame_rate();
    let total_frames = info.duration.to_frame(fps).max(2) - 1;
    let mut rng = XorShift(0x9E37_79B9_7F4A_7C15);
    let lbl = label(&dec, download);

    let seek_to = |dec: &mut VideoDecoder, frame: i64| -> Result<Duration> {
        let t = Time::from_frame(frame, fps);
        let start = Instant::now();
        let got = dec.seek_exact(t)?.context("seek hit end of stream")?;
        if download {
            dec.download()?;
        }
        let el = start.elapsed();
        let got_frame = got.time.to_frame(fps);
        if got_frame != frame {
            bail!("seek to frame {frame} returned frame {got_frame}");
        }
        Ok(el)
    };

    let random: Vec<_> =
        (0..count).map(|_| seek_to(&mut dec, (rng.next() % total_frames as u64) as i64)).collect::<Result<_>>()?;
    report(&format!("seek random {lbl}"), random);

    // Simulated mouse drag: playhead moves ~4 frames per UI update, like a slow scrub.
    let mut frame = total_frames / 3;
    let drag: Vec<_> = (0..count)
        .map(|_| {
            frame = (frame + 1 + (rng.next() % 8) as i64).min(total_frames);
            seek_to(&mut dec, frame)
        })
        .collect::<Result<_>>()?;
    report(&format!("seek drag   {lbl}"), drag);
    Ok(())
}

fn report(name: &str, mut samples: Vec<Duration>) {
    samples.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let pct = |p: f64| ms(samples[((samples.len() - 1) as f64 * p).round() as usize]);
    println!(
        "  {name:<28} n={:<4} p50 {:>6.1} ms  p95 {:>6.1} ms  max {:>6.1} ms",
        samples.len(),
        pct(0.5),
        pct(0.95),
        ms(*samples.last().unwrap())
    );
}

struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// Generate a proxy from scratch and check it frame-for-frame against the source.
fn bench_proxy(file: &Path) -> Result<()> {
    let mut source = void_engine::probe_source(file)?;
    source.id = 1;
    let (tx, rx) = std::sync::mpsc::channel();
    let res =
        std::env::var("VOID_PROXY_RES").ok().and_then(|s| void_engine::ProxyResolution::parse(&s)).unwrap_or_default();
    let mgr = void_engine::ProxyManager::new(res, move || {
        let _ = tx.send(());
    });
    mgr.delete(&source); // force regeneration
    let v = source.video.as_ref().context("no video")?;
    println!(
        "  {} {:.0} Mbit/s @ {} fps, playback risk {:.2}",
        v.codec,
        v.bit_rate as f64 / 1e6,
        v.frame_rate,
        void_engine::playback_risk(&v.codec, v.bit_rate, v.frame_rate.as_f64())
    );
    let start = Instant::now();
    mgr.request(&source);
    let path = loop {
        let _ = rx.recv_timeout(Duration::from_secs(1));
        match mgr.status(source.id) {
            Some(void_engine::ProxyStatus::Ready(p)) => break p,
            Some(void_engine::ProxyStatus::Failed(e)) => bail!("proxy failed: {e}"),
            _ => {}
        }
    };
    let el = start.elapsed().as_secs_f64();
    let src_info = void_media::probe(file)?;
    let px_info = void_media::probe(&path)?;
    let (sv, pv) = (src_info.video_streams().next().unwrap(), px_info.video_streams().next().unwrap());
    let size = std::fs::metadata(&path)?.len();
    println!(
        "  proxy {}x{} in {el:.1}s = {:.1}x realtime, {:.0} MB ({:.1} GB/hour)",
        pv.width,
        pv.height,
        source.duration.as_seconds() / el,
        size as f64 / 1e6,
        size as f64 / source.duration.as_seconds() * 3600.0 / 1e9
    );
    println!("  proxy file: {}", path.display());
    if std::env::var_os("VOID_SKIP_FRAMECHECK").is_some() {
        return Ok(());
    }
    // Frame counts and timestamps must match exactly (no dropped/duplicated frames).
    let count = |p: &Path| -> Result<Vec<Time>> {
        let mut d = VideoDecoder::open(p, HwAccel::Software)?;
        let mut v = vec![];
        while let Some(f) = d.next_frame()? {
            v.push(f.time);
        }
        Ok(v)
    };
    let (a, b) = (count(file)?, count(&path)?);
    let fps = sv.frame_rate;
    let mismatched = a.iter().zip(&b).filter(|(x, y)| x.to_frame(fps) != y.to_frame(fps)).count();
    println!(
        "  frames: source {} proxy {}  timestamp mismatches {}  color tags {} / {} / {}",
        a.len(),
        b.len(),
        mismatched,
        pv.color.matrix,
        pv.color.range,
        pv.color.chroma_location
    );
    Ok(())
}

/// Offline mixing throughput: `copies` overlapping copies of the file's audio
/// streams on separate tracks (with gain and fades), rendered for 60 s through
/// the same `TimelineAudio` export will use.
fn bench_mix(file: &Path, copies: usize) -> Result<()> {
    use std::sync::Arc;
    let copies = copies.clamp(1, 64);
    let mut project = void_core::Project::default();
    let src = project.add_source(void_engine::probe_source(file)?);
    for _ in 0..copies {
        let ids = project.place_source(src, Time::ZERO);
        for id in ids {
            project.set_clip_gain(&[id], -3.0);
            project.set_fade(id, void_core::Edge::Start, Time::from_seconds(2.0));
            project.set_fade(id, void_core::Edge::End, Time::from_seconds(2.0));
        }
    }
    let tracks = project.tracks_of(void_core::TrackKind::Audio).count();
    let rate = 48_000;
    let mut audio = void_engine::TimelineAudio::new(Arc::new(project), rate);
    let chunk = 1024;
    let mut buf = vec![0f32; chunk * 2];
    let secs = 60.0;
    let total = (secs * rate as f64) as usize;
    let start = Instant::now();
    let (mut t, mut done, mut peak) = (Time::ZERO, 0, 0f32);
    while done < total {
        let l = audio.render(t, &mut buf);
        peak = peak.max(l.peaks[0]).max(l.peaks[1]);
        t += audio.frames_to_time(chunk);
        done += chunk;
    }
    let el = start.elapsed().as_secs_f64();
    println!(
        "  mix {tracks} audio tracks ({copies} copies), {secs:.0} s in {el:.2} s = {:.0}x realtime = {:.1}% of one core in real time (peak {:.2})",
        secs / el,
        el / secs * 100.0,
        peak
    );
    Ok(())
}
