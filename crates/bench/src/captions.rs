//! Caption benchmarks: model download, a bench project and a transcription run.

use anyhow::{Context, Result, bail};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use void_captions::{CaptionJob, JobState, Model, ModelState, Request, plan::Scope};
use void_core::file::{self, ProjectFile};
use void_core::{Edge, Project, Rational, Speed, Time, TrackKind};

/// `void-bench captions-model <id>`: download a model like the app does
/// (curl into `~/.local/share/void-editor/models`), with progress.
pub fn download(id: &str) -> Result<()> {
    let model =
        Model::parse(id).with_context(|| format!("unknown model {id} (tiny, base, small, medium, large-v3-turbo)"))?;
    if model.installed() {
        println!("{} is already at {}", model.label(), model.path().display());
        return Ok(());
    }
    println!("downloading {} ({}) from {}", model.file_name(), model.size_label(), model.url());
    let dl = void_captions::model::start_download(model);
    let t0 = Instant::now();
    while !dl.finished() {
        if let ModelState::Downloading { done, total } = dl.state() {
            print!(
                "\r  {:.0} / {:.0} MB ({:.0}%)   ",
                done as f64 / 1e6,
                total as f64 / 1e6,
                100.0 * done as f64 / total.max(1) as f64
            );
            use std::io::Write;
            std::io::stdout().flush().ok();
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    println!();
    match dl.state() {
        ModelState::Ready => println!("ready in {:.1} s: {}", t0.elapsed().as_secs_f64(), model.path().display()),
        ModelState::Failed(e) => bail!("download failed: {e}"),
        other => bail!("unexpected state {other:?}"),
    }
    Ok(())
}

/// `void-bench captions <clip> --out DIR` writes `captions.void`: the clip's
/// last audio stream (the microphone in OBS recordings; the first when there
/// is only one) on a timeline cut up the way a real edit is: a jump cut, a
/// 150 % stretch, a trimmed clip and a reversed shot, the game audio on its
/// own track and a music file's worth of other audio left out. Open it in the
/// app and generate captions from the mic track, or run `captions-run`.
pub fn project(file_path: &Path, out: &Path) -> Result<()> {
    std::fs::create_dir_all(out)?;
    let src = void_engine::probe_source(file_path)?;
    if src.audio.is_empty() {
        bail!("{} has no audio", file_path.display());
    }
    let secs = Time::from_seconds;
    let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
    let id = p.add_source(src.clone());
    let len = src.duration.as_seconds();
    // Shots of the source: (source start, length, speed, reversed).
    let shots: [(f64, f64, f64, bool); 5] = [
        (0.0, 20.0, 1.0, false),
        (24.0, 20.0, 1.0, false),
        (50.0, 20.0, 1.5, false),
        (80.0, 12.0, 1.0, true),
        (95.0, 15.0, 1.0, false),
    ];
    let mut at = 0.0;
    for (from, dur, speed, reverse) in shots {
        if from + dur > len {
            continue;
        }
        let ids = p.place_source_at(id, secs(at), 0);
        for t in &mut p.tracks {
            for c in t.clips.iter_mut().filter(|c| ids.contains(&c.id)) {
                c.source_in = secs(from);
                c.duration = secs(dur);
            }
        }
        if speed != 1.0 {
            p.set_speed(&ids, Speed::from_f64(speed));
        }
        if reverse {
            p.set_reverse(&ids, true);
        }
        let shown = p.clip(ids[0]).map_or(dur, |(_, c)| c.duration.as_seconds());
        at += shown + 1.0;
    }
    if p.tracks_of(TrackKind::Audio).next().is_none() {
        bail!("nothing placed (is the clip shorter than 20 s?)");
    }
    // A split inside the first shot: a word may straddle it.
    let first = p.tracks.iter().flat_map(|t| &t.clips).find(|c| c.start == Time::ZERO).map(|c| c.id);
    if let Some(first) = first {
        p.split(&[first], secs(9.5));
        p.trim(first, Edge::End, secs(9.5), false);
    }
    let path = out.join("captions.void");
    let mut f = ProjectFile::new(p);
    f.set_relative_paths(&path);
    file::write_atomic(&path, file::to_string(&f).as_bytes())?;
    println!(
        "wrote {} ({:.1} s, {} audio tracks)",
        path.display(),
        f.project.duration().as_seconds(),
        f.project.tracks_of(TrackKind::Audio).count()
    );
    Ok(())
}

/// `void-bench captions-run <project.void | clip> [--track A2] [--model small]
/// [--language en] [--cpu] [--out result.void] [--dump DIR]`: transcribe one audio track,
/// print the captions, speed (× realtime) and which device ran it, and
/// optionally write the project with the captions added. A media file instead
/// of a project is placed whole on a new timeline (its last audio stream's
/// track is transcribed), which times a full recording end to end. `--dump`
/// writes every stage of the job into DIR (see `void_captions::dump`).
pub fn run(
    project: &Path,
    track: Option<&str>,
    model: &str,
    language: &str,
    cpu: bool,
    out: Option<&Path>,
    dump: Option<&Path>,
) -> Result<()> {
    if let Some(dir) = dump {
        // Read by `void_captions::dump` inside the job; nothing else uses it.
        // SAFETY: set before the job's thread starts, while this is the only thread.
        unsafe { std::env::set_var("VOID_CAPTIONS_DUMP", dir) };
    }
    let is_project = project.extension().is_some_and(|e| e.eq_ignore_ascii_case("void"));
    let p = Arc::new(if is_project { file::load(project)?.project } else { whole_clip(project)? });
    let model = Model::parse(model).with_context(|| format!("unknown model {model}"))?;
    if !model.installed() {
        bail!("{} isn't downloaded: `void-bench captions-model {}`", model.label(), model.id());
    }
    let track = match track {
        Some(name) => {
            p.tracks_of(TrackKind::Audio).find(|t| t.name == name).with_context(|| format!("no audio track {name}"))?
        }
        None => p.tracks_of(TrackKind::Audio).last().context("no audio tracks")?,
    }
    .id;
    let t0 = Instant::now();
    let job = CaptionJob::start(Request {
        project: p.clone(),
        scope: Scope { track, clips: None, range: None },
        model: model.path(),
        language: language.into(),
        prefer_gpu: !cpu,
        vocabulary: Default::default(),
    });
    let mut last = -1.0;
    while !job.finished() {
        let g = job.progress.lock().clone();
        if (g.fraction - last).abs() > 0.05 {
            eprintln!(
                "  {:.0}% ({:.1} of {:.1} s, {} words, {:.1} s)",
                g.fraction * 100.0,
                g.done_seconds,
                g.total_seconds,
                g.words,
                t0.elapsed().as_secs_f64()
            );
            last = g.fraction;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let wall = t0.elapsed().as_secs_f64();
    let g = job.progress.lock().clone();
    if let JobState::Failed(e) = &g.state {
        bail!("{e}");
    }
    let items = job.take_result().unwrap_or_default();
    // Start and end, not start and duration: both on whole frames, so rounding
    // each on its own could show two touching captions as overlapping.
    for i in &items {
        let (start, end) = (i.start.as_seconds(), (i.start + i.duration).as_seconds());
        println!("{start:9.3} {end:9.3} s  {}", i.text.replace('\n', " / "));
    }
    println!(
        "{} captions from {:.1} s of audio in {:.1} s ({:.1}x realtime) on the {}, model {}",
        items.len(),
        g.total_seconds,
        wall,
        g.total_seconds / wall.max(1e-3),
        if g.gpu == Some(true) { "GPU (Vulkan)" } else { "CPU" },
        model.id()
    );
    if let Some(out) = out {
        let mut q = (*p).clone();
        let style = TextStyleDefaults::style(&q);
        q.add_caption_set(&items, &style, void_core::Transform { y: 0.32, ..void_core::Transform::IDENTITY });
        let mut f = ProjectFile::new(q);
        f.set_relative_paths(out);
        file::write_atomic(out, file::to_string(&f).as_bytes())?;
        println!("wrote {}", out.display());
    }
    Ok(())
}

/// A project holding all of `clip` at 0 on a 60 fps 1080p timeline.
fn whole_clip(clip: &Path) -> Result<Project> {
    let src = void_engine::probe_source(clip)?;
    if src.audio.is_empty() {
        bail!("{} has no audio", clip.display());
    }
    let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
    let id = p.add_source(src);
    p.place_source_at(id, Time::ZERO, 0);
    Ok(p)
}

/// The bench's stand-in for the app's default caption style.
struct TextStyleDefaults;

impl TextStyleDefaults {
    fn style(p: &Project) -> void_core::TextStyle {
        void_core::TextStyle { size: (p.height as f32 * 0.055).round(), bold: true, ..Default::default() }
    }
}
