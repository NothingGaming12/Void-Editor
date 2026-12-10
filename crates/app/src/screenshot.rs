//! `--screenshot PATH [--screenshot-ui WHAT] [--zoom F]`: render the window,
//! save one frame as a binary PPM and quit. Used to compare the UI before and
//! after visual changes (text, icons) on the real renderer, at scale 1 and at
//! a fractional scale (`--zoom 1.25` multiplies `pixels_per_point`).

use crate::app::EditorApp;
use std::path::PathBuf;

/// Frames to let the UI settle (fonts, thumbnails, window size) before the shot.
const SETTLE_FRAMES: u32 = 45;

pub struct Shot {
    pub path: PathBuf,
    /// What to show: `main` (default), `new-project`, `export`,
    /// `export-advanced`, `export-dual`, `queue`, `export-back` (Advanced then back to Simple),
    /// `shortcuts`, `bleep`, `history` (after a few edits and an undo), `freeze`, `sounds` (the Sounds tab on the folder in `VOID_SOUNDS_DIR`),
    /// `speed-ramp` (a dip on the first clip, then the dialog editing it),
    /// `prefs` / `prefs-<section>` / `prefs-search-<words>` (the Preferences window),
    /// `properties` (the first clip selected: the properties card),
    /// `menu-file` (the File menu open), `media-menu` / `track-menu` (the context menu of the first
    /// media item / the last track header), `export-focus` (the Export dialog after three Tabs:
    /// keyboard focus rings), `hover-toolbar` (the pointer over a tool bar button).
    pub ui: String,
    frame: u32,
    requested: bool,
}

impl Shot {
    pub fn new(path: PathBuf, ui: Option<String>) -> Self {
        Self { path, ui: ui.unwrap_or_else(|| "main".into()), frame: 0, requested: false }
    }
}

/// Called at the start of every frame while a shot is pending.
/// Screenshots only: a section asked for with [`scroll_to`] scrolls itself to
/// the top of its panel (`tag` names it); nothing happens in a normal run.
pub fn scroll_here(ui: &mut egui::Ui, tag: &str) {
    let id = egui::Id::unique("screenshot-scroll");
    if ui.ctx().data(|d| d.get_temp::<String>(id)).is_some_and(|t| t == tag) {
        ui.scroll_to_cursor(Some(egui::Align::Min));
    }
}

/// Ask the section `tag` to scroll into view (see [`scroll_here`]).
fn scroll_to(ctx: &egui::Context, tag: &str) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("screenshot-scroll"), tag.to_owned()));
}

pub fn step(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(shot) = app.launch.screenshot.as_mut() else { return };
    shot.frame += 1;
    let frame = shot.frame;
    // `<name>-narrow`: the same target with the properties panel at its
    // narrowest; `<name>-w<N>`: at N points.
    let (ui, props_width) = match shot.ui.rsplit_once('-') {
        Some((base, "narrow")) => (base.to_owned(), Some(crate::style::PROPS_MIN_W)),
        Some((base, w)) if w.strip_prefix('w').and_then(|n| n.parse::<f32>().ok()).is_some() => {
            (base.to_owned(), w[1..].parse().ok())
        }
        _ => (shot.ui.clone(), None),
    };
    ctx.request_repaint();
    if frame == 3 {
        if props_width.is_some() {
            app.launch.props_width = props_width;
        }
        match ui.as_str() {
            "new-project" => app.open_new_project_dialog(),
            "export" | "export-advanced" | "export-back" | "export-focus" => {
                app.export.dialog.open = true;
                app.export.dialog.simple = matches!(ui.as_str(), "export" | "export-focus");
            }
            "export-dual" => {
                app.export.dialog.open = true;
                app.export.dialog.simple = false;
                app.export.dialog.dual = true;
                app.export.dialog.dual_offset = 0.4;
            }
            "queue" => {
                // A scratch queue: the real one lives in the user's cache.
                let dir = std::env::temp_dir().join(format!("void-queue-shot-{}", std::process::id()));
                app.export.queue = void_engine::queue::RenderQueue::open(&dir);
                let project = app.project.clone();
                for name in ["clip.mp4", "clip-vertical.mp4"] {
                    let s = void_engine::export::ExportSettings { path: dir.join(name), ..Default::default() };
                    let _ = app.export.queue.add(&project, "Episode 12", s, false);
                }
                app.export.show_queue = true;
            }
            "shortcuts" => app.run(crate::keymap::Action::CheatSheet, ctx),
            // `prefs` (General), `prefs-<section>` (`prefs-storage`, `prefs-keyboard`, …)
            // or `prefs-search-<words>`.
            p if p == "prefs" || p.starts_with("prefs-") => {
                use crate::prefs_ui::Section;
                app.windows.prefs.open = true;
                let rest = p.strip_prefix("prefs-").unwrap_or("general");
                if let Some(q) = rest.strip_prefix("search-") {
                    app.windows.prefs.query = q.replace('-', " ");
                } else if let Some(s) = Section::ALL.into_iter().find(|s| s.title().to_lowercase().starts_with(rest)) {
                    app.windows.prefs.section = s;
                }
            }
            "keymap-welcome" => app.run(crate::keymap::Action::KeymapPresets, ctx),
            "bleep" => app.windows.bleep.open(),
            "onboarding" | "onboarding-media" | "onboarding-timeline" | "onboarding-last" => {
                app.windows.onboarding.start(app.keymap.preset(), true);
                app.windows.onboarding.step = match ui.as_str() {
                    "onboarding-media" => 1,
                    "onboarding-timeline" => 3,
                    "onboarding-last" => crate::onboarding::STEPS.len() - 1,
                    _ => 0,
                };
            }
            "report" => app.windows.report.open_bug(),
            "history" => {
                use crate::keymap::Action;
                for action in [Action::AddMarker, Action::Split, Action::ToggleSnap, Action::AddMarker] {
                    app.player.seek(void_core::Time::from_seconds(2.0 + app.history.position() as f64));
                    app.run(action, ctx);
                }
                app.run(Action::Undo, ctx);
                app.windows.show_history = true;
            }
            "silence" => {
                app.player.seek(void_core::Time::from_seconds(1.0));
                app.run(crate::keymap::Action::RemoveSilence, ctx);
            }
            "sounds" => app.show_sounds_for_screenshot(),
            "caption-style" => {
                // One word-timed caption, selected, in the Karaoke style.
                use void_core::{BuiltinCaptionStyle, CaptionItem, CaptionStyle, CaptionWord, Time, Transform};
                let t = Time::from_seconds;
                let w = |from, to, a: f64, b: f64| CaptionWord { from, to, start: t(a), end: t(b) };
                let items = [CaptionItem {
                    start: t(1.0),
                    duration: t(3.0),
                    text: "Hello big world".into(),
                    words: vec![w(0, 5, 0.0, 0.8), w(6, 9, 0.9, 1.6), w(10, 15, 1.7, 2.6)],
                }];
                let style =
                    CaptionStyle::builtin(BuiltinCaptionStyle::Karaoke, [app.project.width, app.project.height]);
                let mut ids = vec![];
                app.edit("Add captions", |p| {
                    let text = style.style_for(p.height);
                    if let Some((set, clips)) = p.add_caption_set(&items, &text, Transform::IDENTITY) {
                        p.apply_caption_style(set, &style);
                        ids = clips;
                    }
                    true
                });
                app.selection = ids.into_iter().collect();
                app.player.seek(t(2.2));
            }
            "speed-ramp" => {
                app.player.seek(void_core::Time::from_seconds(3.0));
                app.selection.clear();
                crate::ramp_ui::open(app);
                crate::ramp_ui::apply_now(app);
                app.player.seek(void_core::Time::from_seconds(3.0));
                crate::ramp_ui::open(app);
            }
            "camera" | "camera-glide" => {
                // A zoom block with a recorded path (or a glide), selected, paused.
                use void_core::{Recorder, Time};
                let t = Time::from_seconds;
                let mut id = None;
                app.edit("Add zoom", |p| {
                    id = p.add_zoom(t(1.0), t(4.0));
                    id.is_some()
                });
                if let Some(id) = id {
                    let mut z = app.project.zoom(id).cloned().expect("just added");
                    let fps = app.project.frame_rate;
                    if ui == "camera" {
                        let mut rec = Recorder::new((z.start, z.end()), fps);
                        for n in 0..(4 * fps.num / fps.den) {
                            let s = n as f32 / (fps.num / fps.den) as f32;
                            rec.sample(
                                z.start + Time::from_frame(n, fps),
                                [0.3 + 0.1 * s, 0.5 + 0.15 * (s * 2.0).sin()],
                            );
                        }
                        z.apply_take((z.start, z.end()), rec.samples(), fps);
                    } else {
                        z = crate::zoom_ui::with_mode(&z, crate::zoom_ui::Mode::Glide, z.start);
                    }
                    app.edit("Record camera", |p| p.set_zoom(id, &z));
                    app.selection = [id].into_iter().collect();
                    app.player.seek(t(2.6));
                }
            }
            "text-props" => {
                // A text clip with outline, shadow and box on, selected.
                let t = void_core::Time::from_seconds;
                let mut id = None;
                app.edit("Add text", |p| {
                    let mut c = void_core::TextClip::new("Subscribe");
                    c.style.shadow_distance = 6.0;
                    c.style.box_color[3] = 190;
                    id = Some(p.add_text(c, t(0.0), t(4.0), 1));
                    true
                });
                app.selection = id.into_iter().collect();
                app.player.seek(t(1.0));
                scroll_to(ctx, "text-effects");
            }
            "freeze" => {
                app.player.seek(void_core::Time::from_seconds(3.0));
                app.run(crate::keymap::Action::FreezeFrame, ctx);
            }
            _ => {}
        }
    }
    if frame == SETTLE_FRAMES / 2 && ui == "export-back" {
        app.export.dialog.simple = true;
    }
    if frame == SETTLE_FRAMES / 2 && ui == "shape-props" {
        // The first arrow shape (else any shape) selected, with a drop shadow:
        // the shape properties with their widest rows.
        let shapes = || app.project.tracks.iter().flat_map(|t| t.clips.iter()).filter(|c| c.shape.is_some());
        let arrow = shapes().find(|c| c.shape.as_ref().is_some_and(|s| s.kind == void_core::ShapeKind::Arrow));
        if let Some(id) = arrow.or_else(|| shapes().next()).map(|c| c.id) {
            app.edit("Shadow", |p| p.update_shapes(&[id], |s| s.style.shadow = Some(Default::default())));
            app.selection = [id].into_iter().collect();
        }
    }
    if frame == SETTLE_FRAMES / 2 && ui == "properties" {
        // The first clip selected: the properties card with real rows.
        let first = app.project.tracks.iter().find_map(|t| t.clips.first().map(|c| c.id));
        app.selection = first.into_iter().collect();
    }
    let Some(shot) = app.launch.screenshot.as_mut() else { return };
    if frame == SETTLE_FRAMES && !shot.requested {
        shot.requested = true;
        let path = shot.path.clone();
        let ppp = ctx.pixels_per_point();
        let done = ctx.clone();
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |image| {
            let [w, h] = image.size;
            let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
            ppm.extend(image.pixels.iter().flat_map(|c| [c.r(), c.g(), c.b()]));
            match std::fs::write(&path, ppm) {
                Ok(()) => println!("screenshot: {} ({w}x{h}, {ppp} px per point)", path.display()),
                Err(e) => eprintln!("screenshot: couldn't write {}: {e}", path.display()),
            }
            done.send_viewport_cmd(egui::ViewportCommand::Close);
            done.request_repaint();
        })));
    }
}

/// Synthetic input for the targets that show a menu, a hover or keyboard
/// focus (`raw_input_hook`, before each frame of a screenshot run): a click or
/// key presses at a fixed frame, at a place taken from the last frame's layout.
pub fn input(app: &EditorApp, raw: &mut egui::RawInput) {
    let Some(shot) = app.launch.screenshot.as_ref() else { return };
    let frame = shot.frame + 1; // the frame `raw` is for
    let rects = &app.windows.onboarding.rects;
    let point = match shot.ui.as_str() {
        "menu-file" => Some((egui::pos2(20.0, 14.0), egui::PointerButton::Primary)),
        "media-menu" => rects.media.map(|r| (r.left_top() + egui::vec2(60.0, 60.0), egui::PointerButton::Secondary)),
        "track-menu" => {
            rects.timeline.map(|r| (egui::pos2(r.left() + 40.0, r.top() + 110.0), egui::PointerButton::Secondary))
        }
        "hover-toolbar" => {
            rects.timeline.map(|r| (r.left_top() + egui::vec2(43.0, -16.0), egui::PointerButton::Middle))
        }
        _ => None,
    };
    // The input lands about 30 frames before the capture, so what it opens
    // has finished opening (menus fade and scale in over `dur::OPEN`) even
    // on a high refresh rate display.
    if let Some((at, button)) = point {
        if frame == SETTLE_FRAMES - 34 {
            raw.events.push(egui::Event::PointerMoved(at));
        }
        // Press and release on separate frames, like a real click. A middle
        // "click" only hovers (nothing in the bars reacts to it).
        let step = frame.wrapping_sub(SETTLE_FRAMES - 32);
        if step < 2 && button != egui::PointerButton::Middle {
            let pressed = step == 0;
            raw.events.push(egui::Event::PointerButton { pos: at, button, pressed, modifiers: Default::default() });
        }
    }
    if shot.ui == "export-focus" && (SETTLE_FRAMES - 36..SETTLE_FRAMES - 30).contains(&frame) {
        // Keyboard focus moves only in a focused window (the shot's window may not have it).
        raw.focused = true;
        let pressed = frame % 2 == 0;
        raw.events.push(egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Default::default(),
        });
    }
}
