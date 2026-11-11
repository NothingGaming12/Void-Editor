//! Auto captions: the dialog, the default caption style and the shared style
//! edit.
//!
//! The dialog picks one audio track (and optionally only its selected clips or
//! the in/out range), a whisper model (downloaded on request, with its size
//! shown first) and a language, then runs [`void_captions::CaptionJob`] in the
//! background with progress and Cancel. The result is added in one undo step
//! as a caption set: ordinary text clips on one video track
//! ([`void_core::Project::add_caption_set`]).

use crate::app::EditorApp;
use egui::RichText;
use std::collections::BTreeSet;
use void_captions::{CaptionJob, JobState, Model, ModelState, Request, model, plan::Scope};
use void_core::{ClipId, Project, StreamRef, TextStyle, Time, TrackId, TrackKind, Transform};

/// Language codes offered (`auto` lets whisper decide).
pub const LANGUAGES: [(&str, &str); 13] = [
    ("auto", "Detect automatically"),
    ("en", "English"),
    ("es", "Spanish"),
    ("fr", "French"),
    ("de", "German"),
    ("it", "Italian"),
    ("pt", "Portuguese"),
    ("nl", "Dutch"),
    ("pl", "Polish"),
    ("ru", "Russian"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("zh", "Chinese"),
];

/// The one default look of generated captions: bold, white, black outline,
/// sized to the frame (about 5.5 % of the height in 16:9, 4.2 % in 9:16).
pub fn default_style(project: &Project) -> TextStyle {
    let vertical = project.height > project.width;
    TextStyle {
        size: (project.height as f32 * if vertical { 0.042 } else { 0.055 }).round(),
        bold: true,
        color: [255, 255, 255, 255],
        outline_width: if vertical { 7.0 } else { 5.0 },
        outline_color: [0, 0, 0, 255],
        shadow_distance: 3.0,
        shadow_blur: 6.0,
        shadow_color: [0, 0, 0, 140],
        max_width: 0.86,
        ..TextStyle::default()
    }
}

/// Where generated captions sit: the lower third (a little higher on a
/// vertical frame, clear of the platform's own buttons).
pub fn default_transform(project: &Project) -> Transform {
    Transform { y: if project.height > project.width { 0.2 } else { 0.32 }, ..Transform::IDENTITY }
}

/// Which clips of the track to transcribe.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ScopeKind {
    Whole,
    Selected,
    Range,
}

/// A readable name for an audio track: `A2 · Mic` (the stream title of its
/// first clip, else the file name).
pub fn track_label(p: &Project, track: TrackId) -> String {
    let Some(t) = p.track(track) else { return "?".into() };
    let detail = t.clips.iter().find_map(|c| {
        let src = p.source(c.source)?;
        let StreamRef::Audio(stream) = c.stream else { return None };
        src.audio.iter().find(|a| a.stream == stream).and_then(|a| a.title.clone()).or_else(|| Some(src.name.clone()))
    });
    match detail {
        Some(d) => format!("{} · {d}", t.name),
        None => format!("{} (empty)", t.name),
    }
}

/// The track to offer first: the track of the selected audio clips, else one
/// whose stream is titled like a microphone, else the first audio track.
pub fn guess_track(p: &Project, selection: &BTreeSet<ClipId>) -> Option<TrackId> {
    let selected = selection
        .iter()
        .filter_map(|id| p.clip(*id))
        .find(|(_, c)| matches!(c.stream, StreamRef::Audio(_)))
        .map(|(t, _)| t.id);
    selected.or_else(|| {
        p.tracks_of(TrackKind::Audio)
            .find(|t| {
                let l = track_label(p, t.id).to_lowercase();
                l.contains("mic") || l.contains("voice") || l.contains("narrat")
            })
            .or_else(|| p.tracks_of(TrackKind::Audio).find(|t| !t.clips.is_empty()))
            .map(|t| t.id)
    })
}

/// The dialog's state.
pub struct CaptionsDialog {
    pub open: bool,
    track: Option<TrackId>,
    scope: ScopeKind,
    /// The selected audio clips when the dialog opened (used by `Selected`).
    selected: BTreeSet<ClipId>,
    job: Option<CaptionJob>,
    download: Option<model::Download>,
    /// A model the user clicked Download on, waiting for "yes, download it".
    confirm: Option<Model>,
    /// Which models are on disk (refreshed on open and after a download).
    installed: Vec<(Model, bool)>,
    error: Option<String>,
    /// Edit every caption of a set together in the properties panel.
    pub edit_all: bool,
}

impl Default for CaptionsDialog {
    fn default() -> Self {
        Self {
            open: false,
            track: None,
            scope: ScopeKind::Whole,
            selected: BTreeSet::new(),
            job: None,
            download: None,
            confirm: None,
            installed: vec![],
            error: None,
            edit_all: true,
        }
    }
}

impl CaptionsDialog {
    /// Stop a running job (the project it was for is going away).
    pub fn cancel_job(&mut self) {
        self.job = None;
    }

    fn refresh_models(&mut self) {
        self.installed = Model::ALL.iter().map(|m| (*m, m.installed())).collect();
    }

    fn is_installed(&self, m: Model) -> bool {
        self.installed.iter().any(|(x, ok)| *x == m && *ok)
    }

    fn running(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !j.finished())
    }
}

impl EditorApp {
    /// Open the dialog with a track, scope and model suggested from the
    /// selection and marks.
    pub fn open_captions(&mut self) {
        let audio: BTreeSet<ClipId> = self
            .selection
            .iter()
            .copied()
            .filter(|id| self.project.clip(*id).is_some_and(|(_, c)| matches!(c.stream, StreamRef::Audio(_))))
            .collect();
        let d = &mut self.captions;
        d.open = true;
        d.error = None;
        d.refresh_models();
        d.track = guess_track(&self.project, &self.selection);
        let track = d.track;
        d.selected = audio
            .iter()
            .filter(|id| self.project.clip(**id).is_some_and(|(tr, _)| Some(tr.id) == track))
            .copied()
            .collect();
        d.scope = if !d.selected.is_empty() {
            ScopeKind::Selected
        } else if self.project.marked_range().is_some() {
            ScopeKind::Range
        } else {
            ScopeKind::Whole
        };
    }

    /// Add generated captions as one caption set (one undo step).
    pub fn add_captions(&mut self, items: Vec<void_core::CaptionItem>) {
        let style = default_style(&self.project);
        let transform = default_transform(&self.project);
        let mut added = None;
        self.edit("Add captions", |p| {
            added = p.add_caption_set(&items, &style, transform);
            added.is_some()
        });
        match added {
            Some((_, clips)) => {
                self.status = Some(format!(
                    "Added {} captions: select one to restyle them all together in the properties panel",
                    clips.len()
                ));
                self.selection = clips.into_iter().collect();
            }
            None => self.status = Some("No speech was found to caption".into()),
        }
    }

    /// Remove the generated captions of the selected caption's set, or of every
    /// set when none is selected (one undo step).
    pub fn remove_captions(&mut self) {
        let mut sets: BTreeSet<u64> = self.selection.iter().filter_map(|id| self.project.caption_set_of(*id)).collect();
        if sets.is_empty() {
            sets = self.project.caption_sets().into_iter().collect();
        }
        if sets.is_empty() {
            self.status = Some("No generated captions in this project".into());
            return;
        }
        let mut n = 0;
        self.edit("Remove captions", |p| {
            for s in &sets {
                n += p.caption_set_clips(*s).len();
                p.remove_caption_set(*s);
            }
            n > 0
        });
        self.selection.clear();
        self.status = Some(format!("Removed {n} generated captions"));
    }
}

/// The scope a dialog state stands for.
fn scope_of(d: &CaptionsDialog, project: &Project, track: TrackId) -> Scope {
    Scope {
        track,
        clips: (d.scope == ScopeKind::Selected).then(|| d.selected.clone()),
        range: (d.scope == ScopeKind::Range).then(|| project.marked_range()).flatten(),
    }
}

fn fmt_time(t: Time) -> String {
    let s = t.as_seconds();
    format!("{}:{:04.1}", (s / 60.0) as u32, s % 60.0)
}

/// Show the dialog; a finished job's captions are added here.
pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    // Finished download: refresh what is on disk. Finished job: use the result.
    if app.captions.download.as_ref().is_some_and(|d| d.finished()) {
        if let Some(ModelState::Failed(e)) = app.captions.download.as_ref().map(|d| d.state()) {
            app.captions.error = Some(e);
        }
        app.captions.download = None;
        app.captions.refresh_models();
    }
    if app.captions.job.as_ref().is_some_and(|j| j.finished()) {
        let job = app.captions.job.take().unwrap();
        match job.state() {
            JobState::Done => {
                let items = job.take_result().unwrap_or_default();
                app.captions.open = false;
                app.add_captions(items);
            }
            JobState::Failed(e) => app.captions.error = Some(e),
            JobState::Cancelled => app.status = Some("Caption generation cancelled".into()),
            _ => {}
        }
    }
    if !app.captions.open {
        return;
    }
    if app.captions.running() || app.captions.download.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }

    let r = app.theme.roles.clone();
    let project = app.project.clone();
    let audio_tracks: Vec<(TrackId, String)> =
        project.tracks_of(TrackKind::Audio).map(|t| (t.id, track_label(&project, t.id))).collect();
    let mut model_id = Model::parse(&app.settings.caption_model).unwrap_or(Model::DEFAULT);
    let mut language = app.settings.caption_language.clone();
    let mut gpu = app.settings.caption_gpu;
    let (mut generate, mut cancel_job, mut close, mut start_download, mut remove_model) =
        (false, false, false, None, None);
    let mut remove_all = false;
    let mut abort_download = false;
    let mut confirm_yes = false;
    let mut confirm_no = false;
    let sets = project.caption_sets().len();
    let marked = project.marked_range();

    let theme = app.theme.clone();
    let d = &mut app.captions;
    let busy = d.running();
    let modal = crate::widgets::modal(ctx, egui::Id::unique("captions")).show(ctx, |ui| {
        ui.set_width(520.0);
        crate::widgets::dialog_title(ui, &theme, "Generate captions");
        crate::widgets::dialog_spacing(ui);
        ui.label(
            RichText::new("Transcribes one audio track on this computer (nothing is uploaded) into text clips.")
                .color(r.text_hint),
        );
        ui.add_space(8.0);
        if audio_tracks.is_empty() {
            ui.label(RichText::new("The project has no audio tracks.").color(r.warning));
            close = ui.button("Close").clicked();
            return;
        }
        egui::Grid::new("captions-form").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label(RichText::new("Audio track").color(r.text_hint));
            let current = d.track.and_then(|t| audio_tracks.iter().find(|(id, _)| *id == t)).map(|(_, l)| l.clone());
            ui.add_enabled_ui(!busy, |ui| {
                egui::ComboBox::from_id_salt("captions-track")
                    .width(340.0)
                    .selected_text(current.unwrap_or_else(|| "Choose a track".into()))
                    .show_ui(ui, |ui| {
                        for (id, label) in &audio_tracks {
                            if ui.selectable_label(d.track == Some(*id), label).clicked() {
                                d.track = Some(*id);
                            }
                        }
                    });
            });
            ui.end_row();

            ui.label(RichText::new("Transcribe").color(r.text_hint));
            ui.add_enabled_ui(!busy, |ui| {
                ui.vertical(|ui| {
                    ui.radio_value(&mut d.scope, ScopeKind::Whole, "The whole track");
                    let on_track = d
                        .selected
                        .iter()
                        .filter(|id| project.clip(**id).is_some_and(|(t, _)| Some(t.id) == d.track))
                        .count();
                    ui.add_enabled_ui(on_track > 0, |ui| {
                        ui.radio_value(&mut d.scope, ScopeKind::Selected, format!("Selected clips on it ({on_track})"));
                    });
                    ui.add_enabled_ui(marked.is_some(), |ui| {
                        let label = match marked {
                            Some((a, b)) => format!("The in/out range ({} to {})", fmt_time(a), fmt_time(b)),
                            None => "The in/out range (set marks with I and O)".into(),
                        };
                        ui.radio_value(&mut d.scope, ScopeKind::Range, label);
                    });
                });
            });
            ui.end_row();

            ui.label(RichText::new("Model").color(r.text_hint));
            ui.add_enabled_ui(!busy, |ui| {
                egui::ComboBox::from_id_salt("captions-model")
                    .width(340.0)
                    .selected_text(format!("{} ({})", model_id.label(), model_id.size_label()))
                    .show_ui(ui, |ui| {
                        for m in Model::ALL {
                            let ready = if d.is_installed(m) { "downloaded" } else { "not downloaded" };
                            ui.selectable_value(
                                &mut model_id,
                                m,
                                format!("{} ({}, {ready}): {}", m.label(), m.size_label(), m.note()),
                            );
                        }
                    });
            });
            ui.end_row();

            ui.label(RichText::new("Language").color(r.text_hint));
            ui.add_enabled_ui(!busy, |ui| {
                let shown = LANGUAGES.iter().find(|(c, _)| *c == language).map_or(language.as_str(), |(_, n)| *n);
                egui::ComboBox::from_id_salt("captions-lang").width(340.0).selected_text(shown).show_ui(ui, |ui| {
                    for (code, name) in LANGUAGES {
                        ui.selectable_value(&mut language, code.to_string(), name);
                    }
                });
            });
            ui.end_row();
        });
        ui.add_enabled_ui(!busy, |ui| {
            ui.checkbox(&mut gpu, "Use the GPU (Vulkan) when it works").on_hover_text(
                "Much faster. If the GPU can't be used, the processor does the work, so leaving this on is safe",
            );
        });

        // The chosen model: ready, or downloadable (with its size shown first).
        ui.add_space(6.0);
        if d.is_installed(model_id) {
            ui.label(RichText::new(format!("{} is downloaded and ready.", model_id.label())).color(r.text_hint));
        } else if let Some(dl) = d.download.as_ref().filter(|dl| dl.model == model_id) {
            if let ModelState::Downloading { done, total } = dl.state() {
                let frac = (done as f32 / total.max(1) as f32).clamp(0.0, 1.0);
                ui.add(egui::ProgressBar::new(frac).show_percentage().text(format!(
                    "Downloading {}: {} of {}",
                    model_id.label(),
                    bytes_label(done),
                    bytes_label(total)
                )));
                abort_download = ui.button("Cancel download").clicked();
            }
        } else if d.confirm == Some(model_id) {
            ui.label(
                RichText::new(format!(
                    "Download {} ({}) from huggingface.co into {}? This is the only time the program uses the network.",
                    model_id.file_name(),
                    model_id.size_label(),
                    model::models_dir().display()
                ))
                .color(r.warning),
            );
            ui.horizontal(|ui| {
                confirm_yes = ui.button(format!("Download {}", model_id.size_label())).clicked();
                confirm_no = ui.button("Not now").clicked();
            });
        } else {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{} isn't downloaded ({}).", model_id.label(), model_id.size_label()))
                        .color(r.warning),
                );
                if ui.add_enabled(d.download.is_none(), egui::Button::new("Download...")).clicked() {
                    start_download = Some(model_id);
                }
            });
        }
        egui::CollapsingHeader::new(RichText::new("Models").color(r.text_hint)).default_open(false).show(ui, |ui| {
            for m in Model::ALL {
                ui.horizontal(|ui| {
                    ui.label(format!("{} ({})", m.label(), m.size_label()));
                    ui.label(RichText::new(m.note()).color(r.text_hint));
                    if d.is_installed(m) {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Delete").on_hover_text("Remove the file from disk").clicked() {
                                remove_model = Some(m);
                            }
                        });
                    }
                });
            }
            ui.label(RichText::new(format!("Folder: {}", model::models_dir().display())).color(r.text_hint));
        });

        if let Some(job) = &d.job {
            let p = job.progress.lock().clone();
            ui.add_space(8.0);
            let text = match p.state {
                JobState::Loading => "Loading the model...".to_string(),
                _ => format!(
                    "Transcribing {} of audio on the {}, {} captions so far",
                    fmt_time(Time::from_seconds(p.total_seconds)),
                    if p.gpu == Some(true) { "GPU" } else { "processor" },
                    p.captions
                ),
            };
            ui.add(egui::ProgressBar::new(p.fraction).show_percentage().text(text));
        }
        if let Some(e) = &d.error {
            ui.add_space(4.0);
            ui.label(RichText::new(e).color(r.danger));
        }
        if sets > 0 {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("This project has {sets} generated caption set(s).")).color(r.text_hint),
                );
                remove_all = ui.small_button("Remove them all").clicked();
            });
        }
        crate::widgets::dialog_footer(ui, &theme, |ui| {
            if busy {
                cancel_job = ui.button("Cancel").clicked();
            } else {
                let ok = d.track.is_some() && d.is_installed(model_id);
                generate = ui
                    .add_enabled_ui(ok, |ui| crate::widgets::primary_button(ui, &theme, "Generate"))
                    .inner
                    .on_disabled_hover_text(if d.track.is_none() {
                        "Choose an audio track"
                    } else {
                        "Download the model first"
                    })
                    .clicked();
                close = ui.button("Close").clicked();
            }
        });
    });
    if modal.should_close() && !busy {
        close = true;
    }

    // Remember the choices.
    let (new_model, new_lang) = (model_id.id().to_string(), language.clone());
    if app.settings.caption_model != new_model
        || app.settings.caption_language != new_lang
        || app.settings.caption_gpu != gpu
    {
        app.settings.caption_model = new_model;
        app.settings.caption_language = new_lang;
        app.settings.caption_gpu = gpu;
        app.settings.save();
    }
    let d = &mut app.captions;
    if let Some(m) = start_download {
        d.confirm = Some(m);
    }
    if confirm_no {
        d.confirm = None;
    }
    if confirm_yes {
        d.confirm = None;
        d.error = None;
        d.download = Some(model::start_download(model_id));
    }
    if abort_download && let Some(dl) = &d.download {
        dl.cancel();
    }
    if let Some(m) = remove_model {
        d.error = model::remove(m).err().map(|e| format!("couldn't delete {}: {e}", m.file_name()));
        d.refresh_models();
    }
    if generate && let Some(track) = d.track {
        d.error = None;
        let scope = scope_of(d, &project, track);
        d.job = Some(CaptionJob::start(Request {
            project: std::sync::Arc::new(project.clone()),
            scope,
            model: model_id.path(),
            language,
            prefer_gpu: gpu,
        }));
    }
    if cancel_job && let Some(j) = &d.job {
        j.cancel();
    }
    if close {
        d.open = false;
    }
    if remove_all {
        app.captions.open = false;
        app.selection.clear();
        app.remove_captions();
    }
}

fn bytes_label(b: u64) -> String {
    let mb = b as f64 / 1_048_576.0;
    if mb >= 1000.0 { format!("{:.2} GB", mb / 1024.0) } else { format!("{mb:.0} MB") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_core::{Rational, Source, SourceAudio};

    fn project(w: u32, h: u32) -> Project {
        Project::new(Rational::new(60, 1), w, h)
    }

    fn recording(p: &mut Project) -> Vec<ClipId> {
        let src = p.add_source(Source {
            id: 0,
            path: "/rec.mkv".into(),
            name: "rec.mkv".into(),
            duration: Time::from_seconds(30.0),
            video: None,
            audio: vec![
                SourceAudio { stream: 1, channels: 2, sample_rate: 48_000, title: Some("Game".into()) },
                SourceAudio { stream: 2, channels: 1, sample_rate: 48_000, title: Some("Microphone".into()) },
            ],
            fingerprint: None,
        });
        p.place_source_at(src, Time::ZERO, 0)
    }

    #[test]
    fn default_style_follows_the_frame() {
        let wide = default_style(&project(1920, 1080));
        let tall = default_style(&project(1080, 1920));
        assert_eq!(wide.size, 59.0);
        assert_eq!(tall.size, 81.0);
        assert!(wide.bold && wide.outline_width > 0.0 && wide.color == [255, 255, 255, 255]);
        assert!(wide.max_width < 1.0);
        assert!(default_transform(&project(1920, 1080)).y > default_transform(&project(1080, 1920)).y);
    }

    #[test]
    fn the_microphone_track_is_offered_first() {
        let mut p = project(1920, 1080);
        let ids = recording(&mut p);
        let (game, mic) = (p.clip(ids[0]).unwrap().0.id, p.clip(ids[1]).unwrap().0.id);
        assert_eq!(track_label(&p, mic), "A2 · Microphone");
        assert_eq!(guess_track(&p, &BTreeSet::new()), Some(mic));
        // A selected audio clip decides it.
        assert_eq!(guess_track(&p, &[ids[0]].into()), Some(game));
        assert_eq!(guess_track(&project(1920, 1080), &BTreeSet::new()), None);
    }

    #[test]
    fn scope_follows_the_dialog_choice() {
        let mut p = project(1920, 1080);
        let ids = recording(&mut p);
        let track = p.clip(ids[1]).unwrap().0.id;
        p.in_point = Some(Time::from_seconds(2.0));
        p.out_point = Some(Time::from_seconds(4.0));
        let mut d = CaptionsDialog { selected: [ids[1]].into(), ..Default::default() };
        assert_eq!(scope_of(&d, &p, track), Scope { track, clips: None, range: None });
        d.scope = ScopeKind::Selected;
        assert_eq!(scope_of(&d, &p, track).clips, Some([ids[1]].into()));
        d.scope = ScopeKind::Range;
        assert_eq!(scope_of(&d, &p, track).range, p.marked_range());
    }

    #[test]
    fn fixed_labels_avoid_glyphs_the_font_lacks() {
        // The bundled font has no arrows or ellipsis character.
        let mut labels: Vec<String> = LANGUAGES.iter().map(|(_, n)| n.to_string()).collect();
        for m in Model::ALL {
            labels.push(format!("{} {} {}", m.label(), m.note(), m.size_label()));
        }
        for l in labels {
            assert!(l.chars().all(|c| !matches!(c, '→' | '←' | '↑' | '↓' | '…')), "{l}");
        }
    }
}
