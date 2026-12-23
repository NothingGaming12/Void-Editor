//! Single frames: Freeze frame and Frame to PNG.
//!
//! Both render one picture with the export's compositor
//! (`void_engine::export::render_frame`) on a worker thread, so the window
//! never waits for a decode:
//!
//! - **Freeze frame** renders the clip under the playhead *alone* (no other
//!   layers, zoom or blur; transform, crop and key left to the new clip) at
//!   the source's own size, writes it as a PNG into the project's `media/`
//!   folder and imports it like any other still. One edit then splits the clip
//!   at the playhead, ripples everything later by the hold and places the
//!   still in the gap (`Project::freeze_frame`): one undo step.
//! - **Frame to PNG** renders the whole composite at the playhead at the
//!   project's resolution and saves it where the user chooses.

use crate::app::EditorApp;
use crate::fs_util::unique_path;
use egui::RichText;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use void_core::{Clip, ClipId, Project, StreamRef, Time};
use void_engine::export::{Framing, render_frame};

/// Length of a freeze, seconds: the popup's range and the default.
pub const HOLD_RANGE: std::ops::RangeInclusive<f64> = 0.1..=60.0;
pub const DEFAULT_HOLD_SECONDS: f64 = 2.0;

/// The popup asking how long to hold the frame.
#[derive(Default)]
pub struct FreezeDialog {
    open: bool,
    /// The Freeze button takes focus once, so Enter answers the popup.
    focus: bool,
    seconds: f64,
    /// The clip the popup was opened for.
    target: Option<ClipId>,
}

impl FreezeDialog {
    /// The dialog is showing.
    pub fn is_open(&self) -> bool {
        self.open
    }
}

/// What a running render is for.
enum What {
    Freeze { clip: Box<Clip>, at: Time, hold: Time },
    Png { path: PathBuf },
}

/// A frame being rendered on a worker thread.
pub struct FrameJob {
    rx: Receiver<Result<PathBuf, String>>,
    what: What,
}

/// The video clip a freeze at `at` applies to: a selected one under the
/// playhead, else the topmost footage clip there. Text, stills and audio have
/// nothing to freeze.
pub fn target(project: &Project, selection: &std::collections::BTreeSet<ClipId>, at: Time) -> Option<ClipId> {
    let ok = |c: &Clip| c.stream == StreamRef::Video && !project.is_still(c) && c.contains(at);
    selection
        .iter()
        .filter_map(|id| project.clip(*id))
        .map(|(_, c)| c)
        .find(|c| ok(c))
        .map(|c| c.id)
        .or_else(|| project.top_video_at(at).map(|h| h.clip).filter(|c| ok(c)).map(|c| c.id))
}

/// `clip` on its own: a copy of the project holding just that clip on one
/// video track, at the source's own size and with the look (transform, crop,
/// key, fades, transition) left off, so the picture is the plain frame. `None`
/// for a clip without a picture file.
pub fn clip_alone(project: &Project, id: ClipId) -> Option<Project> {
    let (track, clip) = project.clip(id)?;
    let (track_id, mut clip) = (track.id, clip.clone());
    let video = project.source(clip.source)?.video.as_ref()?;
    let mut p = project.clone();
    p.tracks.retain(|t| t.id == track_id);
    // Replaced rather than cleared: `clear()` would copy the shared lists first.
    p.tracks[0].clips = Default::default();
    p.zooms = Default::default();
    p.blurs = Default::default();
    p.markers = Default::default();
    p.width = video.width;
    p.height = video.height;
    clip.transform = void_core::Transform::IDENTITY;
    clip.crop = void_core::Crop::NONE;
    clip.chroma_key = None;
    clip.fade_in = Time::ZERO;
    clip.fade_out = Time::ZERO;
    clip.transition_in = None;
    clip.link = None;
    p.tracks[0].clips.push(clip);
    Some(p)
}

/// Letters, digits and dashes of `name`, at most 32 of them (for a file name).
fn slug(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    s.chars().take(32).collect()
}

/// Open the freeze popup (`Shift+F`).
pub fn open_freeze(app: &mut EditorApp) {
    let at = app.player.picture_time();
    let Some(id) = target(&app.project, &app.selection, at) else {
        app.status = Some("Nothing to freeze: put the playhead on a video clip".into());
        return;
    };
    let d = &mut app.windows.freeze;
    d.open = true;
    d.focus = true;
    d.target = Some(id);
    d.seconds = app.settings.freeze_seconds;
}

/// The popup.
pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.windows.freeze.open {
        return;
    }
    let theme = app.theme.clone();
    let r = &theme.roles;
    let (mut go, mut close) = (false, false);
    let d = &mut app.windows.freeze;
    let modal = crate::widgets::modal(ctx, egui::Id::unique("freeze")).show(ctx, |ui| {
        ui.set_width(300.0);
        crate::widgets::dialog_title(ui, &theme, "Freeze frame");
        crate::widgets::dialog_spacing(ui);
        ui.label(
            RichText::new("Hold the frame under the playhead. Everything after it moves later.").color(r.text_hint),
        );
        ui.add_space(crate::style::S6);
        crate::widgets::prop_row(ui, &theme, "Hold for", |ui| {
            crate::widgets::field(
                ui,
                egui::DragValue::new(&mut d.seconds).range(HOLD_RANGE).speed(0.05).fixed_decimals(1).suffix(" s"),
            )
        });
        crate::widgets::dialog_footer(ui, &theme, |ui| {
            let button = crate::widgets::primary_button(ui, &theme, "Freeze");
            if std::mem::take(&mut d.focus) {
                button.request_focus();
            }
            go = button.clicked();
            close = crate::widgets::button(ui, "Cancel").clicked();
        });
    });
    if modal.should_close() {
        close = true;
    }
    if go {
        let (target, seconds) =
            (app.windows.freeze.target, app.windows.freeze.seconds.clamp(*HOLD_RANGE.start(), *HOLD_RANGE.end()));
        app.windows.freeze.open = false;
        app.settings.freeze_seconds = seconds;
        app.settings.save();
        if let Some(id) = target {
            start_freeze(app, id, seconds, ctx);
        }
    } else if close {
        app.windows.freeze.open = false;
    }
}

fn start_freeze(app: &mut EditorApp, id: ClipId, seconds: f64, ctx: &egui::Context) {
    if app.windows.frame_job.is_some() {
        app.status = Some("Still rendering the last frame".into());
        return;
    }
    let at = app.player.picture_time();
    let (Some(alone), Some((_, clip))) = (clip_alone(&app.project, id), app.project.clip(id)) else { return };
    if !clip.contains(at) {
        app.status = Some("The playhead moved off the clip".into());
        return;
    }
    let clip = Box::new(clip.clone());
    let source = app.project.source(clip.source).map(|s| s.name.clone()).unwrap_or_default();
    let stem = Path::new(&source).file_stem().map_or(source.clone(), |s| s.to_string_lossy().into_owned());
    let frame = at.to_frame(app.project.frame_rate);
    let dir = crate::tts::media_dir(app.session.path.as_deref());
    let (w, h) = (alone.width, alone.height);
    let hold = Time::from_seconds(seconds).max(Time::from_frame(1, app.project.frame_rate));
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    std::thread::Builder::new()
        .name("freeze-frame".into())
        .spawn(move || {
            let result = void_media::guard::catch("the freeze frame", || -> anyhow::Result<PathBuf> {
                let image = render_frame(&alone, at, w, h, Framing::Crop { offset: 0.0 })?;
                std::fs::create_dir_all(&dir)?;
                let path = unique_path(&dir, &format!("freeze-{}-f{frame}", slug(&stem)), "png");
                image.write_png(&path)?;
                Ok(path)
            })
            .unwrap_or_else(|e| Err(e.into()));
            let _ = tx.send(result.map_err(|e| format!("{e:#}")));
            ctx.request_repaint();
        })
        .expect("spawn freeze thread");
    app.windows.frame_job = Some(FrameJob { rx, what: What::Freeze { clip, at, hold } });
    app.status = Some("Rendering the frame…".into());
}

/// Pick up a finished render (every frame).
pub fn poll(app: &mut EditorApp) {
    let Some(job) = &app.windows.frame_job else { return };
    let Ok(result) = job.rx.try_recv() else { return };
    let Some(FrameJob { what, .. }) = app.windows.frame_job.take() else { return };
    let path = match result {
        Ok(p) => p,
        Err(e) => {
            app.status = Some(format!("Couldn't render the frame: {e}"));
            return;
        }
    };
    match what {
        What::Png { path } => app.status = Some(format!("Saved frame to {}", path.display())),
        What::Freeze { clip, at, hold } => finish_freeze(app, path, &clip, at, hold),
    }
}

/// Import the rendered still and do the edit.
fn finish_freeze(app: &mut EditorApp, path: PathBuf, clip: &Clip, at: Time, hold: Time) {
    // The clip must still be what the frame was taken from.
    if app.project.clip(clip.id).is_none_or(|(_, c)| c != clip) {
        app.status = Some("The clip changed while the frame was rendering; freeze again".into());
        return;
    }
    let src = match void_engine::probe_source(&path) {
        Ok(s) => s,
        Err(e) => {
            app.status = Some(format!("{}: {e:#}", path.display()));
            return;
        }
    };
    let mut placed = None;
    app.edit("Freeze frame", |p| {
        let source = p.add_source(src);
        match p.freeze_frame(clip.id, at, hold, source) {
            Some(new) => {
                placed = Some((source, new));
                true
            }
            None => {
                p.sources.pop(); // nothing else changed
                false
            }
        }
    });
    match placed {
        Some((source, new)) => {
            app.register_media(source);
            app.selection = [new].into_iter().collect();
            app.status = Some(format!("Froze the frame for {:.1} s", hold.as_seconds()));
        }
        None => app.status = Some("Couldn't freeze the frame there".into()),
    }
}

/// Frame to PNG (`Ctrl+Shift+P`): ask where to save the frame under the playhead.
pub fn save_frame(app: &mut EditorApp) {
    if app.project.duration() == Time::ZERO {
        app.status = Some("Nothing on the timeline to save".into());
        return;
    }
    let at = app.player.picture_time();
    let dir = app
        .settings
        .frame_folder
        .clone()
        .filter(|d| d.is_dir())
        .or_else(|| app.session.path.as_ref().and_then(|p| p.parent().map(Path::to_path_buf)))
        .or_else(dirs::picture_dir)
        .or_else(dirs::home_dir)
        .unwrap_or_default();
    let name = app
        .session
        .path
        .as_ref()
        .and_then(|p| p.file_stem())
        .map_or("frame".to_string(), |s| slug(&s.to_string_lossy()));
    let default = unique_path(&dir, &format!("{name}-frame-{}", at.to_frame(app.project.frame_rate)), "png");
    app.dialogs.show(crate::file_dialog::Purpose::FramePng(at), move || {
        crate::file_dialog::save_file("Save frame as PNG", &default, ("PNG image", &["png"])).into_iter().collect()
    });
}

/// `path` ending in `.png` (added when it doesn't already, whatever the case).
fn with_png_extension(path: &Path) -> PathBuf {
    let mut path = path.to_path_buf();
    if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("png")) {
        path.as_mut_os_string().push(".png");
    }
    path
}

/// The user chose where the frame at `at` goes: render it and write it.
pub fn write_frame(app: &mut EditorApp, path: &Path, at: Time, ctx: &egui::Context) {
    if app.windows.frame_job.is_some() {
        app.status = Some("Still rendering the last frame".into());
        return;
    }
    let path = with_png_extension(path);
    if let Some(dir) = path.parent().filter(|d| d.is_dir()) {
        app.settings.frame_folder = Some(dir.to_path_buf());
        app.settings.save();
    }
    let project = app.project.clone();
    let (tx, rx) = channel();
    let (out, ctx) = (path.clone(), ctx.clone());
    std::thread::Builder::new()
        .name("frame-png".into())
        .spawn(move || {
            let result = void_media::guard::catch("the frame export", || -> anyhow::Result<PathBuf> {
                let image = render_frame(&project, at, project.width, project.height, Framing::Crop { offset: 0.0 })?;
                image.write_png(&out)?;
                Ok(out)
            })
            .unwrap_or_else(|e| Err(e.into()));
            let _ = tx.send(result.map_err(|e| format!("{e:#}")));
            ctx.request_repaint();
        })
        .expect("spawn frame thread");
    app.windows.frame_job = Some(FrameJob { rx, what: What::Png { path } });
    app.status = Some("Rendering the frame…".into());
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_core::{Rational, Source, SourceAudio, SourceVideo, TextClip};

    fn secs(s: f64) -> Time {
        Time::from_seconds(s)
    }

    fn project() -> (Project, Vec<ClipId>) {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let s = p.add_source(Source {
            id: 0,
            path: "a.mp4".into(),
            name: "a.mp4".into(),
            duration: secs(30.0),
            video: Some(SourceVideo {
                width: 1280,
                height: 720,
                frame_rate: Rational::new(60, 1),
                codec: "h264".into(),
                bit_rate: 0,
                kind: Default::default(),
            }),
            audio: vec![SourceAudio { stream: 1, channels: 2, sample_rate: 48000, title: None }],
            fingerprint: None,
        });
        let ids = p.place_source(s, Time::ZERO);
        (p, ids)
    }

    #[test]
    fn the_target_is_a_selected_video_clip_else_the_one_under_the_playhead() {
        let (mut p, ids) = project();
        let none = Default::default();
        assert_eq!(target(&p, &none, secs(5.0)), Some(ids[0]));
        assert_eq!(target(&p, &none, secs(40.0)), None, "past the clip");
        // Selecting only the linked audio still freezes the picture under the playhead.
        let audio: std::collections::BTreeSet<_> = [ids[1]].into();
        assert_eq!(target(&p, &audio, secs(5.0)), Some(ids[0]));
        // Text has nothing to freeze, even when it is on top.
        p.add_text(TextClip::new("hi"), Time::ZERO, secs(10.0), 1);
        assert_eq!(target(&p, &none, secs(5.0)), Some(ids[0]));
    }

    #[test]
    fn a_clip_alone_is_the_plain_source_frame_at_the_source_size() {
        let (mut p, ids) = project();
        p.set_transform(ids[0], void_core::Transform { x: 0.2, y: 0.0, scale: 0.5, opacity: 0.5 });
        p.set_crop(&[ids[0]], void_core::Crop { left: 0.2, ..void_core::Crop::NONE });
        p.add_zoom(secs(1.0), secs(2.0));
        p.add_blur(secs(1.0), secs(2.0));
        p.add_marker(secs(1.0), "m");
        p.add_text(TextClip::new("hi"), Time::ZERO, secs(10.0), 1);
        let a = clip_alone(&p, ids[0]).unwrap();
        assert_eq!((a.width, a.height), (1280, 720));
        assert_eq!(a.tracks.len(), 1);
        assert_eq!(a.tracks[0].clips.len(), 1);
        let c = &a.tracks[0].clips[0];
        assert_eq!((c.transform, c.crop), (void_core::Transform::IDENTITY, void_core::Crop::NONE));
        assert!(a.zooms.is_empty() && a.blurs.is_empty() && a.markers.is_empty());
        // The same source time as in the edited project.
        assert_eq!(c.source_time(secs(3.0)), p.clip(ids[0]).unwrap().1.source_time(secs(3.0)));
        assert!(clip_alone(&p, 9999).is_none());
    }

    #[test]
    fn saved_frames_end_in_png() {
        assert_eq!(with_png_extension(Path::new("/a/b/shot")), PathBuf::from("/a/b/shot.png"));
        assert_eq!(with_png_extension(Path::new("/a/b/shot.PNG")), PathBuf::from("/a/b/shot.PNG"));
        assert_eq!(with_png_extension(Path::new("/a/b/shot.v2")), PathBuf::from("/a/b/shot.v2.png"));
    }

    #[test]
    fn file_names_are_safe_and_unique() {
        assert_eq!(slug("My clip (final).mp4"), "My-clip-final-mp4");
        assert_eq!(slug("日本語 clip"), "日本語-clip");
        assert!(slug(&"x".repeat(100)).len() == 32);
        let dir = std::env::temp_dir().join(format!("void-frames-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(unique_path(&dir, "f", "png"), dir.join("f.png"));
        std::fs::write(dir.join("f.png"), b"x").unwrap();
        std::fs::write(dir.join("f-2.png"), b"x").unwrap();
        assert_eq!(unique_path(&dir, "f", "png"), dir.join("f-3.png"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The whole chain on real media: render the clip alone, write the PNG,
    /// import it, freeze, and the hold shows the frame it replaced. Skips
    /// itself without ffmpeg or a GPU.
    #[test]
    fn a_freeze_shows_the_frame_it_holds() {
        if void_render::headless_device().is_none() {
            eprintln!("SKIPPED: no GPU adapter");
            return;
        }
        let dir = std::env::temp_dir().join(format!("void-freeze-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip_path = dir.join("src.mp4");
        let made = void_media::process::command(void_media::tools::ffmpeg())
            .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30:duration=4"])
            .args(["-c:v", "libx264", "-qp", "12", "-pix_fmt", "yuv420p", "-y"])
            .arg(&clip_path)
            .status();
        if !made.is_ok_and(|s| s.success()) {
            eprintln!("SKIPPED: no ffmpeg");
            return;
        }
        let mut p = Project::new(Rational::new(30, 1), 640, 360);
        let src = p.add_source(void_engine::probe_source(&clip_path).unwrap());
        let ids = p.place_source(src, Time::ZERO);
        let at = secs(2.0);
        let fit = Framing::Crop { offset: 0.0 };
        let before = render_frame(&p, at, 640, 360, fit).unwrap();

        let alone = clip_alone(&p, ids[0]).unwrap();
        let png = dir.join("freeze.png");
        render_frame(&alone, at, alone.width, alone.height, fit).unwrap().write_png(&png).unwrap();
        let still = void_engine::probe_source(&png).unwrap();
        assert_eq!(still.video.as_ref().unwrap().kind, void_core::VideoKind::Still);
        let id = p.add_source(still);
        let hold = p.freeze_frame(ids[0], at, secs(1.5), id).unwrap();
        assert_eq!(p.clip(hold).unwrap().1.start, at);

        // Every moment of the hold is the frame at `at` (to PNG's exactness)...
        for t in [2.0, 2.7, 3.45] {
            let shown = render_frame(&p, secs(t), 640, 360, fit).unwrap();
            let err = shown.rgba.iter().zip(&before.rgba).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>()
                / shown.rgba.len() as f64;
            assert!(err < 0.5, "hold at {t} s differs from the frozen frame: {err}");
        }
        // ...and after it the clip resumes where it left off: its picture at
        // 3.5 s is the one the source showed at 2.0 s.
        let resumed = render_frame(&p, secs(3.5), 640, 360, fit).unwrap();
        let err = resumed.rgba.iter().zip(&before.rgba).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>()
            / resumed.rgba.len() as f64;
        assert!(err < 1.0, "the clip resumes at the frame it froze: {err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
