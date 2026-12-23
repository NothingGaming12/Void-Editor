//! Remove silence: the dialog.
//!
//! Opening it chooses the audio (the selected audio clips and the audio linked
//! to selected video, else the audio track under the playhead, else the audio
//! overlapping the in/out range; the in/out range, when set, also limits
//! whatever was chosen) and starts [`void_engine::silence::SilenceJob`], which
//! decodes the source files once into a loudness envelope. The three settings
//! (threshold, minimum length, padding) only re-run the cheap
//! [`void_engine::silence::Analysis::cuts`], so moving a slider never
//! re-decodes anything. The cuts are drawn on the timeline as ghost regions
//! while the (non-modal) dialog is open. **Remove** is one undo step:
//! [`void_core::Project::ripple_cut`].

use crate::app::EditorApp;
use egui::RichText;
use std::collections::BTreeSet;
use void_core::{ClipId, Project, StreamRef, Time, TrackKind};
use void_engine::silence::{self, Analysis, Scope, Settings, SilenceJob, State};

/// The dialog's state.
#[derive(Default)]
pub struct SilenceDialog {
    pub open: bool,
    scope: Scope,
    /// What the scope is, in words (`3 clips on A2`).
    what: String,
    job: Option<SilenceJob>,
    analysis: Option<Analysis>,
    /// The cuts for `shown`, from the current analysis.
    cuts: Vec<(Time, Time)>,
    shown: Option<Settings>,
    error: Option<String>,
}

impl SilenceDialog {
    /// Close the dialog and stop any running analysis.
    pub fn close(&mut self) {
        self.open = false;
        self.job = None;
        self.analysis = None;
        self.cuts.clear();
        self.shown = None;
        self.error = None;
    }

    pub(crate) fn running(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !j.finished())
    }
}

/// The audio to analyse and a description of it. `None` when there is none.
pub fn choose_scope(project: &Project, selection: &BTreeSet<ClipId>, playhead: Time) -> Option<(Scope, String)> {
    let is_audio = |id: ClipId| project.clip(id).is_some_and(|(_, c)| matches!(c.stream, StreamRef::Audio(_)));
    let range = project.marked_range();
    // Selected audio clips, and the audio linked to selected video.
    let selected: Vec<ClipId> = project.with_links(&selection.iter().copied().collect::<Vec<_>>());
    let mut clips: BTreeSet<ClipId> = selected.into_iter().filter(|id| is_audio(*id)).collect();
    let mut what = String::new();
    if !clips.is_empty() {
        what = format!("{} selected audio clip{}", clips.len(), if clips.len() == 1 { "" } else { "s" });
    } else if let Some(t) = project
        .tracks_of(TrackKind::Audio)
        .find(|t| t.clips.iter().any(|c| matches!(c.stream, StreamRef::Audio(_)) && c.contains(playhead)))
    {
        clips = t.clips.iter().filter(|c| matches!(c.stream, StreamRef::Audio(_))).map(|c| c.id).collect();
        what = format!("track {}", t.name);
    } else if let Some((a, b)) = range {
        clips = project
            .tracks_of(TrackKind::Audio)
            .flat_map(|t| &t.clips)
            .filter(|c| matches!(c.stream, StreamRef::Audio(_)) && c.start < b && c.end() > a)
            .map(|c| c.id)
            .collect();
        what = "the audio in the in/out range".into();
    }
    if clips.is_empty() {
        return None;
    }
    if range.is_some() {
        what.push_str(", in/out range only");
    }
    Some((Scope { clips, range }, what))
}

impl EditorApp {
    /// Open the dialog and start analysing.
    pub fn open_silence(&mut self) {
        let chosen = choose_scope(&self.project, &self.selection, self.player.picture_time());
        let d = &mut self.windows.silence;
        d.close();
        d.open = true;
        match chosen {
            Some((scope, what)) => {
                d.scope = scope;
                d.what = what;
                self.analyse_silence();
            }
            None => {
                log::info!("remove silence: no audio clips selected, under the playhead or in the in/out range");
                d.error = Some(
                    "There is no audio to analyse. Select audio clips, put the playhead on an audio track, \
                     or set an in/out range."
                        .into(),
                );
            }
        }
    }

    /// (Re)start the background analysis of the dialog's scope.
    fn analyse_silence(&mut self) {
        let d = &mut self.windows.silence;
        d.analysis = None;
        d.cuts.clear();
        d.shown = None;
        d.error = None;
        match silence::pieces(&self.project, &d.scope) {
            Ok(pieces) => d.job = Some(SilenceJob::start(pieces)),
            Err(e) => {
                log::info!("remove silence: {e}");
                d.error = Some(e.to_string());
            }
        }
    }

    fn silence_settings(&self) -> Settings {
        Settings {
            threshold_db: self.settings.silence_threshold_db,
            min_seconds: self.settings.silence_min_seconds,
            padding_seconds: self.settings.silence_padding_seconds,
        }
        .clamped()
    }

    /// Cut the shown ranges out: one undo step.
    fn apply_silence(&mut self) {
        let cuts = std::mem::take(&mut self.windows.silence.cuts);
        let (n, total) = (cuts.len(), silence::total(&cuts));
        self.edit("Remove silence", |p| p.ripple_cut(&cuts) > Time::ZERO);
        self.settings.save();
        self.windows.silence.close();
        self.status =
            Some(format!("Removed {n} silent stretch{} ({})", if n == 1 { "" } else { "es" }, seconds(total)));
    }
}

fn seconds(t: Time) -> String {
    let s = t.as_seconds();
    if s >= 60.0 { format!("{}:{:04.1}", (s / 60.0) as u32, s % 60.0) } else { format!("{s:.1} s") }
}

/// Collect a finished analysis, keep the cuts in step with the settings, and
/// draw the dialog.
pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.windows.silence.open {
        if !app.view.timeline.ghosts.is_empty() {
            app.view.timeline.ghosts.clear();
        }
        return;
    }
    if app.windows.silence.job.as_ref().is_some_and(|j| j.finished()) {
        let job = app.windows.silence.job.take().unwrap();
        match job.state() {
            State::Done => app.windows.silence.analysis = job.take_result(),
            State::Failed(e) => app.windows.silence.error = Some(e),
            State::Cancelled => app.windows.silence.error = Some("Analysis cancelled".into()),
            State::Running => {}
        }
    }
    // An edit changed the analysed clips: the envelopes no longer describe
    // them, so analyse again.
    if app.windows.silence.analysis.as_ref().is_some_and(|a| !a.matches(&app.project)) {
        app.analyse_silence();
    }
    let mut settings = app.silence_settings();
    if let Some(a) = &app.windows.silence.analysis
        && app.windows.silence.shown != Some(settings)
    {
        app.windows.silence.cuts = a.cuts(&settings, app.project.frame_rate);
        app.windows.silence.shown = Some(settings);
    }
    app.view.timeline.ghosts =
        if app.windows.silence.analysis.is_some() { app.windows.silence.cuts.clone() } else { vec![] };
    if app.windows.silence.running() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }

    let theme = app.theme.clone();
    let r = theme.roles.clone();
    let before = settings;
    let duration = app.project.duration();
    let (mut apply, mut cancel, mut close, mut again) = (false, false, false, false);
    let d = &app.windows.silence;
    let (running, fraction) = (d.running(), d.job.as_ref().map_or(0.0, |j| j.fraction()));
    let (ready, n, removed) = (d.analysis.is_some(), d.cuts.len(), silence::total(&d.cuts));
    let (what, error) = (d.what.clone(), d.error.clone());
    let mut open = true;
    crate::widgets::dialog_window(ctx, "Remove silence", 380.0)
        .default_pos(egui::pos2(ctx.content_rect().right() - 420.0, 80.0))
        .title_bar(false)
        .show(ctx, |ui| {
            crate::widgets::window_title(ui, "Remove silence", &mut open);
            crate::widgets::dialog_spacing(ui);
            if !what.is_empty() {
                ui.label(RichText::new(format!("Analysing {what}")).color(r.text_hint));
            }
            ui.label(
                RichText::new(
                    "Reads the source audio (clip volume and mute are ignored). Nothing is cut until you press Remove.",
                )
                .size(crate::style::TEXT_SMALL)
                .color(r.text_disabled),
            );
            ui.add_space(4.0);
            ui.spacing_mut().slider_width = 170.0;
            crate::widgets::prop_row(ui, &theme, "Threshold", |ui| {
                crate::widgets::slider(
                    ui,
                    &theme.roles,
                    &mut settings.threshold_db,
                    Settings::THRESHOLD_RANGE,
                    " dB",
                    false,
                );
            });
            crate::widgets::prop_row(ui, &theme, "Min length", |ui| {
                crate::widgets::slider(ui, &theme.roles, &mut settings.min_seconds, Settings::MIN_RANGE, " s", false);
            });
            crate::widgets::prop_row(ui, &theme, "Padding", |ui| {
                crate::widgets::slider(
                    ui,
                    &theme.roles,
                    &mut settings.padding_seconds,
                    Settings::PADDING_RANGE,
                    " s",
                    false,
                );
            });
            ui.add_space(4.0);
            if let Some(e) = &error {
                ui.label(RichText::new(e).color(r.warning));
            } else if running {
                ui.add(
                    crate::widgets::progress_bar(ui, &theme, fraction)
                        .text(format!("Analysing audio… {:.0}%", fraction * 100.0)),
                );
            } else if ready && n == 0 {
                ui.label(RichText::new("No silence found with these settings.").color(r.text));
            } else if ready {
                ui.label(
                    RichText::new(format!(
                        "{n} cut{}, {} removed. The timeline becomes {} (from {}).",
                        if n == 1 { "" } else { "s" },
                        seconds(removed),
                        seconds(duration - removed),
                        seconds(duration)
                    ))
                    .color(r.text),
                );
                crate::widgets::hint(ui, &theme, "The red regions on the timeline are what will be cut.");
            }
            crate::widgets::dialog_footer(ui, &theme, |ui| {
                ui.add_enabled_ui(ready && n > 0, |ui| {
                    apply = crate::widgets::primary_button(ui, &theme, "Remove").clicked();
                });
                if running {
                    cancel = crate::widgets::button(ui, "Cancel analysis").clicked();
                } else {
                    close = crate::widgets::button(ui, "Close").clicked();
                    if error.is_some() && !what.is_empty() {
                        again = crate::widgets::button(ui, "Analyse again").clicked();
                    }
                }
            });
        });
    let s = settings.clamped();
    app.settings.silence_threshold_db = s.threshold_db;
    app.settings.silence_min_seconds = s.min_seconds;
    app.settings.silence_padding_seconds = s.padding_seconds;
    if settings != before {
        ctx.request_repaint();
    }
    if cancel && let Some(j) = &app.windows.silence.job {
        j.cancel();
    }
    if again {
        app.analyse_silence();
    }
    if apply {
        app.apply_silence();
    } else if close || !open {
        app.settings.save();
        app.windows.silence.close();
        app.view.timeline.ghosts.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_core::{Rational, Source, SourceAudio, SourceVideo};

    fn t(s: f64) -> Time {
        Time::from_seconds(s)
    }

    /// V1 with A1 (game) and A2 (mic) linked, and a separate music clip on A3.
    fn project() -> (Project, Vec<ClipId>, ClipId) {
        let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
        let rec = p.add_source(Source {
            id: 0,
            path: "/rec.mkv".into(),
            name: "rec".into(),
            duration: t(30.0),
            video: Some(SourceVideo {
                width: 1920,
                height: 1080,
                frame_rate: Rational::new(60, 1),
                codec: "h264".into(),
                bit_rate: 0,
                kind: Default::default(),
            }),
            audio: vec![
                SourceAudio { stream: 1, channels: 2, sample_rate: 48_000, title: None },
                SourceAudio { stream: 2, channels: 1, sample_rate: 48_000, title: None },
            ],
            fingerprint: None,
        });
        let music = p.add_source(Source {
            id: 0,
            path: "/m.mp3".into(),
            name: "m".into(),
            duration: t(60.0),
            video: None,
            audio: vec![SourceAudio { stream: 0, channels: 2, sample_rate: 44_100, title: None }],
            fingerprint: None,
        });
        let ids = p.place_source_at(rec, Time::ZERO, 0);
        let m = p.place_source_at(music, Time::ZERO, 0)[0];
        (p, ids, m)
    }

    #[test]
    fn settings_default_and_survive_a_toml_round_trip() {
        let d = crate::settings::Settings::default();
        let e = Settings::default();
        assert_eq!((d.silence_threshold_db, d.silence_min_seconds, d.silence_padding_seconds), (-40.0, 0.4, 0.1));
        assert_eq!(e, Settings { threshold_db: -40.0, min_seconds: 0.4, padding_seconds: 0.1 });
        let mut s = d.clone();
        s.silence_threshold_db = -55.0;
        s.silence_min_seconds = 0.8;
        let back: crate::settings::Settings = toml::from_str(&toml::to_string_pretty(&s).unwrap()).unwrap();
        assert_eq!((back.silence_threshold_db, back.silence_min_seconds), (-55.0, 0.8));
        // An older settings file without the keys loads with the defaults.
        let old: crate::settings::Settings = toml::from_str("image_seconds = 3.0").unwrap();
        assert_eq!(old.silence_threshold_db, -40.0);
    }

    #[test]
    fn scope_prefers_the_selection_then_the_track_under_the_playhead_then_the_range() {
        let (mut p, ids, music) = project();
        // Selecting the video takes in its linked audio streams, not the music.
        let (scope, what) = choose_scope(&p, &[ids[0]].into_iter().collect(), t(1.0)).unwrap();
        assert_eq!(scope.clips, [ids[1], ids[2]].into_iter().collect());
        assert!(what.contains("2 selected"), "{what}");
        // Selecting one audio clip with Alt-style selection (the clip alone).
        let (scope, _) = choose_scope(&p, &[music].into_iter().collect(), t(1.0)).unwrap();
        assert_eq!(scope.clips, [music].into_iter().collect());
        // Nothing selected: the first audio track with a clip under the playhead (whole track).
        let (scope, what) = choose_scope(&p, &BTreeSet::new(), t(1.0)).unwrap();
        assert_eq!(scope.clips, [ids[1]].into_iter().collect());
        assert!(what.starts_with("track"), "{what}");
        // Past every clip with no marks: nothing; with marks: the audio there.
        assert!(choose_scope(&p, &BTreeSet::new(), t(100.0)).is_none());
        p.in_point = Some(t(40.0));
        p.out_point = Some(t(50.0));
        let (scope, what) = choose_scope(&p, &BTreeSet::new(), t(100.0)).unwrap();
        assert_eq!(scope.clips, [music].into_iter().collect());
        assert_eq!(scope.range, Some((t(40.0), t(50.0))));
        assert!(what.contains("in/out"), "{what}");
    }
}
