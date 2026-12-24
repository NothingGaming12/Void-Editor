//! `void-bench project`: project file save/load timing, round-trip equality,
//! and "a loaded project exports identically to the saved one".
//!
//! ```text
//! void-bench project <dual-audio clip> <cbr clip> [--long] [--out DIR] [--software]
//! void-bench project-writeloop <file.void>   rewrite the file atomically forever (kill -9 tests)
//! void-bench project-check <file.void>       parse and summarise; exit code 1 if unreadable
//! ```

use crate::export::{ExportOpts, build_project};
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};
use void_core::file::{self, ExportPrefs, ViewState};
use void_core::{Project, ProjectFile, Time};
use void_engine::export::{self, Codec, ExportSettings, Framing, Phase, Preset};

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn stats(v: &mut [f64]) -> String {
    v.sort_by(f64::total_cmp);
    format!("median {:.2} ms, max {:.2} ms", v[v.len() / 2], v[v.len() - 1])
}

pub fn run(files: &[PathBuf], o: &ExportOpts) -> Result<()> {
    let dir = o.out.clone().unwrap_or_else(|| std::env::temp_dir().join("void-project-bench"));
    std::fs::create_dir_all(&dir)?;
    let mut project = build_project(files, o.long, false)?;
    project.in_point = Some(Time::from_seconds(10.0));
    project.out_point = Some(Time::from_seconds(14.0));
    let clips: usize = project.tracks.iter().map(|t| t.clips.len()).sum();
    println!(
        "== project: {} clips on {} tracks, {} sources, timeline {:.1} s",
        clips,
        project.tracks.len(),
        project.sources.len(),
        project.duration().as_seconds()
    );
    let path = dir.join(if o.long { "long.void" } else { "short.void" });
    let mut f = ProjectFile::new(project.clone());
    f.view = ViewState { playhead: Time::from_seconds(61.5), px_per_sec: 12.0, scroll: 40.0, scroll_y: 0.0 };
    f.export = Some(ExportPrefs { path: dir.join("out.mp4").display().to_string(), ..Default::default() });
    f.proxy_resolution = Some("720p".into());

    // Save: serialize + atomic write (temp, fsync, rename, fsync dir).
    let (mut ser, mut write) = (vec![], vec![]);
    let mut size = 0;
    for _ in 0..20 {
        let t = Instant::now();
        let mut g = f.clone();
        g.set_relative_paths(&path);
        let text = file::to_string(&g);
        ser.push(ms(t.elapsed()));
        let t = Instant::now();
        file::write_atomic(&path, text.as_bytes())?;
        write.push(ms(t.elapsed()));
        size = text.len();
    }
    println!(
        "  save: serialize {} · atomic write {} · file {:.0} KB",
        stats(&mut ser),
        stats(&mut write),
        size as f64 / 1024.0
    );

    // Load: read + parse (+ migrate), then find media (fingerprints).
    let (mut parse, mut resolve) = (vec![], vec![]);
    let mut loaded = None;
    for i in 0..20 {
        let t = Instant::now();
        let mut g = file::load(&path)?;
        parse.push(ms(t.elapsed()));
        let t = Instant::now();
        let (issues, _) = void_engine::media_link::resolve_media(&mut g, Some(&path));
        let d = ms(t.elapsed());
        if i == 0 {
            // The memo was filled at import; time the real reads too.
            let t = Instant::now();
            for s in &g.project.sources {
                void_core::Fingerprint::of(&s.path)?;
            }
            println!(
                "  load: fingerprinting {} sources from disk (no memo, page cache warm) {:.2} ms",
                g.project.sources.len(),
                ms(t.elapsed())
            );
        }
        resolve.push(d);
        if !issues.is_empty() {
            bail!("media not found: {issues:?}");
        }
        loaded = Some(g);
    }
    println!("  load: read + parse {} · media check (memoized) {}", stats(&mut parse), stats(&mut resolve));
    let loaded = loaded.unwrap();
    let mut expect = f.clone();
    expect.set_relative_paths(&path);
    if loaded != expect {
        bail!("loaded project differs from the saved one");
    }
    println!("  round trip: loaded == saved (project, {} clips, view, export settings, proxy resolution)", clips);

    // Export the in/out range (crosses a cut) from both and compare.
    let codec = if o.software { "x264" } else { "VAAPI H.264" };
    let a = export_range(&project, &dir.join("from-original.mp4"), o.software)?;
    let b = export_range(&loaded.project, &dir.join("from-loaded.mp4"), o.software)?;
    let (ha, hb) = (framemd5(&a)?, framemd5(&b)?);
    let same_bytes = std::fs::read(&a)? == std::fs::read(&b)?;
    let differ = ha.iter().zip(&hb).filter(|(x, y)| x != y).count();
    let video = |h: &[String]| h.iter().filter(|l| l.starts_with("0,")).count();
    println!(
        "  export ({codec}, in/out 10–14 s): {} vs {} video frames ({} vs {} hashed packets incl. audio), {} hashes differ, files byte-identical: {}",
        video(&ha),
        video(&hb),
        ha.len(),
        hb.len(),
        differ + ha.len().abs_diff(hb.len()),
        same_bytes
    );
    if ha != hb {
        if o.software {
            // Same raw input encoded twice by libx264 (VBV + frame threads) also
            // differs, so this run can't show identity; VAAPI output is deterministic.
            println!("  note: libx264 is nondeterministic here; use the VAAPI run for the identity check");
        } else {
            bail!("exports differ");
        }
    }
    Ok(())
}

fn export_range(project: &Project, out: &Path, software: bool) -> Result<PathBuf> {
    let _ = std::fs::remove_file(out);
    let settings = ExportSettings {
        path: out.to_path_buf(),
        preset: Preset::YOUTUBE_1080P60,
        codec: Codec::H264,
        bitrate_kbps: 24000,
        range: project.marked_range(),
        separate_audio: false,
        framing: Framing::Crop { offset: 0.0 },
        software_fallback: true,
        force_software: software,
        ..Default::default()
    };
    let job = export::start_export(Arc::new(project.clone()), settings, || {});
    while !job.finished() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let phase = job.progress.lock().phase.clone();
    if phase != Phase::Done {
        bail!("export failed: {phase:?}");
    }
    Ok(out.to_path_buf())
}

/// Per-frame MD5 of the decoded video and audio packets (`ffmpeg -f framemd5`).
fn framemd5(path: &Path) -> Result<Vec<String>> {
    let out = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path).args(["-f", "framemd5", "-"]).output()?;
    if !out.status.success() {
        bail!("ffmpeg framemd5 failed");
    }
    Ok(String::from_utf8_lossy(&out.stdout).lines().filter(|l| !l.starts_with('#')).map(str::to_owned).collect())
}

/// Rewrite `path` atomically in a loop (changing the playhead each time) so
/// a test script can `kill -9` this process mid-write.
pub fn write_loop(path: &Path) -> Result<()> {
    let mut f = file::load(path).context("loading the project to rewrite")?;
    for n in 0u64.. {
        f.view.playhead = Time(n as i64);
        file::write_atomic(path, file::to_string(&f).as_bytes())?;
        if n % 50 == 0 {
            eprintln!("writes: {n}");
        }
    }
    Ok(())
}

/// Parse a project file and print a one-line summary.
pub fn check(path: &Path) -> Result<()> {
    let t = Instant::now();
    let f = file::load(path).with_context(|| format!("{} is not readable", path.display()))?;
    let clips: usize = f.project.tracks.iter().map(|t| t.clips.len()).sum();
    println!(
        "ok: version {}, {} clips, {} sources, in {:?} out {:?}, playhead {}, autosave of {:?}, parsed in {:.1} ms",
        f.version,
        clips,
        f.project.sources.len(),
        f.project.in_point,
        f.project.out_point,
        f.view.playhead.0,
        f.autosave.as_ref().map(|a| a.project_path.clone()),
        ms(t.elapsed())
    );
    Ok(())
}

/// Write `layers1.void` … `layersN.void`: V1 = the first clip full frame;
/// V2, V3, … = the next clips scaled down in different corners (picture in
/// picture), all 30 s from 10 s into each source. For layer benchmarks:
/// `void-editor layers3.void --bench-play 25`.
pub fn layers(files: &[PathBuf], max: usize, out: &Path) -> Result<()> {
    std::fs::create_dir_all(out)?;
    let corners = [(0.0, 0.0, 1.0), (0.27, -0.25, 0.42), (-0.3, 0.27, 0.36), (0.3, 0.3, 0.3)];
    let sources: Vec<_> = files.iter().map(|f| void_engine::probe_source(f)).collect::<Result<_>>()?;
    for n in 1..=max.min(corners.len()).min(sources.len()) {
        let mut p = Project::new(void_core::Rational::new(60, 1), 1920, 1080);
        for (i, src) in sources.iter().take(n).enumerate() {
            let id = p.add_source(src.clone());
            if i > 0 {
                p.add_track(void_core::TrackKind::Video);
            }
            let ids = p.place_source_at(id, Time::ZERO, i);
            let (x, y, scale) = corners[i];
            for t in &mut p.tracks {
                for c in t.clips.iter_mut().filter(|c| ids.contains(&c.id)) {
                    c.source_in = Time::from_seconds(10.0);
                    c.duration = Time::from_seconds(30.0);
                }
            }
            p.set_transform(ids[0], void_core::Transform { x, y, scale, opacity: 1.0 });
        }
        let path = out.join(format!("layers{n}.void"));
        let mut f = ProjectFile::new(p);
        f.set_relative_paths(&path);
        file::write_atomic(&path, file::to_string(&f).as_bytes())?;
        println!("wrote {} ({} video layers)", path.display(), n);
    }
    Ok(())
}

/// The part of a clip of `duration` seconds the generators use: up to 60 s
/// from its 10 s mark, or all of a clip too short for that.
fn footage_window(duration: f64) -> (f64, f64) {
    let from = if duration >= 11.0 { 10.0 } else { 0.0 };
    (from, (duration - from).clamp(0.1, 60.0))
}

/// Text benches from one footage file (60 s from its 10 s mark on V1):
/// `text-few.void` has five styled captions with fades on V2 (outline,
/// shadow, box, big and small, left/centre/right); `text-many.void` has a
/// new caption every 0.5 s, each lasting 1 s, alternating between V2 and V3
/// (120 captions), so every half second a picture has to be ready. For
/// `void-editor text-many.void --bench-play 40` and `export-project`.
pub fn text(file: &Path, out: &Path) -> Result<()> {
    use void_core::{TextAlign, TextClip};
    std::fs::create_dir_all(out)?;
    let src = void_engine::probe_source(file)?;
    let secs = |s: f64| Time::from_seconds(s);
    let (from, length) = footage_window(src.duration.as_seconds());
    let base = |p: &mut Project| {
        let id = p.add_source(src.clone());
        let ids = p.place_source(id, Time::ZERO);
        for t in &mut p.tracks {
            for c in t.clips.iter_mut().filter(|c| ids.contains(&c.id)) {
                c.source_in = secs(from);
                c.duration = secs(length);
            }
        }
    };
    let write = |p: Project, name: &str| -> Result<()> {
        let path = out.join(format!("{name}.void"));
        let mut f = ProjectFile::new(p);
        f.set_relative_paths(&path);
        file::write_atomic(&path, file::to_string(&f).as_bytes())?;
        println!("wrote {} ({:.1} s)", path.display(), f.project.duration().as_seconds());
        Ok(())
    };

    let mut p = Project::new(void_core::Rational::new(60, 1), 1920, 1080);
    base(&mut p);
    let styles: [(&str, f32, TextAlign, f32); 5] = [
        ("Void Editor", 110.0, TextAlign::Center, 0.0),
        ("Subscribe for more clips!", 64.0, TextAlign::Left, 0.35),
        ("Round 2\nFIGHT", 140.0, TextAlign::Center, -0.2),
        ("a small caption sitting in the lower third of the picture", 44.0, TextAlign::Right, 0.4),
        ("GG ✓", 220.0, TextAlign::Center, 0.0),
    ];
    for (i, (text, size, align, y)) in styles.iter().enumerate() {
        let mut t = TextClip::new(*text);
        t.style.size = *size;
        t.style.align = *align;
        t.style.shadow_distance = if i % 2 == 0 { 8.0 } else { 0.0 };
        t.style.box_color[3] = if i % 3 == 1 { 190 } else { 0 };
        t.style.color = [[255, 255, 255, 255], [255, 220, 90, 255], [255, 90, 90, 255]][i % 3];
        let id = p.add_text(t, secs(2.0 + 10.0 * i as f64), secs(5.0), 1);
        p.set_transform(id, void_core::Transform { x: 0.0, y: *y, scale: 1.0, opacity: 1.0 });
        p.set_fade(id, void_core::Edge::Start, secs(0.5));
        p.set_fade(id, void_core::Edge::End, secs(0.5));
    }
    write(p, "text-few")?;

    let mut p = Project::new(void_core::Rational::new(60, 1), 1920, 1080);
    base(&mut p);
    p.add_track(void_core::TrackKind::Video);
    for i in 0..((length * 2.0) as usize).saturating_sub(2) {
        let mut t = TextClip::new(format!("Caption number {i}: the quick brown fox"));
        t.style.size = 56.0 + (i % 5) as f32 * 8.0;
        t.style.box_color[3] = if i % 2 == 0 { 170 } else { 0 };
        t.style.shadow_distance = 4.0;
        let id = p.add_text(t, secs(i as f64 * 0.5), secs(1.0), 1 + i % 2);
        p.set_transform(id, void_core::Transform { x: 0.0, y: 0.3, scale: 1.0, opacity: 1.0 });
        p.set_fade(id, void_core::Edge::Start, secs(0.1));
    }
    write(p, "text-many")?;

    // Text styles: `text-anim.void` has a text clip every 1.5 s cycling through
    // the animation presets (In and Out); `caption-styles.void` a generated-style
    // caption set of 58 captions (1 s each, four spoken words apiece, Karaoke)
    // and `caption-many.void` 100 captions of 0.55 s (Shorts pop: pop in, a
    // highlighted word, fade) so every half second a different picture is needed.
    use void_core::{AnimKind, BuiltinCaptionStyle, CaptionItem, CaptionStyle, CaptionWord, TextAnim};
    let mut p = Project::new(void_core::Rational::new(60, 1), 1920, 1080);
    base(&mut p);
    let kinds = [
        AnimKind::Pop,
        AnimKind::SlideLeft,
        AnimKind::Typewriter,
        AnimKind::BlurIn,
        AnimKind::SlideUp,
        AnimKind::Fade,
        AnimKind::SlideRight,
        AnimKind::SlideDown,
    ];
    for i in 0..((length / 1.5) as usize).saturating_sub(1).max(1) {
        let mut t = TextClip::new(format!("Animated text number {i}"));
        t.style.size = 90.0;
        t.style.bold = true;
        t.anim_in = TextAnim { kind: kinds[i % kinds.len()], seconds: 0.4, ..TextAnim::NONE };
        t.anim_out = TextAnim { kind: kinds[(i + 3) % kinds.len()], seconds: 0.4, ..TextAnim::NONE };
        let id = p.add_text(t, secs(i as f64 * 1.5), secs(1.5), 1);
        p.set_transform(id, void_core::Transform { x: 0.0, y: 0.25, scale: 1.0, opacity: 1.0 });
    }
    write(p, "text-anim")?;

    let words = ["so", "today", "we", "edit", "faster", "than", "ever", "before"];
    let captions = |n: usize, each: f64, step: usize| -> Vec<CaptionItem> {
        (0..n)
            .map(|i| {
                let ws: Vec<&str> = (0..step).map(|k| words[(i + k) % words.len()]).collect();
                let text = ws.join(" ");
                let mut at = 0;
                let timed = ws
                    .iter()
                    .enumerate()
                    .map(|(k, w)| {
                        let from = at as u32;
                        at += w.len() + 1;
                        let a = each * k as f64 / step as f64;
                        CaptionWord {
                            from,
                            to: from + w.len() as u32,
                            start: secs(a),
                            end: secs(a + each / step as f64),
                        }
                    })
                    .collect();
                CaptionItem { start: secs(i as f64 * each), duration: secs(each), text, words: timed }
            })
            .collect()
    };
    for (name, n, each, which) in [
        ("caption-styles", 58usize, 1.0f64, BuiltinCaptionStyle::Karaoke),
        ("caption-many", 100, 0.55, BuiltinCaptionStyle::ShortsPop),
        // The same captions as plain phrases (no word timing, Default style):
        // what the previous build draws, for before-and-after runs.
        ("caption-many-plain", 100, 0.55, BuiltinCaptionStyle::Default),
    ] {
        let mut p = Project::new(void_core::Rational::new(60, 1), 1920, 1080);
        base(&mut p);
        let style = CaptionStyle::builtin(which, [1920, 1080]);
        let mut items = captions(n, each, 4);
        if which == BuiltinCaptionStyle::Default {
            items.iter_mut().for_each(|i| i.words.clear());
        }
        if let Some((set, _)) =
            p.add_caption_set(&items, &style.style_for(1080), style.transform(void_core::Transform::IDENTITY))
        {
            p.apply_caption_style(set, &style);
        }
        write(p, name)?;
    }

    // The 1.1 text effects: `text-fx.void` has a title every 1.5 s going
    // through the new In / Out presets and the emphases, `text-fx-tall.void`
    // the same at 1080x1920, `caption-words.void` boxed karaoke captions whose
    // words appear as spoken.
    use void_core::{LoopKind, TextLoop};
    let new = [AnimKind::Bounce, AnimKind::Scale, AnimKind::Words, AnimKind::Glitch, AnimKind::Typewriter];
    for (name, w, h) in [("text-fx", 1920, 1080), ("text-fx-tall", 1080, 1920)] {
        let mut p = Project::new(void_core::Rational::new(60, 1), w, h);
        base(&mut p);
        for i in 0..((length / 1.5) as usize).saturating_sub(1).max(1) {
            let mut t = TextClip::new(format!("Look at this title {i}"));
            t.style.size = 110.0;
            t.style.bold = true;
            t.style.box_color[3] = if i % 2 == 1 { 190 } else { 0 };
            t.anim_in = TextAnim::new(new[i % new.len()]);
            t.anim_out = TextAnim::new(new[(i + 1) % new.len()]);
            t.emphasis = TextLoop::new(LoopKind::ALL[i % LoopKind::ALL.len()]);
            p.add_text(t, secs(i as f64 * 1.5), secs(1.5), 1);
        }
        write(p, name)?;
    }
    let mut p = Project::new(void_core::Rational::new(60, 1), 1920, 1080);
    base(&mut p);
    let mut style = CaptionStyle::builtin(BuiltinCaptionStyle::Karaoke, [1920, 1080]);
    style.style.word_reveal = true;
    style.style.box_color = [0, 0, 0, 190];
    let place = style.transform(void_core::Transform::IDENTITY);
    if let Some((set, _)) = p.add_caption_set(&captions(58, 1.0, 4), &style.style_for(1080), place) {
        p.apply_caption_style(set, &style);
    }
    write(p, "caption-words")
}

/// Speed benches: `speed-<pct>.void` with one 20 s clip of `file` (from its
/// 10 s mark) at each speed, plus `speed-mixed.void`: 6 s source stretches
/// at 100, 50, 200, 400, 150 (pitch resampled), 25 and 300 %, back to back.
pub fn speed(file: &Path, out: &Path) -> Result<()> {
    std::fs::create_dir_all(out)?;
    let src = void_engine::probe_source(file)?;
    let write = |p: Project, name: &str| -> Result<()> {
        let path = out.join(format!("{name}.void"));
        let mut f = ProjectFile::new(p);
        f.set_relative_paths(&path);
        file::write_atomic(&path, file::to_string(&f).as_bytes())?;
        println!("wrote {} ({:.1} s)", path.display(), f.project.duration().as_seconds());
        Ok(())
    };
    // Place `src` at `at` with `source_in`, covering `span` of source at `speed`.
    let place = |p: &mut Project, id, at: Time, source_in: f64, span: f64, speed: f64, keep: bool| {
        let ids = p.place_source(id, at);
        for t in &mut p.tracks {
            for c in t.clips.iter_mut().filter(|c| ids.contains(&c.id)) {
                c.source_in = Time::from_seconds(source_in);
                c.duration = Time::from_seconds(span);
            }
        }
        assert!(p.set_speed(&ids, void_core::Speed::from_f64(speed)) || speed == 1.0);
        p.set_keep_pitch(&ids, keep);
        p.duration()
    };
    let (from, _) = footage_window(src.duration.as_seconds());
    let room = (src.duration.as_seconds() - from).max(0.1);
    for speed in [0.25_f64, 0.5, 1.5, 2.0, 3.0, 4.0] {
        let mut p = Project::new(void_core::Rational::new(60, 1), 1920, 1080);
        let id = p.add_source(src.clone());
        place(&mut p, id, Time::ZERO, from, (20.0 * speed).min(room), speed, true);
        write(p, &format!("speed-{:.0}", speed * 100.0))?;
    }
    let mut p = Project::new(void_core::Rational::new(60, 1), 1920, 1080);
    let id = p.add_source(src.clone());
    let mut at = Time::ZERO;
    for (i, (speed, keep)) in
        [(1.0, true), (0.5, true), (2.0, true), (4.0, true), (1.5, false), (0.25, true), (3.0, true)].iter().enumerate()
    {
        let from = from + (i as f64 * 6.0) % (room - 6.0).max(1.0);
        at = place(&mut p, id, at, from, 6.0_f64.min(src.duration.as_seconds() - from), *speed, *keep);
    }
    write(p, "speed-mixed")
}

/// Speed-ramp benchmark projects: `void-bench ramps <clip> --out DIR`
/// writes, for 60 and 120 fps timelines, `ramps-plain-<fps>.void` (10 shots
/// of 6 s of the clip back to back), `ramps-many-<fps>.void` (the same shots
/// with two ramps of every preset, one per shot) and
/// `ramps-pieces-<fps>.void`: the same pieces with the ramp grouping removed
/// and saved as version 15, so the previous build plays exactly the same cuts
/// and speeds (as plain clips) for a before/after comparison.
pub fn ramps(file: &Path, out: &Path) -> Result<()> {
    use void_core::{RampParams, RampPreset, Speed, ramp_window};
    std::fs::create_dir_all(out)?;
    let src = void_engine::probe_source(file)?;
    let write = |f: ProjectFile, name: &str, version: Option<u32>| -> Result<()> {
        let path = out.join(format!("{name}.void"));
        let mut text = file::to_string(&f);
        if let Some(v) = version {
            text = text.replacen(&format!("version: {}", file::VERSION), &format!("version: {v}"), 1);
        }
        file::write_atomic(&path, text.as_bytes())?;
        println!(
            "wrote {} ({:.1} s, {} ramps)",
            path.display(),
            f.project.duration().as_seconds(),
            f.project.ramps.len()
        );
        Ok(())
    };
    let presets = [
        (RampPreset::SlowDip, 0.3),
        (RampPreset::SpeedUp, 3.0),
        (RampPreset::EaseIn, 0.3),
        (RampPreset::EaseOut, 0.4),
        (RampPreset::HitSlow, 0.2),
        (RampPreset::SlowDip, 0.5),
        (RampPreset::SpeedUp, 2.0),
        (RampPreset::EaseIn, 0.5),
        (RampPreset::EaseOut, 0.25),
        (RampPreset::HitSlow, 0.3),
    ];
    let room = (src.duration.as_seconds() - 8.0).max(6.0);
    for fps in [60i64, 120] {
        let mut p = Project::new(void_core::Rational::new(fps, 1), 1920, 1080);
        let id = p.add_source(src.clone());
        let mut shots = vec![];
        let mut at = Time::ZERO;
        for i in 0..presets.len() {
            let ids = p.place_source(id, at);
            let from = 2.0 + (i as f64 * 7.0) % (room - 6.0).max(1.0);
            for t in &mut p.tracks {
                for c in t.clips.iter_mut().filter(|c| ids.contains(&c.id)) {
                    c.source_in = Time::from_seconds(from);
                    c.duration = Time::from_seconds(6.0);
                }
            }
            shots.push(ids[0]);
            at = p.duration();
        }
        let mut path = out.join(format!("ramps-plain-{fps}.void"));
        let mut f = ProjectFile::new(p.clone());
        f.set_relative_paths(&path);
        write(f, &format!("ramps-plain-{fps}"), None)?;
        let frame = Time::from_frame(1, p.frame_rate);
        for (&shot, (preset, target)) in shots.iter().zip(presets) {
            let clip = p.clip(shot).unwrap().1.clone();
            let mid = clip.start + Time(clip.duration.0 / 2);
            let (a, lo, hi) = ramp_window(&clip, preset, mid, None, frame);
            let params = RampParams { target: Speed::from_f64(target), ..RampParams::preset(preset) };
            if let Err(e) = p.add_ramp(shot, params, a, lo, hi) {
                bail!("{preset:?} on shot {shot}: {}", e.message());
            }
        }
        path = out.join(format!("ramps-many-{fps}.void"));
        let mut f = ProjectFile::new(p.clone());
        f.set_relative_paths(&path);
        write(f, &format!("ramps-many-{fps}"), None)?;
        let mut flat = p.clone();
        flat.ramps.clear();
        for t in &mut flat.tracks {
            for c in &mut t.clips {
                c.ramp = None;
            }
        }
        path = out.join(format!("ramps-pieces-{fps}.void"));
        let mut f = ProjectFile::new(flat);
        f.set_relative_paths(&path);
        write(f, &format!("ramps-pieces-{fps}"), Some(15))?;
    }
    Ok(())
}

/// Export a saved project (whole timeline, project size and rate) and report
/// the speed: `void-bench export-project file.void --out out.mp4`.
pub fn export_project(path: &Path, out: &Path, o: &crate::export::ExportOpts) -> Result<()> {
    let p = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("void")) {
        let mut f = file::load(path)?;
        let (issues, _) = void_engine::media_link::resolve_media(&mut f, Some(path));
        if !issues.is_empty() {
            bail!("media missing: {issues:?}");
        }
        f.project
    } else {
        // A clip: the whole of it, in a project of its own size and rate.
        let src = void_engine::probe_source(path)?;
        let v = src.video.clone().context("no video in this file")?;
        let mut p = Project::new(v.frame_rate, v.width, v.height);
        let id = p.add_source(src);
        p.append_source(id);
        p
    };
    let codec = Codec::parse(o.codec.as_deref().unwrap_or("h264"));
    let fps = (p.frame_rate.num as f64 / p.frame_rate.den as f64).round() as i64;
    let preset = Preset::matching(p.width, p.height, fps);
    let _ = std::fs::remove_file(out);
    let settings = ExportSettings {
        path: out.to_path_buf(),
        preset,
        codec,
        bitrate_kbps: o.kbps.unwrap_or_else(|| preset.default_kbps(codec)),
        range: None,
        separate_audio: false,
        framing: Framing::Fit,
        software_fallback: true,
        force_software: o.software,
        rate_mode: if o.cbr { void_engine::export::RateMode::Cbr } else { Default::default() },
        ..Default::default()
    };
    let layers = p.tracks_of(void_core::TrackKind::Video).filter(|t| !t.clips.is_empty()).count();
    let started = Instant::now();
    let job = export::start_export(Arc::new(p.clone()), settings, || {});
    while !job.finished() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let pr = job.progress.lock().clone();
    let secs = started.elapsed().as_secs_f64();
    println!(
        "  {} video layer(s): {:?} in {secs:.1} s = {:.2}x realtime, {} frames, encoder {}",
        layers,
        pr.phase,
        p.duration().as_seconds() / secs,
        pr.frames_done,
        pr.encoder
    );
    if pr.phase != Phase::Done {
        bail!("export failed");
    }
    Ok(())
}

/// Write zoom benchmark projects into `out`: `zoom-few.void` (one 60 s clip
/// with six 5 s zoom blocks of different amounts, focus points and eases),
/// `zoom-many.void` (a 1.5 s block every 2 s, 29 in all, so the picture is
/// zoomed or easing nearly all the time) and `zoom-text.void` (the same as
/// few, with captions over it that zoom along), `zoom-path.void` (camera
/// follow: six 8 s blocks with a recorded, jittery hand-held path each, the
/// camera moving all the time) and `zoom-glide.void` (the same blocks as
/// start-to-end glides). For
/// `void-editor zoom-few.void --bench-play 40` and `export-project`.
pub fn zoom(file: &Path, out: &Path) -> Result<()> {
    use void_core::{TextClip, ZoomBlock};
    std::fs::create_dir_all(out)?;
    let src = void_engine::probe_source(file)?;
    let secs = |s: f64| Time::from_seconds(s);
    let (from, length) = footage_window(src.duration.as_seconds());
    let base = || {
        let mut p = Project::new(void_core::Rational::new(60, 1), 1920, 1080);
        let id = p.add_source(src.clone());
        let ids = p.place_source(id, Time::ZERO);
        for t in &mut p.tracks {
            for c in t.clips.iter_mut().filter(|c| ids.contains(&c.id)) {
                c.source_in = secs(from);
                c.duration = secs(length);
            }
        }
        p
    };
    let write = |p: Project, name: &str| -> Result<()> {
        let path = out.join(format!("{name}.void"));
        let mut f = ProjectFile::new(p);
        f.set_relative_paths(&path);
        file::write_atomic(&path, file::to_string(&f).as_bytes())?;
        println!(
            "wrote {} ({:.1} s, {} zoom blocks)",
            path.display(),
            f.project.duration().as_seconds(),
            f.project.zooms.len()
        );
        Ok(())
    };
    let set = |p: &mut Project, at: f64, len: f64, amount: f32, focus: [f32; 2], ease: f64| {
        if let Some(id) = p.add_zoom(secs(at), secs(len)) {
            let z = ZoomBlock {
                amount,
                focus,
                ease_in: secs(ease),
                ease_out: secs(ease),
                ..p.zoom(id).expect("just added").clone()
            };
            p.set_zoom(id, &z);
        }
    };
    let few = |p: &mut Project| {
        let blocks: [(f32, [f32; 2], f64); 6] = [
            (1.5, [0.5, 0.5], 0.5),
            (2.0, [0.25, 0.3], 0.5),
            (3.0, [0.8, 0.7], 1.0),
            (4.0, [0.5, 0.2], 0.75),
            (2.0, [1.0, 1.0], 0.25),
            (2.5, [0.1, 0.9], 1.0),
        ];
        for (i, (amount, focus, ease)) in blocks.into_iter().enumerate() {
            set(p, 2.0 + 9.0 * i as f64, 5.0, amount, focus, ease);
        }
    };

    let mut p = base();
    few(&mut p);
    write(p, "zoom-few")?;

    let mut p = base();
    for i in 0..((length - 2.0) / 2.0) as usize {
        let focus = [0.2 + 0.6 * ((i * 37 % 10) as f32 / 10.0), 0.2 + 0.6 * ((i * 53 % 10) as f32 / 10.0)];
        set(&mut p, 2.0 * i as f64, 1.5, 1.5 + (i % 6) as f32 * 0.5, focus, 0.4);
    }
    write(p, "zoom-many")?;

    let mut p = base();
    few(&mut p);
    for (i, text) in ["Void Editor", "Zoom with captions", "GG"].into_iter().enumerate() {
        let mut t = TextClip::new(text);
        t.style.size = 120.0;
        t.style.shadow_distance = 6.0;
        let id = p.add_text(t, secs(1.0 + 17.0 * i as f64), secs(14.0), 1);
        p.set_transform(id, void_core::Transform { x: 0.0, y: 0.3, scale: 1.0, opacity: 1.0 });
    }
    write(p, "zoom-text")?;

    // Camera follow: six 8 s blocks with a recorded path each (a wandering,
    // jittery hand-held track recorded through `Recorder` at 60 fps, as the
    // app records), varied smoothing, nudge and movement scale; then the
    // same blocks as glides.
    let path_blocks = |p: &mut Project, glide: bool| {
        let fps = p.frame_rate;
        for i in 0..6 {
            let Some(id) = p.add_zoom(secs(1.0 + 9.5 * i as f64), secs(8.0)) else { continue };
            let mut z = p.zoom(id).expect("just added").clone();
            z.amount = 1.5 + 0.5 * (i % 4) as f32;
            if glide {
                let a = i as f32 / 6.0;
                z.motion = Some(void_core::FocusMotion::Glide { from: [0.2 + 0.1 * a, 0.3], to: [0.8 - 0.1 * a, 0.7] });
            } else {
                let mut rec = void_core::Recorder::new((z.start, z.end()), fps);
                let mut n = 0i64;
                let mut seed = 0x9e37_79b9u32.wrapping_mul(i as u32 + 1);
                while Time::from_frame(n, fps) < z.duration {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    let jitter = (seed >> 16) as f32 / 65_536.0 - 0.5;
                    let s = n as f32 / 60.0;
                    let f = [
                        0.5 + 0.3 * (s * (0.7 + 0.2 * i as f32)).sin() + 0.01 * jitter,
                        0.5 + 0.2 * (s * 1.3).cos() - 0.008 * jitter,
                    ];
                    rec.sample(z.start + Time::from_frame(n, fps), f);
                    n += 1;
                }
                z.apply_take((z.start, z.end()), rec.samples(), fps);
                if let Some(void_core::FocusMotion::Path(path)) = &mut z.motion {
                    path.smoothing = [0.0, 0.2, 0.35, 0.5, 0.8, 1.0][i];
                    path.offset = [0.02 * (i % 3) as f32, -0.01 * (i % 2) as f32];
                    path.scale = [1.0, 0.8, 1.2, 1.0, 0.5, 1.5][i];
                }
            }
            p.set_zoom(id, &z);
        }
    };
    let mut p = base();
    path_blocks(&mut p, false);
    // What sampling the camera costs per frame (the preview does it once per
    // UI frame, the export once per output frame).
    let frames = (length * 60.0) as i64;
    let started = std::time::Instant::now();
    let mut moving = 0;
    for n in 0..frames {
        moving += p.zoom_view_at(Time::from_frame(n, p.frame_rate)).is_some() as usize;
    }
    let per = started.elapsed().as_secs_f64() / frames as f64;
    let points: usize = p
        .zooms
        .iter()
        .map(|z| match &z.motion {
            Some(void_core::FocusMotion::Path(path)) => path.points.len(),
            _ => 0,
        })
        .sum();
    println!(
        "camera paths: {points} points in {} blocks; zoom_view_at {:.2} µs per frame ({moving} of {frames} frames zoomed)",
        p.zooms.len(),
        per * 1e6
    );
    write(p, "zoom-path")?;
    let mut p = base();
    path_blocks(&mut p, true);
    write(p, "zoom-glide")
}

/// Write effect benchmark projects into `out`: `blur-few.void` (one 60 s clip
/// with five blur blocks: Gaussian and mosaic, rectangles and ellipses, one
/// with two regions), `blur-black.void` (blur-heavy with black boxes), `blur-heavy.void` (blocks back to back for the whole
/// clip, each with six large regions at full strength, Gaussian and mosaic
/// alternating, so the picture is blurred all the time), `key.void` (the
/// clip with a second copy chroma-keyed over it, half size) and `key-blur.void`
/// (both at once) and `blur-stack.void` (blur-heavy plus two more sub-lanes
/// of overlapping blocks, so three blocks and nine regions are active at all
/// times, with a caption on V2 throughout: the first two lanes leave the
/// text sharp, the third blurs it too), `look.void` (vignette and the widest
/// glow on the clip), `shake.void` (1.5 s shake blocks every 2 s) and
/// `look-shake.void` (key.void with vignette and glow on both layers, the
/// shakes and a caption on top). For
/// `void-editor blur-heavy.void --bench-play 25`, `--bench-scrub` and
/// `export-project`.
pub fn effects(file: &Path, out: &Path) -> Result<()> {
    use void_core::{BlurKind, BlurRegion, BlurShape, ChromaKey};
    std::fs::create_dir_all(out)?;
    let src = void_engine::probe_source(file)?;
    let secs = |s: f64| Time::from_seconds(s);
    let (from, length) = footage_window(src.duration.as_seconds());
    let base = || {
        let mut p = Project::new(void_core::Rational::new(60, 1), 1920, 1080);
        let id = p.add_source(src.clone());
        let ids = p.place_source(id, Time::ZERO);
        for t in &mut p.tracks {
            for c in t.clips.iter_mut().filter(|c| ids.contains(&c.id)) {
                c.source_in = secs(from);
                c.duration = secs(length);
            }
        }
        (p, id)
    };
    let write = |p: Project, name: &str| -> Result<()> {
        let path = out.join(format!("{name}.void"));
        let mut f = ProjectFile::new(p);
        f.set_relative_paths(&path);
        file::write_atomic(&path, file::to_string(&f).as_bytes())?;
        println!(
            "wrote {} ({:.1} s, {} blur blocks)",
            path.display(),
            f.project.duration().as_seconds(),
            f.project.blurs.len()
        );
        Ok(())
    };
    let region = |shape, rect| BlurRegion { shape, rect };
    let add = |p: &mut Project, at: f64, len: f64, kind: BlurKind, strength: f32, regions: Vec<BlurRegion>| {
        if let Some(id) = p.add_blur(secs(at), secs(len)) {
            let mut b = p.blur(id).expect("just added").clone();
            b.kind = kind;
            b.strength = strength;
            b.regions = regions;
            p.set_blur(id, &b);
        }
    };
    let few = |p: &mut Project| {
        use BlurShape::{Ellipse, Rectangle};
        let blocks = [
            (BlurKind::Gaussian, 0.5, vec![region(Rectangle, [0.1, 0.1, 0.3, 0.3])]),
            (BlurKind::Mosaic, 0.5, vec![region(Ellipse, [0.5, 0.2, 0.3, 0.4])]),
            (
                BlurKind::Gaussian,
                1.0,
                vec![region(Ellipse, [0.3, 0.3, 0.4, 0.4]), region(Rectangle, [0.0, 0.8, 1.0, 0.2])],
            ),
            (BlurKind::Mosaic, 1.0, vec![region(Rectangle, [0.6, 0.6, 0.35, 0.35])]),
            (BlurKind::Gaussian, 0.25, vec![region(Rectangle, [0.0, 0.0, 1.0, 1.0])]),
        ];
        for (i, (kind, strength, regions)) in blocks.into_iter().enumerate() {
            add(p, 2.0 + 9.0 * i as f64, 5.0, kind, strength, regions);
        }
    };
    let heavy = |p: &mut Project, black: bool| {
        use BlurShape::{Ellipse, Rectangle};
        for i in 0..(length / 2.0) as usize {
            let kind = match (black, i % 2) {
                (true, _) => BlurKind::BlackBox,
                (_, 0) => BlurKind::Gaussian,
                _ => BlurKind::Mosaic,
            };
            let regions = (0..6)
                .map(|j| {
                    let (x, y) = (0.05 + 0.3 * (j % 3) as f32, 0.05 + 0.45 * (j / 3) as f32);
                    region(if (i + j) % 2 == 0 { Rectangle } else { Ellipse }, [x, y, 0.3, 0.4])
                })
                .collect();
            add(p, 2.0 * i as f64, 2.0, kind, 1.0, regions);
        }
    };
    let keyed = |p: &mut Project, source| {
        let ids = p.place_source_at(source, Time::ZERO, 1);
        for t in &mut p.tracks {
            for c in t.clips.iter_mut().filter(|c| ids.contains(&c.id)) {
                c.source_in = secs(from);
                c.duration = secs(length);
            }
        }
        let video: Vec<_> = ids
            .iter()
            .copied()
            .filter(|id| p.clip(*id).is_some_and(|(t, _)| t.kind == void_core::TrackKind::Video))
            .collect();
        p.set_chroma_key(&video, Some(ChromaKey::default()));
        for id in video {
            p.set_transform(id, void_core::Transform { x: 0.2, y: 0.15, scale: 0.5, opacity: 1.0 });
        }
    };

    let (mut p, _) = base();
    few(&mut p);
    write(p, "blur-few")?;
    let (mut p, _) = base();
    heavy(&mut p, false);
    write(p, "blur-heavy")?;
    let (mut p, _) = base();
    heavy(&mut p, true);
    write(p, "blur-black")?;
    let (mut p, id) = base();
    keyed(&mut p, id);
    write(p, "key")?;
    let (mut p, id) = base();
    keyed(&mut p, id);
    few(&mut p);
    write(p, "key-blur")?;
    let (mut p, _) = base();
    heavy(&mut p, false);
    for i in 0..(length / 4.0) as usize {
        use BlurShape::{Ellipse, Rectangle};
        let at = 4.0 * i as f64;
        // Lane 1 (offset by a second, so its cuts fall inside lane 0's blocks).
        let two = vec![region(Ellipse, [0.2, 0.2, 0.6, 0.6]), region(Rectangle, [0.0, 0.0, 0.25, 1.0])];
        add(&mut p, at + 1.0, 4.0, BlurKind::Mosaic, 0.6, two);
        // Lane 2: over the caption, and set to blur it.
        if let Some(id) = p.add_blur(secs(at + 0.5), secs(4.0)) {
            let mut b = p.blur(id).expect("just added").clone();
            b.regions = vec![region(Rectangle, [0.25, 0.7, 0.3, 0.25])];
            b.blur_text = true;
            p.set_blur(id, &b);
        }
        let mut t = void_core::TextClip::new(format!("Caption {} stays sharp left of here", i + 1));
        t.style.size = 64.0;
        let id = p.add_text(t, secs(at), secs(4.0), 1);
        p.set_transform(id, void_core::Transform { x: 0.0, y: 0.32, ..void_core::Transform::IDENTITY });
    }
    println!("blur-stack: {} sub-lanes", p.blur_lanes());
    write(p, "blur-stack")?;

    // Vignette, glow and shake.
    let look = |p: &mut Project| {
        let video: Vec<_> = p.tracks_of(void_core::TrackKind::Video).flat_map(|t| &t.clips).map(|c| c.id).collect();
        p.set_vignette(&video, Some(void_core::Vignette { amount: 0.6, softness: 0.6, ..Default::default() }));
        // The widest radius: the most taps.
        p.set_glow(&video, Some(void_core::Glow { threshold: 0.55, amount: 1.0, radius: 1.0, ..Default::default() }));
    };
    let shakes = |p: &mut Project| {
        // 1.5 s impacts every 2 s: shaking three quarters of the time.
        for i in 0..(length / 2.0) as usize {
            if let Some(id) = p.add_shake(secs(2.0 * i as f64 + 0.25), secs(1.5)) {
                let mut b = p.shake(id).expect("just added").clone();
                b.amount = 0.4 + 0.2 * (i % 4) as f32;
                b.frequency = 6.0 + 4.0 * (i % 3) as f32;
                p.set_shake(id, &b);
            }
        }
    };
    let (mut p, _) = base();
    look(&mut p);
    write(p, "look")?;
    let (mut p, _) = base();
    shakes(&mut p);
    write(p, "shake")?;
    // Both, on two layers (the keyed overlay glows too), with a caption on top.
    let (mut p, id) = base();
    keyed(&mut p, id);
    look(&mut p);
    shakes(&mut p);
    let mut t = void_core::TextClip::new("Steady caption over the shake");
    t.style.size = 64.0;
    let text = p.add_text(t, Time::ZERO, secs(length), 1);
    p.set_transform(text, void_core::Transform { x: 0.0, y: 0.32, ..void_core::Transform::IDENTITY });
    write(p, "look-shake")
}

/// Effect stack projects from one clip (up to 60 s): `fx-<id>.void` per
/// effect of `void_core::EFFECTS` at its defaults, `fx-vignette.void`,
/// `fx-glow.void` and `fx-color.void` with their options set, `fx-all.void`
/// (every effect at once) and `fx-stack.void` (the same plus a scaled copy
/// with a wide blur on top: two decodes). For
/// `void-editor fx-all.void --bench-play 20`.
pub fn fx(file: &Path, out: &Path) -> Result<()> {
    use void_core::{ClipId, ColorGrade, EFFECTS, Glow, StackEdit, Transform, Vignette};
    std::fs::create_dir_all(out)?;
    let src = void_engine::probe_source(file)?;
    let length = Time::from_seconds(60.0_f64.min(src.duration.as_seconds()));
    let place = |p: &mut Project, id, lane: usize| -> ClipId {
        let ids = p.place_source_at(id, Time::ZERO, lane);
        for c in p.tracks.iter_mut().flat_map(|t| t.clips.iter_mut()).filter(|c| ids.contains(&c.id)) {
            c.duration = length;
        }
        *ids.iter()
            .find(|id| p.clip(**id).is_some_and(|(t, _)| t.kind == void_core::TrackKind::Video))
            .expect("a video")
    };
    let base = || {
        let mut p = Project::new(void_core::Rational::new(60, 1), 1920, 1080);
        let source = p.add_source(src.clone());
        let clip = place(&mut p, source, 0);
        (p, clip)
    };
    let write = |p: Project, name: &str| -> Result<()> {
        let path = out.join(format!("{name}.void"));
        let mut f = ProjectFile::new(p);
        f.set_relative_paths(&path);
        file::write_atomic(&path, file::to_string(&f).as_bytes())?;
        println!("wrote {} ({:.1} s)", path.display(), f.project.duration().as_seconds());
        Ok(())
    };
    let vignette = Vignette { amount: 0.9, softness: 0.5, size: 0.8, roundness: 1.0, color: [40, 10, 60], off: false };
    let glow = Glow { threshold: 0.55, amount: 1.2, radius: 0.6, tint: Some([255, 180, 90]), off: false };
    let color = ColorGrade { brightness: 0.1, gamma: 0.15, contrast: 0.2, hue: 60.0, ..Default::default() };
    for s in EFFECTS {
        let (mut p, id) = base();
        p.edit_effects(&[id], &StackEdit::Add(s.id));
        write(p, &format!("fx-{}", s.id))?;
    }
    let (mut p, id) = base();
    p.set_vignette(&[id], Some(vignette));
    write(p, "fx-vignette")?;
    let (mut p, id) = base();
    p.set_glow(&[id], Some(glow));
    write(p, "fx-glow")?;
    let (mut p, id) = base();
    p.set_color(&[id], Some(color));
    write(p, "fx-color")?;
    let (mut p, id) = base();
    p.set_color(&[id], Some(ColorGrade { mono: true, ..Default::default() }));
    write(p, "fx-mono")?;
    // Everything at once, then on two layers.
    let (mut p, id) = base();
    for s in EFFECTS {
        p.edit_effects(&[id], &StackEdit::Add(s.id));
    }
    p.set_vignette(&[id], Some(vignette));
    p.set_glow(&[id], Some(glow));
    p.set_color(&[id], Some(color));
    write(p.clone(), "fx-all")?;
    let source = p.clip(id).expect("there").1.source;
    let over = place(&mut p, source, 1);
    p.set_vignette(&[over], Some(vignette));
    p.set_glow(&[over], Some(glow));
    p.set_color(&[over], Some(color));
    for s in EFFECTS {
        p.edit_effects(&[over], &StackEdit::Add(s.id));
    }
    p.set_transform(over, Transform { x: 0.25, y: 0.25, scale: 0.4, ..Transform::IDENTITY });
    let wide = StackEdit::Set { effect: void_core::fx::BLUR.into(), nth: 0, key: "strength", value: 1.0 };
    p.edit_effects(&[over], &wide);
    write(p, "fx-stack")
}

/// Colour benchmark projects from one clip (60 s from the 10 s mark), at 60
/// and 120 fps timelines: `color-plain-<fps>.void` (no grade: the baseline),
/// `color-all-<fps>.void` (every colour control active plus a 33-point LUT,
/// with crop, vignette and glow on top) and `color-two-<fps>.void` (the same
/// grade on two layers: V2 is a scaled copy). Also writes `look.cube`. For
/// `void-editor color-all-60.void --bench-play 25`.
pub fn color(file: &Path, out: &Path) -> Result<()> {
    use void_core::{ColorGrade, Crop, Fingerprint, Glow, LutUse, Transform, Vignette};
    std::fs::create_dir_all(out)?;
    let src = void_engine::probe_source(file)?;
    let secs = |s: f64| Time::from_seconds(s);
    let (from, length) = footage_window(src.duration.as_seconds());
    // A 33-point LUT: a gentle teal and orange split with a lifted black.
    let cube_path = out.join("look.cube");
    let n = 33;
    let mut text = format!("TITLE \"bench look\"\nLUT_3D_SIZE {n}\n");
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                let (r, g, b) = (r as f32 / 32.0, g as f32 / 32.0, b as f32 / 32.0);
                let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let o = [r + 0.10 * (l - 0.4), g + 0.02 * (l - 0.5), b - 0.12 * (l - 0.4)]
                    .map(|v| (0.03 + 0.95 * v).clamp(0.0, 1.0));
                text += &format!("{} {} {}\n", o[0], o[1], o[2]);
            }
        }
    }
    std::fs::write(&cube_path, text)?;
    // Projects store absolute paths (a relative one depends on the folder
    // the editor is started from).
    let cube_path = void_core::file::canonical(&cube_path)?;
    let fingerprint = Fingerprint::of(&cube_path).ok();
    let write = |p: Project, name: &str| -> Result<()> {
        let path = out.join(format!("{name}.void"));
        let mut f = ProjectFile::new(p);
        f.set_relative_paths(&path);
        file::write_atomic(&path, file::to_string(&f).as_bytes())?;
        println!("wrote {} ({:.1} s)", path.display(), f.project.duration().as_seconds());
        Ok(())
    };
    for fps in [60i64, 120] {
        let base = || {
            let mut p = Project::new(void_core::Rational::new(fps, 1), 1920, 1080);
            let id = p.add_source(src.clone());
            let ids = p.place_source(id, Time::ZERO);
            for t in &mut p.tracks {
                for c in t.clips.iter_mut().filter(|c| ids.contains(&c.id)) {
                    c.source_in = secs(from);
                    c.duration = secs(length);
                }
            }
            (p, id, ids)
        };
        let grade = |lut| ColorGrade {
            exposure: 0.35,
            contrast: 0.25,
            saturation: 0.3,
            vibrance: 0.4,
            temperature: 0.2,
            tint: -0.15,
            highlights: -0.3,
            shadows: 0.3,
            lut: Some(LutUse { id: lut, intensity: 0.8 }),
            ..Default::default()
        };
        let all = |p: &mut Project, ids: &[u64]| {
            let lut = p.add_lut("bench look", cube_path.clone(), fingerprint);
            p.set_color(ids, Some(grade(lut)));
            p.set_crop(ids, Crop { left: 0.03, right: 0.03, ..Crop::NONE });
            p.set_vignette(ids, Some(Vignette { amount: 0.4, softness: 0.6, ..Default::default() }));
            p.set_glow(ids, Some(Glow { threshold: 0.6, amount: 0.6, radius: 0.5, ..Default::default() }));
        };
        let (p, ..) = base();
        write(p, &format!("color-plain-{fps}"))?;
        let (mut p, _, ids) = base();
        all(&mut p, &ids);
        write(p, &format!("color-all-{fps}"))?;
        let (mut p, id, ids) = base();
        let second = p.place_source_at(id, Time::ZERO, 1);
        for t in &mut p.tracks {
            for c in t.clips.iter_mut().filter(|c| second.contains(&c.id)) {
                c.source_in = secs(from);
                c.duration = secs(length);
            }
        }
        for c in p.tracks.iter_mut().flat_map(|t| t.clips.iter_mut()).filter(|c| second.contains(&c.id)) {
            c.transform = Transform { x: 0.2, y: -0.15, scale: 0.5, opacity: 1.0 };
        }
        let video: Vec<u64> = ids.iter().chain(&second).copied().collect();
        all(&mut p, &video);
        write(p, &format!("color-two-{fps}"))?;
    }
    Ok(())
}

/// Blurred-background benchmark projects from one clip in a vertical
/// 1080x1920 project, at 60 and 120 fps timelines (ten 6 s shots back to
/// back): `fill-plain-<fps>.void` (a 16:9 clip letterboxed on black, the
/// baseline), `fill-on-<fps>.void` ("Fit with blurred background" on every
/// shot) and `fill-many-<fps>.void` (the same on two layers: V2 carries
/// scaled copies of the shots, also with the fill, and a vignette). For
/// `void-editor fill-on-60.void --bench-play 25`, `--bench-scrub` and
/// `export-project`.
pub fn fill(file: &Path, out: &Path) -> Result<()> {
    use void_core::{BlurFill, Glow, Transform, Vignette};
    std::fs::create_dir_all(out)?;
    let src = void_engine::probe_source(file)?;
    let secs = |s: f64| Time::from_seconds(s);
    let shots = 10usize;
    let length = 6.0;
    let write = |p: Project, name: &str| -> Result<()> {
        let path = out.join(format!("{name}.void"));
        let mut f = ProjectFile::new(p);
        f.set_relative_paths(&path);
        file::write_atomic(&path, file::to_string(&f).as_bytes())?;
        println!("wrote {} ({:.1} s)", path.display(), f.project.duration().as_seconds());
        Ok(())
    };
    for fps in [60i64, 120] {
        let build = |video_min: usize, offset: f64, project: &mut Project, id| -> Vec<u64> {
            let mut videos = vec![];
            for i in 0..shots {
                let at = secs(i as f64 * length);
                let ids = project.place_source_at(id, at, video_min);
                for t in &mut project.tracks {
                    for c in t.clips.iter_mut().filter(|c| ids.contains(&c.id)) {
                        c.source_in = secs(10.0 + offset + i as f64 * length);
                        c.duration = secs(length);
                    }
                }
                videos.extend(
                    ids.into_iter()
                        .filter(|id| project.clip(*id).is_some_and(|(t, _)| t.kind == void_core::TrackKind::Video)),
                );
            }
            videos
        };
        let base = || {
            let mut p = Project::new(void_core::Rational::new(fps, 1), 1080, 1920);
            let id = p.add_source(src.clone());
            let v1 = build(0, 0.0, &mut p, id);
            (p, id, v1)
        };
        let fill = Some(BlurFill::default());
        let (p, ..) = base();
        write(p, &format!("fill-plain-{fps}"))?;
        let (mut p, _, v1) = base();
        p.set_blur_fill(&v1, fill);
        write(p, &format!("fill-on-{fps}"))?;
        let (mut p, id, v1) = base();
        let v2 = build(1, 5.0, &mut p, id);
        p.set_blur_fill(&v1, fill);
        p.set_blur_fill(&v2, fill);
        for c in p.tracks.iter_mut().flat_map(|t| t.clips.iter_mut()).filter(|c| v2.contains(&c.id)) {
            c.transform = Transform { x: 0.0, y: 0.28, scale: 0.45, opacity: 1.0 };
        }
        p.set_vignette(&v2, Some(Vignette { amount: 0.3, softness: 0.6, ..Default::default() }));
        p.set_glow(&v1, Some(Glow { threshold: 0.7, amount: 0.3, radius: 0.4, ..Default::default() }));
        write(p, &format!("fill-many-{fps}"))?;
    }
    Ok(())
}

/// Shapes benchmark projects from one clip (60 s from the 10 s mark, 1920x1080
/// at 60 and 120 fps timelines): `shapes-plain-<fps>.void` (the clip alone, the
/// baseline) and `shapes-many-<fps>.void` (the clip with a highlight box
/// dimming the frame all the time and, over it, eight shapes on screen at once
/// (rectangle with fill and shadow, rounded box, ellipse, line, two arrows,
/// a pop-in box and a wiped arrow), each with an In/Out preset, repeating so
/// something animates every few seconds). For `void-editor shapes-many-60.void
/// --bench-play 25`, `--bench-scrub` and `export-project`.
pub fn shapes(file: &Path, out: &Path) -> Result<()> {
    use void_core::{AnimKind, ShapeClip, ShapeKind, ShapeShadow, TextAnim};
    std::fs::create_dir_all(out)?;
    let src = void_engine::probe_source(file)?;
    let secs = |s: f64| Time::from_seconds(s);
    let (from, length) = footage_window(src.duration.as_seconds());
    let write = |p: Project, name: &str| -> Result<()> {
        let path = out.join(format!("{name}.void"));
        let mut f = ProjectFile::new(p);
        f.set_relative_paths(&path);
        file::write_atomic(&path, file::to_string(&f).as_bytes())?;
        let shapes = f.project.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.is_shape()).count();
        println!("wrote {} ({:.1} s, {shapes} shape clips)", path.display(), f.project.duration().as_seconds());
        Ok(())
    };
    for fps in [60i64, 120] {
        let mut p = Project::new(void_core::Rational::new(fps, 1), 1920, 1080);
        let id = p.add_source(src.clone());
        let ids = p.place_source_at(id, Time::ZERO, 0);
        for t in &mut p.tracks {
            for c in t.clips.iter_mut().filter(|c| ids.contains(&c.id)) {
                c.source_in = secs(from);
                c.duration = secs(length);
            }
        }
        write(p.clone(), &format!("shapes-plain-{fps}"))?;
        let mk = |kind, a, b, f: &dyn Fn(&mut ShapeClip)| {
            let mut s = ShapeClip::new(kind);
            (s.a, s.b) = (a, b);
            f(&mut s);
            s
        };
        let anim = |kind, seconds| TextAnim { kind, seconds, ..TextAnim::NONE };
        let set = [
            mk(ShapeKind::Highlight, [0.2, 0.2], [0.8, 0.75], &|s| s.style.dim = 0.6),
            mk(ShapeKind::Rectangle, [0.05, 0.05], [0.3, 0.25], &|s| {
                s.style.fill = [255, 220, 0, 90];
                s.style.shadow = Some(ShapeShadow::default());
                s.anim_in = anim(AnimKind::Fade, 0.4);
            }),
            mk(ShapeKind::RoundedRect, [0.7, 0.05], [0.95, 0.25], &|s| s.anim_in = anim(AnimKind::Pop, 0.4)),
            mk(ShapeKind::Ellipse, [0.35, 0.3], [0.65, 0.6], &|s| s.style.outline = [0, 200, 255, 255]),
            mk(ShapeKind::Line, [0.05, 0.9], [0.95, 0.9], &|s| s.anim_in = anim(AnimKind::Wipe, 1.0)),
            mk(ShapeKind::Arrow, [0.1, 0.8], [0.4, 0.5], &|s| {
                s.style.shadow = Some(ShapeShadow::default());
                s.anim_in = anim(AnimKind::Wipe, 0.8);
            }),
            mk(ShapeKind::Arrow, [0.9, 0.8], [0.6, 0.5], &|s| s.style.both_ends = true),
            mk(ShapeKind::RoundedRect, [0.4, 0.62], [0.6, 0.72], &|s| {
                s.style.fill = [0, 0, 0, 160];
                s.anim_in = anim(AnimKind::SlideUp, 0.5);
                s.anim_out = anim(AnimKind::Fade, 0.5);
            }),
        ];
        // Each shape lives for 10 s and repeats; the highlight box all the way.
        for (i, s) in set.iter().enumerate() {
            if i == 0 {
                p.add_shape(s.clone(), Time::ZERO, secs(length), 1);
                continue;
            }
            let mut at = (i as f64 - 1.0) * 1.2;
            while at < length {
                p.add_shape(s.clone(), secs(at), secs(9.0), 1);
                at += 10.0;
            }
        }
        write(p, &format!("shapes-many-{fps}"))?;
    }
    Ok(())
}

/// Crop benchmark projects from one clip (60 s from the 10 s mark, 60 fps
/// timeline): `crop.void` (the clip with its top and bottom 12 % cut off,
/// letterbox style), `crop-cam.void` (the clip full frame on V1 and a second
/// copy on V2 cropped to its lower right corner and moved up as a facecam:
/// two layers, like `key.void`) and `crop-all.void` (crop-cam plus zoom
/// blocks, blur blocks and captions, so every part of the compositor that
/// touches placement runs together). For `void-editor crop-cam.void
/// --bench-play 25`, `--bench-scrub` and `export-project`.
pub fn crop(file: &Path, out: &Path) -> Result<()> {
    use void_core::{BlurKind, BlurRegion, BlurShape, Crop, Transform};
    std::fs::create_dir_all(out)?;
    let src = void_engine::probe_source(file)?;
    let secs = |s: f64| Time::from_seconds(s);
    let (from, length) = footage_window(src.duration.as_seconds());
    let place = |p: &mut Project, id, video_min| {
        let ids = p.place_source_at(id, Time::ZERO, video_min);
        for t in &mut p.tracks {
            for c in t.clips.iter_mut().filter(|c| ids.contains(&c.id)) {
                c.source_in = secs(from);
                c.duration = secs(length);
            }
        }
        ids.into_iter().find(|id| p.clip(*id).is_some_and(|(t, _)| t.kind == void_core::TrackKind::Video))
    };
    let base = || {
        let mut p = Project::new(void_core::Rational::new(60, 1), 1920, 1080);
        let id = p.add_source(src.clone());
        let v1 = place(&mut p, id, 0);
        (p, id, v1)
    };
    let write = |p: Project, name: &str| -> Result<()> {
        let path = out.join(format!("{name}.void"));
        let mut f = ProjectFile::new(p);
        f.set_relative_paths(&path);
        file::write_atomic(&path, file::to_string(&f).as_bytes())?;
        let cropped = f.project.tracks.iter().flat_map(|t| &t.clips).filter(|c| !c.crop.is_none()).count();
        println!("wrote {} ({:.1} s, {cropped} cropped clips)", path.display(), f.project.duration().as_seconds());
        Ok(())
    };
    let cam = |p: &mut Project, id| {
        if let Some(cam) = place(p, id, 1) {
            p.set_crop(&[cam], Crop { left: 0.65, top: 0.6, right: 0.05, bottom: 0.05 });
            p.set_transform(cam, Transform { x: 0.05, y: -0.25, scale: 1.4, opacity: 1.0 });
        }
    };

    let (mut p, _, v1) = base();
    p.set_crop(&v1.into_iter().collect::<Vec<_>>(), Crop { top: 0.12, bottom: 0.12, ..Crop::NONE });
    write(p, "crop")?;
    let (mut p, id, _) = base();
    cam(&mut p, id);
    write(p, "crop-cam")?;
    let (mut p, id, v1) = base();
    cam(&mut p, id);
    p.set_crop(&v1.into_iter().collect::<Vec<_>>(), Crop { left: 0.02, right: 0.02, ..Crop::NONE });
    for i in 0..(length / 10.0) as usize {
        let at = 10.0 * i as f64;
        if let Some(z) = p.add_zoom(secs(at + 1.0), secs(5.0)) {
            let mut b = p.zoom(z).expect("just added").clone();
            b.amount = 1.5 + 0.5 * (i % 3) as f32;
            b.focus = [0.3 + 0.1 * (i % 4) as f32, 0.4 + 0.05 * (i % 3) as f32];
            p.set_zoom(z, &b);
        }
        if let Some(b) = p.add_blur(secs(at + 3.0), secs(4.0)) {
            let mut bb = p.blur(b).expect("just added").clone();
            bb.kind = if i % 2 == 0 { BlurKind::Gaussian } else { BlurKind::Mosaic };
            bb.regions = vec![BlurRegion { shape: BlurShape::Ellipse, rect: [0.1, 0.1, 0.3, 0.3] }];
            p.set_blur(b, &bb);
        }
        let mut t = void_core::TextClip::new(format!("Cropped facecam {}", i + 1));
        t.style.size = 64.0;
        let id = p.add_text(t, secs(at), secs(5.0), 2);
        p.set_transform(id, Transform { x: 0.0, y: 0.35, ..Transform::IDENTITY });
    }
    write(p, "crop-all")
}

/// Write transition projects for one or two clips (cuts alternate between
/// them): `trans-few.void` (a 6 s shot each, five cuts with one transition of
/// every kind, crossfades on the linked audio), `trans-many.void` (3 s shots
/// for a minute, a transition on every cut, 0.5–1.5 s long, with sped-up and
/// slowed shots among them: two decodes for a third of the time) and
/// `trans-all.void` (trans-few with crops, zoom blocks, blur blocks and
/// captions). `trans-new.void` has every transition added in 1.1 (1 s each, on
/// 3 s shots) and a soft wipe. `trans-cuts.void` is trans-many without the transitions, the
/// baseline to compare against. For `void-editor trans-many.void
/// --bench-play 25`, `--bench-scrub` and `export-project`.
pub fn transitions(files: &[std::path::PathBuf], out: &Path) -> Result<()> {
    use void_core::{BlurKind, BlurRegion, BlurShape, Crop, Speed, TrackKind, Transform, TransitionKind};
    std::fs::create_dir_all(out)?;
    let sources: Vec<void_core::Source> = files.iter().map(|f| void_engine::probe_source(f)).collect::<Result<_>>()?;
    anyhow::ensure!(!sources.is_empty(), "transitions needs a clip");
    let secs = |s: f64| Time::from_seconds(s);
    // `count` shots of `len` seconds, back to back, each from another part
    // of its recording (so every cut is a real change of picture).
    let shots = |len: f64, count: usize| {
        let mut p = Project::new(void_core::Rational::new(60, 1), 1920, 1080);
        let ids: Vec<_> = sources.iter().map(|s| p.add_source(s.clone())).collect();
        for i in 0..count {
            let src = &sources[i % sources.len()];
            let room = (src.duration.as_seconds() - len - 12.0).max(1.0);
            let from = 10.0 + (i as f64 * 7.3) % room;
            let at = p.duration();
            let placed = p.place_source_at(ids[i % ids.len()], at, 0);
            for t in &mut p.tracks {
                for c in t.clips.iter_mut().filter(|c| placed.contains(&c.id)) {
                    c.source_in = secs(from);
                    c.duration = secs(len);
                }
            }
        }
        p
    };
    let v1 = |p: &Project| -> Vec<void_core::ClipId> {
        p.tracks_of(TrackKind::Video).next().map(|t| t.clips.iter().map(|c| c.id).collect()).unwrap_or_default()
    };
    let add = |p: &mut Project, lengths: &[f64]| {
        for (i, id) in v1(p).into_iter().enumerate().skip(1) {
            // The first six, so these projects stay comparable between versions.
            let kind = TransitionKind::ALL[(i - 1) % 6];
            p.add_transition(id, kind, secs(lengths[(i - 1) % lengths.len()]), true);
        }
    };
    let write = |p: Project, name: &str| -> Result<()> {
        let path = out.join(format!("{name}.void"));
        let mut f = ProjectFile::new(p);
        f.set_relative_paths(&path);
        file::write_atomic(&path, file::to_string(&f).as_bytes())?;
        let all = f.project.transitions();
        let on_video = all.iter().filter(|t| f.project.track(t.track).is_some_and(|t| t.kind == TrackKind::Video));
        let blended: f64 = on_video.clone().map(|t| t.transition.duration.as_seconds()).sum();
        let video = on_video.count();
        println!(
            "wrote {} ({:.1} s, {} transitions on video, {} audio crossfades, {:.1} s blending)",
            path.display(),
            f.project.duration().as_seconds(),
            video,
            all.len() - video,
            blended.max(0.0),
        );
        Ok(())
    };

    let mut few = shots(6.0, 6);
    add(&mut few, &[1.0, 1.0, 0.75, 0.75, 0.5]);
    write(few.clone(), "trans-few")?;

    let new: Vec<TransitionKind> = TransitionKind::ALL.into_iter().skip(6).collect();
    let mut each = shots(3.0, new.len() + 2);
    let ids = v1(&each);
    for (id, kind) in ids[1..].iter().zip(&new) {
        each.add_transition(*id, *kind, secs(1.0), true);
    }
    let soft = each.add_transition(ids[new.len() + 1], TransitionKind::WipeRight, secs(1.0), true);
    each.set_transition_look(&soft, void_core::TransitionLook { softness: Some(40), ..Default::default() });
    write(each, "trans-new")?;

    let mut many = shots(3.0, 20);
    let ids = v1(&many);
    for (i, id) in ids.iter().enumerate() {
        if i % 5 == 3 {
            many.set_speed(&[*id], Speed::from_f64(2.0));
        } else if i % 7 == 5 {
            many.set_speed(&[*id], Speed::from_f64(0.5));
        }
    }
    write(many.clone(), "trans-cuts")?;
    add(&mut many, &[0.5, 1.0, 1.5]);
    write(many, "trans-many")?;

    let mut all = few;
    let ids = v1(&all);
    for (i, id) in ids.iter().enumerate() {
        // Every other shot letterboxed, one scaled down: both sides of a
        // transition then have different crops and placements.
        if i % 2 == 0 {
            all.set_crop(&[*id], Crop { top: 0.1, bottom: 0.1, ..Crop::NONE });
        }
        if i == 3 {
            all.set_transform(*id, Transform { x: 0.1, y: 0.05, scale: 0.8, opacity: 1.0 });
        }
        let at = 6.0 * i as f64;
        if let Some(z) = all.add_zoom(secs(at + 3.5), secs(5.0)) {
            // Across the cut: the zoom eases while the transition runs.
            let mut b = all.zoom(z).expect("just added").clone();
            b.amount = 1.5 + 0.5 * (i % 3) as f32;
            b.focus = [0.3 + 0.1 * (i % 4) as f32, 0.45];
            all.set_zoom(z, &b);
        }
        if let Some(b) = all.add_blur(secs(at + 4.5), secs(3.0)) {
            let mut bb = all.blur(b).expect("just added").clone();
            bb.kind = if i % 2 == 0 { BlurKind::Gaussian } else { BlurKind::Mosaic };
            bb.regions = vec![BlurRegion { shape: BlurShape::Ellipse, rect: [0.35, 0.3, 0.3, 0.35] }];
            all.set_blur(b, &bb);
        }
        let mut t = void_core::TextClip::new(format!("Shot {}", i + 1));
        t.style.size = 64.0;
        let text = all.add_text(t, secs(at + 1.0), secs(4.0), 1);
        all.set_transform(text, Transform { x: 0.0, y: 0.35, ..Transform::IDENTITY });
    }
    write(all, "trans-all")
}

/// Reverse benches: `reverse.void` (one 20 s clip of `files[0]` from its 10 s
/// mark, reversed, with its audio), `reverse-cuts.void` (6 s shots, every
/// other one reversed, from each file in turn) and `reverse-mixed.void`
/// (reversed shots at 50 %, 200 % and 150 % with the pitch following, a crop,
/// a transition between two reversed shots, a split and a trimmed shot). For
/// `void-editor reverse.void --bench-play 20`, `--bench-scrub` and
/// `export-project`; the renders are made in the background on first open.
pub fn reverse(files: &[std::path::PathBuf], out: &Path) -> Result<()> {
    use void_core::{Crop, Edge, Speed, TransitionKind};
    std::fs::create_dir_all(out)?;
    let sources: Vec<void_core::Source> = files.iter().map(|f| void_engine::probe_source(f)).collect::<Result<_>>()?;
    anyhow::ensure!(!sources.is_empty(), "reverse needs a clip");
    let secs = |s: f64| Time::from_seconds(s);
    let write = |p: Project, name: &str| -> Result<()> {
        let path = out.join(format!("{name}.void"));
        let mut f = ProjectFile::new(p);
        f.set_relative_paths(&path);
        file::write_atomic(&path, file::to_string(&f).as_bytes())?;
        let reversed = f.project.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.reverse).count();
        println!("wrote {} ({:.1} s, {reversed} reversed clips)", path.display(), f.project.duration().as_seconds());
        Ok(())
    };
    // One shot of `len` s from `from` s into source `i` (all its streams).
    let shot = |p: &mut Project, ids: &[u32], i: usize, from: f64, len: f64| {
        let at = p.duration();
        let placed = p.place_source_at(ids[i % ids.len()], at, 0);
        for t in &mut p.tracks {
            for c in t.clips.iter_mut().filter(|c| placed.contains(&c.id)) {
                c.source_in = secs(from);
                c.duration = secs(len);
            }
        }
        placed
    };
    let new = || Project::new(void_core::Rational::new(60, 1), 1920, 1080);
    let room = |s: &void_core::Source, len: f64| (s.duration.as_seconds() - len - 12.0).max(1.0);

    let mut p = new();
    let ids: Vec<u32> = sources.iter().map(|s| p.add_source(s.clone())).collect();
    let placed = shot(&mut p, &ids, 0, 10.0, 20.0_f64.min(room(&sources[0], 0.0)));
    p.set_reverse(&placed, true);
    write(p, "reverse")?;

    let mut p = new();
    let ids: Vec<u32> = sources.iter().map(|s| p.add_source(s.clone())).collect();
    for i in 0..10 {
        let from = 10.0 + (i as f64 * 7.3) % room(&sources[i % sources.len()], 6.0);
        let placed = shot(&mut p, &ids, i, from, 6.0);
        p.set_reverse(&placed, i % 2 == 1);
    }
    write(p, "reverse-cuts")?;

    let mut p = new();
    let ids: Vec<u32> = sources.iter().map(|s| p.add_source(s.clone())).collect();
    let r = |i: usize| room(&sources[i % sources.len()], 6.0);
    let mut shots = vec![];
    for (i, (speed, keep)) in
        [(0.5, true), (2.0, true), (1.5, false), (1.0, true), (1.0, true), (1.0, true)].iter().enumerate()
    {
        let placed = shot(&mut p, &ids, i, 10.0 + (i as f64 * 9.1) % r(i), 6.0);
        if *speed != 1.0 {
            p.set_speed(&placed, Speed::from_f64(*speed));
            p.set_keep_pitch(&placed, *keep);
        }
        shots.push(placed);
    }
    // Reverse all but the fourth; crop the first; dissolve between the
    // second and third; trim the fifth's tail and split the sixth.
    for (i, placed) in shots.iter().enumerate() {
        if i != 3 {
            p.set_reverse(placed, true);
        }
    }
    p.set_crop(&shots[0][..1], Crop { top: 0.1, bottom: 0.1, ..Crop::NONE });
    p.add_transition(shots[2][0], TransitionKind::CrossDissolve, secs(1.0), true);
    let end = p.clip(shots[4][0]).map(|(_, c)| c.end()).unwrap_or(Time::ZERO);
    p.trim(shots[4][0], Edge::End, end - secs(1.5), false);
    if let Some((_, c)) = p.clip(shots[5][0]) {
        let mid = c.start + Time(c.duration.0 / 2);
        p.split(&shots[5], mid);
    }
    write(p, "reverse-mixed")
}

/// `void-bench reverse-build <clips…>`: render a 30 s reversed span of each
/// clip the way the app does, and report the time, size, frame count and
/// decode speed of the result, plus how well its first and last frames match
/// the original (mean absolute luma difference).
pub fn reverse_build(files: &[std::path::PathBuf], seconds: f64) -> Result<()> {
    use void_media::{HwAccel, VideoDecoder};
    let dir = std::env::temp_dir().join(format!("void-reverse-bench-{}", std::process::id()));
    for file in files {
        let src = void_engine::probe_source(file)?;
        let fps = src.video.as_ref().map(|v| v.frame_rate).context("no video")?;
        let mut p = Project::new(fps, 1920, 1080);
        let id = p.add_source(src.clone());
        let placed = p.place_source_at(id, Time::ZERO, 0);
        let from = 10.0_f64.min((src.duration.as_seconds() - seconds - 1.0).max(0.0));
        for t in &mut p.tracks {
            for c in t.clips.iter_mut().filter(|c| placed.contains(&c.id)) {
                c.source_in = Time::from_seconds(from);
                c.duration = Time::from_seconds(seconds.min(src.duration.as_seconds() - from - 0.5));
            }
        }
        p.set_reverse(&placed, true);
        let started = std::time::Instant::now();
        let ready = void_engine::reverse::render_all_in(&dir, &p, &|| false, &|_| {})?;
        let took = started.elapsed().as_secs_f64();
        println!("{}: {} render(s) in {took:.1} s ({:.1}× realtime)", src.name, ready.len(), seconds / took);
        for r in &ready {
            let bytes = std::fs::metadata(&r.path)?.len();
            let len = (r.need.hi - r.need.lo).as_seconds();
            println!(
                "  {:?} {}×{}  {:.1} MB ({:.1} Mbit/s, {:.1} GB/hour)  {:.2} s",
                r.need.part,
                r.width,
                r.height,
                bytes as f64 / 1e6,
                bytes as f64 * 8.0 / len / 1e6,
                bytes as f64 / len * 3600.0 / 1e9,
                len
            );
            if r.need.part != void_engine::reverse::Part::Video {
                continue;
            }
            let info = void_media::probe(&r.path)?;
            let v = info.video_streams().next().context("no video in the render")?;
            let frames = (r.need.hi - r.need.lo).to_frame(fps);
            println!("  frames {} (expected {frames}), fps {:.3}", v.frame_count, v.frame_rate.as_f64());
            for (name, accel) in [("hardware", HwAccel::platform_default()), ("software", HwAccel::Software)] {
                let mut dec = VideoDecoder::open(&r.path, accel)?;
                let t0 = std::time::Instant::now();
                let mut n = 0;
                while let Some(f) = dec.next_frame()? {
                    let _ = dec.take_frame(f)?;
                    n += 1;
                }
                println!("  decode {name}: {:.0} fps", n as f64 / t0.elapsed().as_secs_f64());
            }
            // First and last frame of the render against the original's.
            let luma = |path: &Path, accel, at: Time| -> Result<Vec<u8>> {
                let mut dec = VideoDecoder::open(path, accel)?;
                dec.seek_keyframe(at)?;
                while let Some(f) = dec.next_frame()? {
                    if dec.current_covers(at) || f.time > at {
                        return Ok(dec.take_frame(f)?.planes[0].0.clone());
                    }
                }
                anyhow::bail!("no frame at {at}")
            };
            let d = Time::from_frame(1, fps);
            let n = frames;
            for (label, ri, si) in [("first", 0, n - 1), ("last", n - 1, 0)] {
                let a = luma(&r.path, HwAccel::Software, Time::from_frame(ri, fps) + Time(d.0 / 4))?;
                let b = luma(&src.path, HwAccel::Software, r.need.lo + Time::from_frame(si, fps) + Time(d.0 / 4))?;
                let len = a.len().min(b.len());
                let mad = (0..len).map(|i| (a[i] as i32 - b[i] as i32).abs() as f64).sum::<f64>() / len as f64;
                println!("  {label} render frame vs original frame {si}: mean abs luma diff {mad:.2}");
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// `void-bench reverse-prepare project.void`: render everything the saved
/// project's reversed clips need into the app's cache (as the app would in
/// the background), so a following `--bench-play` starts with them ready.
pub fn reverse_prepare(path: &Path) -> Result<()> {
    let mut f = file::load(path)?;
    let (issues, _) = void_engine::media_link::resolve_media(&mut f, Some(path));
    if !issues.is_empty() {
        bail!("media missing: {issues:?}");
    }
    let needs = void_engine::reverse::needs(&f.project);
    let secs: f64 = needs.iter().map(|n| (n.hi - n.lo).as_seconds()).sum();
    let started = std::time::Instant::now();
    let ready = void_engine::reverse::render_all(&f.project, &|| false, &|_| {})?;
    let took = started.elapsed().as_secs_f64();
    let bytes: u64 = ready.iter().map(|r| std::fs::metadata(&r.path).map_or(0, |m| m.len())).sum();
    println!(
        "{} render(s), {secs:.1} s of source, in {took:.1} s ({:.1}× realtime), {:.1} MB",
        ready.len(),
        secs / took,
        bytes as f64 / 1e6
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_clips_are_used_from_their_start() {
        assert_eq!(footage_window(3600.0), (10.0, 60.0));
        assert_eq!(footage_window(30.0), (10.0, 20.0));
        assert_eq!(footage_window(10.5), (0.0, 10.5));
        assert_eq!(footage_window(0.5), (0.0, 0.5));
        for d in [0.0, 0.2, 1.0, 3.0, 9.9, 10.0, 11.0, 75.0] {
            let (from, length) = footage_window(d);
            assert!(length > 0.0 && (d < 0.1 || from + length <= d + 1e-9), "{d}: {from} {length}");
        }
    }
}
