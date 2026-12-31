//! The Preferences window (File > Preferences…, Ctrl+,): every setting that
//! used to be scattered over dialogs and panels, in one searchable window.
//!
//! * A section list on the left (General, Playback, Editing, Keyboard,
//!   Export, Captions and models, Sounds, Storage, Appearance, About) and the
//!   section's settings on the right.
//! * The search box filters by name: every word must appear in a setting's
//!   label, description, keywords or section ([`matches`]). While searching,
//!   the matches of every section are listed together.
//! * Each setting has a **Reset** button (enabled when it differs from the
//!   default) and takes effect at once where it can; the few that are read
//!   when the engine starts (decoder, audio device, language) say "Restart
//!   to apply" once changed.
//! * **Reset all settings…** (with confirmation) puts every setting listed
//!   here back to its default. User data kept in the same file (saved
//!   caption styles, starred sounds, folders only dialogs remember) and the
//!   keyboard shortcuts (Keyboard > Reset all) are left alone.
//!
//! Everything is stored in `settings.toml` through [`Settings`]; only the
//! keyboard section writes `keymap.toml`, as the shortcuts window did. The
//! window only reads and writes settings and calls the same functions the
//! old controls called (`set_proxy_resolution`, `ExportDialog::apply_prefs`,
//! `ProxyManager::reset`, …): it changes no playback code.

use crate::app::EditorApp;
use crate::settings::Settings;
use crate::theme::Theme;
use egui::{Align, Layout, RichText, Vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use void_engine::export::{Container, Quality};

/// Size of the window's content.
pub const PREFS_SIZE: Vec2 = egui::vec2(900.0, 560.0);
/// Width of the section list.
const NAV_W: f32 = 180.0;
/// Width of a setting's label column (less on a narrow page: [`label_col`]).
const LABEL_W: f32 = 210.0;

/// The label column for a page `ui.available_width()` wide: [`LABEL_W`],
/// or 30 % of a narrower page (a large interface scale in a small window),
/// so a wide control and its Reset button still fit beside it.
fn label_col(ui: &egui::Ui) -> f32 {
    (ui.available_width() * 0.3).clamp(140.0, LABEL_W)
}

/// The sections of the window, in list order.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    General,
    Playback,
    Editing,
    Keyboard,
    Export,
    Hardware,
    Captions,
    Sounds,
    Storage,
    Appearance,
    Privacy,
    Statistics,
    About,
}

impl Section {
    pub const ALL: [Section; 13] = [
        Section::General,
        Section::Playback,
        Section::Editing,
        Section::Keyboard,
        Section::Export,
        Section::Hardware,
        Section::Captions,
        Section::Sounds,
        Section::Storage,
        Section::Appearance,
        Section::Privacy,
        Section::Statistics,
        Section::About,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Section::General => "General",
            Section::Playback => "Playback",
            Section::Editing => "Editing",
            Section::Keyboard => "Keyboard",
            Section::Export => "Export",
            Section::Hardware => "Hardware acceleration",
            Section::Captions => "Captions and models",
            Section::Sounds => "Sounds",
            Section::Storage => "Storage",
            Section::Appearance => "Appearance",
            Section::Privacy => "Privacy",
            Section::Statistics => "Statistics",
            Section::About => "About",
        }
    }
}

/// How a setting is drawn: a labelled row, or a block using the full width.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Row,
    Block,
}

/// One entry of the window.
#[derive(Copy, Clone, Debug)]
pub struct Item {
    pub section: Section,
    /// Identifies the setting ([`is_default`], [`reset`], drawing); for
    /// plain settings it is the `settings.toml` key.
    pub key: &'static str,
    pub label: &'static str,
    /// One line under the control.
    pub hint: &'static str,
    /// More words the search finds it by.
    pub keywords: &'static str,
    /// Read only when the program starts.
    pub restart: bool,
    pub kind: Kind,
}

const fn row(
    section: Section,
    key: &'static str,
    label: &'static str,
    hint: &'static str,
    keywords: &'static str,
) -> Item {
    Item { section, key, label, hint, keywords, restart: false, kind: Kind::Row }
}

const fn restart(mut i: Item) -> Item {
    i.restart = true;
    i
}

const fn block(mut i: Item) -> Item {
    i.kind = Kind::Block;
    i
}

use Section as S;

/// Every entry, in display order.
pub const ITEMS: &[Item] = &[
    // General
    row(
        S::General,
        "project_size",
        "Default resolution",
        "Size of new projects (File > New and untitled ones)",
        "project size width height 1080p 4k vertical shorts",
    ),
    row(
        S::General,
        "project_fps",
        "Default frame rate",
        "Frame rate of new projects",
        "project fps frames per second 60 30 120",
    ),
    row(
        S::General,
        "project_folder",
        "Projects folder",
        "Where the New Project dialog starts",
        "folder directory location new project",
    ),
    row(
        S::General,
        "autosave_seconds",
        "Autosave interval",
        "Unsaved changes are written in the background at least this often (and 2 s after the last edit)",
        "autosave backup crash recovery save",
    ),
    row(
        S::General,
        "version_history",
        "Version history",
        "Keeps versions of saved projects to go back to (File > Version history), in the data folder",
        "versions snapshots backup restore undo",
    ),
    row(
        S::General,
        "recent_projects",
        "Recent projects",
        "How many the start screen lists",
        "recent history start screen",
    ),
    restart(row(
        S::General,
        "language",
        "Interface language",
        "Only English exists so far",
        "language locale translation",
    )),
    // Playback
    row(
        S::Playback,
        "proxy_resolution",
        "Proxy resolution",
        "Proxies are used while scrubbing and for sources too heavy to play; changing it rebuilds them",
        "proxy quality 540p 720p 1080p scrub",
    ),
    restart(row(
        S::Playback,
        "audio_device",
        "Audio output",
        "Device the preview plays through",
        "sound speakers headphones output device cpal",
    )),
    row(
        S::Playback,
        "audio_scrub",
        "Audio while scrubbing",
        "Short snippets while dragging the playhead (Shift+S)",
        "scrub audio snippets sound",
    ),
    row(
        S::Playback,
        "use_proxies",
        "Default playback quality",
        "What playback starts with; P switches for this session",
        "proxies originals quality full playback",
    ),
    // Editing
    row(
        S::Editing,
        "snapping",
        "Snapping",
        "Snap to clip edges, the playhead and markers on the timeline (N)",
        "snap magnet timeline",
    ),
    row(
        S::Editing,
        "smart_guides",
        "Smart guides",
        "Snap layers, crops, zoom focus and blur regions on the preview (Shift+N, hold Alt to skip)",
        "guides snap preview align",
    ),
    row(
        S::Editing,
        "transition_seconds",
        "Transition length",
        "Length of a new transition (Ctrl+D)",
        "transition dissolve wipe default duration",
    ),
    row(
        S::Editing,
        "fade_seconds",
        "Fade length",
        "Length of a new fade from / to black at a free clip edge",
        "fade black edge default duration",
    ),
    row(
        S::Editing,
        "image_seconds",
        "Still image length",
        "Length of an image when placed on the timeline",
        "image still photo picture png jpg duration",
    ),
    row(
        S::Editing,
        "delete_ripples",
        "Delete closes gaps",
        "On: Delete ripple-deletes and Shift+Delete leaves the gap",
        "ripple delete gap backspace",
    ),
    row(
        S::Editing,
        "camera_countdown",
        "Camera countdown",
        "Seconds before a camera take started with the button or Ctrl+Shift+R",
        "camera record countdown zoom follow",
    ),
    row(
        S::Editing,
        "camera_rate",
        "Camera recording speed",
        "Play slower while recording a camera path for a steadier hand",
        "camera record speed slow",
    ),
    // Keyboard
    block(row(
        S::Keyboard,
        "keyboard",
        "Keyboard shortcuts",
        "",
        "keys keymap bindings shortcuts rebind preset premiere resolve kdenlive shotcut capcut final cut",
    )),
    // Export
    row(
        S::Export,
        "export_folder",
        "Export folder",
        "Where exports go unless the dialog picks another folder",
        "folder directory output location",
    ),
    row(
        S::Export,
        "export_mode",
        "Dialog mode",
        "Simple picks the quality by file size; Advanced shows every option",
        "simple advanced",
    ),
    row(
        S::Export,
        "export_quality",
        "Quality (Simple)",
        "Bitrate of Simple exports",
        "quality bitrate size small balanced high",
    ),
    row(
        S::Export,
        "export_resolution",
        "Resolution",
        "Output size of new exports",
        "preset resolution size 1080p 4k shorts vertical",
    ),
    row(S::Export, "export_fps", "Frame rate", "Output frame rate of new exports", "preset fps frames per second"),
    row(
        S::Export,
        "export_codec",
        "Video codec",
        "H.264 plays everywhere; HEVC is smaller; AV1 smaller still (newer GPUs)",
        "codec h264 hevc h265 avc av1",
    ),
    row(
        S::Export,
        "export_container",
        "Container",
        "File type of Advanced exports (Simple always writes MP4)",
        "container mp4 mkv mov format",
    ),
    row(
        S::Export,
        "queue_restore",
        "Unfinished exports at start",
        "What happens to queued exports left by the last session",
        "queue render restore resume",
    ),
    row(
        S::Export,
        "queue_show_on_add",
        "Show the queue when adding",
        "Open the render queue window for every export added to it",
        "queue render window",
    ),
    // Hardware acceleration
    restart(row(S::Hardware, "decoder", "Video decoding", DECODER_HELP, DECODER_KEYWORDS)),
    row(S::Hardware, "export_encoder", "Video encoding", ENCODER_HELP, ENCODER_KEYWORDS),
    block(row(
        S::Hardware,
        "hw_detect",
        "Detected hardware",
        "",
        "detect redetect re-detect vaapi amd amf nvidia nvdec nvenc cuda gpu hardware experimental bug report",
    )),
    // Captions
    row(
        S::Captions,
        "caption_models_folder",
        "Models folder",
        "Where whisper models are kept (files are not moved when this changes)",
        "whisper model folder directory",
    ),
    block(row(
        S::Captions,
        "caption_models",
        "Models",
        "",
        "whisper download delete model size tiny base small medium large",
    )),
    row(S::Captions, "caption_model", "Default model", "Used by Generate captions (Ctrl+Shift+C)", "whisper model"),
    row(
        S::Captions,
        "caption_language",
        "Default language",
        "Spoken language, or Automatic",
        "language whisper auto english",
    ),
    row(
        S::Captions,
        "caption_gpu",
        "Use the GPU",
        "Run whisper on the GPU (Vulkan) when it works",
        "gpu vulkan cpu whisper",
    ),
    row(
        S::Captions,
        "caption_words",
        "Your words",
        "Names and terms captions should know and spell your way, one per line. Used on this computer only",
        "vocabulary custom words names gamer tags terms spelling prompt whisper",
    ),
    row(
        S::Captions,
        "caption_replacements",
        "Corrections",
        "Written instead of what captions keep getting wrong. Upper and lower case don't matter in the first field",
        "replace replacement heard wrong fix custom words spelling",
    ),
    // Sounds
    row(
        S::Sounds,
        "sounds_folder",
        "Sound effects folder",
        "The folder the Sounds tab lists under My folder (searched recursively)",
        "sfx sound effects library folder",
    ),
    // Storage
    row(
        S::Storage,
        "proxy_cache_gb",
        "Proxy cache limit",
        "Least recently used proxies are deleted beyond this (never the open project's)",
        "cache size limit disk space proxy gb full",
    ),
    row(
        S::Storage,
        "reverse_cache_gb",
        "Reverse render cache limit",
        "Least recently used reversed clip renders are deleted beyond this (never the open project's)",
        "cache size limit disk space reverse reversed gb full",
    ),
    block(row(S::Storage, "cache_proxies", "Proxies", "", "cache disk space clear proxy")),
    block(row(S::Storage, "cache_reverse", "Reverse renders", "", "cache disk space clear reversed")),
    block(row(S::Storage, "cache_peaks", "Waveforms", "", "cache disk space clear peaks audio")),
    block(row(S::Storage, "cache_thumbs", "Thumbnails", "", "cache memory clear filmstrip")),
    block(row(S::Storage, "cache_queue", "Export queue", "", "cache disk space clear render queue snapshots")),
    block(row(S::Storage, "cache_sounds", "Sound library index", "", "cache disk space clear sfx sounds index")),
    block(row(S::Storage, "cache_online", "Online sounds", "", "cache disk space clear community online preview")),
    // Appearance
    row(
        S::Appearance,
        "look",
        "Look",
        "The design of the whole interface: glass over the colours of your video, a shiny summer sky, or the menus of a pixel-art game. The picture and exports never change. Applies at once",
        "look design style skin liquid glass blur transparent experimental appearance",
    ),
    block(row(
        S::Appearance,
        "theme",
        "Theme",
        "",
        "theme themes dark light mode colour color palette skin nothing catppuccin mocha nord gruvbox dracula tokyo \
         night high contrast new edit duplicate delete import export custom",
    )),
    block(row(
        S::Appearance,
        "accent",
        "Accent colour",
        "",
        "accent color colour theme palette mauve custom picker playhead selection focus reset",
    )),
    row(S::Appearance, "ui_scale", "Interface scale", "Size of the whole interface", "ui scale zoom size dpi hidpi"),
    row(
        S::Appearance,
        "track_height",
        "Track height",
        "Height of the timeline's tracks. The slider left of the ruler and Alt + wheel over the timeline change it too",
        "track height timeline compact tall short rows size",
    ),
    row(S::Appearance, "font_scale", "Text size", "Size of body text, buttons and numbers", "font text size"),
    row(S::Appearance, "compact", "Compact mode", "Tighter spacing in panels and lists", "compact dense spacing"),
    row(
        S::Appearance,
        "title_bar",
        "Title bar",
        "Custom: a slim bar with the menus and window buttons. System: the window manager's frame (best on tiling ones such as Hyprland). Applies at once",
        "title bar window frame decorations system custom native tiling hyprland sway csd ssd border minimise maximise close",
    ),
    row(
        S::Appearance,
        "effects_quality",
        "Effects quality",
        "Shadows of menus and dialogs, and the softer fades of lists and pages (Low: none)",
        "effects quality shadows performance low medium high fades",
    ),
    row(
        S::Appearance,
        "reduce_animations",
        "Reduce animations",
        "Hover fades, slides, openings and cross-fades jump to their end",
        "reduce motion animations accessibility fades slides transitions",
    ),
    // Privacy
    row(
        S::Privacy,
        "update_check",
        "Check for updates",
        "Once a day, one request to GitHub for the latest release. Off: Void Editor makes no automatic network request at all",
        "update updates new version release github network internet privacy automatic",
    ),
    row(
        S::Privacy,
        "community_server",
        "Online tab",
        "The site the media panel's Online tab shows. It is asked only while you use that tab, and gets your search and which file you want, nothing about you or your projects",
        "community online server address website sounds themes network internet privacy",
    ),
    row(
        S::Privacy,
        "discord_presence",
        "Discord",
        "Through the Discord app on this computer (a local connection, not a network request): shows \"Playing Void Editor\" and for how long, nothing about your projects",
        "discord rich presence profile status playing activity privacy social",
    ),
    row(
        S::Privacy,
        "crash_ask",
        "Offer to report crashes",
        "After a crash, show the report at the next start. Nothing is ever sent by the program",
        "crash report panic bug privacy ask prompt",
    ),
    block(row(
        S::Privacy,
        "privacy",
        "What Void Editor sends",
        "",
        "privacy network telemetry analytics data sent ip github update check now last checked bug report crash redact",
    )),
    // Statistics: the numbers first, the switch as a footer below a rule.
    block(row(
        S::Statistics,
        "statistics",
        "Your statistics",
        "",
        "statistics stats usage time active editing hours sessions streak exports cuts undo projects captions chart days weekday copy summary export json reset",
    )),
    row(
        S::Statistics,
        "stats_enabled",
        "Track statistics",
        "Counts and times on this computer only (never sent, never in bug reports). Off: nothing is counted or written; what was counted is kept until you reset it",
        "statistics stats usage time streak local counts tracking privacy",
    ),
    // About
    block(row(
        S::About,
        "about",
        "About Void Editor",
        "",
        "about version licence license gpl gpu vaapi ffmpeg decoder links github log logs folder",
    )),
];

/// Whether `item` shows for the search `query`: every word (case-insensitive)
/// must appear in its label, description, keywords, key or section.
pub fn matches(item: &Item, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let hay = format!("{} {} {} {} {}", item.label, item.hint, item.keywords, item.key, item.section.title())
        .to_lowercase()
        .replace('_', " ");
    query.split_whitespace().all(|w| hay.contains(w))
}

/// Whether this build offers `item` at all: the whisper GPU choice needs a
/// build with Vulkan (`void_captions::GPU_BUILD`).
pub fn available(item: &Item) -> bool {
    item.key != "caption_gpu" || void_captions::GPU_BUILD
}

/// The entries the search `query` shows, in display order.
pub fn filtered(query: &str) -> Vec<&'static Item> {
    ITEMS.iter().filter(|i| available(i) && matches(i, query)).collect()
}

macro_rules! plain_fields {
    ($($f:ident),* $(,)?) => {
        /// Whether a plain settings key is at its default (`None`: not a plain key).
        fn field_is_default(s: &Settings, d: &Settings, key: &str) -> Option<bool> {
            match key {
                $(stringify!($f) => Some(s.$f == d.$f),)*
                _ => None,
            }
        }

        /// Put a plain settings key back to its default; false if not a plain key.
        fn reset_field(s: &mut Settings, d: &Settings, key: &str) -> bool {
            match key {
                $(stringify!($f) => { s.$f = d.$f.clone(); true })*
                _ => false,
            }
        }
    };
}

plain_fields!(
    project_fps,
    project_folder,
    autosave_seconds,
    version_history,
    recent_projects,
    proxy_cache_gb,
    reverse_cache_gb,
    language,
    proxy_resolution,
    decoder,
    audio_device,
    audio_scrub,
    use_proxies,
    snapping,
    smart_guides,
    transition_seconds,
    fade_seconds,
    image_seconds,
    delete_ripples,
    camera_countdown,
    camera_rate,
    export_encoder,
    queue_restore,
    queue_show_on_add,
    caption_models_folder,
    caption_model,
    caption_language,
    caption_gpu,
    caption_words,
    caption_replacements,
    sounds_folder,
    look,
    theme,
    accent,
    ui_scale,
    track_height,
    font_scale,
    compact,
    title_bar,
    effects_quality,
    reduce_animations,
    update_check,
    community_server,
    crash_ask,
    discord_presence,
    stats_enabled,
);

/// The export preferences' field behind an `export_*` key, as a string.
fn export_value(p: &void_core::file::ExportPrefs, key: &str) -> Option<String> {
    Some(match key {
        // An empty path (nothing exported yet) is the dialog's default folder.
        "export_folder" => match folder_of(&p.path) {
            f if f.is_empty() => folder_of(&default_export_prefs().path),
            f => f,
        },
        "export_mode" => p.simple.to_string(),
        "export_quality" => p.quality.clone(),
        "export_resolution" => p.resolution.clone(),
        "export_fps" => p.fps.clone(),
        "export_codec" => p.codec.clone(),
        "export_container" => p.container.clone(),
        _ => return None,
    })
}

fn folder_of(path: &str) -> String {
    Path::new(path).parent().map(|d| d.display().to_string()).unwrap_or_default()
}

/// `p` as the export dialog reads it (empty or legacy values filled in).
fn normalized(p: &void_core::file::ExportPrefs) -> void_core::file::ExportPrefs {
    crate::export_ui::ExportDialog::from_prefs(p).prefs()
}

/// The export preferences as a fresh dialog has them.
fn default_export_prefs() -> void_core::file::ExportPrefs {
    crate::export_ui::ExportDialog::default().prefs()
}

/// Whether the setting `key` has its default value. Entries without a value
/// (storage, about, the keyboard block) count as default.
pub fn is_default(s: &Settings, key: &str) -> bool {
    let d = Settings::default();
    if let Some(v) = field_is_default(s, &d, key) {
        return v;
    }
    match key {
        "project_size" => (s.project_width, s.project_height) == (d.project_width, d.project_height),
        // Through the dialog, so old or empty values compare as the dialog reads them.
        _ => match (export_value(&normalized(&s.export), key), export_value(&default_export_prefs(), key)) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        },
    }
}

/// Put the setting `key` back to its default in `s` (pure: the caller applies
/// it to the running program). Returns false for keys without a value.
pub fn reset(s: &mut Settings, key: &str) -> bool {
    let d = Settings::default();
    if reset_field(s, &d, key) {
        return true;
    }
    if key == "project_size" {
        (s.project_width, s.project_height) = (d.project_width, d.project_height);
        return true;
    }
    let def = default_export_prefs();
    let p = &mut s.export;
    match key {
        "export_folder" => {
            let name = Path::new(&p.path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            p.path = Path::new(&folder_of(&def.path)).join(name).display().to_string();
        }
        "export_mode" => p.simple = def.simple,
        "export_quality" => p.quality = def.quality,
        "export_resolution" => p.resolution = def.resolution,
        "export_fps" => p.fps = def.fps,
        "export_codec" => p.codec = def.codec,
        "export_container" => p.container = def.container,
        _ => return false,
    }
    true
}

/// Reset every setting of the window ([`reset`] for each entry).
pub fn reset_all(s: &mut Settings) {
    for item in ITEMS {
        reset(s, item.key);
    }
}

/// Values read when the program started, to tell when a restart is needed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Started {
    pub decoder: String,
    pub audio_device: String,
    pub language: String,
}

impl Started {
    pub fn of(s: &Settings) -> Self {
        Self { decoder: s.decoder.clone(), audio_device: s.audio_device.clone(), language: s.language.clone() }
    }

    /// The restart-only setting `key` differs from what is running.
    pub fn differs(&self, s: &Settings, key: &str) -> bool {
        match key {
            "decoder" => s.decoder != self.decoder,
            "audio_device" => s.audio_device != self.audio_device,
            "language" => s.language != self.language,
            _ => false,
        }
    }
}

/// System facts for the About section, gathered off the UI thread.
#[derive(Clone, Debug, Default)]
pub struct AboutInfo {
    pub ffmpeg_libs: String,
    pub ffmpeg_cli: String,
}

fn gather_about() -> AboutInfo {
    let cli = void_media::process::command(void_media::tools::ffmpeg())
        .args(["-hide_banner", "-version"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.lines().next().map(str::to_string))
        .unwrap_or_else(|| "not found (exports and proxies need the ffmpeg program)".into());
    AboutInfo { ffmpeg_libs: void_media::ffmpeg_version(), ffmpeg_cli: cli }
}

/// A cache folder of the Storage section.
fn cache_path(jobs: &crate::state::Background, key: &str) -> Option<PathBuf> {
    let cache = || void_media::paths::cache().unwrap_or_else(|| std::env::temp_dir().join("void-editor"));
    Some(match key {
        "cache_proxies" => jobs.proxies.cache_dir().to_path_buf(),
        "cache_reverse" => jobs.reverse.cache_dir().to_path_buf(),
        "cache_peaks" => cache().join("peaks"),
        "cache_queue" => void_engine::queue::default_dir(),
        "cache_sounds" => cache().join("sounds"),
        "cache_online" => cache().join("online"),
        _ => return None,
    })
}

/// Bytes in `dir` and below (missing = 0). Symbolic links are not followed.
pub fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .filter_map(|e| e.ok())
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

/// Delete the files and folders inside `dir` (the folder itself stays).
pub fn clear_dir(dir: &Path) -> std::io::Result<()> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(()) };
    for e in entries.filter_map(|e| e.ok()) {
        let path = e.path();
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            std::fs::remove_dir_all(&path)?;
        } else {
            std::fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// "1.2 GB", "340 MB", "12 KB".
pub fn bytes_label(b: u64) -> String {
    let b = b as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.0} MB", b / 1e6)
    } else if b >= 1e3 {
        format!("{:.0} KB", b / 1e3)
    } else {
        format!("{b:.0} bytes")
    }
}

/// State of the window.
pub struct PrefsUi {
    pub open: bool,
    pub section: Section,
    pub query: String,
    /// "Reset all settings" waits for confirmation.
    confirm_reset_all: bool,
    /// What the program started with (restart-only settings).
    pub started: Started,
    /// Cache sizes by Storage key, and the scan filling them.
    sizes: HashMap<&'static str, u64>,
    sizes_rx: Option<Receiver<Vec<(&'static str, u64)>>>,
    sizes_stale: bool,
    /// Audio output devices (listed once, off the UI thread).
    devices: Option<Vec<String>>,
    devices_rx: Option<Receiver<Vec<String>>>,
    about: Option<AboutInfo>,
    about_rx: Option<Receiver<AboutInfo>>,
    message: Option<String>,
    /// The theme file's own accent (the "Theme" swatch), loaded once.
    theme_accent: Option<egui::Color32>,
    /// The text of "Your words" as typed.
    caption_words: String,
    /// Statistics: "Reset statistics" waits for confirmation.
    pub stats_confirm_reset: bool,
}

impl Default for PrefsUi {
    fn default() -> Self {
        Self {
            open: false,
            section: Section::General,
            query: String::new(),
            confirm_reset_all: false,
            started: Started::default(),
            sizes: HashMap::new(),
            sizes_rx: None,
            sizes_stale: true,
            devices: None,
            devices_rx: None,
            about: None,
            about_rx: None,
            message: None,
            theme_accent: None,
            caption_words: String::new(),
            stats_confirm_reset: false,
        }
    }
}

impl PrefsUi {
    /// The default theme's accent (with the user's `theme.toml`), loaded once.
    pub fn theme_accent(&mut self) -> egui::Color32 {
        *self.theme_accent.get_or_insert_with(|| crate::theme::Theme::load().roles.accent)
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        self.confirm_reset_all = false;
        self.sizes_stale = true;
    }

    /// Open at `section` (the F1 quick view's "Change shortcuts…").
    pub fn open_at(&mut self, section: Section) {
        self.open = true;
        self.section = section;
        self.query.clear();
        self.sizes_stale = true;
    }

    /// Every section with the number of entries the search shows in it.
    pub fn visible_sections(&self) -> Vec<(Section, usize)> {
        let hits = filtered(&self.query);
        Section::ALL.iter().map(|&s| (s, hits.iter().filter(|i| i.section == s).count())).collect()
    }

    /// Start listing what the section needs in the background.
    fn poll(&mut self, app_dirs: Vec<(&'static str, PathBuf)>, wanted: &[&Item]) {
        if let Some(sizes) = take_answer(&mut self.sizes_rx) {
            self.sizes = sizes.into_iter().collect();
        }
        if wanted.iter().any(|i| i.section == Section::Storage) && self.sizes_stale && self.sizes_rx.is_none() {
            self.sizes_stale = false;
            let (tx, rx) = channel();
            void_media::guard::spawn("prefs-sizes", "a Preferences helper", move || {
                let _ = tx.send(app_dirs.into_iter().map(|(k, d)| (k, dir_size(&d))).collect());
            })
            .ok();
            self.sizes_rx = Some(rx);
        }
        if let Some(d) = take_answer(&mut self.devices_rx) {
            self.devices = Some(d);
        }
        if wanted.iter().any(|i| i.key == "audio_device") && self.devices.is_none() && self.devices_rx.is_none() {
            let (tx, rx) = channel();
            void_media::guard::spawn("prefs-devices", "a Preferences helper", move || {
                let _ = tx.send(void_audio::output_device_names());
            })
            .ok();
            self.devices_rx = Some(rx);
        }
        if let Some(a) = take_answer(&mut self.about_rx) {
            self.about = Some(a);
        }
        if wanted.iter().any(|i| i.section == Section::About) && self.about.is_none() && self.about_rx.is_none() {
            let (tx, rx) = channel();
            void_media::guard::spawn("prefs-about", "a Preferences helper", move || {
                let _ = tx.send(gather_about());
            })
            .ok();
            self.about_rx = Some(rx);
        }
    }

    /// Something is still being gathered in the background (keep repainting).
    fn waiting(&self) -> bool {
        self.sizes_rx.is_some() || self.devices_rx.is_some() || self.about_rx.is_some()
    }
}

/// The answer of a background helper, once. A helper that died (a panic
/// drops its sender) also clears `rx`, so the window stops waiting for it.
fn take_answer<T>(rx: &mut Option<Receiver<T>>) -> Option<T> {
    match rx.as_ref()?.try_recv() {
        Ok(v) => {
            *rx = None;
            Some(v)
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => None,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            *rx = None;
            None
        }
    }
}

/// Draw the window (call every frame).
pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.windows.prefs.open {
        return;
    }
    // The Keyboard section's key caps take the presses before anything else.
    if app.windows.prefs.section == Section::Keyboard || !app.windows.prefs.query.trim().is_empty() {
        app.windows.shortcuts.capture_keys(ctx, &mut app.keymap);
    }
    let theme = app.theme.clone();
    let shown: Vec<&'static Item> = if app.windows.prefs.query.trim().is_empty() {
        ITEMS.iter().filter(|i| available(i) && i.section == app.windows.prefs.section).collect()
    } else {
        filtered(&app.windows.prefs.query)
    };
    let dirs: Vec<(&'static str, PathBuf)> = if shown.iter().any(|i| i.section == Section::Storage) {
        ITEMS.iter().filter_map(|i| cache_path(&app.jobs, i.key).map(|d| (i.key, d))).collect()
    } else {
        vec![]
    };
    app.windows.prefs.poll(dirs, &shown);
    if app.windows.prefs.waiting() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    let mut open = true;
    // One size for every page, centred once when the window opens: the body
    // is laid out in an exact rectangle that no page can grow (long pages
    // scroll inside it), so switching pages never moves or resizes it.
    // Below the title bar; in a window too short for the whole body, the
    // body gets shorter (its pages scroll) rather than the window covering
    // the menus.
    let screen = crate::widgets::dialog_area(ctx);
    let frame_h = ctx.global_style().spacing.window_margin.sum().y + 2.0;
    let body_h = PREFS_SIZE.y.min(screen.height() - crate::widgets::WINDOW_TITLE_H - frame_h).max(120.0);
    let outer = Vec2::new(PREFS_SIZE.x, body_h + crate::widgets::WINDOW_TITLE_H);
    egui::Window::new("Preferences")
        .default_pos(screen.center() - outer / 2.0)
        .constrain_to(screen)
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .fixed_size(outer)
        .show(ctx, |ui| {
            crate::widgets::window_title(ui, "Preferences", &mut open);
            let area = Vec2::new(ui.available_width(), body_h);
            let (rect, _) = ui.allocate_exact_size(area, egui::Sense::hover());
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Min)));
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            let ui = &mut ui;
            ui.allocate_ui_with_layout(Vec2::new(NAV_W, body_h), Layout::top_down(Align::Min), |ui| {
                ui.set_width(NAV_W);
                let list = egui::ScrollArea::vertical().id_salt("prefs-nav").auto_shrink([false, false]);
                list.show(ui, |ui| nav(app, ui, &theme));
            });
            ui.separator();
            let body_w = ui.available_width().min(PREFS_SIZE.x - NAV_W - 2.0 * crate::style::S16);
            // A page switch cross-fades the new page in (typing a search
            // does not: the matches update as you type).
            let page =
                if app.windows.prefs.query.trim().is_empty() { app.windows.prefs.section as u64 } else { u64::MAX };
            let fade = crate::design::motion::fade_on_change(ui.ctx(), egui::Id::unique("prefs-page"), page);
            ui.allocate_ui_with_layout(Vec2::new(body_w, body_h), Layout::top_down(Align::Min), |ui| {
                ui.set_width(body_w);
                ui.set_max_height(body_h);
                if fade < 1.0 {
                    ui.multiply_opacity(fade);
                }
                // The keyboard list scrolls by itself (its search box stays put).
                if shown.len() == 1 && shown[0].key == "keyboard" {
                    body(app, ui, &theme, &shown);
                } else {
                    egui::ScrollArea::vertical().id_salt("prefs-body").auto_shrink([false, false]).show(ui, |ui| {
                        body(app, ui, &theme, &shown);
                    });
                }
            });
        });
    if !open {
        app.windows.prefs.open = false;
        app.windows.shortcuts.cancel();
    }
}

/// The left column: search, section list, Reset all.
fn nav(app: &mut EditorApp, ui: &mut egui::Ui, theme: &Theme) {
    let r = &theme.roles;
    let search =
        crate::widgets::text_edit(&mut app.windows.prefs.query).hint_text("Search settings").desired_width(NAV_W);
    let resp = crate::widgets::field(ui, search);
    if resp.changed() {
        app.windows.shortcuts.cancel();
    }
    ui.add_space(crate::style::S8);
    let searching = !app.windows.prefs.query.trim().is_empty();
    // The current section's highlight slides to the row picked (painted
    // behind the rows, at a spring-driven offset from the list's top).
    let highlight = ui.painter().add(egui::Shape::Noop);
    let top = ui.cursor().top();
    // The pixel look's rows are roomy as they are.
    let row_h = crate::style::control_h() + if crate::looks::is_pixel() { 0.0 } else { 2.0 };
    if crate::looks::is_pixel() {
        ui.spacing_mut().item_spacing.y = 2.0 * crate::looks::pixel::CELL;
    }
    let mut current_at = None;
    for (section, hits) in app.windows.prefs.visible_sections() {
        let current = !searching && app.windows.prefs.section == section;
        let ink = if current {
            r.accent
        } else if searching && hits == 0 {
            r.text_disabled
        } else {
            r.text
        };
        let text =
            if searching && hits > 0 { format!("{}  ({hits})", section.title()) } else { section.title().to_string() };
        let (rect, row) = ui.allocate_exact_size(Vec2::new(NAV_W, row_h), egui::Sense::click());
        row.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, current, &text));
        if current {
            current_at = Some(rect.top() - top);
        }
        if ui.is_rect_visible(rect) {
            let hover = crate::widgets::row_hover(ui, &row);
            if hover > 0.0 && !current {
                ui.painter().rect_filled(rect, crate::style::RADIUS, r.widget.gamma_multiply(hover));
            }
            let galley = ui.painter().layout_no_wrap(text, egui::FontId::proportional(crate::style::TEXT_BODY), ink);
            let at = egui::pos2(rect.left() + crate::style::S8, rect.center().y - galley.size().y / 2.0);
            ui.painter().galley(at, galley, ink);
        }
        if row.clicked() {
            app.windows.prefs.section = section;
            app.windows.prefs.query.clear();
            app.windows.prefs.sizes_stale = true;
            app.windows.shortcuts.cancel();
        }
    }
    if let Some(y) = current_at {
        let id = egui::Id::unique("prefs-nav-highlight");
        let y = crate::design::motion::spring(ui.ctx(), id, y, crate::design::tokens::Spring::SNAPPY);
        let rect = egui::Rect::from_min_size(egui::pos2(ui.min_rect().left(), top + y), Vec2::new(NAV_W, row_h));
        ui.painter().set(highlight, egui::Shape::rect_filled(rect, crate::style::RADIUS, theme.accent_fill()));
    }
    ui.add_space(crate::style::S16);
    if app.windows.prefs.confirm_reset_all {
        ui.label(
            RichText::new("Reset every setting in this window to its default? Shortcuts, saved caption styles and starred sounds are kept.")
                .size(crate::style::TEXT_SMALL)
                .color(r.warning),
        );
        ui.horizontal(|ui| {
            if crate::widgets::danger_button(ui, theme, "Reset all").clicked() {
                reset_all_settings(app, ui.ctx());
                app.windows.prefs.confirm_reset_all = false;
            }
            if crate::widgets::button(ui, "Cancel").clicked() {
                app.windows.prefs.confirm_reset_all = false;
            }
        });
    } else if crate::widgets::button(ui, "Reset all settings…").clicked() {
        app.windows.prefs.confirm_reset_all = true;
    }
    if let Some(m) = &app.windows.prefs.message {
        ui.add_space(crate::style::S4);
        ui.add(egui::Label::new(RichText::new(m).size(crate::style::TEXT_SMALL).color(r.text_hint)).wrap());
    }
    if let Some(path) = Settings::path() {
        ui.add_space(crate::style::S8);
        ui.add(
            egui::Label::new(
                RichText::new(format!("Saved to {}", path.display()))
                    .size(crate::style::TEXT_MICRO)
                    .color(r.text_disabled),
            )
            .wrap(),
        );
    }
}

/// The right column: the entries of the section (or the search matches).
fn body(app: &mut EditorApp, ui: &mut egui::Ui, theme: &Theme, shown: &[&'static Item]) {
    let r = &theme.roles;
    crate::widgets::dialog_spacing(ui);
    let searching = !app.windows.prefs.query.trim().is_empty();
    if shown.is_empty() {
        ui.label(RichText::new("No setting matches.").color(r.text_hint));
        return;
    }
    let mut section = None;
    for item in shown {
        // Statistics' switch is a footer under its numbers: a rule sets it apart.
        if item.key == "stats_enabled" && section == Some(item.section) {
            let gap = ui.spacing().item_spacing.y;
            ui.add_space((crate::style::S12 - gap).max(0.0));
            crate::widgets::rule(ui, theme);
            ui.add_space((crate::style::S8 - gap).max(0.0));
        }
        if section != Some(item.section) {
            section = Some(item.section);
            if searching || item.kind == Kind::Row || matches!(item.section, Section::Storage | Section::Appearance) {
                if searching {
                    crate::widgets::section(ui, theme, item.section.title());
                } else {
                    ui.label(
                        RichText::new(item.section.title())
                            .font(crate::style::semibold(crate::style::TEXT_TITLE))
                            .color(r.text),
                    );
                    ui.add_space(crate::style::S4);
                }
            }
        }
        match item.kind {
            Kind::Row => setting_row(app, ui, theme, item),
            Kind::Block => block_item(app, ui, theme, item),
        }
        if item.key == "stats_enabled" {
            crate::screenshot::scroll_here(ui, "stats-footer");
        }
    }
}

/// A labelled setting: label (and restart note), control, Reset; the hint below.
fn setting_row(app: &mut EditorApp, ui: &mut egui::Ui, theme: &Theme, item: &Item) {
    let r = &theme.roles;
    let changed_restart = item.restart && app.windows.prefs.started.differs(&app.settings, item.key);
    let label_w = label_col(ui);
    ui.horizontal(|ui| {
        info_label(ui, label_w, item.label, r.text);
        let control_w = (ui.available_width() - crate::style::icon_button() - crate::style::S8).max(100.0);
        ui.allocate_ui_with_layout(
            Vec2::new(control_w, ui.spacing().interact_size.y),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_min_width(control_w);
                control(app, ui, theme, item.key)
            },
        );
        let mut default = is_default(&app.settings, item.key);
        if item.key == "look" {
            // `--look` may show another than the saved one.
            default = app.view.looks.wanted(app.settings.interface_look()) == Default::default();
        }
        let tip = if default { "This is the default" } else { "Reset to the default" };
        let resp = ui.add_enabled_ui(!default, |ui| {
            crate::widgets::icon_button(ui, theme, crate::icons::Icon::Reset, || tip.to_string())
        });
        if resp.inner.clicked() {
            reset_item(app, item.key, ui.ctx());
        }
    });
    ui.horizontal(|ui| {
        if crate::looks::is_pixel() {
            // Whole-pixel letters may end a little past the width egui wrapped at.
            ui.set_max_width(ui.available_width() - crate::style::S8);
        }
        ui.add_space(label_w + ui.spacing().item_spacing.x);
        let mut hint = item.hint.to_string();
        if changed_restart {
            hint = format!("{hint}. Restart Void Editor to apply.");
        } else if item.restart {
            hint = format!("{hint}. Applies after a restart.");
        }
        let color = if changed_restart { r.warning } else { r.text_hint };
        ui.add(egui::Label::new(RichText::new(hint).size(crate::style::TEXT_SMALL).color(color)).wrap());
    });
    if let Some(notice) = crate::looks::current().notice().filter(|_| item.key == "look") {
        ui.horizontal(|ui| {
            ui.add_space(label_w + ui.spacing().item_spacing.x);
            ui.add(
                egui::Label::new(RichText::new(notice).size(crate::style::TEXT_SMALL).color(r.text_secondary)).wrap(),
            );
        });
    }
    ui.add_space(crate::style::S4);
}

/// Reset one entry and apply it.
fn reset_item(app: &mut EditorApp, key: &str, ctx: &egui::Context) {
    if key == "look" {
        app.view.looks.chosen();
    }
    let before = app.settings.clone();
    if reset(&mut app.settings, key) {
        apply(app, &before, ctx);
    }
}

/// Reset every entry and apply it.
fn reset_all_settings(app: &mut EditorApp, ctx: &egui::Context) {
    app.view.looks.chosen();
    let before = app.settings.clone();
    reset_all(&mut app.settings);
    apply(app, &before, ctx);
    app.windows.prefs.message = Some("Every setting is back to its default.".into());
}

/// Make the running program follow `app.settings` where it differs from
/// `before`, then save. The one place settings changed in this window take
/// effect; each branch calls what the old control called.
pub fn apply(app: &mut EditorApp, before: &Settings, ctx: &egui::Context) {
    let s = app.settings.clone();
    if s.proxy_resolution != before.proxy_resolution {
        app.settings.proxy_resolution = before.proxy_resolution.clone();
        app.set_proxy_resolution(s.proxy_resolution());
        app.settings.proxy_resolution = s.proxy_resolution.clone();
    }
    if s.audio_scrub != before.audio_scrub {
        app.player.set_audio_scrub(s.audio_scrub);
    }
    if s.proxy_cache_gb != before.proxy_cache_gb || s.reverse_cache_gb != before.reverse_cache_gb {
        app.jobs.proxies.set_cache_limit(s.proxy_cache_limit());
        app.jobs.reverse.set_cache_limit(s.reverse_cache_limit());
        app.windows.prefs.sizes_stale = true;
    }
    if s.use_proxies != before.use_proxies && app.jobs.use_proxies != s.use_proxies {
        app.jobs.use_proxies = s.use_proxies;
        app.jobs.proxy_changes = None;
    }
    app.view.snapping = s.snapping;
    app.launch.default_fps = void_core::Rational::new(s.project_fps.clamp(1, 240), 1);
    app.session.recent_max = s.recent_projects;
    app.session.autosave_interval = s.autosave_interval();
    if s.theme != before.theme
        || s.accent != before.accent
        || s.font_scale != before.font_scale
        || s.compact != before.compact
    {
        app.reload_theme(ctx);
    }
    app.view.timeline.set_track_height(s.track_height);
    if s.ui_scale != before.ui_scale {
        let zoom = s.ui_scale.clamp(0.5, 3.0);
        // The pixel look rounds it to whole pixels itself.
        if !app.view.looks.pixel.set_plain_zoom(zoom) {
            ctx.set_zoom_factor(zoom);
        }
    }
    if s.caption_models_folder != before.caption_models_folder {
        void_captions::model::set_models_dir(s.caption_models_folder.clone());
        app.windows.captions.refresh_models();
    }
    if s.sounds_folder != before.sounds_folder {
        app.panels.sounds.stop_preview(&app.player);
        app.panels.sounds.folder_changed(s.sounds_folder.as_deref());
    }
    if s.export_encoder != before.export_encoder {
        // Encoding takes effect at once (the next export, proxy or reversed
        // render); decoding keeps what the player started with.
        let decode = void_media::backend::choices().0;
        void_media::backend::configure(decode, void_media::backend::Choice::parse(&s.export_encoder));
        app.export.dialog.force_software = s.export_encoder == "software";
    }
    if app.settings.export != before.export {
        // The dialog holds the live export settings; settings.export mirrors it.
        app.export.dialog.apply_prefs(&app.settings.export.clone());
        app.settings.export = app.export.dialog.prefs();
    }
    if s.audio_device != before.audio_device {
        void_audio::set_preferred_device(Some(s.audio_device.clone()));
    }
    if s.discord_presence != before.discord_presence {
        app.jobs.discord.set_enabled(s.discord_presence);
    }
    if s.stats_enabled != before.stats_enabled {
        app.stats.set_enabled(s.stats_enabled);
    }
    app.settings.save();
}

/// Edit `app.settings` with `f`, then [`apply`] the change.
fn change(app: &mut EditorApp, ctx: &egui::Context, f: impl FnOnce(&mut Settings)) {
    let before = app.settings.clone();
    f(&mut app.settings);
    if app.settings.to_toml() != before.to_toml() {
        apply(app, &before, ctx);
    }
}

/// A dropdown of `(value, label)` options; returns the picked value when it changed.
fn combo<T: PartialEq + Clone>(
    ui: &mut egui::Ui,
    id: &str,
    current: &T,
    options: &[(T, String)],
    width: f32,
) -> Option<T> {
    let label = options.iter().find(|(v, _)| v == current).map_or_else(|| "Custom".to_string(), |(_, l)| l.clone());
    let mut picked = None;
    crate::widgets::combo(id).selected_text(label).width(width).show_ui(ui, |ui| {
        for (v, l) in options {
            if ui.selectable_label(v == current, l).clicked() && v != current {
                picked = Some(v.clone());
            }
        }
    });
    picked
}

/// A number field committing on every change.
fn number<N: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    value: &mut N,
    range: std::ops::RangeInclusive<N>,
    suffix: &str,
    speed: f64,
    decimals: usize,
) -> bool {
    let dv = egui::DragValue::new(value).range(range).suffix(suffix).speed(speed).fixed_decimals(decimals);
    crate::widgets::field(ui, dv).changed()
}

/// A folder row: the path, Choose…, and Open.
fn folder_row(ui: &mut egui::Ui, theme: &Theme, path: Option<&Path>, empty: &str) -> (bool, bool) {
    let text = path.map_or_else(|| empty.to_string(), |p| p.display().to_string());
    let size = Vec2::new((ui.available_width() - 150.0).max(80.0), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_width(size.x);
        let label = RichText::new(&text).font(crate::style::mono(crate::style::TEXT_SMALL)).color(theme.roles.text);
        ui.add(egui::Label::new(label).truncate()).on_hover_text(&text);
    });
    let choose = crate::widgets::button(ui, "Choose…").clicked();
    let open =
        crate::widgets::add_button_enabled(ui, path.is_some_and(|p| p.is_dir()), egui::Button::new("Open")).clicked();
    (choose, open)
}

/// The control of a row entry.
fn control(app: &mut EditorApp, ui: &mut egui::Ui, theme: &Theme, key: &str) {
    let ctx = ui.ctx().clone();
    let s = app.settings.clone();
    match key {
        "project_size" => {
            let options: Vec<((u32, u32), String)> =
                crate::new_project::RESOLUTIONS.iter().map(|(l, w, h)| ((*w, *h), l.to_string())).collect();
            let mut size = (s.project_width, s.project_height);
            if let Some(v) = combo(ui, "prefs-size", &size, &options, 200.0) {
                size = v;
            }
            let (mut w, mut h) = size;
            let a = number(ui, &mut w, 16..=8192, "", 2.0, 0);
            ui.label("×");
            let b = number(ui, &mut h, 16..=8192, "", 2.0, 0);
            if a || b || size != (s.project_width, s.project_height) {
                change(app, &ctx, |s| {
                    s.project_width = w - w % 2;
                    s.project_height = h - h % 2;
                });
            }
        }
        "project_fps" => {
            let options: Vec<(i64, String)> =
                crate::new_project::FRAME_RATES.iter().map(|f| (*f, format!("{f} fps"))).collect();
            let mut fps = s.project_fps;
            if let Some(v) = combo(ui, "prefs-fps", &fps, &options, 120.0) {
                fps = v;
            }
            number(ui, &mut fps, 1..=240, " fps", 0.2, 0);
            if fps != s.project_fps {
                change(app, &ctx, |s| s.project_fps = fps);
            }
        }
        "project_folder" => {
            let (choose, open) = folder_row(ui, theme, s.project_folder.as_deref(), "Videos folder (last one used)");
            if choose {
                let start = s.project_folder.clone();
                app.dialogs.show(crate::file_dialog::Purpose::ProjectsFolder, move || {
                    crate::file_dialog::pick_folder("Projects folder", start.as_deref()).into_iter().collect()
                });
            }
            if open && let Some(p) = &s.project_folder {
                app.opener.open_folder(p);
            }
        }
        "autosave_seconds" => {
            let mut v = s.autosave_seconds;
            if number(ui, &mut v, 5..=3600, " s", 1.0, 0) {
                change(app, &ctx, |s| s.autosave_seconds = v);
            }
        }
        "version_history" => {
            toggle(app, ui, &ctx, s.version_history, "At each save and every 5 minutes", |s, v| s.version_history = v)
        }
        "proxy_cache_gb" => {
            let mut v = s.proxy_cache_gb;
            let range = crate::settings::CACHE_GB_MIN..=crate::settings::CACHE_GB_MAX;
            if number(ui, &mut v, range, " GB", 0.5, 0) {
                change(app, &ctx, |s| s.proxy_cache_gb = v);
            }
        }
        "reverse_cache_gb" => {
            let mut v = s.reverse_cache_gb;
            let range = crate::settings::CACHE_GB_MIN..=crate::settings::CACHE_GB_MAX;
            if number(ui, &mut v, range, " GB", 0.5, 0) {
                change(app, &ctx, |s| s.reverse_cache_gb = v);
            }
        }
        "recent_projects" => {
            let mut v = s.recent_projects;
            if number(ui, &mut v, 0..=crate::session::RECENT_LIMIT, "", 0.1, 0) {
                change(app, &ctx, |s| s.recent_projects = v);
            }
        }
        "language" => {
            let options = [("en".to_string(), "English".to_string())];
            if let Some(v) = combo(ui, "prefs-lang", &s.language, &options, 160.0) {
                change(app, &ctx, |s| s.language = v);
            }
        }
        "proxy_resolution" => {
            let mut res = s.proxy_resolution();
            let options = void_engine::ProxyResolution::ALL.map(|r| (r, r.label()));
            if crate::widgets::segmented(ui, theme, &mut res, &options) {
                change(app, &ctx, |s| s.set_proxy_resolution(res));
            }
        }
        "decoder" => {
            if let Some(v) = backend_choice(&app.opener, ui, theme, &s.decoder, true) {
                change(app, &ctx, |s| s.decoder = v);
            }
        }
        "audio_device" => {
            let mut options = vec![(String::new(), "System default".to_string())];
            match &app.windows.prefs.devices {
                Some(list) => options.extend(list.iter().map(|d| (d.clone(), d.clone()))),
                None => {
                    crate::widgets::spinner(ui, theme);
                }
            }
            if !s.audio_device.is_empty() && !options.iter().any(|(v, _)| *v == s.audio_device) {
                options.push((s.audio_device.clone(), format!("{} (not found)", s.audio_device)));
            }
            if let Some(v) = combo(ui, "prefs-audio", &s.audio_device, &options, 320.0) {
                change(app, &ctx, |s| s.audio_device = v);
            }
        }
        "audio_scrub" => toggle(app, ui, &ctx, s.audio_scrub, "Play snippets", |s, v| s.audio_scrub = v),
        "use_proxies" => {
            let mut v = s.use_proxies;
            if crate::widgets::segmented(
                ui,
                theme,
                &mut v,
                &[(true, "Proxies when they help"), (false, "Originals only")],
            ) {
                change(app, &ctx, |s| s.use_proxies = v);
            }
        }
        "snapping" => toggle(app, ui, &ctx, s.snapping, "Snap on the timeline", |s, v| s.snapping = v),
        "smart_guides" => toggle(app, ui, &ctx, s.smart_guides, "Snap on the preview", |s, v| s.smart_guides = v),
        "transition_seconds" => {
            let mut v = s.transition_seconds;
            if number(ui, &mut v, 0.05..=void_core::MAX_TRANSITION_SECONDS, " s", 0.01, 2) {
                change(app, &ctx, |s| s.transition_seconds = v);
            }
        }
        "fade_seconds" => {
            let mut v = s.fade_seconds;
            if number(ui, &mut v, 0.05..=void_core::MAX_TRANSITION_SECONDS, " s", 0.01, 2) {
                change(app, &ctx, |s| s.fade_seconds = v);
            }
        }
        "image_seconds" => {
            let mut v = s.image_seconds;
            if number(ui, &mut v, 0.1..=3600.0, " s", 0.1, 1) {
                change(app, &ctx, |s| s.image_seconds = v);
            }
        }
        "delete_ripples" => toggle(app, ui, &ctx, s.delete_ripples, "Delete ripples", |s, v| s.delete_ripples = v),
        "camera_countdown" => {
            let mut v = s.camera_countdown;
            let options: Vec<(u32, String)> = crate::camera_ui::COUNTDOWNS
                .iter()
                .map(|n| (*n, if *n == 0 { "Off".to_string() } else { format!("{n} s") }))
                .collect();
            let labels: Vec<(u32, &str)> = options.iter().map(|(n, l)| (*n, l.as_str())).collect();
            if crate::widgets::segmented(ui, theme, &mut v, &labels) {
                change(app, &ctx, |s| s.camera_countdown = v);
            }
        }
        "camera_rate" => {
            let mut v = s.camera_rate;
            if crate::widgets::segmented(ui, theme, &mut v, &[(100, "100%"), (50, "50%"), (25, "25%")]) {
                change(app, &ctx, |s| s.camera_rate = v);
            }
        }
        "export_folder" => {
            let folder = folder_of(&s.export.path);
            let path = (!folder.is_empty()).then(|| PathBuf::from(&folder));
            let (choose, open) = folder_row(ui, theme, path.as_deref(), "Videos folder");
            if choose {
                let start = path.clone();
                app.dialogs.show(crate::file_dialog::Purpose::ExportFolder, move || {
                    crate::file_dialog::pick_folder("Export folder", start.as_deref()).into_iter().collect()
                });
            }
            if open && let Some(p) = &path {
                app.opener.open_folder(p);
            }
        }
        "export_mode" => {
            let mut v = s.export.simple;
            if crate::widgets::segmented(ui, theme, &mut v, &[(true, "Simple"), (false, "Advanced")]) {
                change(app, &ctx, |s| s.export.simple = v);
            }
        }
        "export_quality" => {
            let options: Vec<(String, String)> =
                Quality::ALL.iter().map(|q| (q.key().to_string(), q.label().to_string())).collect();
            if let Some(v) = combo(ui, "prefs-quality", &s.export.quality, &options, 200.0) {
                change(app, &ctx, |s| s.export.quality = v);
            }
        }
        "export_resolution" => {
            let mut options = vec![("match".to_string(), "Match project".to_string())];
            options.extend(crate::export_ui::SIZES.iter().map(|(l, w, h)| (format!("{w}x{h}"), l.to_string())));
            if let Some(v) = combo(ui, "prefs-res", &s.export.resolution, &options, 240.0) {
                change(app, &ctx, |s| s.export.resolution = v);
            }
        }
        "export_fps" => {
            let mut options = vec![("match".to_string(), "Match project".to_string())];
            options.extend(crate::export_ui::RATE_CHOICES.iter().map(|&(f, n)| {
                let label = void_engine::export::rate_label(f, n);
                (label.clone(), format!("{label} fps"))
            }));
            if let Some(v) = combo(ui, "prefs-efps", &s.export.fps, &options, 160.0) {
                change(app, &ctx, |s| s.export.fps = v);
            }
        }
        "export_codec" => {
            let mut v = s.export.codec.clone();
            let options = [("h264".to_string(), "H.264"), ("hevc".to_string(), "HEVC"), ("av1".to_string(), "AV1")];
            let labels: Vec<(&str, &str)> = options.iter().map(|(k, l)| (k.as_str(), *l)).collect();
            let mut pick = v.as_str();
            if crate::widgets::segmented(ui, theme, &mut pick, &labels) {
                v = pick.to_string();
                change(app, &ctx, |s| s.export.codec = v);
            }
        }
        "export_container" => {
            let options: Vec<(String, String)> =
                Container::ALL.iter().map(|c| (c.ext().to_string(), c.label().to_string())).collect();
            if let Some(v) = combo(ui, "prefs-container", &s.export.container, &options, 160.0) {
                change(app, &ctx, |s| s.export.container = v);
            }
        }
        "export_encoder" => {
            if let Some(v) = backend_choice(&app.opener, ui, theme, &s.export_encoder, false) {
                change(app, &ctx, |s| s.export_encoder = v);
            }
        }
        "queue_restore" => {
            let mut v = s.queue_restore.as_str();
            let options = [("ask", "Ask"), ("resume", "Resume"), ("discard", "Discard")];
            if crate::widgets::segmented(ui, theme, &mut v, &options) {
                let v = v.to_string();
                change(app, &ctx, |s| s.queue_restore = v);
            }
        }
        "queue_show_on_add" => {
            toggle(app, ui, &ctx, s.queue_show_on_add, "Open the window", |s, v| s.queue_show_on_add = v)
        }
        "caption_models_folder" => {
            let shown = void_captions::model::models_dir();
            let (choose, open) = folder_row(ui, theme, Some(&shown), "");
            if choose {
                app.dialogs.show(crate::file_dialog::Purpose::ModelsFolder, move || {
                    crate::file_dialog::pick_folder("Whisper models folder", Some(&shown)).into_iter().collect()
                });
            }
            if open {
                let dir = void_captions::model::models_dir();
                let _ = std::fs::create_dir_all(&dir);
                app.opener.open_folder(&dir);
            }
        }
        "caption_model" => {
            let options: Vec<(String, String)> = void_captions::Model::ALL
                .iter()
                .map(|m| (m.id().to_string(), format!("{} ({})", m.label(), m.size_label())))
                .collect();
            if let Some(v) = combo(ui, "prefs-model", &s.caption_model, &options, 240.0) {
                change(app, &ctx, |s| s.caption_model = v);
            }
        }
        "caption_language" => {
            let mut v = s.caption_language.clone();
            let auto = v == "auto";
            let mut a = auto;
            if crate::widgets::checkbox(ui, &mut a, "Automatic").changed() {
                v = if a { "auto".into() } else { "en".into() };
            }
            if !a {
                let edit = crate::widgets::text_edit(&mut v).desired_width(60.0).hint_text("en");
                crate::widgets::field(ui, edit).on_hover_text("A language code such as en, de, fr, es, ja");
            }
            let v = v.trim().to_lowercase();
            if v != s.caption_language && !v.is_empty() {
                change(app, &ctx, |s| s.caption_language = v);
            }
        }
        "caption_gpu" => match void_captions::gpu_unavailable_reason() {
            None => toggle(app, ui, &ctx, s.caption_gpu, "Vulkan when available", |s, v| s.caption_gpu = v),
            // Windows without a Vulkan driver: greyed out, with the reason.
            Some(why) => {
                ui.add_enabled_ui(false, |ui| toggle(app, ui, &ctx, false, "Not available", |_, _| {}))
                    .response
                    .on_disabled_hover_text(format!("{why}. Captions run on the processor."));
            }
        },
        "caption_words" => {
            // What is typed, kept as typed while its words are what is saved.
            let parse = |t: &str| -> Vec<String> {
                t.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
            };
            let mut text = std::mem::take(&mut app.windows.prefs.caption_words);
            if parse(&text) != s.caption_words {
                text = s.caption_words.join("\n");
            }
            let edit = egui::TextEdit::multiline(&mut text).desired_rows(4).desired_width(260.0);
            let hint = "Herobrine\nVoid Editor";
            if crate::widgets::field(ui, edit.hint_text(hint)).changed() {
                let words = parse(&text);
                change(app, &ctx, |s| s.caption_words = words);
            }
            app.windows.prefs.caption_words = text;
        }
        "caption_replacements" => {
            let mut pairs = s.caption_replacements.clone();
            let mut remove = None;
            ui.vertical(|ui| {
                for (i, [heard, write]) in pairs.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        let edit = crate::widgets::text_edit(heard).desired_width(110.0).hint_text("Heard");
                        crate::widgets::field(ui, edit);
                        let edit = crate::widgets::text_edit(write).desired_width(110.0).hint_text("Write");
                        crate::widgets::field(ui, edit);
                        if crate::widgets::icon_button(ui, theme, crate::icons::Icon::Trash, || "Remove".into())
                            .clicked()
                        {
                            remove = Some(i);
                        }
                    });
                }
                if crate::widgets::button(ui, "Add correction").clicked() {
                    pairs.push(Default::default());
                }
            });
            if let Some(i) = remove {
                pairs.remove(i);
            }
            if pairs != s.caption_replacements {
                change(app, &ctx, |s| s.caption_replacements = pairs);
            }
        }
        "sounds_folder" => {
            let (choose, open) = folder_row(ui, theme, s.sounds_folder.as_deref(), "Not set");
            if choose {
                crate::sounds_ui::choose_folder(app);
            }
            if open && let Some(p) = &s.sounds_folder {
                app.opener.open_folder(p);
            }
            if s.sounds_folder.is_some() && crate::widgets::button(ui, "Rescan").clicked() {
                app.panels.sounds.folder_changed(s.sounds_folder.as_deref());
            }
        }
        "ui_scale" => {
            let mut v = s.ui_scale;
            let options: Vec<(f32, String)> =
                [0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0].iter().map(|f| (*f, format!("{:.0}%", f * 100.0))).collect();
            if let Some(n) = combo(ui, "prefs-scale", &v, &options, 120.0) {
                v = n;
                change(app, &ctx, |s| s.ui_scale = v);
            }
        }
        "track_height" => {
            let mut percent = (s.track_height * 100.0).round();
            let (lo, hi) = (*crate::timeline::TRACK_HEIGHTS.start(), *crate::timeline::TRACK_HEIGHTS.end());
            let range = lo * 100.0..=hi * 100.0;
            if crate::widgets::slider(ui, &theme.roles, &mut percent, range, " %", true).changed() {
                change(app, &ctx, |s| s.track_height = percent.round() / 100.0);
            }
        }
        "font_scale" => {
            let options: Vec<(f32, String)> =
                crate::style::FONT_SCALES.iter().map(|f| (*f, format!("{:.0}%", f * 100.0))).collect();
            if let Some(v) = combo(ui, "prefs-font", &s.font_scale, &options, 120.0) {
                change(app, &ctx, |s| s.font_scale = v);
            }
        }
        "compact" => toggle(app, ui, &ctx, s.compact, "Compact spacing", |s, v| s.compact = v),
        "look" => {
            use crate::looks::LookId;
            let options = LookId::ALL.map(|l| (l, l.label().to_string()));
            if let Some(l) = combo(ui, "prefs-look", &app.view.looks.wanted(s.interface_look()), &options, 210.0) {
                app.view.looks.chosen();
                change(app, &ctx, |s| s.look = l.key().into());
            }
            if let Some(why) = &app.view.looks.glass_problem {
                let why = RichText::new(format!("Not available here: {why}")).size(crate::style::TEXT_SMALL);
                ui.add(egui::Label::new(why.color(theme.roles.warning)).wrap());
            }
        }
        "title_bar" => {
            use crate::titlebar::Mode;
            let mut v = s.title_bar();
            let options = Mode::ALL.map(|m| (m, m.label()));
            if crate::widgets::segmented(ui, theme, &mut v, &options) {
                change(app, &ctx, |s| s.title_bar = v.key().into());
            }
        }
        "effects_quality" => {
            use crate::design::Quality;
            let mut v = s.effects().quality;
            let options = Quality::ALL.map(|q| (q, q.label()));
            if crate::widgets::segmented(ui, theme, &mut v, &options) {
                change(app, &ctx, |s| s.effects_quality = v.key().into());
            }
        }
        "reduce_animations" => {
            toggle(app, ui, &ctx, s.reduce_animations, "Reduce animations", |s, v| s.reduce_animations = v)
        }
        "update_check" => toggle(app, ui, &ctx, s.update_check, "Check once a day", |s, v| s.update_check = v),
        "community_server" => {
            // Taken over when the field is left, once it is an address.
            let id = egui::Id::unique("community-server");
            let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| s.community_server.clone());
            let field = crate::widgets::field(ui, egui::TextEdit::singleline(&mut text).desired_width(340.0));
            let address = crate::online::net::server(&text);
            if field.lost_focus() {
                if let Some(a) = address {
                    change(app, &ctx, |s| s.community_server = a);
                    ui.data_mut(|d| d.remove::<String>(id));
                } else {
                    ui.data_mut(|d| d.insert_temp(id, text));
                }
            } else if field.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, text));
            } else if address.is_none() {
                let why = RichText::new("Not used: it must look like https://example.com").color(theme.roles.warning);
                ui.label(why.size(crate::style::TEXT_SMALL));
            }
        }
        "crash_ask" => toggle(app, ui, &ctx, s.crash_ask, "Ask at the next start", |s, v| s.crash_ask = v),
        "stats_enabled" => {
            toggle(app, ui, &ctx, s.stats_enabled, "Track statistics on this computer", |s, v| s.stats_enabled = v)
        }
        "discord_presence" => {
            toggle(app, ui, &ctx, s.discord_presence, "Show Void Editor on my Discord profile", |s, v| {
                s.discord_presence = v
            })
        }
        _ => {}
    }
}

/// A checkbox bound to a boolean setting.
fn toggle(
    app: &mut EditorApp,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    value: bool,
    text: &str,
    set: impl FnOnce(&mut Settings, bool),
) {
    let mut v = value;
    if crate::widgets::checkbox(ui, &mut v, text).changed() {
        change(app, ctx, |s| set(s, v));
    }
}

/// Entries drawn across the full width: the keyboard editor, the model
/// list, the cache rows and About.
fn block_item(app: &mut EditorApp, ui: &mut egui::Ui, theme: &Theme, item: &Item) {
    match item.key {
        // A look with its own colours: themes and accents wait, and say so.
        "theme" | "accent" if crate::looks::current().theme().is_some() => {
            let label_w = label_col(ui);
            ui.horizontal(|ui| {
                ui.add_enabled_ui(false, |ui| {
                    ui.spacing_mut().interact_size.x = label_w;
                    ui.allocate_ui_with_layout(
                        Vec2::new(label_w, ui.spacing().interact_size.y),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_min_width(label_w);
                            ui.label(item.label);
                        },
                    );
                    let (theme_name, accent) = crate::looks::own_names();
                    let now = if item.key == "theme" { theme_name } else { accent };
                    let _ = crate::widgets::button(ui, now);
                });
                let note = if item.key == "theme" {
                    "This look brings its own colours. Choose the Default look to change this."
                } else {
                    "Part of the look, like the theme."
                };
                ui.add(
                    egui::Label::new(RichText::new(note).size(crate::style::TEXT_SMALL).color(theme.roles.text_hint))
                        .wrap(),
                );
            });
        }
        "theme" => crate::themes::ui::theme_block(app, ui, theme),
        "accent" => {
            let label_w = label_col(ui);
            crate::themes::ui::accent_block(app, ui, theme, label_w);
        }
        "keyboard" if !app.windows.prefs.query.trim().is_empty() => {
            // While searching: point at the Keyboard page, filtered the same way.
            let query = app.windows.prefs.query.trim().to_lowercase();
            let hits = crate::keymap::Action::ALL
                .iter()
                .filter(|&&a| crate::shortcuts_ui::matches(&query, a, &app.keymap))
                .count();
            let label_w = label_col(ui);
            ui.horizontal(|ui| {
                ui.add_space(label_w + ui.spacing().item_spacing.x);
                let text = if hits > 0 {
                    format!("Show {hits} matching shortcut{}", if hits == 1 { "" } else { "s" })
                } else {
                    "Open keyboard shortcuts".to_string()
                };
                if crate::widgets::button(ui, text).clicked() {
                    app.windows.shortcuts.query = if hits > 0 { query.clone() } else { String::new() };
                    app.windows.prefs.open_at(Section::Keyboard);
                }
            });
        }
        "keyboard" => {
            ui.label(
                RichText::new("Keyboard shortcuts")
                    .font(crate::style::semibold(crate::style::TEXT_TITLE))
                    .color(theme.roles.text),
            );
            let size = Vec2::new(ui.available_width(), PREFS_SIZE.y);
            app.windows.shortcuts.editor(ui, &mut app.keymap, theme, size);
        }
        "caption_models" => models(&mut app.windows.captions, ui, theme),
        "hw_detect" => hardware(app, ui, theme),
        "privacy" => privacy(app, ui, theme),
        "statistics" => crate::stats_ui::page(app, ui, theme),
        "about" => about(app, ui, theme),
        key => cache_row(app, ui, theme, item, key),
    }
}

/// The decoding row's help and search words: the platform's Auto order.
#[cfg(not(windows))]
const DECODER_HELP: &str =
    "Auto uses VAAPI, else NVIDIA, else software, and measures hardware against software per source";
#[cfg(windows)]
const DECODER_HELP: &str =
    "Auto uses D3D11VA, else NVIDIA, else software, and measures hardware against software per source";
#[cfg(not(windows))]
const DECODER_KEYWORDS: &str =
    "hardware software vaapi nvidia nvdec cuda gpu cpu decoder hwaccel playback acceleration";
#[cfg(windows)]
const DECODER_KEYWORDS: &str =
    "hardware software d3d11va dxva direct3d vaapi nvidia nvdec cuda gpu cpu decoder hwaccel playback acceleration";
/// The encoding row's. On Windows only exports encode on the GPU with AMF.
#[cfg(not(windows))]
const ENCODER_HELP: &str =
    "Exports, proxies and reversed clips. A choice that doesn't work falls back to another encoder, then software";
#[cfg(windows)]
const ENCODER_HELP: &str =
    "Exports. Auto uses AMD AMF, else software. A choice that doesn't work falls back to software";
#[cfg(not(windows))]
const ENCODER_KEYWORDS: &str = "encoder vaapi nvidia nvenc gpu hardware software x264 x265 av1 export acceleration";
#[cfg(windows)]
const ENCODER_KEYWORDS: &str =
    "encoder amd amf vaapi nvidia nvenc gpu hardware software x264 x265 av1 export acceleration";
#[cfg(not(windows))]
const NVIDIA_HINT: &str = "NVIDIA support (NVDEC decode, NVENC encode) is experimental and untested on real NVIDIA \
                           hardware. Auto never picks it over a working VAAPI. A decoder change applies after a restart.";
#[cfg(windows)]
const NVIDIA_HINT: &str = "NVIDIA support (NVDEC decode, NVENC encode) is experimental and untested on real NVIDIA \
                           hardware. Auto decodes with D3D11VA first and encodes with AMD AMF or software; NVENC is \
                           used only when you pick it. A decoder change applies after a restart.";

/// Auto / VAAPI / NVIDIA (experimental) / Software for decoding or
/// encoding (Windows: D3D11VA for decoding and AMD AMF for encoding instead
/// of VAAPI), with the experimental warning and a bug-report button when NVIDIA is picked.
/// Returns the new settings value when changed.
fn backend_choice(
    opener: &crate::opener::Opener,
    ui: &mut egui::Ui,
    theme: &Theme,
    current: &str,
    decode: bool,
) -> Option<String> {
    use void_media::backend::{Backend, Choice, EXPERIMENTAL_NOTE};
    let r = &theme.roles;
    let mut v = Choice::parse(current);
    let options: Vec<(Choice, &str)> = Choice::options(decode).into_iter().map(|c| (c, c.label())).collect();
    let changed = ui
        .vertical(|ui| {
            let changed = crate::widgets::segmented(ui, theme, &mut v, &options);
            if v == Choice::Prefer(Backend::Nvidia) {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(EXPERIMENTAL_NOTE).size(crate::style::TEXT_SMALL).color(r.warning));
                    if crate::widgets::small_button(ui, "Report a bug")
                        .on_hover_text(void_media::backend::BUG_REPORT_URL)
                        .clicked()
                    {
                        opener.open_url(void_media::backend::BUG_REPORT_URL);
                    }
                });
            }
            changed
        })
        .inner;
    changed.then(|| v.id().to_string())
}

/// Hardware acceleration > Detected hardware: what each backend can do on
/// this machine, what is in use, and Re-detect.
fn hardware(app: &mut EditorApp, ui: &mut egui::Ui, theme: &Theme) {
    use void_media::backend::{self as hw, Backend, VideoCodec};
    let r = &theme.roles;
    ui.add_space(crate::style::S4);
    crate::widgets::section(ui, theme, "Detected hardware");
    let small = |t: String, c| RichText::new(t).size(crate::style::TEXT_SMALL).color(c);
    match hw::detection() {
        None => {
            ui.label(small("Not detected yet.".into(), r.text_hint));
        }
        Some(d) => {
            let backends: Vec<Backend> = Backend::hardware().iter().copied().chain([Backend::Software]).collect();
            let mut labels: Vec<&str> = backends.iter().map(|b| b.label()).collect();
            labels.extend(["Decoding now", "Encoding"]);
            let label_w = info_label_w(ui, &labels);
            for b in backends {
                ui.horizontal(|ui| {
                    info_label(ui, label_w, b.label(), r.text_hint);
                    let codecs: Vec<&str> = d
                        .decode
                        .iter()
                        .find(|s| s.backend == b)
                        .map(|s| s.codecs.iter().map(|c| c.label()).collect())
                        .unwrap_or_default();
                    let decode = match d.decode_result(b) {
                        _ if !b.decodes() => "no decoder".to_string(),
                        Ok(()) if codecs.is_empty() => "decode yes".to_string(),
                        Ok(()) => format!("decode {}", codecs.join(", ")),
                        Err(why) => format!("decode no: {why}"),
                    };
                    let encode = if !b.encodes() {
                        "no encoder".to_string()
                    } else if !d.encode_done {
                        "encode: checking…".to_string()
                    } else {
                        let ok: Vec<&str> = VideoCodec::ALL
                            .iter()
                            .filter(|c| d.encode_result(b, **c) == Some(Ok(())))
                            .map(|c| c.label())
                            .collect();
                        if ok.is_empty() { "encode none".into() } else { format!("encode {}", ok.join(", ")) }
                    };
                    let works = d.decode_result(b).is_ok() || (d.encode_done && encode != "encode none");
                    let colour = if works { r.text } else { r.text_hint };
                    let note = if b.experimental() { " · experimental" } else { "" };
                    ui.add(egui::Label::new(small(format!("{decode} · {encode}{note}"), colour)).truncate())
                        .on_hover_text(
                            d.encode
                                .iter()
                                .filter(|e| e.backend == b && !e.ok)
                                .map(|e| format!("{}: {}", e.codec.label(), e.detail))
                                .collect::<Vec<_>>()
                                .join("\n"),
                        );
                });
            }
        }
    }
    let decode = hw::decode_backend();
    let running = app.player_accel_label();
    let label_w = info_label_w(ui, &["Decoding now", "Encoding"]);
    info_row(ui, theme, label_w, "Decoding now", running);
    if let Some(f) = &decode.fallback {
        ui.label(small(f.clone(), r.warning));
    }
    let encode = hw::expected_encoder(VideoCodec::H264, true);
    let encode_label =
        encode.as_ref().map_or("none".to_string(), |e| void_engine::export::encoder_label(e.backend, VideoCodec::H264));
    info_row(ui, theme, label_w, "Encoding", encode_label);
    if let Some(f) = encode.and_then(|e| e.fallback) {
        ui.label(small(f, r.warning));
    }
    ui.horizontal(|ui| {
        let busy = hw::detecting();
        if crate::widgets::add_button_enabled(ui, !busy, egui::Button::new("Re-detect"))
            .on_hover_text("Probe every backend again (a tiny decode and encode each), ignoring the cached result")
            .clicked()
        {
            let cache = void_media::paths::cache().unwrap_or_else(|| std::env::temp_dir().join("void-editor"));
            hw::start_detection(std::sync::Arc::new(hw::SystemProber), Some(hw::cache_file(&cache)), true);
            let d = hw::decode_backend();
            app.status = Some(match d.fallback {
                Some(f) => format!("Hardware detected again. {f}"),
                None => "Hardware detected again".into(),
            });
        }
        if busy {
            crate::widgets::spinner(ui, theme);
            ui.label(small("Checking encoders…".into(), r.text_hint));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }
    });
    crate::widgets::hint(ui, theme, NVIDIA_HINT);
}

/// Captions > Models: every model with its size, Download / Delete.
fn models(captions: &mut crate::captions_ui::CaptionsDialog, ui: &mut egui::Ui, theme: &Theme) {
    use void_captions::Model;
    use void_captions::model::ModelState;
    let r = &theme.roles;
    crate::widgets::section(ui, theme, "Models");
    if captions.installed.is_empty() {
        captions.refresh_models();
    }
    let mut download = None;
    let mut remove = None;
    let mut confirm = None;
    let mut cancel = false;
    egui::Grid::new("prefs-models").num_columns(4).spacing([16.0, 6.0]).show(ui, |ui| {
        for m in Model::ALL {
            ui.label(RichText::new(m.label()).color(r.text));
            ui.label(
                RichText::new(m.size_label())
                    .font(crate::style::mono(crate::style::TEXT_SMALL))
                    .color(r.text_secondary),
            );
            ui.label(RichText::new(m.note()).size(crate::style::TEXT_SMALL).color(r.text_hint));
            ui.horizontal(|ui| {
                let d = &captions;
                if let Some(dl) = d.download.as_ref().filter(|dl| dl.model == m) {
                    if let ModelState::Downloading { done, total } = dl.state() {
                        let frac = (done as f32 / total.max(1) as f32).clamp(0.0, 1.0);
                        ui.add(crate::widgets::progress_bar(ui, theme, frac).desired_width(120.0).show_percentage());
                        cancel = crate::widgets::small_button(ui, "Cancel").clicked();
                    }
                } else if d.is_installed(m) {
                    crate::widgets::status_dot(ui, r.success, "Downloaded");
                    if crate::widgets::small_button(ui, "Delete").on_hover_text("Remove the file from disk").clicked() {
                        remove = Some(m);
                    }
                } else if d.confirm == Some(m) {
                    ui.label(RichText::new(format!("Download {}?", m.size_label())).color(r.warning));
                    if crate::widgets::small_button(ui, "Download").clicked() {
                        download = Some(m);
                    }
                    if crate::widgets::small_button(ui, "Not now").clicked() {
                        captions.confirm = None;
                    }
                } else if crate::widgets::add_button_enabled(
                    ui,
                    d.download.is_none(),
                    if crate::looks::is_own() {
                        egui::Button::new("Download…")
                    } else {
                        egui::Button::new("Download…").small()
                    },
                )
                .on_hover_text(format!("{} from huggingface.co (asks first)", m.file_name()))
                .clicked()
                {
                    confirm = Some(m);
                }
            });
            ui.end_row();
        }
    });
    crate::widgets::hint(
        ui,
        theme,
        "Downloading a model is the only time captions use the network; transcription runs offline.",
    );
    if let Some(e) = &captions.error {
        ui.label(RichText::new(e).size(crate::style::TEXT_SMALL).color(r.danger));
    }
    ui.add_space(crate::style::S8);
    let d = captions;
    if let Some(m) = confirm {
        d.confirm = Some(m);
    }
    if let Some(m) = download {
        d.confirm = None;
        d.error = None;
        d.download = Some(void_captions::model::start_download(m));
    }
    if cancel && let Some(dl) = &d.download {
        dl.cancel();
    }
    if let Some(m) = remove {
        d.error = void_captions::model::remove(m).err().map(|e| format!("couldn't delete {}: {e}", m.file_name()));
        d.refresh_models();
    }
    if d.download.is_some() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }
}

/// One Storage row: what it is, its size, Clear and Open folder.
fn cache_row(app: &mut EditorApp, ui: &mut egui::Ui, theme: &Theme, item: &Item, key: &str) {
    let r = &theme.roles;
    let path = cache_path(&app.jobs, key);
    let (size, note) = match key {
        "cache_thumbs" => (
            format!("{} sources", app.project.sources.len()),
            "Kept in memory while a project is open (never on disk); Clear rebuilds them",
        ),
        "cache_proxies" => (
            String::new(),
            "Clear deletes every proxy (playback switches to the originals and the open project's are built again); \
             files a running build or export is using are kept",
        ),
        "cache_reverse" => (
            String::new(),
            "Clear deletes every render (the open project's reversed clips render again); renders a running export \
             is reading are kept",
        ),
        "cache_peaks" => (String::new(), "Waveform peak files; rebuilt when a source is next opened"),
        "cache_queue" => {
            (String::new(), "Snapshots of queued exports; Clear removes finished, failed and cancelled jobs")
        }
        "cache_online" => (String::new(), "Sounds you listened to in the Online tab, up to 100 MB"),
        "cache_sounds" => (String::new(), "Index of the Sounds tab folder; rebuilt at the next scan"),
        _ => (String::new(), ""),
    };
    let limit = match key {
        "cache_proxies" => Some(app.settings.proxy_cache_limit()),
        "cache_reverse" => Some(app.settings.reverse_cache_limit()),
        _ => None,
    };
    let size = if path.is_some() {
        match (app.windows.prefs.sizes.get(key), limit) {
            (Some(b), Some(l)) => format!("{} of {}", bytes_label(*b), bytes_label(l)),
            (Some(b), None) => bytes_label(*b),
            (None, _) => "…".to_string(),
        }
    } else {
        size
    };
    let label_w = label_col(ui);
    ui.horizontal(|ui| {
        info_label(ui, label_w, item.label, r.text);
        ui.add_sized(
            [150.0, ui.spacing().interact_size.y],
            egui::Label::new(RichText::new(size).font(crate::style::mono(crate::style::TEXT_SMALL)).color(r.text)),
        );
        let busy = key == "cache_queue" && app.export.queue.running();
        if crate::widgets::add_button_enabled(ui, !busy, egui::Button::new("Clear"))
            .on_disabled_hover_text("An export from the queue is running")
            .clicked()
        {
            clear_cache(app, key);
        }
        if let Some(dir) = &path
            && crate::widgets::add_button_enabled(ui, dir.is_dir(), egui::Button::new("Open folder")).clicked()
        {
            app.opener.open_folder(dir);
        }
    });
    ui.horizontal(|ui| {
        ui.add_space(label_w + ui.spacing().item_spacing.x);
        let text = match &path {
            Some(p) => format!("{note}. {}", p.display()),
            None => note.to_string(),
        };
        ui.add(egui::Label::new(RichText::new(text).size(crate::style::TEXT_SMALL).color(r.text_hint)).wrap());
    });
    ui.add_space(crate::style::S4);
}

/// Clear one cache, then rebuild what the open project needs.
///
/// Proxies and reverse renders (audit bug 5): the running build is aborted
/// and playback is switched to the originals first, so nothing in this
/// program is reading what is deleted; files an export or the render queue
/// holds ([`void_engine::disk_cache::hold`]) and partial files a build is
/// still writing are kept and the message says so.
fn clear_cache(app: &mut EditorApp, key: &str) {
    let mut kept = 0;
    let mut swept = |r: std::io::Result<void_engine::disk_cache::Swept>| {
        r.map(|s| {
            kept = s.kept;
        })
    };
    let result = match key {
        "cache_proxies" => {
            app.jobs.proxies.reset();
            app.player.set_proxies(Default::default(), app.jobs.use_proxies);
            let r = swept(void_engine::disk_cache::clear(app.jobs.proxies.cache_dir(), &|_| false));
            for src in app.project.sources.clone() {
                app.jobs.proxies.request(&src);
            }
            app.jobs.proxy_changes = None;
            r
        }
        "cache_reverse" => {
            app.jobs.reverse.reset();
            app.player.set_reversed(vec![]);
            let r = swept(void_engine::disk_cache::clear(app.jobs.reverse.cache_dir(), &|_| false));
            app.jobs.reverse.request(&app.project);
            app.jobs.reverse_changes = None;
            app.refresh_reverse_pending();
            r
        }
        "cache_thumbs" => {
            let ctx = app.egui_ctx.clone();
            app.jobs.thumb_worker = void_engine::ThumbnailWorker::new(move || ctx.request_repaint());
            app.jobs.thumbs = Default::default();
            for src in &app.project.sources {
                if let Some(v) = &src.video {
                    let image = v.kind != void_core::VideoKind::Video;
                    app.jobs.thumb_worker.request(src.id, src.path.clone(), src.duration, image);
                }
            }
            Ok(())
        }
        "cache_queue" => {
            app.export.queue.clear_finished();
            Ok(())
        }
        other => match cache_path(&app.jobs, other) {
            Some(dir) => clear_dir(&dir),
            None => Ok(()),
        },
    };
    app.windows.prefs.message = Some(match result {
        Ok(()) if kept > 0 => format!(
            "Cleared, except {kept} file{} in use by a running export or build (cleared next time, or remove them \
             once it ends).",
            if kept == 1 { "" } else { "s" }
        ),
        Ok(()) => "Cleared.".to_string(),
        Err(e) => format!("Couldn't clear everything: {e}"),
    });
    app.windows.prefs.sizes_stale = true;
}

/// Privacy: what is sent (one optional request), what is not, and the update
/// check's "Check now", "Last checked" and notice.
fn privacy(app: &mut EditorApp, ui: &mut egui::Ui, theme: &Theme) {
    let r = &theme.roles;
    let text = |ui: &mut egui::Ui, t: &str| {
        ui.add(egui::Label::new(RichText::new(t).size(crate::style::TEXT_SMALL).color(r.text_secondary)).wrap());
    };
    crate::widgets::section(ui, theme, "Nothing about you is sent");
    text(
        ui,
        "Void Editor has no analytics, no telemetry, no accounts and no embedded tokens or webhooks. It never \
         uploads your projects, footage, file names or settings. The update check below is the only network \
         request it makes on its own, and you can turn it off.",
    );
    crate::widgets::section(ui, theme, "Discord (a local connection)");
    text(
        ui,
        "If the Discord app is running on this computer, Void Editor tells it, through Discord's local connection \
         (no network request from Void Editor), to show \"Playing Void Editor\" with \"Editing a video\" and how \
         long the editor has been open. Nothing else: no project, file or clip names. Discord then shows it on your \
         profile. On by default; turn it off with the Discord switch above, which clears it at once.",
    );
    let state = match (app.settings.discord_presence, app.jobs.discord.state()) {
        (false, _) | (_, crate::discord::State::Off) => "Off.",
        (true, crate::discord::State::Waiting) => {
            "The Discord app isn't running (or didn't answer); tried again every minute."
        }
        (true, crate::discord::State::Shown) => "Shown on your Discord profile now.",
    };
    ui.label(RichText::new(format!("Status: {state}")).size(crate::style::TEXT_SMALL).color(r.text_hint));
    crate::widgets::section(ui, theme, "Statistics (stay on this computer)");
    text(
        ui,
        "Preferences > Statistics counts how long the editor is open, edits and exports: counts, times and dates \
         only, never names, paths or content. They are kept in a file on this computer, never sent and never put \
         in bug reports. Switch them off, export them or reset them on that page.",
    );
    if crate::widgets::button(ui, "Open Statistics").clicked() {
        app.windows.prefs.section = Section::Statistics;
    }
    crate::widgets::section(ui, theme, "Themes (files on this computer)");
    text(
        ui,
        "Your themes are files in the settings folder. One comes from elsewhere only when you import it or add it in \
         the Online tab, and the editor never uploads any. A theme holds only colours, a few numbers and texts, and nothing in it is opened or run.",
    );
    crate::widgets::section(ui, theme, "The Online tab (only while you use it)");
    text(
        ui,
        &format!(
            "The media panel's Online tab lists sounds and themes people shared on {}. The site is contacted when you \
             open that tab, search, listen or add something, and never otherwise. It gets your search, which file you \
             want and the program version, and sees your IP address like any website. No account, no id, nothing \
             about your computer or projects, and nothing is uploaded. Files are checked before they are used.",
            crate::online::net::host(&app.settings.community_server)
        ),
    );
    crate::widgets::section(ui, theme, "The update check (the one automatic request)");
    text(
        ui,
        &format!(
            "When it is on, at most once a day a background thread makes one HTTPS GET to GitHub's releases address \
         for this project ({}) and compares the version. The request carries no id and no system information, only the program name and version \
         (void-editor/{}) as the User-Agent that GitHub requires. Like any web request it shows your IP \
         address to GitHub. The check itself downloads and installs nothing: a newer release shows a small pop-up at every \
             start until you skip that version, and a notice in the status bar. Only when you click Update now are \
             the new version and its checksums downloaded from GitHub's release hosts, checked and installed. Being offline, having no releases yet or being rate limited \
         is ignored silently.",
            crate::update::api_url(env!("CARGO_PKG_VERSION")).trim_start_matches("https://"),
            env!("CARGO_PKG_VERSION")
        ),
    );
    let now = crate::update::unix_now();
    ui.horizontal(|ui| {
        let checking = app.jobs.updates.checking();
        if crate::widgets::add_button_enabled(ui, !checking, egui::Button::new("Check now")).clicked() {
            app.jobs.update_status = None;
            let ctx = ui.ctx().clone();
            app.jobs.updates.check_now(&ctx);
        }
        if checking {
            crate::widgets::spinner(ui, theme);
            ui.label(RichText::new("Asking GitHub…").color(r.text_hint));
        }
    });
    let label_w = info_label_w(ui, &["Last checked"]);
    info_row(ui, theme, label_w, "Last checked", crate::update::ago(app.settings.update_last_check, now));
    if let Some(s) = &app.jobs.update_status {
        ui.label(RichText::new(s.as_str()).size(crate::style::TEXT_SMALL).color(r.text_hint));
    }
    if let Some(release) = crate::update::notice(&app.settings) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Version {} is available.", release.tag)).color(r.accent));
            if crate::widgets::button(ui, "Update…").clicked() {
                crate::update_ui::open(app);
            }
            if crate::widgets::button(ui, "Open release page").on_hover_text(release.url.as_str()).clicked() {
                app.opener.open_url(&release.url);
            }
        });
    }
    crate::widgets::section(ui, theme, "Bug and crash reports");
    text(
        ui,
        "Help > Report a bug builds a report on your computer: version, commit, OS and kernel, GPU and driver, the \
         hardware backends found and the last log lines, plus your own words. You see the exact text and can edit or \
         delete any part. Then you choose: open a prefilled GitHub issue in your browser (you submit it there), or \
         copy the text. The program never sends it. After a crash, a similar report is written to the folder below and \
         offered at the next start. Your home folder and user name are replaced in the text by default.",
    );
    ui.horizontal(|ui| {
        if crate::widgets::button(ui, "Report a bug…").clicked() {
            app.windows.report.open_bug();
        }
        let dir = crate::crash::dir();
        let open = crate::widgets::add_button_enabled(
            ui,
            dir.as_ref().is_some_and(|d| d.is_dir()),
            egui::Button::new("Open crash folder"),
        );
        if open.clicked()
            && let Some(d) = dir
        {
            app.opener.open_folder(&d);
        }
    });
    crate::widgets::section(ui, theme, "Other network use");
    text(
        ui,
        "Whisper caption models are downloaded from Hugging Face only when you click Download, with your system's \
         curl. Links in About and the release page open in your browser only when you click them.",
    );
}

/// Width of `text` on one line in the body font.
fn text_width(ui: &egui::Ui, text: &str) -> f32 {
    let font = egui::FontId::proportional(crate::style::TEXT_BODY);
    ui.painter().layout_no_wrap(text.to_string(), font, egui::Color32::PLACEHOLDER).size().x
}

/// A label column wide enough for every one of `labels` (at least the
/// properties panel's, at most 45 % of the page; a longer label wraps).
pub(crate) fn info_label_w(ui: &egui::Ui, labels: &[&str]) -> f32 {
    let widest = labels.iter().map(|l| text_width(ui, l)).fold(0.0, f32::max);
    (widest + crate::style::S8).min(ui.available_width() * 0.45).max(crate::style::LABEL_W)
}

/// A row label in a column `w` wide: wrapped onto more lines when it does
/// not fit, never clipped.
pub(crate) fn info_label(ui: &mut egui::Ui, w: f32, label: &str, color: egui::Color32) {
    if text_width(ui, label) <= w {
        // One line, centred on the row like the control beside it.
        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, ui.spacing().interact_size.y), egui::Sense::hover());
        let font = egui::FontId::proportional(crate::style::TEXT_BODY);
        ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, label, font, color);
        return;
    }
    ui.allocate_ui_with_layout(Vec2::new(w, ui.spacing().interact_size.y), Layout::top_down(Align::Min), |ui| {
        ui.set_width(w);
        ui.add(egui::Label::new(RichText::new(label).size(crate::style::TEXT_BODY).color(color)).wrap());
    });
}

/// A read-only row: the label in a `label_w` column, the value after it
/// (cut short with an ellipsis if it must be, the whole of it on hover).
pub(crate) fn info_row(ui: &mut egui::Ui, theme: &Theme, label_w: f32, label: &str, value: impl Into<String>) {
    let value = value.into();
    ui.horizontal(|ui| {
        info_label(ui, label_w, label, theme.roles.text_hint);
        ui.add(
            egui::Label::new(
                RichText::new(&value).font(crate::style::mono(crate::style::TEXT_SMALL)).color(theme.roles.text),
            )
            .truncate(),
        )
        .on_hover_text(&value);
    });
}

/// About: version, licence, GPU / decoder / FFmpeg, links and folders.
fn about(app: &mut EditorApp, ui: &mut egui::Ui, theme: &Theme) {
    let r = &theme.roles;
    crate::logo::show(ui, crate::logo::ABOUT_SLOT, 1.0);
    ui.label(RichText::new("Void Editor").font(crate::style::semibold(crate::style::TEXT_DISPLAY)).color(r.text));
    ui.label(
        RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION")))
            .font(crate::style::mono(crate::style::TEXT_SMALL))
            .color(r.text_secondary),
    );
    ui.add_space(crate::style::S4);
    ui.label(
        RichText::new("A simple, fast, native video editor. Licensed under the GNU General Public License v3.0 or later (GPL-3.0-or-later).")
            .color(r.text_hint),
    );
    // One label column for the page, as wide as its longest label (the
    // properties panel's narrow column clipped "FFmpeg libraries").
    let label_w = info_label_w(
        ui,
        &["GPU", "Decoding", "FFmpeg libraries", "ffmpeg program", "Settings", "Data", "Local data", "Cache"],
    );
    crate::widgets::section(ui, theme, "System");
    info_row(ui, theme, label_w, "GPU", &app.launch.gpu_info);
    info_row(ui, theme, label_w, "Decoding", app.player_accel_label());
    if let Some(d) = void_media::backend::detection() {
        ui.add(egui::Label::new(RichText::new(d.summary()).size(crate::style::TEXT_SMALL).color(r.text_hint)).wrap());
    }
    if ui.link("Hardware acceleration settings").clicked() {
        app.windows.prefs.open_at(Section::Hardware);
    }
    match &app.windows.prefs.about {
        Some(a) => {
            info_row(ui, theme, label_w, "FFmpeg libraries", &a.ffmpeg_libs);
            info_row(ui, theme, label_w, "ffmpeg program", &a.ffmpeg_cli);
        }
        None => {
            ui.horizontal(|ui| {
                crate::widgets::spinner(ui, theme);
                ui.label(RichText::new("Checking the decoder, encoders and FFmpeg…").color(r.text_hint));
            });
        }
    }
    crate::widgets::section(ui, theme, "Links");
    // Not `hyperlink_to`: egui's open_url does nothing in this build (see `opener`).
    for (text, url) in [
        ("Source code (GitHub)", "https://github.com/NothingGaming12/Void-Editor"),
        ("GPL-3.0 licence text", "https://www.gnu.org/licenses/gpl-3.0.html"),
    ] {
        if ui.link(text).on_hover_text(url).clicked() {
            app.opener.open_url(url);
        }
    }
    crate::widgets::section(ui, theme, "Folders");
    use void_media::paths;
    let config = paths::config().unwrap_or_default();
    let data = paths::data().unwrap_or_default();
    let local = paths::local_data().unwrap_or_default();
    let cache = paths::cache().unwrap_or_default();
    // Windows keeps models, autosaves and crash files in a second, local
    // data folder; on Linux it is the same folder and isn't listed twice.
    let local = (local != data).then_some(("Local data", local));
    for (label, dir) in [("Settings", config), ("Data", data)].into_iter().chain(local).chain([("Cache", cache)]) {
        ui.horizontal(|ui| {
            info_label(ui, label_w, label, r.text_hint);
            // The path takes what the Open button leaves (it used to push the
            // button out of the page).
            let open = egui::Button::new("Open").small();
            let open_w = text_width(ui, "Open") + 2.0 * ui.spacing().button_padding.x;
            let path_w = (ui.available_width() - open_w - ui.spacing().item_spacing.x).max(40.0);
            let text = dir.display().to_string();
            ui.allocate_ui_with_layout(
                Vec2::new(path_w, ui.spacing().interact_size.y),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_width(path_w);
                    ui.add(
                        egui::Label::new(RichText::new(&text).font(crate::style::mono(crate::style::TEXT_SMALL)))
                            .truncate(),
                    )
                    .on_hover_text(&text);
                },
            );
            if crate::widgets::add_button_enabled(ui, dir.is_dir(), open).clicked() {
                app.opener.open_folder(&dir);
            }
        });
    }
    crate::widgets::hint(
        ui,
        theme,
        "Logs: Void Editor writes its log to the terminal it was started from (no log file); set RUST_LOG=debug for more.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_entry_is_unique_and_every_section_has_one() {
        let mut keys: Vec<_> = ITEMS.iter().map(|i| i.key).collect();
        keys.sort();
        let n = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), n, "duplicate keys");
        for s in Section::ALL {
            assert!(ITEMS.iter().any(|i| i.section == s), "{s:?} is empty");
        }
        // Entries of one section are listed together.
        let order: Vec<Section> = ITEMS.iter().map(|i| i.section).collect();
        for w in order.windows(2) {
            let (a, b) = (w[0], w[1]);
            if a != b {
                assert!(!order.iter().skip_while(|s| **s != b).any(|s| *s == a), "{a:?} appears after {b:?}");
            }
        }
    }

    /// The whisper GPU choice shows only in builds with Vulkan (CI checks the
    /// build without, `--no-default-features`).
    #[test]
    fn the_gpu_choice_shows_only_with_vulkan() {
        let keys = |q: &str| filtered(q).into_iter().map(|i| i.key).collect::<Vec<_>>();
        assert_eq!(keys("gpu").contains(&"caption_gpu"), void_captions::GPU_BUILD);
        assert_eq!(keys("").contains(&"caption_gpu"), void_captions::GPU_BUILD);
        assert_eq!(void_captions::GPU_BUILD, cfg!(feature = "vulkan"));
    }

    #[test]
    fn search_filters_by_name_keywords_and_section() {
        let keys = |q: &str| filtered(q).into_iter().map(|i| i.key).collect::<Vec<_>>();
        assert_eq!(filtered("").len(), ITEMS.iter().filter(|i| available(i)).count());
        assert!(keys("proxy").contains(&"proxy_resolution"));
        assert!(keys("PROXY").contains(&"proxy_resolution"), "case-insensitive");
        assert!(keys("vaapi").contains(&"decoder") && keys("vaapi").contains(&"export_encoder"));
        assert!(keys("autosave").contains(&"autosave_seconds"));
        assert!(keys("whisper download").contains(&"caption_models"));
        assert!(keys("cache clear").contains(&"cache_proxies"));
        assert!(keys("accent").contains(&"accent"));
        assert!(keys("premiere").contains(&"keyboard"));
        assert!(keys("ffmpeg").contains(&"about"));
        assert!(keys("fade length").contains(&"fade_seconds"), "words match in any field");
        assert_eq!(keys("storage").len(), ITEMS.iter().filter(|i| i.section == Section::Storage).count(), "by section");
        assert!(keys("zzzz").is_empty());
        assert!(!keys("proxy").contains(&"accent"));
    }

    #[test]
    fn defaults_and_reset_cover_every_setting() {
        let mut s = Settings::default();
        for item in ITEMS {
            assert!(is_default(&s, item.key), "{} is not default on a fresh Settings", item.key);
        }
        // Change everything the window can change, then reset one by one.
        s.project_width = 1080;
        s.project_height = 1920;
        s.project_fps = 30;
        s.autosave_seconds = 90;
        s.version_history = false;
        s.caption_words = vec!["Mara".into()];
        s.caption_replacements = vec![["mirror".into(), "Mara".into()]];
        s.project_folder = Some("/p".into());
        s.language = "xx".into();
        s.recent_projects = 3;
        s.proxy_resolution = "1080p".into();
        s.decoder = "software".into();
        s.audio_device = "USB".into();
        s.audio_scrub = false;
        s.use_proxies = false;
        s.snapping = false;
        s.smart_guides = false;
        s.transition_seconds = 1.0;
        s.fade_seconds = 2.0;
        s.image_seconds = 9.0;
        s.delete_ripples = true;
        s.camera_countdown = 10;
        s.camera_rate = 25;
        s.export_encoder = "software".into();
        s.queue_restore = "discard".into();
        s.queue_show_on_add = true;
        s.caption_models_folder = Some("/m".into());
        s.caption_model = "tiny".into();
        s.caption_language = "de".into();
        s.caption_gpu = false;
        s.sounds_folder = Some("/s".into());
        s.look = "liquid-glass".into();
        s.theme = "nord".into();
        s.accent = "blue".into();
        s.ui_scale = 1.5;
        s.track_height = 0.5;
        s.font_scale = 1.2;
        s.compact = true;
        s.title_bar = "system".into();
        s.effects_quality = "low".into();
        s.reduce_animations = true;
        s.update_check = false;
        s.community_server = "https://example.com".into();
        s.crash_ask = false;
        s.discord_presence = false;
        s.stats_enabled = false;
        s.proxy_cache_gb = 99;
        s.reverse_cache_gb = 98;
        s.export.simple = false;
        s.export.quality = "high".into();
        s.export.resolution = "1080x1920".into();
        s.export.fps = "30".into();
        s.export.codec = "hevc".into();
        s.export.container = "mkv".into();
        let elsewhere = std::env::temp_dir();
        s.export.path = elsewhere.join("clip.mp4").display().to_string();
        s.caption_styles =
            vec![void_core::CaptionStyle::builtin(void_core::BuiltinCaptionStyle::Karaoke, [1920, 1080])];
        s.sound_favourites = vec!["/s/a.wav".into()];
        s.extra.insert("future".into(), toml::Value::Boolean(true));
        let has_value = |i: &&Item| i.kind == Kind::Row || matches!(i.key, "theme" | "accent");
        let rows: Vec<_> = ITEMS.iter().filter(has_value).collect();
        for item in &rows {
            assert!(!is_default(&s, item.key), "{} wasn't changed by the test", item.key);
        }
        let mut one = s.clone();
        assert!(reset(&mut one, "snapping"));
        assert!(one.snapping && one.compact, "Reset touches only its setting");
        assert!(reset(&mut one, "export_codec"));
        assert_eq!(one.export.codec, "h264");
        assert_eq!(one.export.container, "mkv");
        assert!(reset(&mut one, "export_folder"));
        assert!(
            one.export.path.ends_with("clip.mp4") && !one.export.path.starts_with(&*elsewhere.display().to_string()),
            "{}",
            one.export.path
        );
        assert!(!reset(&mut one, "about"), "entries without a value have nothing to reset");

        reset_all(&mut s);
        for item in ITEMS {
            assert!(is_default(&s, item.key), "{} after Reset all", item.key);
        }
        // User data and unknown keys survive Reset all.
        assert_eq!(s.caption_styles.len(), 1);
        assert_eq!(s.sound_favourites, vec!["/s/a.wav".to_string()]);
        assert!(s.extra.contains_key("future"));
    }

    #[test]
    fn restart_only_settings_report_a_pending_restart() {
        let mut s = Settings::default();
        let started = Started::of(&s);
        assert!(!started.differs(&s, "decoder"));
        s.decoder = "software".into();
        assert!(started.differs(&s, "decoder") && !started.differs(&s, "audio_device"));
        for item in ITEMS.iter().filter(|i| i.restart) {
            assert!(["decoder", "audio_device", "language"].contains(&item.key), "{}", item.key);
        }
    }

    #[test]
    fn cache_folders_are_sized_and_cleared() {
        let dir = std::env::temp_dir().join(format!("void-prefs-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.bin"), vec![0u8; 1000]).unwrap();
        std::fs::write(dir.join("sub").join("b.bin"), vec![0u8; 500]).unwrap();
        assert_eq!(dir_size(&dir), 1500);
        clear_dir(&dir).unwrap();
        assert!(dir.is_dir(), "the folder itself stays");
        assert_eq!(dir_size(&dir), 0);
        assert_eq!(dir_size(&dir.join("missing")), 0);
        clear_dir(&dir.join("missing")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(bytes_label(1_500_000_000), "1.5 GB");
        assert_eq!(bytes_label(340_000_000), "340 MB");
        assert_eq!(bytes_label(12_000), "12 KB");
    }

    /// Ctrl+, opens the window, it is remappable and listed in the F1 sheet.
    #[test]
    fn ctrl_comma_opens_preferences() {
        use crate::keymap::{Action, Binding, Keymap};
        let km = Keymap::defaults();
        assert_eq!(km.bindings(Action::Preferences), &[Binding::parse("Ctrl+Comma").unwrap()]);
        assert_eq!(Action::Preferences.group(), "File");
        assert!(crate::shortcuts_ui::matches("preferences", Action::Preferences, &km));
        assert!(crate::shortcuts_ui::matches("ctrl+,", Action::Preferences, &km));
    }

    #[test]
    fn labels_avoid_glyphs_the_font_lacks() {
        for item in ITEMS {
            for text in [item.label, item.hint] {
                assert!(!text.contains(['→', '←', '↑', '↓']), "{text}");
            }
        }
    }
}
