//! Text to speech with `espeak-ng` (offline, no models).
//!
//! The dialog renders a WAV into the project's `media/` folder, imports it
//! like any other file and places it on the first free audio track at the
//! playhead, as one undo step. After that it is ordinary media: volume,
//! fades, trims, speed and export need no special case.
//!
//! The engine, compositor and file format are untouched. If `espeak-ng` is
//! missing the dialog says how to install it instead of failing.

use crate::app::EditorApp;
use egui::RichText;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::mpsc::{Receiver, channel};

/// The executable name.
const ESPEAK: &str = "espeak-ng";
/// How to get it, shown when it isn't installed.
pub const INSTALL_HINT: &str =
    "Install it with `sudo pacman -S espeak-ng` (Arch / Artix) or `sudo apt install espeak-ng` (Debian / Ubuntu).";
/// espeak-ng's ranges: words per minute and pitch.
pub const SPEED_RANGE: std::ops::RangeInclusive<u32> = 80..=450;
pub const PITCH_RANGE: std::ops::RangeInclusive<u32> = 0..=99;
pub const DEFAULT_SPEED: u32 = 175;
pub const DEFAULT_PITCH: u32 = 50;
/// Longest text accepted (a script, not a book).
const MAX_CHARS: usize = 5000;

/// A voice from `espeak-ng --voices`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Voice {
    /// What `-v` takes (the language code, e.g. `en-gb`).
    pub id: String,
    /// Display name, e.g. `English_(Great_Britain)`.
    pub name: String,
}

impl Voice {
    pub fn label(&self) -> String {
        format!("{} ({})", self.name.replace('_', " "), self.id)
    }
}

/// Parse the table printed by `espeak-ng --voices`:
/// `Pty Language Age/Gender VoiceName File Other Languages`.
pub fn parse_voices(output: &str) -> Vec<Voice> {
    output
        .lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            (f.len() >= 4).then(|| Voice { id: f[1].to_string(), name: f[3].to_string() })
        })
        .collect()
}

/// `espeak-ng` arguments for one utterance (the text itself goes through
/// stdin, so it can't be mistaken for an option). `wav` = write a file,
/// otherwise it plays on the default output.
pub fn arguments(voice: &str, speed: u32, pitch: u32, wav: Option<&Path>) -> Vec<String> {
    let mut a = vec![
        "-v".to_string(),
        voice.to_string(),
        "-s".to_string(),
        speed.clamp(*SPEED_RANGE.start(), *SPEED_RANGE.end()).to_string(),
        "-p".to_string(),
        pitch.clamp(*PITCH_RANGE.start(), *PITCH_RANGE.end()).to_string(),
        "--stdin".to_string(),
    ];
    if let Some(wav) = wav {
        a.push("-w".into());
        a.push(wav.display().to_string());
    }
    a
}

/// Whether `espeak-ng` can be run.
pub fn installed() -> bool {
    void_media::process::command(ESPEAK)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// The installed voices (empty if the program can't be run).
pub fn list_voices() -> Vec<Voice> {
    match void_media::process::command(ESPEAK).arg("--voices").output() {
        Ok(o) if o.status.success() => parse_voices(&String::from_utf8_lossy(&o.stdout)),
        _ => vec![],
    }
}

/// Start espeak-ng with `text` on stdin. Playback (no `wav`) is the preview.
fn spawn(text: &str, voice: &str, speed: u32, pitch: u32, wav: Option<&Path>) -> std::io::Result<Child> {
    let mut cmd = void_media::process::command(ESPEAK);
    cmd.args(arguments(voice, speed, pitch, wav));
    cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = void_media::process::spawn_tied(&mut cmd)?;
    // A short script fits the pipe buffer, but write from a thread anyway so a
    // slow start can never block the UI.
    if let Some(mut stdin) = child.stdin.take() {
        let text = text.to_string();
        let _ = void_media::guard::spawn("tts-stdin", "the speech writer", move || {
            let _ = stdin.write_all(text.as_bytes());
        });
    }
    Ok(child)
}

/// Render `text` to `wav` (blocking). Fails if no audio came out.
pub fn render(text: &str, voice: &str, speed: u32, pitch: u32, wav: &Path) -> Result<(), String> {
    let child = spawn(text, voice, speed, pitch, Some(wav)).map_err(|e| format!("couldn't run {ESPEAK}: {e}"))?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let size = std::fs::metadata(wav).map(|m| m.len()).unwrap_or(0);
    if !out.status.success() || size <= 44 {
        let _ = std::fs::remove_file(wav);
        let err = String::from_utf8_lossy(&out.stderr);
        let err = err.trim();
        return Err(if err.is_empty() { "espeak-ng produced no audio".into() } else { err.to_string() });
    }
    Ok(())
}

/// Where speech files go: `<project folder>/media`, or the user data
/// directory while the project has no file yet.
pub fn media_dir(project_file: Option<&Path>) -> PathBuf {
    match project_file.and_then(Path::parent) {
        Some(dir) => dir.join("media"),
        None => void_media::paths::local_data_sub("tts")
            .unwrap_or_else(|| std::env::temp_dir().join("void-editor").join("tts")),
    }
}

/// A file name for `text` that doesn't exist yet in `dir`:
/// `speech-<first words>.wav`, then `-2`, `-3`, …
pub fn unique_name(dir: &Path, text: &str) -> PathBuf {
    let slug: String = text
        .split_whitespace()
        .take(4)
        .collect::<Vec<_>>()
        .join("-")
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '-')
        .take(32)
        .collect();
    let base = if slug.is_empty() { "speech".to_string() } else { format!("speech-{slug}") };
    crate::fs_util::unique_path(dir, &base, "wav")
}

/// The dialog's state.
pub struct TtsDialog {
    open: bool,
    text: String,
    voices: Vec<Voice>,
    /// `None` until checked when the dialog first opens.
    available: Option<bool>,
    voice: String,
    speed: u32,
    pitch: u32,
    error: Option<String>,
    /// The preview that is playing, if any.
    preview: Option<Child>,
    /// A render in progress and the project generation it was started in;
    /// the answer is the new file.
    rendering: Option<(u64, Receiver<Result<PathBuf, String>>)>,
}

impl Default for TtsDialog {
    fn default() -> Self {
        Self {
            open: false,
            text: String::new(),
            voices: vec![],
            available: None,
            voice: "en-us".into(),
            speed: DEFAULT_SPEED,
            pitch: DEFAULT_PITCH,
            error: None,
            preview: None,
            rendering: None,
        }
    }
}

impl TtsDialog {
    /// The dialog is showing.
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self) {
        self.open = true;
        self.error = None;
        if self.available.is_none() {
            let ok = installed();
            self.available = Some(ok);
            if ok {
                self.voices = list_voices();
                if !self.voices.iter().any(|v| v.id == self.voice)
                    && let Some(v) = self.voices.first()
                {
                    self.voice = v.id.clone();
                }
            }
        }
    }

    fn stop_preview(&mut self) {
        if let Some(mut c) = self.preview.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn close(&mut self) {
        self.open = false;
        self.stop_preview();
    }

    fn previewing(&mut self) -> bool {
        match self.preview.as_mut().map(|c| c.try_wait()) {
            Some(Ok(None)) => true,
            Some(_) => {
                self.preview = None;
                false
            }
            None => false,
        }
    }

    /// Why Preview / Add can't run, if so.
    fn problem(&self) -> Option<&'static str> {
        let t = self.text.trim();
        if t.is_empty() {
            Some("Type some text.")
        } else if t.chars().count() > MAX_CHARS {
            Some("The text is too long (5000 characters at most).")
        } else {
            None
        }
    }
}

impl Drop for TtsDialog {
    fn drop(&mut self) {
        self.stop_preview();
    }
}

/// Show the dialog; a finished render is imported and placed here.
pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    // A finished render becomes a clip.
    if let Some((generation, rx)) = &app.windows.tts.rendering {
        let stale = *generation != app.generation;
        match rx.try_recv() {
            // Rendered for a project that has since been closed (audit bug
            // 14): its file sits in that project's media folder; don't add
            // it to this one.
            Ok(Ok(path)) if stale => {
                app.windows.tts.rendering = None;
                log::info!("speech {} finished after its project closed; not added", path.display());
                app.status = Some("Speech finished after its project was closed, so it was not added.".into());
            }
            Ok(Ok(path)) => {
                app.windows.tts.rendering = None;
                app.windows.tts.close();
                app.add_speech(path);
            }
            Ok(Err(e)) => {
                app.windows.tts.rendering = None;
                app.windows.tts.error = Some(e);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(50))
            }
            Err(_) => app.windows.tts.rendering = None,
        }
    }
    if !app.windows.tts.open {
        return;
    }
    let r = app.theme.roles.clone();
    let theme = app.theme.clone();
    let busy = app.windows.tts.rendering.is_some();
    let previewing = app.windows.tts.previewing();
    if previewing {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    let (mut do_preview, mut do_add, mut cancel, mut stop) = (false, false, false, false);
    let d = &mut app.windows.tts;
    let modal = crate::widgets::modal(ctx, egui::Id::unique("tts")).show(ctx, |ui| {
        ui.set_width(440.0);
        crate::widgets::dialog_title(ui, &theme, "Text to speech");
        crate::widgets::dialog_spacing(ui);
        ui.add_space(8.0);
        if d.available == Some(false) {
            ui.label(RichText::new("espeak-ng isn't installed.").color(r.warning));
            ui.label(RichText::new(INSTALL_HINT).color(r.text_hint));
            ui.add_space(8.0);
            cancel = crate::widgets::button(ui, "Close").clicked();
            return;
        }
        ui.add(
            egui::TextEdit::multiline(&mut d.text)
                .desired_rows(4)
                .desired_width(f32::INFINITY)
                .hint_text("What should it say?"),
        );
        ui.add_space(6.0);
        egui::Grid::new("tts-form").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label(RichText::new("Voice").color(r.text_hint));
            let label = d.voices.iter().find(|v| v.id == d.voice).map_or_else(|| d.voice.clone(), Voice::label);
            crate::widgets::combo("tts-voice").width(300.0).selected_text(label).show_ui(ui, |ui| {
                for v in &d.voices {
                    ui.selectable_value(&mut d.voice, v.id.clone(), v.label());
                }
            });
            ui.end_row();
            ui.label(RichText::new("Speed").color(r.text_hint));
            crate::widgets::slider(ui, &theme.roles, &mut d.speed, SPEED_RANGE, " wpm", false);
            ui.end_row();
            ui.label(RichText::new("Pitch").color(r.text_hint));
            crate::widgets::slider(ui, &theme.roles, &mut d.pitch, PITCH_RANGE, "", false);
            ui.end_row();
        });
        let problem = d.problem();
        if let Some(p) = problem {
            ui.label(RichText::new(p).color(r.text_hint));
        }
        if let Some(e) = &d.error {
            ui.label(RichText::new(e).color(r.danger));
        }
        crate::widgets::dialog_footer(ui, &theme, |ui| {
            let ok = problem.is_none() && !busy;
            do_add = ui
                .add_enabled_ui(ok, |ui| crate::widgets::primary_button(ui, &theme, "Add"))
                .inner
                .on_hover_text("Render to the project's media folder and place it at the playhead")
                .clicked();
            cancel = crate::widgets::button(ui, "Close").clicked();
            if previewing {
                stop = crate::widgets::button(ui, "Stop").clicked();
            } else {
                do_preview = crate::widgets::add_button_enabled(ui, ok, egui::Button::new("Preview")).clicked();
            }
            if busy {
                crate::widgets::spinner(ui, &theme);
            }
        });
    });
    if modal.should_close() {
        cancel = true;
    }
    if stop {
        app.windows.tts.stop_preview();
    }
    if do_preview {
        let d = &mut app.windows.tts;
        d.stop_preview();
        match spawn(d.text.trim(), &d.voice, d.speed, d.pitch, None) {
            Ok(c) => {
                d.preview = Some(c);
                d.error = None;
            }
            Err(e) => d.error = Some(format!("couldn't run {ESPEAK}: {e}")),
        }
    }
    if do_add {
        let dir = media_dir(app.session.path.as_deref());
        let d = &mut app.windows.tts;
        d.stop_preview();
        d.error = None;
        if let Err(e) = std::fs::create_dir_all(&dir) {
            d.error = Some(format!("couldn't create {}: {e}", dir.display()));
        } else {
            let wav = unique_name(&dir, &d.text);
            let (text, voice, speed, pitch) = (d.text.trim().to_string(), d.voice.clone(), d.speed, d.pitch);
            let (tx, rx) = channel();
            let _ = void_media::guard::spawn("tts", "text to speech", move || {
                // A panic becomes an ordinary error in the dialog (audit bug 3).
                let r = void_media::guard::catch("text to speech", || render(&text, &voice, speed, pitch, &wav))
                    .unwrap_or_else(|e| Err(e.to_string()));
                let _ = tx.send(r.map(|()| wav));
            });
            d.rendering = Some((app.generation, rx));
        }
    }
    if cancel {
        app.windows.tts.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VOICES: &str = "Pty Language       Age/Gender VoiceName          File                 Other Languages\n \
 5  af              --/M      Afrikaans          gmw/af               \n \
 5  en-gb           --/M      English_(Great_Britain) gmw/en         (en 2)\n";

    #[test]
    fn voices_parse_from_the_table() {
        let v = parse_voices(VOICES);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0], Voice { id: "af".into(), name: "Afrikaans".into() });
        assert_eq!(v[1].id, "en-gb");
        assert_eq!(v[1].label(), "English (Great Britain) (en-gb)");
        assert!(parse_voices("").is_empty());
        assert!(parse_voices("header only\n").is_empty());
    }

    #[test]
    fn arguments_clamp_and_keep_text_out_of_the_command_line() {
        let a = arguments("en-us", 10_000, 500, None);
        assert_eq!(a, ["-v", "en-us", "-s", "450", "-p", "99", "--stdin"]);
        let a = arguments("de", 1, 0, Some(Path::new("/x/y.wav")));
        assert_eq!(&a[2..6], ["-s", "80", "-p", "0"]);
        assert_eq!(&a[a.len() - 2..], ["-w", "/x/y.wav"]);
    }

    #[test]
    fn media_folder_sits_next_to_the_project() {
        assert_eq!(media_dir(Some(Path::new("/p/Show/Show.void"))), Path::new("/p/Show/media"));
        // `VOID_DATA_DIR` (isolated test runs) moves the folder.
        if std::env::var_os("VOID_DATA_DIR").is_none() {
            assert!(media_dir(None).ends_with("void-editor/tts"));
        }
    }

    #[test]
    fn names_are_unique_and_safe() {
        let dir = std::env::temp_dir().join(format!("void-tts-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = unique_name(&dir, "Hello, world! ../../etc");
        assert_eq!(a, dir.join("speech-Hello-world-etc.wav"));
        std::fs::write(&a, b"x").unwrap();
        assert_eq!(unique_name(&dir, "Hello, world! ../../etc"), dir.join("speech-Hello-world-etc-2.wav"));
        assert_eq!(unique_name(&dir, "!!!"), dir.join("speech.wav"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dialog_validates_text() {
        let mut d = TtsDialog::default();
        assert!(d.problem().is_some());
        d.text = "hi".into();
        assert!(d.problem().is_none());
        d.text = "x".repeat(MAX_CHARS + 1);
        assert!(d.problem().is_some());
    }

    /// Renders with the real program when it is installed (skipped otherwise).
    #[test]
    fn renders_a_playable_wav() {
        if !installed() {
            eprintln!("skipped: espeak-ng not installed");
            return;
        }
        let dir = std::env::temp_dir().join(format!("void-tts-render-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("a.wav");
        render("-hello there", "en-us", 175, 50, &wav).unwrap();
        let src = void_engine::probe_source(&wav).unwrap();
        assert!(src.video.is_none() && src.audio.len() == 1);
        assert!(src.duration.as_seconds() > 0.3, "{:?}", src.duration);
        // Slower speech is longer.
        let slow = dir.join("b.wav");
        render("-hello there", "en-us", 90, 50, &slow).unwrap();
        assert!(void_engine::probe_source(&slow).unwrap().duration > src.duration);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Placing the file is ordinary media placement: an audio track, one undo step.
    #[test]
    fn speech_is_an_ordinary_audio_clip() {
        use void_core::{Project, Source, SourceAudio, Time, TrackKind};
        let mut p = Project::default();
        let video_tracks = p.tracks_of(TrackKind::Video).count();
        let src = Source {
            id: 0,
            path: "speech.wav".into(),
            name: "speech.wav".into(),
            duration: Time::from_seconds(2.0),
            video: None,
            audio: vec![SourceAudio { stream: 0, channels: 1, sample_rate: 22050, title: None }],
            fingerprint: None,
        };
        let id = p.add_source(src);
        let ids = p.place_source_at(id, Time::from_seconds(1.0), 0);
        assert_eq!(ids.len(), 1);
        assert_eq!(p.tracks_of(TrackKind::Video).count(), video_tracks);
        let (track, clip) = p.clip(ids[0]).unwrap();
        assert_eq!(track.kind, TrackKind::Audio);
        assert_eq!(clip.start, Time::from_seconds(1.0));
        let first_track = track.id;
        // A second line at the same spot goes to the next free audio track.
        let copy = p.source(id).unwrap().clone();
        let id2 = p.add_source(copy);
        let ids2 = p.place_source_at(id2, Time::from_seconds(1.5), 0);
        assert_ne!(p.clip(ids2[0]).unwrap().0.id, first_track);
    }
}
