//! Small notices that float below the menu bar: a chosen theme that can't be
//! used, the Discord presence note (shown once after the update that added
//! it) and the update pop-up (a newer release was found by the daily check).
//!
//! One at a time, the theme note, then the Discord note first: the update pop-up waits until no
//! other notice is open, and then for the editor to be idle (no export,
//! render or caption job, no other dialog, no gesture or typing) so it never
//! takes over in the middle of something.

use crate::app::EditorApp;
use crate::update::Release;
use std::time::{Duration, Instant};

/// What is showing, or waiting to show.
#[derive(Default)]
pub struct Notices {
    /// Why the chosen theme can't be used (the default one is shown).
    pub theme: Option<String>,
    /// The Discord note is open.
    pub discord: bool,
    /// The update pop-up's state.
    pub update: UpdatePopup,
}

// ------------------------------------------------------------- update pop-up

/// How long the editor must stay idle before the update pop-up opens.
pub const IDLE_FOR: Duration = Duration::from_secs(2);

/// The update pop-up: shown at every start (once per run) while a newer
/// release is known, until that version is skipped. "Later" closes it for
/// this run only; "Open release page" leaves it open.
#[derive(Default)]
pub struct UpdatePopup {
    /// The release shown in the open pop-up.
    pub open: Option<Release>,
    /// The tag shown this run ("Later" closes it until the next start).
    shown: Option<String>,
    /// Since when the editor has been idle (and no other notice open).
    idle_since: Option<Instant>,
}

/// The pop-up is wanted for `latest` (the release the status bar notice
/// shows): the daily check is on, the version was not skipped, and it was
/// not shown yet in this run.
pub fn update_popup_due(check_on: bool, latest: Option<&Release>, skipped: &str, shown: Option<&str>) -> bool {
    check_on && latest.is_some_and(|r| r.tag != skipped && shown != Some(r.tag.as_str()))
}

/// What the user chose in the pop-up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateChoice {
    Open,
    Later,
    Skip,
}

impl UpdatePopup {
    /// Call every frame: opens the pop-up for `due` (see [`update_popup_due`])
    /// once the editor has been `idle` for [`IDLE_FOR`] with no `other`
    /// notice open. Returns true when it opened now.
    pub fn tick(&mut self, due: Option<Release>, idle: bool, other: bool, now: Instant) -> bool {
        if self.open.is_some() {
            return false;
        }
        let Some(release) = due else {
            self.idle_since = None;
            return false;
        };
        if !idle || other {
            self.idle_since = None;
            return false;
        }
        let since = *self.idle_since.get_or_insert(now);
        if now.duration_since(since) < IDLE_FOR {
            return false;
        }
        self.idle_since = None;
        self.shown = Some(release.tag.clone());
        self.open = Some(release);
        true
    }

    /// The tag shown this run, if any.
    pub fn shown(&self) -> Option<&str> {
        self.shown.as_deref()
    }

    /// Act on `choice`: [`UpdateChoice::Later`] and [`UpdateChoice::Skip`]
    /// close the pop-up (Later until the next start); [`UpdateChoice::Open`]
    /// leaves it open (opening the page is not a dismissal). Returns the tag
    /// to remember as skipped (settings.toml) for Skip.
    pub fn close(&mut self, choice: UpdateChoice) -> Option<String> {
        if choice == UpdateChoice::Open {
            return None;
        }
        let release = self.open.take()?;
        (choice == UpdateChoice::Skip).then_some(release.tag)
    }
}

/// The editor is idle enough for the update pop-up: no export, render,
/// caption, silence or frame job runs, no dialog or prompt is open, nothing
/// is playing, dragged, pressed or typed into.
pub fn editor_idle(app: &EditorApp, ctx: &egui::Context) -> bool {
    let w = &app.windows;
    let dialogs = w.prefs.open
        || w.themes.busy()
        || w.onboarding.open
        || w.welcome.open
        || w.report.open
        || w.show_cheat_sheet
        || w.show_history
        || w.new_project.is_open()
        || w.tts.is_open()
        || w.bleep.is_open()
        || w.captions.open
        || w.silence.open
        || w.freeze.is_open()
        || w.ramp.is_open()
        || w.pending_remove.is_some()
        || w.pending_track_delete.is_some()
        || app.export.dialog.open
        || app.export.show_queue
        || app.session.pending.is_some()
        || app.session.relink.is_some()
        || !app.session.recovery.is_empty();
    let jobs = app.export.dialog.busy()
        || app.export.queue.running()
        || w.captions.running()
        || w.silence.running()
        || w.frame_job.is_some();
    let input = ctx.input(|i| i.pointer.any_down())
        || ctx.dragged_id().is_some()
        || ctx.memory(|m| m.focused().is_some())
        || egui::DragAndDrop::has_any_payload(ctx);
    !(dialogs || jobs || input || app.player.is_playing() || app.tools.camera.is_some())
}

/// Open the update pop-up when it is due and the editor is idle (call every
/// frame, after the other windows).
pub fn step(app: &mut EditorApp, ctx: &egui::Context) {
    if app.launch.bench.is_some() || app.launch.screenshot.is_some() {
        return;
    }
    let latest = crate::update::notice(&app.settings);
    let notices = &app.windows.notices;
    let due = latest.filter(|r| {
        update_popup_due(app.settings.update_check, Some(r), &app.settings.update_skipped, notices.update.shown())
    });
    if due.is_none() && notices.update.open.is_none() {
        return;
    }
    let idle = editor_idle(app, ctx);
    let other = app.windows.notices.discord || app.windows.notices.theme.is_some();
    if app.windows.notices.update.tick(due, idle, other, Instant::now()) {
        ctx.request_repaint();
    } else if app.windows.notices.update.open.is_none() {
        // Come back when the idle time is up, even with no input.
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

/// The Discord note's text (also on the welcome flow's last screen).
pub const DISCORD_TEXT: &str = "Void Editor shows on your Discord profile while it is open (just the app name and \
     time). Turn it off in Preferences > Privacy.";

/// Whether the Discord note should open at start-up: never shown before,
/// and not a first run (the welcome flow shows it on its last screen).
pub fn discord_notice_due(shown: bool, onboarding: bool) -> bool {
    !shown && !onboarding
}

/// Remember that the Discord note was seen.
fn discord_seen(app: &mut EditorApp) {
    app.windows.notices.discord = false;
    app.settings.discord_notice_shown = true;
    app.settings.save();
}

/// Draw the open notice (call every frame; cheap when none is open).
pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    if app.windows.notices.theme.is_some() {
        theme_problem(app, ctx);
    } else if app.windows.notices.discord {
        discord(app, ctx);
    } else if app.windows.notices.update.open.is_some() {
        update(app, ctx);
    }
}

fn update(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(release) = app.windows.notices.update.open.clone() else { return };
    let theme = app.theme.clone();
    let r = &theme.roles;
    let mut open = true;
    let mut choice = None;
    let area = crate::widgets::dialog_area(ctx);
    crate::widgets::dialog_window(ctx, "Update available", 400.0)
        .id(egui::Id::unique("update-popup"))
        .title_bar(false)
        .default_pos(egui::pos2(area.center().x - 200.0, area.top() + crate::style::S16))
        .show(ctx, |ui| {
            crate::widgets::window_title(ui, "Update available", &mut open);
            crate::widgets::dialog_spacing(ui);
            ui.label(
                egui::RichText::new(format!("Void Editor {} is available.", release.tag))
                    .font(crate::style::semibold(crate::style::TEXT_BODY))
                    .color(r.text),
            );
            ui.label(
                egui::RichText::new(format!(
                    "You have {}. The release page has the notes and the downloads; nothing is downloaded or \
                     installed by the editor.",
                    env!("CARGO_PKG_VERSION")
                ))
                .size(crate::style::TEXT_SMALL)
                .color(r.text_hint),
            );
            crate::widgets::dialog_footer(ui, &theme, |ui| {
                if crate::widgets::primary_button(ui, &theme, "Open release page")
                    .on_hover_text(release.url.as_str())
                    .clicked()
                {
                    choice = Some(UpdateChoice::Open);
                }
                if crate::widgets::button(ui, "Later").clicked() {
                    choice = Some(UpdateChoice::Later);
                }
                if crate::widgets::button(ui, "Skip this version").clicked() {
                    choice = Some(UpdateChoice::Skip);
                }
            });
        });
    let choice = match (choice, open) {
        (Some(c), _) => c,
        (None, false) => UpdateChoice::Later,
        (None, true) => return,
    };
    if choice == UpdateChoice::Open {
        // The pop-up stays: only Later (or its close button) and Skip close it.
        app.opener.open_url(&release.url);
    }
    if let Some(tag) = app.windows.notices.update.close(choice) {
        app.settings.update_skipped = tag;
        app.settings.save();
    }
}

/// The chosen theme is gone or damaged. Shown once: closing it chooses the
/// default theme, so the next start is quiet. The theme's file is left alone.
fn theme_problem(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(problem) = app.windows.notices.theme.clone() else { return };
    let theme = app.theme.clone();
    let r = &theme.roles;
    let mut open = true;
    let (mut prefs, mut dismiss) = (false, false);
    let area = crate::widgets::dialog_area(ctx);
    crate::widgets::dialog_window(ctx, "Theme", 400.0)
        .id(egui::Id::unique("theme-notice"))
        .title_bar(false)
        .default_pos(egui::pos2(area.center().x - 200.0, area.top() + crate::style::S16))
        .show(ctx, |ui| {
            crate::widgets::window_title(ui, "Theme", &mut open);
            crate::widgets::dialog_spacing(ui);
            ui.add(egui::Label::new(egui::RichText::new(problem).color(r.text)).wrap());
            let text = "The default theme is used instead. Nothing in the themes folder was changed.";
            ui.add(egui::Label::new(egui::RichText::new(text).color(r.text_secondary)).wrap());
            crate::widgets::dialog_footer(ui, &theme, |ui| {
                if crate::widgets::primary_button(ui, &theme, "Choose a theme").clicked() {
                    prefs = true;
                }
                if crate::widgets::button(ui, "Dismiss").clicked() {
                    dismiss = true;
                }
            });
        });
    if prefs {
        app.windows.prefs.open_at(crate::prefs_ui::Section::Appearance);
    }
    if prefs || dismiss || !open {
        app.windows.notices.theme = None;
        app.settings.theme = crate::themes::presets::DEFAULT.into();
        app.settings.save();
    }
}

fn discord(app: &mut EditorApp, ctx: &egui::Context) {
    let theme = app.theme.clone();
    let r = &theme.roles;
    let mut open = true;
    let mut prefs = false;
    let mut dismiss = false;
    let area = crate::widgets::dialog_area(ctx);
    crate::widgets::dialog_window(ctx, "Discord", 380.0)
        .id(egui::Id::unique("discord-notice"))
        .title_bar(false)
        .default_pos(egui::pos2(area.center().x - 190.0, area.top() + crate::style::S16))
        .show(ctx, |ui| {
            crate::widgets::window_title(ui, "Discord", &mut open);
            crate::widgets::dialog_spacing(ui);
            ui.add(egui::Label::new(egui::RichText::new(DISCORD_TEXT).color(r.text_secondary)).wrap());
            crate::widgets::dialog_footer(ui, &theme, |ui| {
                if crate::widgets::primary_button(ui, &theme, "Open Privacy settings").clicked() {
                    prefs = true;
                }
                if crate::widgets::button(ui, "Dismiss").clicked() {
                    dismiss = true;
                }
            });
        });
    if prefs {
        app.windows.prefs.open_at(crate::prefs_ui::Section::Privacy);
    }
    if prefs || dismiss || !open {
        discord_seen(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(tag: &str) -> Release {
        Release { tag: tag.into(), url: format!("{}/tag/{tag}", crate::update::RELEASES_URL) }
    }

    #[test]
    fn the_update_popup_shows_once_per_run_and_skip_is_remembered() {
        let r = rel("v1.0.3");
        assert!(update_popup_due(true, Some(&r), "", None), "a new version");
        assert!(!update_popup_due(false, Some(&r), "", None), "\"Check once a day\" off: never");
        assert!(!update_popup_due(true, None, "", None), "nothing newer");
        assert!(!update_popup_due(true, Some(&r), "v1.0.3", None), "skipped");
        assert!(!update_popup_due(true, Some(&r), "", Some("v1.0.3")), "already shown this run");
        assert!(update_popup_due(true, Some(&rel("v1.0.4")), "v1.0.3", Some("v1.0.3")), "a later version shows again");

        // Later: closed for this run; a new run (a new UpdatePopup) shows it again.
        let t0 = Instant::now();
        let mut p = UpdatePopup::default();
        assert!(!p.tick(Some(r.clone()), true, false, t0), "waits for the idle time");
        assert!(p.tick(Some(r.clone()), true, false, t0 + IDLE_FOR));
        assert_eq!(p.open.as_ref().map(|r| r.tag.as_str()), Some("v1.0.3"));
        assert_eq!(p.close(UpdateChoice::Later), None, "Later skips nothing");
        assert!(p.open.is_none());
        assert!(!update_popup_due(true, Some(&r), "", p.shown()), "not again this run");
        let next_run = UpdatePopup::default();
        assert!(update_popup_due(true, Some(&r), "", next_run.shown()), "again at the next start");
        // Open release page leaves it open; Later then closes it.
        let mut p = UpdatePopup::default();
        p.tick(Some(r.clone()), true, false, t0);
        p.tick(Some(r.clone()), true, false, t0 + IDLE_FOR);
        assert_eq!(p.close(UpdateChoice::Open), None);
        assert!(p.open.is_some(), "opening the page does not dismiss it");
        assert_eq!(p.close(UpdateChoice::Later), None);
        assert!(p.open.is_none());
        // Skip: the tag to remember.
        let mut p = UpdatePopup::default();
        p.tick(Some(r.clone()), true, false, t0);
        p.tick(Some(r.clone()), true, false, t0 + IDLE_FOR);
        assert_eq!(p.close(UpdateChoice::Skip).as_deref(), Some("v1.0.3"));
        assert_eq!(p.close(UpdateChoice::Skip), None, "nothing open, nothing to skip");
    }

    /// One editor run: a fresh pop-up state, ticked until idle long enough;
    /// returns whether it opened, and the pop-up.
    fn run(r: &Release, skipped: &str) -> (bool, UpdatePopup) {
        let t0 = Instant::now();
        let mut p = UpdatePopup::default();
        for k in 0..3 {
            let due = Some(r.clone()).filter(|r| update_popup_due(true, Some(r), skipped, p.shown()));
            p.tick(due, true, false, t0 + IDLE_FOR * k);
        }
        (p.open.is_some(), p)
    }

    #[test]
    fn the_update_popup_shows_at_every_start_until_skipped() {
        let r = rel("v1.1.0");
        let mut skipped = String::new();
        // Later at three starts in a row: it is back at each next start.
        for start in 0..3 {
            let (opened, mut p) = run(&r, &skipped);
            assert!(opened, "start {start}");
            // Opening the release page keeps it up; Later closes it for this run.
            assert_eq!(p.close(UpdateChoice::Open), None);
            assert!(p.open.is_some());
            assert_eq!(p.close(UpdateChoice::Later), None, "Later is for this run only");
            let due_again = update_popup_due(true, Some(&r), &skipped, p.shown());
            assert!(!due_again, "not again in the same run after Later");
        }
        // Skip: never again for this version, at any start.
        let (_, mut p) = run(&r, &skipped);
        skipped = p.close(UpdateChoice::Skip).expect("skip names the version");
        for _ in 0..3 {
            assert!(!run(&r, &skipped).0, "a skipped version stays quiet");
        }
        // A still newer version shows again, and keeps showing until skipped too.
        let newer = rel("v1.2.0");
        assert!(run(&newer, &skipped).0);
        assert!(run(&newer, &skipped).0);
    }

    #[test]
    fn the_update_popup_waits_for_an_idle_editor() {
        let r = rel("v2.0.0");
        let t0 = Instant::now();
        let mut p = UpdatePopup::default();
        // Busy (an export, a dialog, a drag) all along: never opens.
        for n in 0..10 {
            assert!(!p.tick(Some(r.clone()), false, false, t0 + IDLE_FOR * n));
        }
        // Idle, then busy again before the idle time is up: the wait starts over.
        p.tick(Some(r.clone()), true, false, t0);
        p.tick(Some(r.clone()), false, false, t0 + IDLE_FOR / 2);
        assert!(!p.tick(Some(r.clone()), true, false, t0 + IDLE_FOR));
        assert!(!p.tick(Some(r.clone()), true, false, t0 + IDLE_FOR + IDLE_FOR / 2));
        assert!(p.tick(Some(r.clone()), true, false, t0 + IDLE_FOR * 2));
        // Once open it stays as it is.
        assert!(!p.tick(Some(rel("v3.0.0")), true, false, t0 + IDLE_FOR * 9));
        assert_eq!(p.open.unwrap().tag, "v2.0.0");
    }

    #[test]
    fn only_one_notice_at_a_time_the_discord_note_first() {
        let r = rel("v1.1.0");
        let t0 = Instant::now();
        let mut n = Notices { discord: true, ..Default::default() };
        // The Discord note is open: the update pop-up waits, however idle.
        for k in 0..5 {
            let other = n.discord;
            assert!(!n.update.tick(Some(r.clone()), true, other, t0 + IDLE_FOR * k));
        }
        assert!(n.update.open.is_none());
        // Dismissed: the pop-up follows at the next idle moment.
        n.discord = false;
        let t1 = t0 + IDLE_FOR * 10;
        assert!(!n.update.tick(Some(r.clone()), true, n.discord, t1));
        assert!(n.update.tick(Some(r.clone()), true, n.discord, t1 + IDLE_FOR));
        assert!(n.update.open.is_some() && !n.discord);
    }

    #[test]
    fn the_discord_note_shows_once_and_not_over_the_welcome_flow() {
        assert!(discord_notice_due(false, false), "an existing user after the update");
        assert!(!discord_notice_due(true, false), "seen once already");
        assert!(!discord_notice_due(false, true), "a new install: the welcome flow says it");
        assert!(!DISCORD_TEXT.contains(['→', '←']));
    }
}
