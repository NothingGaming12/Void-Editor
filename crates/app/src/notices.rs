//! Small one-time notices that float below the menu bar: the Discord
//! presence note (shown once after the update that added it).
//!
//! One notice at a time: [`Notices::busy`] tells the others to wait.

use crate::app::EditorApp;

/// What is showing, or waiting to show.
#[derive(Default)]
pub struct Notices {
    /// The Discord note is open.
    pub discord: bool,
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
    if app.windows.notices.discord {
        discord(app, ctx);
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

    #[test]
    fn the_discord_note_shows_once_and_not_over_the_welcome_flow() {
        assert!(discord_notice_due(false, false), "an existing user after the update");
        assert!(!discord_notice_due(true, false), "seen once already");
        assert!(!discord_notice_due(false, true), "a new install: the welcome flow says it");
        assert!(!DISCORD_TEXT.contains(['→', '←']));
    }
}
