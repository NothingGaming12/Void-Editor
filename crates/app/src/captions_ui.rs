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
use void_core::{ClipId, Project, StreamRef, Time, TrackId, TrackKind, Transform};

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

/// Which clips of the track to transcribe.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ScopeKind {
    Whole,
    Selected,
    Range,
}

/// The source and audio stream of a track's first audio clip.
fn first_stream(p: &Project, track: TrackId) -> Option<(&void_core::Source, &void_core::SourceAudio)> {
    p.track(track)?.clips.iter().find_map(|c| {
        let src = p.source(c.source)?;
        let StreamRef::Audio(stream) = c.stream else { return None };
        Some((src, src.audio.iter().find(|a| a.stream == stream)?))
    })
}

/// A readable name for an audio track: `A2 · Mic`, or `A1 · Audio 1
/// (stereo)` for a stream with no name of its own: the stream of its first
/// clip, named as on the timeline ([`void_core::Source::audio_label`]).
pub fn track_label(p: &Project, track: TrackId) -> String {
    let Some(t) = p.track(track) else { return "?".into() };
    let detail = t.clips.iter().find_map(|c| {
        let src = p.source(c.source)?;
        let StreamRef::Audio(stream) = c.stream else { return None };
        Some(src.audio_label(stream).unwrap_or_else(|| src.name.clone()))
    });
    match detail {
        Some(d) => format!("{} · {d}", t.name),
        None => format!("{} (empty)", t.name),
    }
}

/// Words in a stream or file name that mean a microphone.
const MIC_WORDS: [&str; 4] = ["mic", "voice", "commentary", "narrat"];

fn sounds_like_mic(name: &str) -> bool {
    let n = name.to_lowercase();
    MIC_WORDS.iter().any(|w| n.contains(w))
}

/// The track to offer first:
/// 1. the track of the selected audio clips;
/// 2. else one whose stream's own name says microphone (`Mic`, `Voice`,
///    `Commentary`, `Narration`, ...; muxer defaults like `SoundHandler` are
///    no name);
/// 3. else one with an unnamed stream whose file name says so (`voiceover.wav`);
/// 4. else, when some tracks are mono and others are not, the first unnamed
///    mono one (an OBS recording's clean mic, rather than the stereo mix of
///    game and voice);
/// 5. else the first audio track with clips.
pub fn guess_track(p: &Project, selection: &BTreeSet<ClipId>) -> Option<TrackId> {
    let selected = selection
        .iter()
        .filter_map(|id| p.clip(*id))
        .find(|(_, c)| matches!(c.stream, StreamRef::Audio(_)))
        .map(|(t, _)| t.id);
    if selected.is_some() {
        return selected;
    }
    let tracks: Vec<(TrackId, &void_core::Source, &void_core::SourceAudio)> =
        p.tracks_of(TrackKind::Audio).filter_map(|t| first_stream(p, t.id).map(|(s, a)| (t.id, s, a))).collect();
    let named_mic = tracks.iter().find(|(_, _, a)| a.name().is_some_and(sounds_like_mic));
    let file_mic = || tracks.iter().find(|(_, s, a)| a.name().is_none() && sounds_like_mic(&s.name));
    let mono = || {
        let mixed = tracks.iter().any(|(_, _, a)| a.channels == 1) && tracks.iter().any(|(_, _, a)| a.channels > 1);
        tracks.iter().find(|(_, _, a)| mixed && a.channels == 1 && a.name().is_none())
    };
    named_mic
        .or_else(file_mic)
        .or_else(mono)
        .map(|(t, _, _)| *t)
        .or_else(|| p.tracks_of(TrackKind::Audio).find(|t| !t.clips.is_empty()).map(|t| t.id))
}

/// The dialog's state.
pub struct CaptionsDialog {
    pub open: bool,
    track: Option<TrackId>,
    scope: ScopeKind,
    /// The selected audio clips when the dialog opened (used by `Selected`).
    selected: BTreeSet<ClipId>,
    job: Option<CaptionJob>,
    pub(crate) download: Option<model::Download>,
    /// A model the user clicked Download on, waiting for "yes, download it".
    pub(crate) confirm: Option<Model>,
    /// Which models are on disk (refreshed on open and after a download).
    pub(crate) installed: Vec<(Model, bool)>,
    pub(crate) error: Option<String>,
    /// Edit every caption of a set together in the properties panel.
    pub edit_all: bool,
    /// A caption set the new captions replace (Regenerate in the properties).
    replace: Option<void_core::CaptionSetId>,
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
            replace: None,
        }
    }
}

impl CaptionsDialog {
    /// Stop a running job (the project it was for is going away).
    pub fn cancel_job(&mut self) {
        self.job = None;
    }

    /// `--bench-captions`: caption the first audio track with clips with
    /// `model`, on the GPU when there is one. False when there is no such track.
    pub(crate) fn start_bench(&mut self, project: &Project, model: std::path::PathBuf) -> bool {
        let Some(track) = project.tracks_of(TrackKind::Audio).find(|t| !t.clips.is_empty()).map(|t| t.id) else {
            return false;
        };
        self.job = Some(CaptionJob::start(Request {
            project: std::sync::Arc::new(project.clone()),
            scope: Scope { track, clips: None, range: None },
            model,
            language: "en".into(),
            prefer_gpu: true,
            vocabulary: Default::default(),
        }));
        true
    }

    pub(crate) fn refresh_models(&mut self) {
        self.installed = Model::ALL.iter().map(|m| (*m, m.installed())).collect();
    }

    pub(crate) fn is_installed(&self, m: Model) -> bool {
        self.installed.iter().any(|(x, ok)| *x == m && *ok)
    }

    pub(crate) fn running(&self) -> bool {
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
        let d = &mut self.windows.captions;
        d.open = true;
        d.replace = None;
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

    /// Transcribe again to replace a caption set (the properties panel's
    /// Regenerate): the dialog opens with the replacement noted.
    pub fn regenerate_captions(&mut self, set: void_core::CaptionSetId) {
        self.open_captions();
        self.windows.captions.replace = Some(set);
    }

    /// Add generated captions as one caption set in the chosen style (one
    /// undo step); with a set to replace, that set goes in the same step.
    pub fn add_captions(&mut self, items: Vec<void_core::CaptionItem>) {
        let chosen = self.chosen_caption_style();
        let style = chosen.style_for(self.project.height);
        let transform = chosen.transform(Transform::IDENTITY);
        let replace = self.windows.captions.replace.take();
        let mut added = None;
        self.edit(if replace.is_some() { "Regenerate captions" } else { "Add captions" }, |p| {
            if let Some(old) = replace {
                p.remove_caption_set(old);
            }
            added = p.add_caption_set(&items, &style, transform);
            if let Some((set, _)) = added {
                p.apply_caption_style(set, &chosen);
            }
            added.is_some() || replace.is_some()
        });
        match added {
            Some((_, clips)) => {
                self.status = Some(format!(
                    "Added {} captions in the {} style: pick another in the properties panel",
                    clips.len(),
                    chosen.name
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
    if app.windows.captions.download.as_ref().is_some_and(|d| d.finished()) {
        if let Some(ModelState::Failed(e)) = app.windows.captions.download.as_ref().map(|d| d.state()) {
            app.windows.captions.error = Some(e);
        }
        app.windows.captions.download = None;
        app.windows.captions.refresh_models();
    }
    if app.windows.captions.job.as_ref().is_some_and(|j| j.finished()) {
        let job = app.windows.captions.job.take().unwrap();
        match job.state() {
            JobState::Done => {
                let seconds = job.progress.lock().total_seconds;
                app.stats.record(crate::stats::Event::Captions(seconds));
                let items = job.take_result().unwrap_or_default();
                app.windows.captions.open = false;
                app.add_captions(items);
            }
            JobState::Failed(e) => app.windows.captions.error = Some(e),
            JobState::Cancelled => app.status = Some("Caption generation cancelled".into()),
            _ => {}
        }
    }
    // Keep frames coming while work runs in the background, even with the
    // window closed, so its progress is live and a finished job lands.
    if app.windows.captions.running() || app.windows.captions.download.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    if !app.windows.captions.open {
        return;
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
    let style_entries = app.caption_style_entries();
    let style_name = app.settings.caption_style.clone();
    let mut style_pick = None;
    let d = &mut app.windows.captions;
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
            close = crate::widgets::button(ui, "Close").clicked();
            return;
        }
        egui::Grid::new("captions-form").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label(RichText::new("Audio track").color(r.text_hint));
            let current = d.track.and_then(|t| audio_tracks.iter().find(|(id, _)| *id == t)).map(|(_, l)| l.clone());
            ui.add_enabled_ui(!busy, |ui| {
                crate::widgets::combo("captions-track")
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
                crate::widgets::combo("captions-model")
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
                crate::widgets::combo("captions-lang").width(340.0).selected_text(shown).show_ui(ui, |ui| {
                    for (code, name) in LANGUAGES {
                        ui.selectable_value(&mut language, code.to_string(), name);
                    }
                });
            });
            ui.end_row();
        });
        // A build without Vulkan always runs on the processor: no choice to offer.
        if void_captions::GPU_BUILD {
            // Windows without a Vulkan driver: shown, greyed out, with the reason.
            match void_captions::gpu_unavailable_reason() {
                None => {
                    ui.add_enabled_ui(!busy, |ui| {
                        crate::widgets::checkbox(ui, &mut gpu, "Use the GPU (Vulkan) when it works").on_hover_text(
                            "Much faster. If the GPU can't be used, the processor does the work, so leaving this on is safe",
                        );
                    });
                }
                Some(why) => {
                    ui.add_enabled_ui(false, |ui| {
                        let mut off = false;
                        crate::widgets::checkbox(ui, &mut off, "Use the GPU (Vulkan) when it works");
                    })
                    .response
                    .on_disabled_hover_text(format!("{why}. Captions run on the processor."));
                    ui.label(RichText::new("No Vulkan on this computer: captions run on the processor.").color(r.text_hint));
                }
            }
        }

        // The chosen model: ready, or downloadable (with its size shown first).
        ui.add_space(6.0);
        if d.is_installed(model_id) {
            ui.label(RichText::new(format!("{} is downloaded and ready.", model_id.label())).color(r.text_hint));
        } else if let Some(dl) = d.download.as_ref().filter(|dl| dl.model == model_id) {
            if let ModelState::Downloading { done, total } = dl.state() {
                let frac = (done as f32 / total.max(1) as f32).clamp(0.0, 1.0);
                ui.add(crate::widgets::progress_bar(ui, &theme, frac).show_percentage().text(format!(
                    "Downloading {}: {} of {}",
                    model_id.label(),
                    bytes_label(done),
                    bytes_label(total)
                )));
                abort_download = crate::widgets::button(ui, "Cancel download").clicked();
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
                confirm_yes = crate::widgets::button(ui, format!("Download {}", model_id.size_label())).clicked();
                confirm_no = crate::widgets::button(ui, "Not now").clicked();
            });
        } else {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{} isn't downloaded ({}).", model_id.label(), model_id.size_label()))
                        .color(r.warning),
                );
                if crate::widgets::add_button_enabled(ui, d.download.is_none(), egui::Button::new("Download..."))
                    .clicked()
                {
                    start_download = Some(model_id);
                }
            });
        }
        let models = egui::Id::unique("captions-models-open");
        let mut models_open = ui.data(|d| d.get_temp(models)).unwrap_or(false);
        if crate::widgets::disclosure(ui, &theme, "Models", "", &mut models_open).changed() {
            ui.data_mut(|d| d.insert_temp(models, models_open));
        }
        if models_open {
            ui.indent(models, |ui| {
                for m in Model::ALL {
                    ui.horizontal(|ui| {
                        ui.label(format!("{} ({})", m.label(), m.size_label()));
                        ui.label(RichText::new(m.note()).color(r.text_hint));
                        if d.is_installed(m) {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if crate::widgets::small_button(ui, "Delete").on_hover_text("Remove the file from disk").clicked() {
                                    remove_model = Some(m);
                                }
                            });
                        }
                    });
                }
                ui.label(RichText::new(format!("Folder: {}", model::models_dir().display())).color(r.text_hint));
            });
        }

        ui.add_space(6.0);
        ui.label(RichText::new("Style").color(r.text_hint));
        style_pick = crate::caption_styles_ui::gallery(ui, &theme, &style_entries, Some(&style_name), true);
        if d.replace.is_some() {
            ui.label(
                RichText::new("The captions you are replacing are removed when this finishes.").color(r.text_hint),
            );
        }

        if let Some(job) = &d.job {
            let p = job.progress.lock().clone();
            ui.add_space(8.0);
            let text = match p.state {
                JobState::Loading => "Loading the model...".to_string(),
                _ => format!(
                    "Transcribed {} of {} on the {}, {} words",
                    fmt_time(Time::from_seconds(p.done_seconds)),
                    fmt_time(Time::from_seconds(p.total_seconds)),
                    if p.gpu == Some(true) { "GPU" } else { "processor" },
                    p.words
                ),
            };
            ui.add(crate::widgets::progress_bar(ui, &theme, p.fraction).show_percentage().text(text));
            // Captions are laid out once a stretch of audio is fully
            // transcribed, so the live count is of words.
            if p.state == JobState::Transcribing {
                ui.label(
                    RichText::new("Words found so far; they become captions when the transcription ends.")
                        .color(r.text_hint),
                );
            }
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
                remove_all = crate::widgets::small_button(ui, "Remove them all").clicked();
            });
        }
        crate::widgets::dialog_footer(ui, &theme, |ui| {
            if busy {
                cancel_job = crate::widgets::button(ui, "Cancel").clicked();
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
                close = crate::widgets::button(ui, "Close").clicked();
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
    match style_pick {
        Some(crate::caption_styles_ui::Pick::Apply(s)) => {
            app.settings.caption_style = s.name;
            app.settings.save();
        }
        Some(crate::caption_styles_ui::Pick::Delete(name)) => app.delete_caption_style(&name),
        None => {}
    }
    let (words, replacements) = (app.settings.caption_words.clone(), app.settings.caption_replacements.clone());
    let d = &mut app.windows.captions;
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
            vocabulary: void_captions::Vocabulary::new(&words, &replacements),
        }));
    }
    if cancel_job && let Some(j) = &d.job {
        j.cancel();
    }
    if close {
        d.open = false;
    }
    if remove_all {
        app.windows.captions.open = false;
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
    fn new_captions_get_the_chosen_style_scaled_to_the_frame() {
        use void_core::{BuiltinCaptionStyle, CaptionStyle};
        let wide = CaptionStyle::builtin(BuiltinCaptionStyle::Default, [1920, 1080]);
        let tall = CaptionStyle::builtin(BuiltinCaptionStyle::Default, [1080, 1920]);
        assert_eq!((wide.style_for(1080).size, tall.style_for(1920).size), (59.0, 81.0));
        assert!(wide.transform(Transform::IDENTITY).y > tall.transform(Transform::IDENTITY).y);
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

    /// A file with these audio streams `(channels, stored title)` on the
    /// timeline: one audio track each, in order. Returns the tracks.
    fn streams(p: &mut Project, name: &str, list: &[(u32, Option<&str>)]) -> Vec<TrackId> {
        let src = p.add_source(Source {
            id: 0,
            path: format!("/{name}").into(),
            name: name.into(),
            duration: Time::from_seconds(30.0),
            video: None,
            audio: list
                .iter()
                .enumerate()
                .map(|(i, &(channels, title))| SourceAudio {
                    stream: i + 1,
                    channels,
                    sample_rate: 48_000,
                    title: title.map(str::to_string),
                })
                .collect(),
            fingerprint: None,
        });
        let ids = p.place_source_at(src, Time::ZERO, 0);
        ids.iter().map(|id| p.clip(*id).unwrap().0.id).collect()
    }

    #[test]
    fn tracks_are_named_like_their_timeline_clips() {
        let mut p = project(1920, 1080);
        let t = streams(&mut p, "rec.mp4", &[(2, Some("SoundHandler")), (1, Some("Mic")), (6, None)]);
        assert_eq!(track_label(&p, t[0]), "A1 · Audio 1 (stereo)");
        assert_eq!(track_label(&p, t[1]), "A2 · Mic");
        assert_eq!(track_label(&p, t[2]), "A3 · Audio 3 (5.1)");
        // The same stream names as the clips on the timeline.
        let src = p.source(p.track(t[1]).unwrap().clips[0].source).unwrap();
        assert_eq!(src.audio_clip_label(2), "rec.mp4 · Mic");
        assert_eq!(src.audio_clip_label(1), "rec.mp4 · Audio 1 (stereo)");
    }

    #[test]
    fn the_default_track_prefers_a_named_mic_then_an_unnamed_mono_stream() {
        let guess = |list: &[(u32, Option<&str>)]| {
            let mut p = project(1920, 1080);
            let t = streams(&mut p, "rec.mp4", list);
            let g = guess_track(&p, &BTreeSet::new()).unwrap();
            t.iter().position(|x| *x == g).unwrap()
        };
        // A stream named like a microphone wins, whatever its layout.
        assert_eq!(guess(&[(2, Some("Game")), (2, Some("Voice")), (1, None)]), 1);
        assert_eq!(guess(&[(1, None), (2, Some("Commentary"))]), 1);
        assert_eq!(guess(&[(2, Some("SoundHandler")), (1, Some("microphone"))]), 1);
        assert_eq!(guess(&[(2, None), (1, Some("Narration"))]), 1);
        // Unnamed (or only a muxer's default): the mono stream over the stereo mix.
        assert_eq!(guess(&[(2, Some("SoundHandler")), (1, Some("SoundHandler"))]), 1);
        assert_eq!(guess(&[(2, None), (1, None)]), 1);
        assert_eq!(guess(&[(2, Some("Game")), (1, None)]), 1);
        // Nothing to go by: the first track, as before.
        assert_eq!(guess(&[(2, None)]), 0);
        assert_eq!(guess(&[(1, None)]), 0);
        assert_eq!(guess(&[(2, None), (2, None)]), 0);
        assert_eq!(guess(&[(1, None), (1, None)]), 0);
        assert_eq!(guess(&[(2, Some("Game")), (2, Some("Music"))]), 0);
        // A named mono track that isn't a mic is not "unnamed mono".
        assert_eq!(guess(&[(2, None), (1, Some("Music"))]), 0);
        // A file named like a voice track, its stream unnamed.
        let mut p = project(1920, 1080);
        streams(&mut p, "game.mp4", &[(2, None)]);
        let voice = streams(&mut p, "voiceover.wav", &[(2, Some("SoundHandler"))]);
        assert_eq!(guess_track(&p, &BTreeSet::new()), Some(voice[0]));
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
