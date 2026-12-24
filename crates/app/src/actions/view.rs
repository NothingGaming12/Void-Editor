//! View and windows: timeline zoom, snapping, guides, proxies, audio scrubbing, stats, theme reload, and the toggles of the history, queue, shortcuts, Preferences, welcome and report windows.

use crate::app::EditorApp;
use crate::keymap::Action;
use crate::keymap::Keymap;
use crate::theme::Theme;

/// Run one of this area's actions; [`super::run`] routes only those here,
/// so every other action is ignored.
pub(super) fn run(app: &mut EditorApp, action: Action, ctx: &egui::Context) {
    let at = app.player.position();
    match action {
        Action::WelcomeTour => {
            app.windows.onboarding.start(app.keymap.preset(), app.settings.update_check, app.settings.discord_presence);
        }
        Action::ReportBug => app.windows.report.open_bug(),
        Action::KeymapPresets => {
            app.windows.welcome = crate::keymap_presets::Welcome { open: true, pick: app.keymap.preset() };
        }
        Action::ToggleHistory => app.windows.show_history = !app.windows.show_history,
        Action::ToggleQueue => app.export.show_queue = !app.export.show_queue,
        Action::ToggleProxies => app.toggle_proxies(),
        Action::ToggleAudioScrub => app.toggle_audio_scrub(),
        Action::ToggleSnap => {
            app.view.snapping = !app.view.snapping;
            app.settings.snapping = app.view.snapping;
            app.settings.save();
            app.status = Some(format!("Snapping {}", if app.view.snapping { "on" } else { "off" }));
        }
        Action::ToggleGuides => {
            app.settings.smart_guides = !app.settings.smart_guides;
            app.settings.save();
            let on = if app.settings.smart_guides { "on" } else { "off" };
            app.status = Some(format!("Smart guides {on} (hold Alt while dragging to skip them)"));
        }
        Action::ZoomIn => app.view.timeline.zoom_keyboard(1.5, at),
        Action::ZoomOut => app.view.timeline.zoom_keyboard(1.0 / 1.5, at),
        Action::ZoomFit => app.view.timeline.fit_smooth(app.player.duration()),
        Action::TracksTaller | Action::TracksShorter => {
            let height = app.view.timeline.next_track_height(action == Action::TracksTaller);
            app.set_track_height(height, true);
        }
        Action::TracksNormal => app.set_track_height(1.0, true),
        Action::CheatSheet => app.windows.show_cheat_sheet = !app.windows.show_cheat_sheet,
        Action::Preferences => {
            app.windows.prefs.toggle();
            app.windows.shortcuts.cancel();
        }
        Action::ToggleStats => app.preview.show_stats = !app.preview.show_stats,
        Action::ResetStats => app.player.reset_stats(),
        Action::ReloadTheme => {
            app.reload_theme(ctx);
            app.keymap = Keymap::load();
            app.status = Some("Reloaded theme and keymap".into());
        }
        _ => {}
    }
}

impl EditorApp {
    /// Switch between proxies and originals (e.g. to check full quality while playing).
    pub fn toggle_proxies(&mut self) {
        self.jobs.use_proxies = !self.jobs.use_proxies;
        self.jobs.proxy_changes = None; // push on the next frame
        self.status = Some(format!("Proxies {}", if self.jobs.use_proxies { "on" } else { "off (originals)" }));
    }

    /// Make the timeline's tracks `height` times as high as the default;
    /// `save` = remember it (not at every step of a drag).
    pub fn set_track_height(&mut self, height: f32, save: bool) {
        self.view.timeline.set_track_height(height);
        self.settings.track_height = self.view.timeline.track_height();
        if save {
            self.settings.save();
            self.status = Some(format!("Track height {:.0} %", self.settings.track_height * 100.0));
        }
    }

    pub fn toggle_audio_scrub(&mut self) {
        let on = !self.player.audio_scrub();
        self.player.set_audio_scrub(on);
        self.settings.audio_scrub = on;
        self.settings.save();
        self.status = Some(format!("Audio scrubbing {}", if on { "on" } else { "off" }));
    }

    /// Change the proxy resolution (saved): existing proxies at other
    /// resolutions are deleted and regenerated.
    pub fn set_proxy_resolution(&mut self, res: void_engine::ProxyResolution) {
        if res == self.jobs.proxies.resolution() {
            return;
        }
        self.jobs.proxies.set_resolution(res);
        self.settings.set_proxy_resolution(res);
        self.settings.save();
        self.jobs.proxy_changes = None;
        self.status = Some(format!("Proxy quality {}: regenerating proxies", res.label()));
    }

    /// Load the chosen theme and accent and apply the appearance preferences
    /// (F5 and Preferences > Appearance). While the theme editor is open its
    /// draft stays the look.
    pub fn reload_theme(&mut self, ctx: &egui::Context) {
        self.windows.themes.reload();
        let theme = match self.windows.themes.draft_theme() {
            Some(t) => t,
            None => {
                let chosen = crate::themes::store::choose(&self.settings);
                self.windows.notices.theme = chosen.problem;
                chosen.theme
            }
        };
        self.set_theme(ctx, theme);
    }

    /// Paint the interface with `theme` from now on, the way the look in force wears it.
    pub fn set_theme(&mut self, ctx: &egui::Context, theme: Theme) {
        self.theme = std::sync::Arc::new(crate::looks::current().dress(theme));
        crate::style::apply_look(ctx, &self.theme, self.settings.look());
    }
}
