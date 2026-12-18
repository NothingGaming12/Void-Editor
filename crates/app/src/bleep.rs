//! A generated bleep: a sine tone written as a WAV into the project's media
//! folder and placed as an ordinary audio clip, so it can be trimmed, moved,
//! faded and mixed like any other. No external files or programs.
//!
//! Two entry points share the tone generator:
//! - the **Bleep dialog** (`Action::AddBleep`) adds a tone of a chosen length
//!   at the playhead, on the first free audio track;
//! - **Bleep selection** (`Action::BleepSelection`) censors the in/out range
//!   (else the selected audio clips): it splits those audio clips at the range
//!   edges, mutes the middle part and puts a bleep of exactly that length over
//!   it. All of it is one undo step ([`apply`] is the single project edit).
//!
//! The engine, compositor and file format are untouched.

use crate::app::EditorApp;
use egui::RichText;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use void_core::edit::MIN_GAIN_DB;
use void_core::{ClipId, Edge, Project, SourceId, StreamRef, Time, TrackId};

/// Sample rate of the generated files.
pub const SAMPLE_RATE: u32 = 48_000;
pub const DEFAULT_FREQUENCY: f32 = 1000.0;
pub const FREQUENCY_RANGE: std::ops::RangeInclusive<f32> = 100.0..=8000.0;
pub const DEFAULT_SECONDS: f32 = 0.5;
/// Up to two minutes: long enough to cover a whole rant.
pub const SECONDS_RANGE: std::ops::RangeInclusive<f32> = 0.05..=120.0;
/// Quiet by default: a full-scale 1 kHz tone is painful.
pub const DEFAULT_DB: f32 = -12.0;
pub const DB_RANGE: std::ops::RangeInclusive<f32> = -40.0..=0.0;
/// Fade at both ends of the tone, so it never clicks (the clip's own fades
/// can lengthen it).
const EDGE_FADE: f32 = 0.004;

/// `seconds` of a sine at `frequency` Hz and `db` dBFS peak, mono, with
/// [`EDGE_FADE`] ramps at both ends. Parameters are clamped to their ranges.
pub fn tone(frequency: f32, seconds: f32, db: f32) -> Vec<i16> {
    let frequency = frequency.clamp(*FREQUENCY_RANGE.start(), *FREQUENCY_RANGE.end());
    let db = db.clamp(*DB_RANGE.start(), *DB_RANGE.end());
    let amplitude = 10f32.powf(db / 20.0);
    let n = ((seconds.max(0.0) * SAMPLE_RATE as f32).round() as usize).max(1);
    let ramp = (EDGE_FADE * SAMPLE_RATE as f32).min(n as f32 / 2.0).max(1.0);
    (0..n)
        .map(|i| {
            let phase = (i as f64 * frequency as f64 / SAMPLE_RATE as f64).fract() * std::f64::consts::TAU;
            let edge = ((i as f32 + 0.5) / ramp).min((n as f32 - i as f32 - 0.5) / ramp).clamp(0.0, 1.0);
            (phase.sin() as f32 * amplitude * edge * i16::MAX as f32).round() as i16
        })
        .collect()
}

/// Write mono 16-bit PCM samples as a WAV file.
pub fn write_wav(path: &Path, samples: &[i16]) -> std::io::Result<()> {
    let data_len = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + samples.len() * 2);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    b.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes()); // byte rate
    b.extend_from_slice(&2u16.to_le_bytes()); // block align
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, b)
}

/// A file name for a bleep that doesn't exist yet in `dir`:
/// `bleep-1000hz-500ms.wav`, then `-2`, `-3`, …
pub fn unique_name(dir: &Path, frequency: f32, seconds: f32) -> PathBuf {
    let base = format!("bleep-{}hz-{}ms", frequency.round() as u32, (seconds * 1000.0).round() as u32);
    crate::fs_util::unique_path(dir, &base, "wav")
}

/// Generate the file for a tone in the project's media folder.
pub fn make_file(project_file: Option<&Path>, frequency: f32, seconds: f32, db: f32) -> Result<PathBuf, String> {
    let dir = crate::tts::media_dir(project_file);
    std::fs::create_dir_all(&dir).map_err(|e| format!("couldn't create {}: {e}", dir.display()))?;
    let path = unique_name(&dir, frequency, seconds);
    write_wav(&path, &tone(frequency, seconds, db)).map_err(|e| format!("couldn't write {}: {e}", path.display()))?;
    Ok(path)
}

/// What "Bleep selection" will act on.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// The range to censor.
    pub start: Time,
    pub end: Time,
    /// The audio clips to mute inside it.
    pub targets: Vec<ClipId>,
}

/// The range and audio clips for "Bleep selection": the selection's audio
/// clips (Alt-click picks one stream of a link group, e.g. only the mic; with
/// only video selected, its linked audio), over the marked
/// in/out range if there is one, else over the span of those clips.
pub fn plan(p: &Project, selection: &BTreeSet<ClipId>) -> Result<Plan, &'static str> {
    let ids: Vec<ClipId> = selection.iter().copied().filter(|id| p.clip(*id).is_some()).collect();
    let is_audio = |id: &ClipId| p.clip(*id).is_some_and(|(_, c)| matches!(c.stream, StreamRef::Audio(_)));
    let mut audio: Vec<ClipId> = ids.iter().copied().filter(is_audio).collect();
    if audio.is_empty() {
        // Only video is selected: its linked audio.
        audio = p.with_links(&ids).into_iter().filter(is_audio).collect();
    }
    if audio.is_empty() {
        return Err("Select the audio clip to bleep (or the video it is linked to)");
    }
    let (start, end) = match p.marked_range() {
        Some(range) => range,
        None => (
            audio.iter().filter_map(|id| p.clip(*id)).map(|(_, c)| c.start).min().unwrap(),
            audio.iter().filter_map(|id| p.clip(*id)).map(|(_, c)| c.end()).max().unwrap(),
        ),
    };
    audio.retain(|id| p.clip(*id).is_some_and(|(_, c)| c.start < end && c.end() > start));
    if audio.is_empty() {
        return Err("The selected audio doesn't reach the marked range");
    }
    // Only what the clips actually cover: a range that starts before the clip
    // or runs past it is shortened to the clips.
    let start = start.max(audio.iter().filter_map(|id| p.clip(*id)).map(|(_, c)| c.start).min().unwrap());
    let end = end.min(audio.iter().filter_map(|id| p.clip(*id)).map(|(_, c)| c.end()).max().unwrap());
    if end <= start {
        return Err("The range is empty");
    }
    Ok(Plan { start, end, targets: audio })
}

/// Split the clip on `track` that straddles `at`, if any (with its links).
fn cut(p: &mut Project, track: TrackId, at: Time) {
    let id = p
        .tracks
        .iter()
        .find(|t| t.id == track)
        .and_then(|t| t.clips.iter().find(|c| c.start < at && at < c.end()))
        .map(|c| c.id);
    if let Some(id) = id {
        p.split(&[id], at);
    }
}

/// The whole "Bleep selection" edit on `p`: split each target at the plan's
/// edges, mute the part inside (clip volume at the bottom of the range), and
/// put the bleep `source` over `[start, end)` on the first free audio track.
/// Returns the new bleep clip.
pub fn apply(p: &mut Project, plan: &Plan, source: SourceId) -> Option<ClipId> {
    // Remember where each target is (ids change under splits that touch their links).
    let spots: Vec<(TrackId, Time, Time)> = plan
        .targets
        .iter()
        .filter_map(|id| p.clip(*id))
        .map(|(t, c)| (t.id, c.start.max(plan.start), c.end().min(plan.end)))
        .collect();
    for &(track, s, e) in &spots {
        cut(p, track, s);
        cut(p, track, e);
    }
    for &(track, s, _) in &spots {
        let id = p.tracks.iter().find(|t| t.id == track).and_then(|t| t.clip_at(s)).map(|c| c.id);
        if let Some(id) = id {
            p.set_clip_gain(&[id], MIN_GAIN_DB);
        }
    }
    let bleep = p.place_source_at(source, plan.start, 0).into_iter().next()?;
    // The file is as long as the range, give or take a sample.
    p.trim(bleep, Edge::End, plan.end, false);
    Some(bleep)
}

/// The settings of a generated bleep, read back from its file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    pub seconds: f32,
    pub frequency: f32,
    pub db: f32,
}

/// Read a bleep's settings from its WAV (`bleep-<hz>hz-<ms>ms[-N].wav`, mono
/// 16-bit as [`write_wav`] writes it): frequency from the name, length and
/// peak level from the samples. `None` for any other file.
pub fn read_params(path: &Path) -> Option<Params> {
    let name = path.file_name()?.to_str()?;
    let frequency: f32 = name.strip_prefix("bleep-")?.split("hz").next()?.parse().ok()?;
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 44 || &bytes[..4] != b"RIFF" || &bytes[36..40] != b"data" {
        return None;
    }
    let samples: Vec<i16> = bytes[44..].as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
    let peak = samples.iter().map(|s| s.unsigned_abs()).max()? as f32;
    let db = (20.0 * (peak / i16::MAX as f32).max(1e-6).log10() * 10.0).round() / 10.0;
    Some(Params { seconds: samples.len() as f32 / SAMPLE_RATE as f32, frequency, db })
}

/// Point `clip` at the freshly generated `source` (a tone of `seconds`): the
/// clip plays the whole new tone from its start, clamped to the room before
/// the next clip on its track. The old source goes if nothing else uses it.
/// Returns false if there is no such clip.
pub fn retone(p: &mut Project, clip: ClipId, source: void_core::Source, seconds: Time) -> bool {
    let Some((track, c)) = p.clip(clip) else { return false };
    let (start, speed, old) = (c.start, c.speed, c.source);
    let room = track.clips.iter().filter(|o| o.id != clip && o.start > start).map(|o| o.start - start).min();
    let mut duration = speed.timeline_span(seconds);
    if let Some(room) = room {
        duration = duration.min(room);
    }
    let id = p.add_source(source);
    for c in p.tracks.iter_mut().flat_map(|t| t.clips.iter_mut()).filter(|c| c.id == clip) {
        c.source = id;
        c.source_in = Time::ZERO;
        c.duration = duration;
        c.fade_in = c.fade_in.min(duration);
        c.fade_out = c.fade_out.min(duration - c.fade_in);
    }
    if p.clips_using(old) == 0 {
        p.remove_source(old);
    }
    true
}

/// The dialog's state (its frequency and volume also serve "Bleep selection").
pub struct BleepDialog {
    open: bool,
    pub seconds: f32,
    pub frequency: f32,
    pub db: f32,
    error: Option<String>,
    /// Bleep settings read from each audio file (`None` = not a bleep).
    pub params: std::collections::HashMap<PathBuf, Option<Params>>,
}

impl Default for BleepDialog {
    fn default() -> Self {
        Self {
            open: false,
            seconds: DEFAULT_SECONDS,
            frequency: DEFAULT_FREQUENCY,
            db: DEFAULT_DB,
            error: None,
            params: Default::default(),
        }
    }
}

impl BleepDialog {
    /// The dialog is showing.
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self) {
        self.open = true;
        self.error = None;
    }
}

impl EditorApp {
    /// Add a bleep of `seconds` at the playhead (one undo step).
    pub fn add_bleep(&mut self, seconds: f32) {
        let (frequency, db) = (self.windows.bleep.frequency, self.windows.bleep.db);
        let path = match make_file(self.session.path.as_deref(), frequency, seconds, db) {
            Ok(p) => p,
            Err(e) => return self.windows.bleep.error = Some(e),
        };
        let src = match void_engine::probe_source(&path) {
            Ok(s) => s,
            Err(e) => return self.windows.bleep.error = Some(format!("{}: {e:#}", path.display())),
        };
        let at = self.player.position();
        let mut placed = None;
        self.edit("Add bleep", |p| {
            let id = p.add_source(src);
            placed = Some((id, p.place_source_at(id, at, 0)));
            true
        });
        if let Some((id, clips)) = placed {
            self.register_media(id);
            self.selection = clips.into_iter().collect();
            self.status = Some("Added a bleep: trim, move or fade it like any clip".into());
        }
    }

    /// Play the dialog's tone through the audio device (the preview).
    pub fn preview_bleep(&mut self) {
        let d = &self.windows.bleep;
        let mono: Vec<f32> = tone(d.frequency, d.seconds, d.db).iter().map(|&s| s as f32 / i16::MAX as f32).collect();
        self.player.play_preview(&mono, SAMPLE_RATE);
    }

    /// Change a bleep clip's length, frequency or volume: a new WAV is
    /// generated and the clip points at it, as one undo step.
    pub fn retone_bleep(&mut self, clip: ClipId, params: Params) {
        let path = match make_file(self.session.path.as_deref(), params.frequency, params.seconds, params.db) {
            Ok(p) => p,
            Err(e) => return self.status = Some(e),
        };
        let src = match void_engine::probe_source(&path) {
            Ok(s) => s,
            Err(e) => return self.status = Some(format!("{}: {e:#}", path.display())),
        };
        let mut new_id = None;
        let seconds = Time::from_seconds(params.seconds as f64);
        self.edit("Edit bleep", |p| {
            let ok = retone(p, clip, src, seconds);
            new_id = p.clip(clip).map(|(_, c)| c.source);
            ok
        });
        if let Some(id) = new_id {
            self.register_media(id);
        }
    }

    /// "Bleep selection": censor the in/out range or the selected audio.
    pub fn bleep_selection(&mut self) {
        let plan = match plan(&self.project, &self.selection) {
            Ok(p) => p,
            Err(e) => return self.status = Some(e.to_string()),
        };
        let seconds = (plan.end - plan.start).as_seconds() as f32;
        let path =
            match make_file(self.session.path.as_deref(), self.windows.bleep.frequency, seconds, self.windows.bleep.db)
            {
                Ok(p) => p,
                Err(e) => return self.status = Some(e),
            };
        let src = match void_engine::probe_source(&path) {
            Ok(s) => s,
            Err(e) => return self.status = Some(format!("{}: {e:#}", path.display())),
        };
        let mut placed = None;
        self.edit("Bleep selection", |p| {
            let id = p.add_source(src);
            placed = apply(p, &plan, id).map(|clip| (id, clip));
            placed.is_some()
        });
        if let Some((id, clip)) = placed {
            self.register_media(id);
            self.selection = [clip].into_iter().collect();
            self.status = Some(format!("Bleeped {} to {}: the original audio is muted under it", plan.start, plan.end));
        }
    }
}

/// The settings of the bleep `clip` plays, if it is one (cached per file).
pub fn clip_params(app: &mut EditorApp, clip: &void_core::Clip) -> Option<Params> {
    if !matches!(clip.stream, StreamRef::Audio(_)) {
        return None;
    }
    let path = app.project.source(clip.source)?.path.clone();
    *app.windows.bleep.params.entry(path.clone()).or_insert_with(|| read_params(&path))
}

/// Properties of a bleep clip: length, frequency and volume. Edits apply
/// when a field is released or confirmed (each one writes a new WAV).
pub fn properties(app: &mut EditorApp, ui: &mut egui::Ui, clip: &void_core::Clip, current: Params) {
    let r = app.theme.roles.clone();
    ui.add_space(10.0);
    ui.label(RichText::new("Bleep").color(r.text_hint));
    let key = ui.scope_id().with(("bleep-edit", clip.id));
    let mut p: Params = ui
        .data_mut(|d| d.get_temp::<(Params, Params)>(key))
        .filter(|(base, _)| *base == current)
        .map_or(current, |(_, p)| p);
    let mut commit = false;
    let mut field = |ui: &mut egui::Ui, label: &str, dv: egui::DragValue| {
        ui.horizontal(|ui| {
            crate::widgets::row_label(ui, label, r.text_hint);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let resp = ui.add(dv);
                if resp.drag_stopped() || resp.lost_focus() {
                    commit = true;
                }
            });
        });
    };
    field(
        ui,
        "Length",
        egui::DragValue::new(&mut p.seconds).range(SECONDS_RANGE).speed(0.01).fixed_decimals(2).suffix(" s"),
    );
    field(
        ui,
        "Frequency",
        egui::DragValue::new(&mut p.frequency).range(FREQUENCY_RANGE).speed(5.0).fixed_decimals(0).suffix(" Hz"),
    );
    field(
        ui,
        "Tone volume",
        egui::DragValue::new(&mut p.db).range(DB_RANGE).speed(0.1).fixed_decimals(1).suffix(" dB"),
    );
    ui.label(
        RichText::new("Changing these writes a new tone file. The clip volume above still applies.")
            .size(crate::style::TEXT_MICRO)
            .color(r.text_disabled),
    );
    if commit && p != current {
        ui.data_mut(|d| d.remove::<(Params, Params)>(key));
        app.retone_bleep(clip.id, p);
    } else {
        ui.data_mut(|d| d.insert_temp(key, (current, p)));
    }
}

/// Show the dialog.
pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.windows.bleep.open {
        return;
    }
    let r = app.theme.roles.clone();
    let (mut add, mut close, mut preview) = (false, false, false);
    let theme = app.theme.clone();
    let d = &mut app.windows.bleep;
    let modal = crate::widgets::modal(ctx, egui::Id::unique("bleep")).show(ctx, |ui| {
        ui.set_width(380.0);
        crate::widgets::dialog_title(ui, &theme, "Bleep");
        crate::widgets::dialog_spacing(ui);
        ui.label(RichText::new("A generated tone, placed as an audio clip at the playhead.").color(r.text_hint));
        ui.add_space(8.0);
        egui::Grid::new("bleep-form").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label(RichText::new("Length").color(r.text_hint));
            crate::widgets::slider(ui, &theme.roles, &mut d.seconds, SECONDS_RANGE, " s", true);
            ui.end_row();
            ui.label(RichText::new("Frequency").color(r.text_hint));
            crate::widgets::slider(ui, &theme.roles, &mut d.frequency, FREQUENCY_RANGE, " Hz", true);
            ui.end_row();
            ui.label(RichText::new("Volume").color(r.text_hint));
            crate::widgets::slider(ui, &theme.roles, &mut d.db, DB_RANGE, " dB", false);
            ui.end_row();
        });
        ui.label(
            RichText::new("Bleep selection (Shift+B) uses this frequency and volume over the in/out range.")
                .color(r.text_hint),
        );
        if let Some(e) = &d.error {
            ui.label(RichText::new(e).color(r.danger));
        }
        crate::widgets::dialog_footer(ui, &theme, |ui| {
            add = crate::widgets::primary_button(ui, &theme, "Add")
                .on_hover_text("Place the tone at the playhead")
                .clicked();
            close = crate::widgets::button(ui, "Close").clicked();
            preview = crate::widgets::button(ui, "Preview")
                .on_hover_text("Hear the tone at this length, pitch and volume")
                .clicked();
        });
    });
    if modal.should_close() {
        close = true;
    }
    if preview {
        app.preview_bleep();
    }
    if add {
        app.player.stop_preview();
        let seconds = app.windows.bleep.seconds;
        app.windows.bleep.error = None;
        app.add_bleep(seconds);
        if app.windows.bleep.error.is_none() {
            app.windows.bleep.open = false;
        }
    }
    if close {
        app.player.stop_preview();
        app.windows.bleep.open = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use void_core::{Source, SourceAudio, SourceVideo, TrackKind};

    fn t(s: f64) -> Time {
        Time::from_seconds(s)
    }

    /// Bleeps go up to two minutes (a whole rant), in the dialog and properties.
    #[test]
    fn bleeps_can_be_two_minutes_long() {
        assert_eq!(*SECONDS_RANGE.end(), 120.0);
        assert_eq!(tone(1000.0, 120.0, -12.0).len(), 120 * SAMPLE_RATE as usize);
    }

    #[test]
    fn tone_has_the_asked_length_pitch_and_level() {
        let s = tone(1000.0, 0.5, -6.0);
        assert_eq!(s.len(), 24_000);
        let peak = s.iter().map(|v| v.unsigned_abs()).max().unwrap() as f32 / i16::MAX as f32;
        assert!((peak - 0.501).abs() < 0.02, "-6 dB peak: {peak}");
        // 1 kHz over 0.5 s = 500 cycles = 1000 sign changes.
        let crossings = s.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count();
        assert!((995..=1005).contains(&crossings), "{crossings}");
        // Silent at the very ends (no click), full in the middle.
        assert!(s[0].abs() < 600 && s[s.len() - 1].abs() < 600);
        assert!(s[10_000..14_000].iter().any(|v| v.abs() > 15_000));
        // Out-of-range parameters are clamped, a tiny length still gives a sample.
        assert_eq!(tone(10.0, 1.0, 10.0).len(), 48_000);
        assert!(!tone(1000.0, 0.0, -12.0).is_empty());
        let loud = tone(440.0, 0.1, 12.0);
        assert!(loud.iter().map(|v| v.unsigned_abs()).max().unwrap() <= i16::MAX as u16);
    }

    #[test]
    fn the_file_is_a_playable_mono_wav_of_the_right_length() {
        let dir = std::env::temp_dir().join(format!("void-bleep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = unique_name(&dir, 1000.0, 0.5);
        assert_eq!(a, dir.join("bleep-1000hz-500ms.wav"));
        write_wav(&a, &tone(1000.0, 0.5, -12.0)).unwrap();
        assert_eq!(unique_name(&dir, 1000.0, 0.5), dir.join("bleep-1000hz-500ms-2.wav"));
        let src = void_engine::probe_source(&a).unwrap();
        assert!(src.video.is_none() && src.audio.len() == 1);
        assert_eq!((src.audio[0].channels, src.audio[0].sample_rate), (1, SAMPLE_RATE));
        assert!((src.duration.as_seconds() - 0.5).abs() < 0.01, "{:?}", src.duration);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn wav_source(seconds: f64) -> Source {
        Source {
            id: 0,
            path: "bleep.wav".into(),
            name: "bleep.wav".into(),
            duration: t(seconds),
            video: None,
            audio: vec![SourceAudio { stream: 0, channels: 1, sample_rate: SAMPLE_RATE, title: None }],
            fingerprint: None,
        }
    }

    /// A 10 s recording (video + two audio streams, linked) on V1 / A1 / A2.
    fn recording() -> (Project, Vec<ClipId>) {
        let mut p = Project::default();
        let src = p.add_source(Source {
            id: 0,
            path: "rec.mp4".into(),
            name: "rec.mp4".into(),
            duration: t(10.0),
            video: Some(SourceVideo {
                width: 1920,
                height: 1080,
                frame_rate: void_core::Rational::new(60, 1),
                codec: "h264".into(),
                bit_rate: 0,
                kind: Default::default(),
            }),
            audio: vec![
                SourceAudio { stream: 1, channels: 2, sample_rate: 48_000, title: None },
                SourceAudio { stream: 2, channels: 2, sample_rate: 48_000, title: None },
            ],
            fingerprint: None,
        });
        let ids = p.place_source_at(src, Time::ZERO, 0);
        (p, ids)
    }

    fn audio_clips(p: &Project, track: usize) -> Vec<(Time, Time, f32)> {
        p.tracks_of(TrackKind::Audio).nth(track).unwrap().clips.iter().map(|c| (c.start, c.end(), c.gain_db)).collect()
    }

    #[test]
    fn plan_uses_the_marked_range_or_the_selected_audio() {
        let (mut p, ids) = recording();
        let a1 = ids[1];
        let sel: BTreeSet<_> = [a1].into();
        // No marks: the whole selected clip, and only that stream.
        let plan0 = plan(&p, &sel).unwrap();
        assert_eq!(plan0.targets, vec![a1]);
        assert_eq!((plan0.start, plan0.end), (Time::ZERO, t(10.0)));
        // Marks narrow it.
        p.in_point = Some(t(2.0));
        p.out_point = Some(t(3.0));
        let plan1 = plan(&p, &sel).unwrap();
        assert_eq!((plan1.start, plan1.end), (t(2.0), t(3.0)));
        // A selected video stands for its linked audio streams (not itself).
        let vplan = plan(&p, &[ids[0]].into()).unwrap();
        assert_eq!(vplan.targets.len(), 2);
        assert!(!vplan.targets.contains(&ids[0]));
        // Nothing selected, or marks outside the clip: a message, not a panic.
        assert!(plan(&p, &BTreeSet::new()).is_err());
        p.in_point = Some(t(20.0));
        p.out_point = Some(t(21.0));
        assert!(plan(&p, &sel).is_err());
    }

    #[test]
    fn bleep_selection_splits_mutes_the_middle_and_places_the_tone() {
        let (mut p, ids) = recording();
        p.in_point = Some(t(2.0));
        p.out_point = Some(t(3.0));
        let plan = plan(&p, &[ids[1]].into()).unwrap();
        let before = p.clone();
        let src = p.add_source(wav_source(1.0));
        let bleep = apply(&mut p, &plan, src).expect("placed");
        // The link group is cut at 2 s and 3 s (as any split does), but only the
        // selected stream's middle is muted: A2 (say, the game) keeps playing.
        for track in 0..2 {
            let clips = audio_clips(&p, track);
            assert_eq!(clips.len(), 3, "track {track}: {clips:?}");
            assert_eq!((clips[0].0, clips[0].1), (Time::ZERO, t(2.0)));
            assert_eq!((clips[1].0, clips[1].1), (t(2.0), t(3.0)));
            assert_eq!((clips[2].0, clips[2].1), (t(3.0), t(10.0)));
            let muted: Vec<f32> = clips.iter().map(|c| c.2).collect();
            let want = if track == 0 { [0.0, MIN_GAIN_DB, 0.0] } else { [0.0; 3] };
            assert_eq!(muted, want, "track {track}");
        }
        // The tone sits on a third audio track at exactly the range.
        let (track, clip) = p.clip(bleep).unwrap();
        assert_eq!(p.tracks_of(TrackKind::Audio).position(|x| x.id == track.id), Some(2));
        assert_eq!((clip.start, clip.end(), clip.gain_db), (t(2.0), t(3.0), 0.0));
        // Total length unchanged, no overlaps (insert_clip would have refused), the video plays on.
        assert_eq!(p.duration(), before.duration());
        let v = p.tracks_of(TrackKind::Video).next().unwrap();
        assert_eq!(v.clips.iter().map(|c| c.duration).fold(Time::ZERO, |a, b| a + b), t(10.0));
    }

    #[test]
    fn a_range_inside_one_clip_and_one_overlapping_the_edge() {
        let (mut p, ids) = recording();
        // A range that starts at the clip's head.
        p.in_point = Some(t(0.0));
        p.out_point = Some(t(1.5));
        let plan = plan(&p, &[ids[1]].into()).unwrap();
        let src = p.add_source(wav_source(1.5));
        apply(&mut p, &plan, src).unwrap();
        let clips = audio_clips(&p, 0);
        assert_eq!(clips.len(), 2);
        assert_eq!((clips[0].0, clips[0].1, clips[0].2), (Time::ZERO, t(1.5), MIN_GAIN_DB));
        assert_eq!(clips[1].2, 0.0);
    }

    /// Through the real mixer: under the bleep the recording is silent and the
    /// tone is heard at its level; either side of it the recording plays.
    #[test]
    fn the_mix_has_the_tone_in_place_of_the_speech() {
        use std::sync::Arc;
        let dir = std::env::temp_dir().join(format!("void-bleep-mix-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (speech, beep) = (dir.join("speech.wav"), dir.join("bleep.wav"));
        write_wav(&speech, &tone(300.0, 4.0, 0.0)).unwrap();
        let mut p = Project::default();
        let mut src = wav_source(4.0);
        src.path = speech;
        let id = p.add_source(src);
        let clip = p.place_source_at(id, Time::ZERO, 0)[0];
        p.in_point = Some(t(1.0));
        p.out_point = Some(t(2.0));
        let plan = plan(&p, &[clip].into()).unwrap();
        write_wav(&beep, &tone(2000.0, 1.0, -12.0)).unwrap();
        let mut b = wav_source(1.0);
        b.path = beep;
        let bid = p.add_source(b);
        apply(&mut p, &plan, bid).unwrap();

        let mut audio = void_engine::TimelineAudio::new(Arc::new(p), SAMPLE_RATE);
        let mut level = |at: f64| {
            let mut buf = vec![0f32; SAMPLE_RATE as usize / 5 * 2];
            audio.render(t(at), &mut buf);
            let rms = (buf.iter().map(|v| v * v).sum::<f32>() / buf.len() as f32).sqrt();
            let crossings = buf
                .chunks(2)
                .map(|f| f[0])
                .collect::<Vec<_>>()
                .windows(2)
                .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
                .count();
            (rms, crossings)
        };
        let (before, before_x) = level(0.4);
        let (inside, inside_x) = level(1.4);
        let (after, _) = level(2.6);
        assert!(before > 0.4 && after > 0.4, "speech plays outside the range: {before} {after}");
        assert!(
            (0.09..0.16).contains(&inside),
            "tone at -12 dB peak, mono spread over two channels (rms {:.3}): {inside}",
            0.251 * 0.5
        );
        // 0.2 s of 300 Hz = 120 crossings; of 2 kHz = 800. The speech is gone.
        assert!(before_x < 140 && (700..900).contains(&inside_x), "{before_x} {inside_x}");
        // The mixer's decoders hold the files open; Windows won't delete them until they close.
        drop(audio);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn settings_are_read_back_from_the_file() {
        let dir = std::env::temp_dir().join(format!("void-bleep-params-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = unique_name(&dir, 1500.0, 0.8);
        write_wav(&path, &tone(1500.0, 0.8, -9.0)).unwrap();
        let got = read_params(&path).unwrap();
        assert_eq!((got.frequency, got.seconds), (1500.0, 0.8));
        assert!((got.db + 9.0).abs() < 0.2, "{}", got.db);
        // Not a bleep: other names and other files.
        let other = dir.join("speech-hello.wav");
        write_wav(&other, &tone(1500.0, 0.1, -9.0)).unwrap();
        assert_eq!(read_params(&other), None);
        assert_eq!(read_params(&dir.join("bleep-1000hz-1ms.wav")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn retone_repoints_the_clip_in_one_edit_and_respects_neighbours() {
        let mut p = Project::default();
        let a = p.add_source(wav_source(0.5));
        let b = p.add_source(wav_source(0.5));
        let first = p.place_source_at(a, Time::ZERO, 0)[0];
        let next = p.place_source_at(b, t(1.0), 0)[0];
        // Longer: plays the whole new tone from its start.
        let before = p.clone();
        assert!(retone(&mut p, first, wav_source(0.8), t(0.8)));
        let c = p.clip(first).unwrap().1;
        assert_eq!((c.duration, c.source_in), (t(0.8), Time::ZERO));
        assert_ne!(c.source, a);
        assert!(p.source(a).is_none(), "the old tone file is no longer media of the project");
        assert!(p.source(b).is_some() && p.clip(next).is_some());
        // Longer than the gap to the next clip: clamped, never overlapping.
        assert!(retone(&mut p, first, wav_source(3.0), t(3.0)));
        assert_eq!(p.clip(first).unwrap().1.duration, t(1.0));
        // Undo is just the snapshot taken before.
        assert_eq!(before.clip(first).unwrap().1.source, a);
        assert!(!retone(&mut p, 9999, wav_source(1.0), t(1.0)));
    }
}
