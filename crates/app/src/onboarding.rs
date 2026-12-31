//! First-run welcome flow: pick a keyboard preset, a short tour of the main
//! areas with highlights, then where to find settings, shortcuts and help.
//! Skippable at every step (Esc or Skip), never modal: it only draws a dim
//! with a hole over the area being explained and a card beside it, so a
//! project can be opened, files dropped and the window used meanwhile.
//! Help > Replay welcome tour shows it again.

use crate::app::EditorApp;
use crate::keymap_presets::Preset;
use egui::{Align2, Pos2, Rect, Vec2};

/// Panel rectangles of the last frame, for the tour's highlights.
#[derive(Clone, Copy, Debug, Default)]
pub struct TourRects {
    pub media: Option<Rect>,
    pub preview: Option<Rect>,
    pub timeline: Option<Rect>,
    pub properties: Option<Rect>,
    pub export: Option<Rect>,
}

/// Which area a tour step explains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Media,
    Preview,
    Timeline,
    Properties,
    Export,
}

/// One screen of the flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Keys,
    Tour(Area),
    Last,
}

/// The screens in order.
pub const STEPS: [Step; 7] = [
    Step::Keys,
    Step::Tour(Area::Media),
    Step::Tour(Area::Preview),
    Step::Tour(Area::Timeline),
    Step::Tour(Area::Properties),
    Step::Tour(Area::Export),
    Step::Last,
];

impl Area {
    pub fn title(self) -> &'static str {
        match self {
            Area::Media => "Media panel",
            Area::Preview => "Preview",
            Area::Timeline => "Timeline",
            Area::Properties => "Properties",
            Area::Export => "Export",
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Area::Media => {
                "Your footage lives here. Import with Ctrl+I or drop files on the window, then drag a clip onto the \
                 timeline (or double-click it to append). Proxies for smooth scrubbing build in the background."
            }
            Area::Preview => {
                "What you see is what exports. Space plays, the arrow keys step by a frame, and you can click a layer \
                 to move or scale it. Smart guides snap it to the frame."
            }
            Area::Timeline => {
                "Tracks for video and audio, with the zoom, blur and shake lanes on top. S splits at the playhead, \
                 drag clip edges to trim, Shift+Delete ripple-deletes, and N toggles snapping."
            }
            Area::Properties => {
                "Settings for whatever is selected: a clip, a text or shape, an effect block. With nothing selected it \
                 shows the project's own settings."
            }
            Area::Export => {
                "Ctrl+M opens Export: pick a size and frame rate, or fit under a size limit such as 10 MB. Exports run \
                 in the background and never freeze the editor."
            }
        }
    }
}

/// The welcome flow's state.
#[derive(Clone, Debug, Default)]
pub struct Onboarding {
    pub open: bool,
    /// Index into [`STEPS`].
    pub step: usize,
    /// Highlighted keyboard preset.
    pub pick: Preset,
    /// The last screen's "check for updates" box.
    pub updates: bool,
    /// The last screen's "show on my Discord profile" box.
    pub discord: bool,
    pub rects: TourRects,
}

/// Whether to start the flow when the program starts: a first run, i.e. it was
/// never finished or skipped and the user has no keymap.toml or stored
/// keyboard choice (existing users upgrading are not interrupted; Help >
/// Replay welcome tour is always there).
pub fn should_start(onboarding_done: bool, keymap_file_exists: bool, keymap_choice_stored: bool) -> bool {
    !onboarding_done && !keymap_file_exists && !keymap_choice_stored
}

impl Onboarding {
    /// Start (or restart) the flow at the first screen.
    pub fn start(&mut self, current: Preset, updates: bool, discord: bool) {
        self.open = true;
        self.step = 0;
        self.pick = current;
        self.updates = updates;
        self.discord = discord;
    }

    pub fn current(&self) -> Step {
        STEPS[self.step.min(STEPS.len() - 1)]
    }

    /// Next screen; false on the last one.
    pub fn next(&mut self) -> bool {
        if self.step + 1 < STEPS.len() {
            self.step += 1;
            true
        } else {
            false
        }
    }

    pub fn back(&mut self) {
        self.step = self.step.saturating_sub(1);
    }
}

/// How a frame of the flow ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    None,
    Next,
    Back,
    Skip,
    Done,
}

/// Where the card goes for `area`: a point and which corner sits on it.
fn card_anchor(area: Area, r: Rect) -> (Pos2, Align2) {
    match area {
        Area::Media => (Pos2::new(r.right() + 12.0, r.top() + 40.0), Align2::LEFT_TOP),
        Area::Preview => (Pos2::new(r.center().x, r.top() + 24.0), Align2::CENTER_TOP),
        Area::Timeline => (Pos2::new(r.center().x, r.top() - 12.0), Align2::CENTER_BOTTOM),
        Area::Properties => (Pos2::new(r.left() - 12.0, r.top() + 40.0), Align2::RIGHT_TOP),
        Area::Export => (Pos2::new(r.right(), r.bottom() + 12.0), Align2::RIGHT_TOP),
    }
}

fn area_rect(rects: &TourRects, a: Area) -> Option<Rect> {
    match a {
        Area::Media => rects.media,
        Area::Preview => rects.preview,
        Area::Timeline => rects.timeline,
        Area::Properties => rects.properties,
        Area::Export => rects.export,
    }
}

/// Dim everything but `hole`, outline it in the accent colour. Painting only:
/// the dim takes no input.
fn highlight(ctx: &egui::Context, theme: &crate::theme::Theme, hole: Rect, opacity: f32) {
    let screen = ctx.content_rect();
    let mut p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::NULL.with("tour-dim")));
    p.set_opacity(opacity);
    let dim = theme.roles.scrim.gamma_multiply(0.62);
    let hole = hole.intersect(screen);
    for r in [
        Rect::from_min_max(screen.min, Pos2::new(screen.max.x, hole.min.y)),
        Rect::from_min_max(Pos2::new(screen.min.x, hole.max.y), screen.max),
        Rect::from_min_max(Pos2::new(screen.min.x, hole.min.y), Pos2::new(hole.min.x, hole.max.y)),
        Rect::from_min_max(Pos2::new(hole.max.x, hole.min.y), Pos2::new(screen.max.x, hole.max.y)),
    ] {
        p.rect_filled(r, 0.0, dim);
    }
    p.rect_stroke(hole.shrink(1.0), 2.0, egui::Stroke::new(2.0, theme.roles.accent), egui::StrokeKind::Inside);
}

/// Draw the flow (call every frame; cheap when closed).
pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    // Work from a crashed first session comes first: the tour would cover the offer.
    if !app.session.recovery.is_empty() {
        return;
    }
    if !app.windows.onboarding.open {
        return;
    }
    let theme = app.theme.clone();
    let r = theme.roles.clone();
    let step = app.windows.onboarding.current();
    let mut outcome = Outcome::None;
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        outcome = Outcome::Skip;
    }

    let rect = match step {
        Step::Tour(a) => area_rect(&app.windows.onboarding.rects, a),
        _ => None,
    };
    // The card and the highlighted area glide from step to step
    // (`Spring::GENTLE`); a tour that just opened starts in place.
    use crate::design::motion;
    use crate::design::tokens::{Easing, Spring};
    let card_id = egui::Id::unique("tour-card");
    let continuing = motion::list_begin(ctx, card_id.with("shown"));
    let glide = |key: &str, v: f32| {
        let id = card_id.with(key);
        if !continuing {
            motion::reset(ctx, id);
        }
        motion::spring(ctx, id, v, Spring::GENTLE)
    };
    if let Some(rect) = rect {
        let hole = Rect::from_min_max(
            Pos2::new(glide("hole-l", rect.left()), glide("hole-t", rect.top())),
            Pos2::new(glide("hole-r", rect.right()), glide("hole-b", rect.bottom())),
        );
        // The dim fades in when the tour first points somewhere.
        let dim = motion::ease(ctx, card_id.with("dim"), 1.0, crate::design::tokens::dur::OPEN, Easing::DECELERATE);
        highlight(ctx, &theme, hole, dim);
    } else {
        // Cleared at once, so the dim fades in again when it next points.
        motion::ease(ctx, card_id.with("dim"), 0.0, 0.0, Easing::LINEAR);
    }
    let title = match step {
        Step::Keys => "Welcome to Void Editor".to_string(),
        Step::Tour(a) => a.title().to_string(),
        Step::Last => "You're all set".to_string(),
    };
    // One window for every step (its own id), so it opens once and then moves.
    let mut window = crate::widgets::dialog_window(ctx, &title, 440.0).id(card_id).order(egui::Order::Tooltip);
    // egui's title bar is a box of its own, which the looks would draw as a second panel.
    let own = crate::looks::is_own();
    window = window.title_bar(!own);
    let size = egui::AreaState::load(ctx, card_id).and_then(|s| s.size);
    let target = match (step, rect, size) {
        (Step::Tour(a), Some(rect), Some(size)) => {
            let (pos, pivot) = card_anchor(a, rect);
            Some(pivot.anchor_size(pos, size).min)
        }
        (Step::Tour(_), Some(_), None) => None,
        (_, _, Some(size)) => Some(ctx.content_rect().center() - size / 2.0),
        _ => None,
    };
    window = match (target, step, rect) {
        (Some(t), _, _) => {
            let ppp = ctx.pixels_per_point();
            let at = Pos2::new(glide("x", t.x), glide("y", t.y));
            window
                .pivot(Align2::LEFT_TOP)
                .fixed_pos(Pos2::new(crate::pixels::round(at.x, ppp), crate::pixels::round(at.y, ppp)))
        }
        (None, Step::Tour(a), Some(rect)) => {
            let (pos, pivot) = card_anchor(a, rect);
            window.pivot(pivot).fixed_pos(pos)
        }
        _ => window.anchor(Align2::CENTER_CENTER, Vec2::ZERO),
    };
    // Each step's text cross-fades in.
    let fade = motion::fade_on_change(ctx, card_id.with("step"), app.windows.onboarding.step as u64);
    window.show(ctx, |ui| {
        crate::widgets::dialog_spacing(ui);
        ui.set_width(420.0);
        if fade < 1.0 {
            ui.multiply_opacity(fade);
        }
        if own {
            ui.label(egui::RichText::new(&title).font(crate::style::semibold(crate::style::TEXT_TITLE)).color(r.text));
        }
        let small = |t: &str| egui::RichText::new(t.to_string()).size(crate::style::TEXT_SMALL).color(r.text_hint);
        // The title and the buttons stay in the window; the rest may scroll.
        let room = crate::widgets::dialog_area(ctx).height() - 130.0;
        crate::widgets::fitted(ui, room, |ui| match step {
            Step::Keys => {
                ui.label(small(
                    "A quick start in three short steps. First: which editor's keyboard shortcuts do you want? You \
                     can change this any time in Preferences > Keyboard.",
                ));
                ui.add_space(crate::style::S4);
                for p in Preset::ALL {
                    let on = app.windows.onboarding.pick == p;
                    if ui.radio(on, egui::RichText::new(p.name()).color(r.text)).clicked() {
                        app.windows.onboarding.pick = p;
                    }
                    ui.indent(p.id(), |ui| {
                        ui.label(small(p.blurb()));
                    });
                }
            }
            Step::Tour(a) => {
                ui.add(egui::Label::new(egui::RichText::new(a.text()).color(r.text_secondary)).wrap());
                if rect.is_none() {
                    ui.label(small("(The highlighted area is not on screen right now.)"));
                }
            }
            Step::Last => {
                ui.add(egui::Label::new(egui::RichText::new("Three places to know:").color(r.text_secondary)).wrap());
                ui.horizontal(|ui| {
                    if ui.link("Preferences").clicked() {
                        app.windows.prefs.open_at(crate::prefs_ui::Section::General);
                    }
                    ui.label(small("(Ctrl+,) every setting, searchable"));
                });
                ui.horizontal(|ui| {
                    if ui.link("Keyboard shortcuts").clicked() {
                        app.windows.show_cheat_sheet = true;
                    }
                    ui.label(small("(F1) the full list, rebind in place"));
                });
                ui.label(small("Help menu: Replay welcome tour, Report a bug, Keyboard presets."));
                ui.add_space(crate::style::S6);
                crate::widgets::checkbox(ui, &mut app.windows.onboarding.updates, "Check for new versions once a day");
                ui.label(small(
                    "One request to GitHub for the latest release. It sends nothing about you or your computer \
                     (GitHub sees your IP address, like any web request). It never downloads or installs anything. \
                     It is the only automatic network request. See Preferences > Privacy.",
                ));
                ui.add_space(crate::style::S4);
                crate::widgets::checkbox(
                    ui,
                    &mut app.windows.onboarding.discord,
                    "Show Void Editor on my Discord profile",
                );
                ui.label(small(crate::notices::DISCORD_TEXT));
            }
        });
        crate::widgets::dialog_footer(ui, &theme, |ui| {
            let last = step == Step::Last;
            let go = crate::widgets::primary_button(ui, &theme, if last { "Done" } else { "Next" });
            if go.clicked() || (ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                outcome = if last { Outcome::Done } else { Outcome::Next };
            }
            if app.windows.onboarding.step > 0 && crate::widgets::button(ui, "Back").clicked() {
                outcome = Outcome::Back;
            }
            if !last && crate::widgets::button(ui, "Skip").clicked() {
                outcome = Outcome::Skip;
            }
            ui.label(small(&format!("{} / {}", app.windows.onboarding.step + 1, STEPS.len())));
        });
    });

    match outcome {
        Outcome::None => {}
        Outcome::Back => app.windows.onboarding.back(),
        Outcome::Next => {
            if step == Step::Keys && app.windows.onboarding.pick != app.keymap.preset() {
                app.keymap.set_preset(app.windows.onboarding.pick, true);
                app.windows.shortcuts.save(&app.keymap);
            }
            app.windows.onboarding.next();
        }
        Outcome::Skip | Outcome::Done => finish(app),
    }
}

/// Close the flow for good: remember it, and keep the update choice.
pub fn finish(app: &mut EditorApp) {
    app.windows.onboarding.open = false;
    app.settings.onboarding_done = true;
    app.settings.keymap_choice_stored = true;
    app.settings.update_check = app.windows.onboarding.updates;
    app.settings.discord_presence = app.windows.onboarding.discord;
    app.settings.discord_notice_shown = true;
    app.jobs.discord.set_enabled(app.settings.discord_presence);
    app.settings.save();
    app.status = Some("Welcome tour: Help > Replay welcome tour shows it again".into());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flow_starts_only_on_a_first_run() {
        assert!(should_start(false, false, false));
        assert!(!should_start(true, false, false), "finished or skipped once");
        assert!(!should_start(false, true, false), "existing users with their own keys");
        assert!(!should_start(false, false, true), "answered the old keyboard question");
    }

    #[test]
    fn steps_walk_forward_and_back_within_the_flow() {
        let mut o = Onboarding::default();
        o.start(Preset::Premiere, false, true);
        assert!(o.open && o.pick == Preset::Premiere && o.current() == Step::Keys);
        o.back();
        assert_eq!(o.step, 0, "no step before the first");
        let mut n = 0;
        while o.next() {
            n += 1;
        }
        assert_eq!(n, STEPS.len() - 1);
        assert_eq!(o.current(), Step::Last);
        assert!(!o.next());
        o.back();
        assert_eq!(o.current(), Step::Tour(Area::Export));
        // The tour names every main area once, in screen order.
        let areas: Vec<_> = STEPS.iter().filter_map(|s| if let Step::Tour(a) = s { Some(*a) } else { None }).collect();
        assert_eq!(areas, [Area::Media, Area::Preview, Area::Timeline, Area::Properties, Area::Export]);
        assert!(areas.iter().all(|a| !a.title().is_empty() && !a.text().contains(['→', '←', '↑', '↓'])));
    }

    #[test]
    fn cards_sit_beside_their_area() {
        let r = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(200.0, 300.0));
        assert_eq!(card_anchor(Area::Media, r).1, Align2::LEFT_TOP);
        assert!(card_anchor(Area::Media, r).0.x > r.right());
        assert!(card_anchor(Area::Properties, r).0.x < r.left());
        assert!(card_anchor(Area::Timeline, r).0.y < r.top());
        assert_eq!(card_anchor(Area::Export, r).1, Align2::RIGHT_TOP);
    }
}
