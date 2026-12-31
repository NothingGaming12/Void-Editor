//! `--screenshot PATH [--screenshot-ui WHAT] [--zoom F]`: render the window,
//! save one frame as a binary PPM and quit. Used to compare the UI before and
//! after visual changes (text, icons) on the real renderer, at scale 1 and at
//! a fractional scale (`--zoom 1.25` multiplies `pixels_per_point`).

use crate::app::EditorApp;
use std::path::PathBuf;

/// Frames to let the UI settle (fonts, thumbnails, window size) before the shot.
const SETTLE_FRAMES: u32 = 45;
/// Longest wait for thumbnails, waveforms, proxies and the sound list.
const MEDIA_WAIT_SECS: f32 = 30.0;

pub struct Shot {
    pub path: PathBuf,
    /// What to show: `main` (default), `new-project`, `export`,
    /// `export-advanced`, `export-dual` (`-crop`: scrolled to the crop window; `-simple`), `queue`, `export-back` (Advanced then back to Simple),
    /// `shortcuts`, `captions` (the Auto captions window), `bleep`, `history` (after a few edits and an undo), `freeze`, `versions`, `sounds` (the Sounds tab on the folder in `VOID_SOUNDS_DIR`),
    /// `caption-stack` (two generated captions at once, the upper one selected),
    /// `speed-ramp` (a dip on the first clip, then the dialog editing it),
    /// `prefs` / `prefs-<section>` / `prefs-search-<words>` (the Preferences window), `prefs-statistics-rows` (scrolled to the figures), `prefs-statistics-bottom` (to the switch at the bottom),
    /// `properties` (the first clip selected: the properties card), `properties-<y>` (the same,
    /// scrolled down by `y` points) and `properties-<y>-<cx>-<cy>` (then a click at that point),
    /// `transition-<n>` (the `n`th transition selected, from 0, the playhead on it),
    /// `transition-<n>-<cx>-<cy>` (then a click there), `transition-menu` (a right-click on the first),
    /// `theme-editor` (a copy of the chosen theme), `theme-import`, `theme-notice`,
    /// `menu-file` (the File menu open), `media-menu` / `track-menu` (the context menu of the first
    /// media item / the last track header), `export-focus` (the Export dialog after three Tabs:
    /// keyboard focus rings), `hover-toolbar` (the pointer over a tool bar button).
    /// `look-on` / `look-off` (the look switched while running, as in Preferences).
    /// Timeline targets (a tall timeline fitted to the project, the playhead at 33 s; made for
    /// `void-bench timeline` projects): `tl-main`, `tl-select` (clips, a block and a transition
    /// selected), `tl-hover` (the pointer over a clip), `tl-marker` (over a marker), `tl-drag` (a
    /// clip being moved), `tl-box` (a selection box being drawn), `tl-drop` (a media item dragged
    /// over the lanes), `tl-zoomin` (zoomed in on 26 s at 160 px/s).
    pub ui: String,
    /// `--screenshot-at SECONDS`: with the playhead there.
    pub at: Option<f64>,
    /// `--screenshot-size WxH`: wait (up to about 10 s) until the window has
    /// this physical size before settling, so shots of one size compare (the
    /// window manager sizes the window; see docs/design/restyle-2/README.md).
    pub size: Option<[u32; 2]>,
    /// `--screenshot-input STEPS`: played once the target is up, before the shot.
    pub script: Script,
    frame: u32,
    waited: u32,
    /// When the first frame ran (thumbnails, waveforms and proxies finish first, see [`MEDIA_WAIT_SECS`]).
    started: Option<std::time::Instant>,
    requested: bool,
}

impl Shot {
    pub fn new(path: PathBuf, ui: Option<String>, size: Option<[u32; 2]>) -> Self {
        Self {
            path,
            ui: ui.unwrap_or_else(|| "main".into()),
            at: None,
            size,
            script: Script::default(),
            frame: 0,
            waited: 0,
            started: None,
            requested: false,
        }
    }
}

/// Real input for a shot, one step after the other, separated by `;`:
/// `click:Edit`, `rclick:V1`, `hover:Export…` (the middle of the text on top
/// that reads so; `#2` after it: the second such text), `click:@120,40` (at a
/// point; negative from the right and bottom), `scroll:-200`, `key:Escape`,
/// `key:Ctrl+Shift+Z`, `text:words`, `drag:@10,20>@200,20` (press, move, let
/// go), `hold:` (the same, without letting go), `release:`. Also `ui:NAME`
/// (another `--screenshot-ui` target), `look:NAME`, `theme:ID`, `size:1280x720`,
/// `zoom:1.5`, `reset:` (close every window), `seek:SECONDS`, `play:` (or pause), `wait:` and, for many
/// pictures in one run, `shot:NAME` (`<path>-NAME.ppm`) and `film:NAME,20` (the
/// next 20 frames, while the steps after it play). Prints each text of a shot
/// that is cut off, outside the window or on top of another, and the look in force.
#[derive(Default)]
pub struct Script {
    steps: Vec<(String, String)>,
    tick: u32,
    /// Where the pointer is for the current step.
    at: Option<egui::Pos2>,
    window: egui::Vec2,
    /// Where a drag in progress starts and ends.
    held: Option<(egui::Pos2, egui::Pos2)>,
    /// The texts of the last frame, back to front.
    texts: Vec<Seen>,
    /// Frames still to be filmed: the name and the next frame's number, and how many are left.
    film: Option<(String, u32, u32)>,
    filming: Option<std::time::Instant>,
}

/// A text of the last frame: what, where, the part shown, and in which layer.
struct Seen {
    text: String,
    rect: egui::Rect,
    clip: egui::Rect,
    layer: usize,
}

/// Frames a step takes: what it opens has finished opening.
const STEP_FRAMES: u32 = 36;

impl Script {
    pub fn parse(steps: &str) -> Self {
        let step = |s: &str| s.trim().split_once(':').map(|(a, b)| (a.to_owned(), b.to_owned()));
        Self { steps: steps.split(';').filter_map(step).collect(), ..Default::default() }
    }

    fn step(&self) -> Option<&(String, String)> {
        self.steps.get((self.tick / STEP_FRAMES) as usize)
    }

    /// Where the step's `target` is in the last frame.
    fn find(&self, target: &str) -> Option<egui::Pos2> {
        if let Some((x, y)) = target.strip_prefix('@').and_then(|p| p.split_once(',')) {
            let from = |v: &str, side: f32| v.parse::<f32>().ok().map(|n| if n < 0.0 { side + n } else { n });
            return Some(egui::pos2(from(x, self.window.x)?, from(y, self.window.y)?));
        }
        let (name, n) = target.rsplit_once('#').and_then(|(t, n)| Some((t, n.parse().ok()?))).unwrap_or((target, 1));
        let hits = self.texts.iter().rev().filter(|t| t.text == name && t.rect.intersects(t.clip));
        hits.map(|t| t.rect.intersect(t.clip).center()).nth(n - 1)
    }

    fn input(&mut self, raw: &mut egui::RawInput) {
        let Some((what, target)) = self.step().cloned() else { return };
        let part = self.tick % STEP_FRAMES;
        let button = if what == "rclick" { egui::PointerButton::Secondary } else { egui::PointerButton::Primary };
        let press = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        match (what.as_str(), part) {
            // Pressed on the first frame, moved over sixteen, let go at the end.
            ("drag" | "hold", _) => {
                let ends = target.split_once('>').and_then(|(a, b)| Some((self.find(a)?, self.find(b)?)));
                if part == 0 {
                    self.held = ends;
                    if ends.is_none() {
                        println!("screenshot: can't drag \"{target}\"");
                    }
                }
                if let Some((from, to)) = self.held {
                    match part {
                        0 => raw.events.push(egui::Event::PointerMoved(from)),
                        2 => raw.events.push(press(from, true)),
                        3..=18 => {
                            let at = from + (to - from) * ((part - 2) as f32 / 16.0);
                            self.at = Some(at);
                            raw.events.push(egui::Event::PointerMoved(at));
                        }
                        22 if what == "drag" => raw.events.push(press(to, false)),
                        _ => {}
                    }
                }
            }
            ("release", 0) => raw.events.extend(self.at.map(|at| press(at, false))),
            ("click" | "rclick" | "hover", 0) => {
                self.at = self.find(&target);
                match self.at {
                    Some(at) => raw.events.push(egui::Event::PointerMoved(at)),
                    None => println!("screenshot: nothing reads \"{target}\""),
                }
            }
            ("click" | "rclick", 2 | 3) => {
                if let Some(pos) = self.at {
                    let modifiers = Default::default();
                    raw.events.push(egui::Event::PointerButton { pos, button, pressed: part == 2, modifiers });
                }
            }
            ("scroll", 0..8) => raw.events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, target.parse::<f32>().unwrap_or(0.0) / 8.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: Default::default(),
            }),
            ("key", 0 | 1) => {
                let name = target.rsplit('+').next().unwrap_or(&target);
                let with = |m: &str| target.split('+').any(|p| p == m);
                let modifiers = egui::Modifiers {
                    alt: with("Alt"),
                    ctrl: with("Ctrl"),
                    shift: with("Shift"),
                    command: with("Ctrl"),
                    ..Default::default()
                };
                raw.events.push(egui::Event::ModifiersChanged(if part == 0 { modifiers } else { Default::default() }));
                if let Some(key) = egui::Key::from_name(name) {
                    raw.focused = true;
                    raw.events.push(egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: part == 0,
                        repeat: false,
                        modifiers,
                    });
                }
            }
            ("text", 0) => raw.events.push(egui::Event::Text(target)),
            _ => {}
        }
        self.tick += 1;
    }

    /// Texts cut off by what they are in, or by the window (a scrolled list's
    /// are not reported in full), and texts of one layer that lie on each other.
    fn report(&self, window: egui::Rect) {
        let shown = |t: &Seen| t.rect.intersect(t.clip).intersect(window);
        for (i, t) in self.texts.iter().enumerate() {
            let (r, seen) = (t.rect, shown(t));
            if !seen.is_positive() || t.text.trim().is_empty() {
                continue;
            }
            if seen.width() < r.width() - 1.5 || seen.height() < r.height() * 0.6 {
                println!("cut: \"{}\" {r:?} shown {seen:?}", t.text);
            }
            for o in &self.texts[i + 1..] {
                let both = seen.intersect(shown(o));
                if o.layer == t.layer && both.width() > 2.0 && both.height() > 4.0 && !o.text.trim().is_empty() {
                    println!("overlap: \"{}\" and \"{}\" at {both:?}", t.text, o.text);
                }
            }
        }
    }
}

/// End of a frame, before a look repaints it: remember every text and where it is.
pub fn remember_texts(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(shot) = app.launch.screenshot.as_mut().filter(|s| !s.script.steps.is_empty()) else { return };
    let layers: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
    let texts = &mut shot.script.texts;
    texts.clear();
    fn add(shape: &egui::Shape, clip: egui::Rect, layer: usize, texts: &mut Vec<Seen>) {
        match shape {
            egui::Shape::Text(t) => {
                texts.push(Seen {
                    text: t.galley.text().to_owned(),
                    rect: t.galley.rect.translate(t.pos.to_vec2()),
                    clip,
                    layer,
                });
            }
            egui::Shape::Vec(list) => list.iter().for_each(|s| add(s, clip, layer, texts)),
            _ => {}
        }
    }
    ctx.graphics(|g| {
        for (n, layer) in layers.into_iter().enumerate() {
            for s in g.get(layer).into_iter().flat_map(|l| l.all_entries()) {
                add(&s.shape, s.clip_rect, n, texts);
            }
        }
    });
}

/// Screenshots: time `secs` on the row of the `n`th video track from V1
/// (`Some`), or on the zoom lane (`None`), in the last frame's timeline.
fn timeline_point(app: &EditorApp, video: Option<usize>, secs: f64) -> Option<egui::Pos2> {
    let full = app.windows.onboarding.rects.timeline?;
    let project = app.player.project();
    let track = match video {
        Some(n) => Some(project.tracks_of(void_core::TrackKind::Video).nth(n)?.id),
        None => None,
    };
    app.view.timeline.shot_point(project, full, track, void_core::Time::from_seconds(secs))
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
    if let Some([w, h]) = shot.size {
        let size = ctx.content_rect().size() * ctx.pixels_per_point();
        let matches = (size.x.round() as u32, size.y.round() as u32) == (w, h);
        if !matches && shot.waited < 1200 {
            if shot.waited == 0 {
                // Tiling window managers size the window themselves; elsewhere ask for it.
                let points = egui::vec2(w as f32, h as f32) / ctx.pixels_per_point();
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(points));
            }
            shot.waited += 1;
            ctx.request_repaint();
            return;
        }
    }
    // Thumbnails, waveforms and proxies come in first, then whatever the
    // target opened (the sound list), for a limited time.
    let started = *shot.started.get_or_insert_with(std::time::Instant::now);
    let jobs = &app.jobs;
    let busy = match shot.frame {
        2 => {
            jobs.thumb_worker.busy() || jobs.waveforms.busy() || jobs.use_proxies && jobs.proxies.busy() || {
                // A moment for them to be asked for at all.
                started.elapsed().as_secs_f32() < 0.5
            }
        }
        6 => app.panels.sounds.scanning() || app.panels.online.waiting(),
        _ => false,
    };
    if busy && started.elapsed().as_secs_f32() < MEDIA_WAIT_SECS {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        return;
    }
    if shot.frame == SETTLE_FRAMES - 1 && shot.script.step().is_some() {
        // The input script runs first (`input` counts its frames).
        return script_step(app, ctx);
    }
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
        if let Some(at) = shot.at {
            app.player.seek(void_core::Time::from_seconds(at));
        }
        if ui.starts_with("tl-") {
            app.launch.timeline_height = Some((ctx.content_rect().height() * 0.62).round());
            app.view.timeline.request_fit(app.player.duration());
            app.player.seek(void_core::Time::from_seconds(33.0));
        }
        show(app, ctx, &ui);
    }
    // look-round-on, look-round-aero, look-round-pixel: there and back again.
    if frame == SETTLE_FRAMES / 4 && ui.starts_with("look-round-") {
        app.settings.look = match ui.as_str() {
            "look-round-aero" => crate::looks::LookId::FrutigerAero,
            "look-round-pixel" => crate::looks::LookId::CozyPixel,
            _ => crate::looks::LookId::LiquidGlass,
        }
        .key()
        .into();
    }
    if frame == SETTLE_FRAMES / 2 && ui.starts_with("look-") {
        // look-on, look-aero, look-pixel, look-off: switch while running.
        app.settings.look = match ui.as_str() {
            "look-on" => crate::looks::LookId::LiquidGlass,
            "look-aero" => crate::looks::LookId::FrutigerAero,
            "look-pixel" => crate::looks::LookId::CozyPixel,
            _ => crate::looks::LookId::Default,
        }
        .key()
        .into();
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
    if frame == SETTLE_FRAMES / 2 && ui == "tl-zoomin" {
        app.view.timeline.px_per_sec = 160.0;
        app.view.timeline.scroll = 26.0;
    }
    if frame == SETTLE_FRAMES / 2 && ui == "tl-select" {
        // A clip on V1 with its linked audio, a sound effect, a zoom block and a transition.
        let p = &app.project;
        let v1 = p.tracks_of(void_core::TrackKind::Video).next().and_then(|t| t.clips.get(4)).map(|c| c.id);
        let mut ids: Vec<_> = p.with_links(&v1.into_iter().collect::<Vec<_>>());
        ids.extend(p.tracks_of(void_core::TrackKind::Audio).last().and_then(|t| t.clips.get(2)).map(|c| c.id));
        ids.extend(p.zooms.get(1).map(|z| z.id));
        ids.extend(p.blurs.get(1).map(|b| b.id));
        ids.extend(p.transitions().get(1).map(|t| t.transition.id));
        app.selection = ids.into_iter().collect();
    }
    if frame == SETTLE_FRAMES / 2
        && ui == "tl-drop"
        && let Some(src) = app.project.sources.first().map(|s| s.id)
    {
        egui::DragAndDrop::set_payload(ctx, src);
    }
    if frame == 2
        && let Some(n) = ui.strip_prefix("transition-")
    {
        let n = n.split('-').next().and_then(|n| n.parse().ok()).unwrap_or(0);
        if let Some(t) = app.project.transitions().get(n).copied() {
            app.player.seek(t.cut);
            app.selection = [t.transition.id].into();
        }
    }
    let scrolled = properties_target(&ui).is_some();
    if (frame == SETTLE_FRAMES / 2 && ui == "properties") || (frame == 2 && scrolled) {
        // The first clip selected: the properties card with real rows.
        let first = app.project.tracks.iter().find_map(|t| t.clips.first().map(|c| c.id));
        app.selection = first.into_iter().collect();
    }
    let Some(shot) = app.launch.screenshot.as_mut() else { return };
    if frame == SETTLE_FRAMES && !shot.requested {
        shot.requested = true;
        if !shot.script.steps.is_empty() {
            shot.script.report(ctx.content_rect());
            println!("look: {}, saved: {}", crate::looks::current().key(), app.settings.look);
        }
        capture(ctx, shot.path.clone(), true);
    }
}

/// Open the target `ui`.
fn show(app: &mut EditorApp, ctx: &egui::Context, ui: &str) {
    match ui {
        "new-project" => app.open_new_project_dialog(),
        // The first audio track as the voice, a new one as music.
        "ducking" => {
            app.edit("Music ducking", |p| {
                let voice = p.tracks_of(void_core::TrackKind::Audio).next().map(|t| t.id);
                let music = p.add_track(void_core::TrackKind::Audio);
                p.set_duck_role(music, void_core::DuckRole::Music);
                voice.is_some_and(|v| p.set_duck_role(v, void_core::DuckRole::Voice))
            });
            app.selection.clear();
        }
        // Two templates of the open project; `-new` starts a project from the first.
        "templates" | "templates-save" | "templates-new" | "templates-created" => {
            let first = app.project.tracks.iter().flat_map(|t| t.clips.iter()).map(|c| c.id).next();
            app.selection = first.into_iter().collect();
            app.open_save_template();
            if ui != "templates-save" {
                let root = crate::templates::root();
                let f = app.template_file(&first.into_iter().collect::<Vec<_>>());
                for name in ["Long videos", "Shorts with intro"] {
                    let _ = crate::templates::save(&root.join(format!("{name}.void")), &f);
                }
                app.windows.templates.open();
            }
            // Its intro is made missing first: reported, not fatal.
            if ui == "templates-created" {
                app.windows.templates.close();
                let root = crate::templates::root();
                let mut f = app.template_file(&first.into_iter().collect::<Vec<_>>());
                for s in f.project.sources.iter_mut() {
                    s.path = root.join("gone.mp4");
                }
                let t = root.join("Long videos.void");
                let _ = crate::templates::save(&t, &f);
                app.create_project(&crate::new_project::NewProjectSpec {
                    parent: root.join("made"),
                    name: "From template".into(),
                    width: 1080,
                    height: 1920,
                    fps: 30,
                    ntsc: false,
                    template: Some(t),
                });
            }
            if ui == "templates-new" {
                app.windows.templates.close();
                app.open_new_project_dialog();
                app.windows
                    .new_project
                    .choose_template(crate::templates::list(&crate::templates::root()).into_iter().next());
            }
        }
        "export" | "export-advanced" | "export-back" | "export-focus" => {
            app.export.dialog.open = true;
            app.export.dialog.simple = matches!(ui, "export" | "export-focus");
            app.export.dialog.advanced_open = !matches!(ui, "export" | "export-focus");
        }
        "export-dual" | "export-dual-crop" | "export-dual-simple" => {
            app.export.dialog.open = true;
            app.export.dialog.simple = ui == "export-dual-simple";
            app.export.dialog.advanced_open = true;
            app.export.dialog.dual = true;
            app.export.dialog.dual_fit = false;
            app.export.dialog.dual_offset = 0.4;
            if ui == "export-dual-crop" {
                // Scrolled to the crop window and the Range row under it.
                scroll_to(ctx, "export-crop");
            }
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
        // A real export of the loaded media into the temp folder, with the
        // dialog showing its progress.
        "export-progress" => {
            let path = std::env::temp_dir().join(format!("void-export-shot-{}.mp4", std::process::id()));
            let project = app.player.project().clone();
            crate::export_ui::start_bench(&mut app.export.dialog, project, path, ctx);
            app.export.dialog.open = true;
        }
        "shortcuts" => app.run(crate::keymap::Action::CheatSheet, ctx),
        "captions" => app.open_captions(),
        // Statistics scrolled down to its rows of figures.
        // Statistics scrolled to its rows of figures, or to the bottom (the switch).
        "prefs-statistics-rows" | "prefs-statistics-bottom" => {
            app.windows.prefs.open = true;
            app.windows.prefs.section = crate::prefs_ui::Section::Statistics;
            scroll_to(ctx, if ui == "prefs-statistics-rows" { "stats-rows" } else { "stats-footer" });
        }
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
        // The title bar: `titlebar` (as is), `-max` (drawn as maximised), `-unfocused`,
        // `-system` (Title bar: System), `-hover-close` / `-hover-max` (the pointer on a button).
        t if t.starts_with("titlebar") => {
            use crate::titlebar::{Mode, WindowState};
            let normal = WindowState::default();
            app.view.chrome.shot_state = match t {
                "titlebar-max" => Some(WindowState { maximized: true, ..normal }),
                "titlebar-unfocused" => Some(WindowState { focused: false, ..normal }),
                _ => Some(normal),
            };
            // The custom bar whatever the settings say (a tiling setup picks System).
            app.view.chrome.shot_mode = Some(if t == "titlebar-system" { Mode::System } else { Mode::Custom });
        }
        "keymap-welcome" => app.run(crate::keymap::Action::KeymapPresets, ctx),
        "bleep" => app.windows.bleep.open(),
        "onboarding" | "onboarding-media" | "onboarding-timeline" | "onboarding-last" => {
            app.windows.onboarding.start(app.keymap.preset(), true, true);
            app.windows.onboarding.step = match ui {
                "onboarding-media" => 1,
                "onboarding-timeline" => 3,
                "onboarding-last" => crate::onboarding::STEPS.len() - 1,
                _ => 0,
            };
        }
        "report" => app.windows.report.open_bug(),
        "theme-editor" => {
            let id = app.settings.theme.clone();
            app.windows.themes.open_for_screenshot(&id);
        }
        // The import question for the file in `VOID_SHOT_THEME`.
        "theme-import" => {
            if let Some(path) = std::env::var_os("VOID_SHOT_THEME") {
                app.windows.themes.offer_import(std::path::Path::new(&path));
            }
        }
        "theme-notice" => {
            app.windows.notices.theme = Some("Your theme \"Sunset\" was not found in the themes folder.".into())
        }
        "discord-notice" => app.windows.notices.discord = true,
        "update-popup" => {
            app.windows.notices.update.open = Some(crate::update::Release {
                tag: "v9.9.9".into(),
                url: format!("{}/tag/v9.9.9", crate::update::RELEASES_URL),
            })
        }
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
        "online" => app.show_online_for_screenshot(crate::online::net::Kind::Sound, false),
        "online-used" => app.show_online_for_screenshot(crate::online::net::Kind::Sound, true),
        "online-themes" => app.show_online_for_screenshot(crate::online::net::Kind::Theme, false),
        "online-themes-used" => app.show_online_for_screenshot(crate::online::net::Kind::Theme, true),
        // Of the open project; two are taken for it, and `-restored` goes back to the first.
        "versions" | "versions-restored" => {
            if let Some(p) = app.session.path.clone() {
                let _ = app.keep_version_now(&p, crate::versions::Kind::Saved);
                app.run(crate::keymap::Action::AddMarker, ctx);
                let _ = app.keep_version_now(&p, crate::versions::Kind::Automatic);
                app.player.seek(void_core::Time::from_seconds(1.0));
                app.run(crate::keymap::Action::AddMarker, ctx);
                let dir = crate::versions::dir_of(&crate::versions::root(), &p);
                if ui == "versions-restored"
                    && let Some(first) = crate::versions::list(&dir).last()
                {
                    app.restore_version(&first.path);
                }
            }
            app.windows.versions.open = true;
        }
        "caption-style" | "caption-words" => {
            // One word-timed caption, selected, in the Karaoke style (its
            // words shown as spoken, the panel at the word options).
            use void_core::{BuiltinCaptionStyle, CaptionItem, CaptionStyle, CaptionWord, Time, Transform};
            let t = Time::from_seconds;
            let w = |from, to, a: f64, b: f64| CaptionWord { from, to, start: t(a), end: t(b) };
            let items = [CaptionItem {
                start: t(1.0),
                duration: t(3.0),
                text: "Hello big world".into(),
                words: vec![w(0, 5, 0.0, 0.8), w(6, 9, 0.9, 1.6), w(10, 15, 1.7, 2.6)],
            }];
            let mut style =
                CaptionStyle::builtin(BuiltinCaptionStyle::Karaoke, [app.project.width, app.project.height]);
            style.style.word_reveal = ui == "caption-words";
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
            if ui == "caption-words" {
                scroll_to(ctx, "text-highlight");
            }
        }
        // Two generated captions at once (a set per speaker), the upper one selected.
        "caption-stack" => {
            use void_core::{CaptionItem, TextStyle, Time, Transform};
            let t = Time::from_seconds;
            let mut top = vec![];
            app.edit("Add captions", |p| {
                let style = TextStyle { size: p.height as f32 / 14.0, ..Default::default() };
                let place = Transform { y: 0.32, ..Transform::IDENTITY };
                for text in ["The lower caption", "The upper one, selected"] {
                    let item = CaptionItem { start: t(0.5), duration: t(4.0), text: text.into(), words: vec![] };
                    top = p.add_caption_set(&[item], &style, place).map(|(_, clips)| clips).unwrap_or_default();
                }
                true
            });
            app.selection = top.into_iter().collect();
            app.player.seek(t(2.0));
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
                        rec.sample(z.start + Time::from_frame(n, fps), [0.3 + 0.1 * s, 0.5 + 0.15 * (s * 2.0).sin()]);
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
        "text-props" | "text-animation" => {
            // A text clip with outline, shadow and box on, selected; or one
            // with every kind of animation row.
            let t = void_core::Time::from_seconds;
            let mut id = None;
            app.edit("Add text", |p| {
                let mut c = void_core::TextClip::new("Subscribe");
                c.style.shadow_distance = 6.0;
                c.style.box_color[3] = 190;
                if ui == "text-animation" {
                    c.anim_in = void_core::TextAnim::new(void_core::AnimKind::SlideUp);
                    c.anim_out = void_core::TextAnim::new(void_core::AnimKind::Typewriter);
                    c.emphasis = void_core::TextLoop::new(void_core::LoopKind::Pulse);
                }
                id = Some(p.add_text(c, t(0.0), t(4.0), 1));
                true
            });
            app.selection = id.into_iter().collect();
            app.player.seek(t(1.0));
            scroll_to(ctx, if ui == "text-props" { "text-effects" } else { "text-animation" });
        }
        "freeze" => {
            app.player.seek(void_core::Time::from_seconds(3.0));
            app.run(crate::keymap::Action::FreezeFrame, ctx);
        }
        _ => {}
    }
}

/// A step of the script that is not input: pictures, sizes, looks.
fn script_step(app: &mut EditorApp, ctx: &egui::Context) {
    ctx.request_repaint();
    let Some(shot) = app.launch.screenshot.as_mut() else { return };
    let file = |name: &str| {
        let stem = shot.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        shot.path.with_file_name(format!("{stem}-{name}.ppm"))
    };
    let script = &mut shot.script;
    script.window = ctx.content_rect().size();
    if let Some((name, n, left)) = script.film.take() {
        let since = script.filming.get_or_insert_with(std::time::Instant::now).elapsed();
        println!("film: {name} {n:03} at {:.1} ms", since.as_secs_f64() * 1000.0);
        capture(ctx, file(&format!("{name}-{n:03}")), false);
        script.film = (left > 1).then_some((name, n + 1, left - 1));
    }
    // `input` has counted this frame already.
    if script.tick % STEP_FRAMES != 1 {
        return;
    }
    let Some((what, target)) = script.step().cloned() else { return };
    match what.as_str() {
        "shot" => {
            println!("shot: {target}");
            script.report(ctx.content_rect());
            capture(ctx, file(&target), false);
        }
        "film" => {
            let (name, n) = target.split_once(',').unwrap_or((&target, "20"));
            script.film = Some((name.to_owned(), 0, n.trim().parse().unwrap_or(20)));
            script.filming = None;
            // The steps after it start at once.
            script.tick += STEP_FRAMES - 1;
        }
        "size" => {
            if let Some((w, h)) = target.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))) {
                let size = egui::Vec2::new(w, h) / ctx.pixels_per_point();
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
            }
        }
        "zoom" => ctx.set_zoom_factor(target.parse().unwrap_or(1.0)),
        "look" => {
            app.settings.look = target;
            app.view.looks.chosen();
        }
        "theme" => crate::themes::ui::choose_for_screenshot(app, ctx, target),
        "seek" => app.player.seek(void_core::Time::from_seconds(target.parse().unwrap_or(0.0))),
        "play" => app.run(crate::keymap::Action::PlayPause, ctx),
        "ui" => show(app, ctx, &target),
        // Every window closed, nothing selected.
        "reset" => {
            let old = std::mem::take(&mut app.windows);
            app.windows.onboarding.rects = old.onboarding.rects;
            app.export.dialog.open = false;
            app.export.show_queue = false;
            app.selection.clear();
        }
        _ => {}
    }
}

/// Save the next picture of the window as `path`; `last`: then quit.
fn capture(ctx: &egui::Context, path: PathBuf, last: bool) {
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
        if last {
            done.send_viewport_cmd(egui::ViewportCommand::Close);
            done.request_repaint();
        }
    })));
}

/// The numbers of a `properties-<y>[-<cx>-<cy>]` target: scroll offset, then the click.
fn properties_target(ui: &str) -> Option<Vec<f32>> {
    ui.strip_prefix("properties-")?.split('-').map(|n| n.parse().ok()).collect()
}

/// How far the properties panel is scrolled for the shot being taken.
pub fn properties_offset(app: &EditorApp) -> Option<f32> {
    properties_target(&app.launch.screenshot.as_ref()?.ui)?.first().copied()
}

/// Synthetic input for the targets that show a menu, a hover or keyboard
/// focus (`raw_input_hook`, before each frame of a screenshot run): a click or
/// key presses at a fixed frame, at a place taken from the last frame's layout.
pub fn input(app: &mut EditorApp, raw: &mut egui::RawInput) {
    if let Some(shot) = app.launch.screenshot.as_mut().filter(|s| s.frame == SETTLE_FRAMES - 1) {
        shot.script.input(raw);
    }
    let Some(shot) = app.launch.screenshot.as_ref() else { return };
    let frame = shot.frame + 1; // the frame `raw` is for
    let rects = &app.windows.onboarding.rects;
    let point = match shot.ui.as_str() {
        // File, after the app's logo in the custom title bar.
        "menu-file" if crate::looks::is_pixel() => Some((egui::pos2(94.0, 29.0), egui::PointerButton::Primary)),
        "menu-file" if crate::looks::is_own() => Some((egui::pos2(75.0, 29.0), egui::PointerButton::Primary)),
        "menu-file" => {
            Some((egui::pos2(if app.view.chrome.custom() { 60.0 } else { 20.0 }, 14.0), egui::PointerButton::Primary))
        }
        "media-menu" => rects.media.map(|r| (r.left_top() + egui::vec2(60.0, 60.0), egui::PointerButton::Secondary)),
        "track-menu" => {
            let down = if crate::looks::is_pixel() { 157.0 } else { 110.0 };
            rects.timeline.map(|r| (egui::pos2(r.left() + 40.0, r.top() + down), egui::PointerButton::Secondary))
        }
        "titlebar-hover-close" | "titlebar-hover-max" => {
            let n = if shot.ui == "titlebar-hover-close" { 0.5 } else { 1.5 };
            rects
                .timeline
                .map(|r| (egui::pos2(r.right() - n * crate::titlebar::BUTTON_W, 16.0), egui::PointerButton::Middle))
        }
        "hover-toolbar" => {
            rects.timeline.map(|r| (r.left_top() + egui::vec2(43.0, -16.0), egui::PointerButton::Middle))
        }
        "tl-hover" | "tl-drop" => timeline_point(app, Some(0), 24.6).map(|p| (p, egui::PointerButton::Middle)),
        "tl-marker" => timeline_point(app, None, 58.0)
            .zip(rects.timeline)
            .map(|(p, r)| (egui::pos2(p.x + 1.0, r.top() + 20.0), egui::PointerButton::Middle)),
        "transition-menu" => app.project.transitions().first().and_then(|t| {
            let p = timeline_point(app, Some(0), t.cut.as_seconds())?;
            Some((p + egui::vec2(3.0, 12.0), egui::PointerButton::Secondary))
        }),
        ui => match properties_target(ui.replace("transition-", "properties-").as_str()).as_deref() {
            Some([_, x, y]) => Some((egui::pos2(*x, *y), egui::PointerButton::Primary)),
            _ => None,
        },
    };
    // A press, then the pointer moving over a dozen frames, never released:
    // the gesture is in progress when the shot is taken.
    let drag = match shot.ui.as_str() {
        "tl-drag" => timeline_point(app, Some(0), 26.0).map(|p| (p, egui::vec2(96.0, 0.0))),
        "tl-box" => timeline_point(app, None, 1.2).map(|p| (p - egui::vec2(0.0, 6.0), egui::vec2(240.0, 150.0))),
        _ => None,
    };
    if let Some((from, by)) = drag {
        let step = frame.wrapping_sub(SETTLE_FRAMES - 34);
        let at = |i: u32| from + by * (i.min(12) as f32 / 12.0);
        if step == 0 {
            raw.events.push(egui::Event::PointerMoved(from));
        } else if step == 1 {
            let modifiers = Default::default();
            raw.events.push(egui::Event::PointerButton {
                pos: from,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers,
            });
        } else if (2..=14).contains(&step) {
            raw.events.push(egui::Event::PointerMoved(at(step - 1)));
        }
    }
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
