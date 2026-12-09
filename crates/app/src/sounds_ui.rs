//! The "Sounds" tab of the media panel: a sound-effects browser.
//!
//! A folder (kept in `settings.toml`) is scanned in the background by
//! [`void_engine::SoundLibrary`]; this module draws the searchable list
//! (folders as collapsible groups, duration, a small waveform, a favourite
//! star) and handles previews. A preview decodes on a thread and plays through
//! the audio-scrub snippet path (`Player::play_sound`): it never touches the
//! timeline's clock or playback, and starting playback silences it.
//! Dragging an entry onto the timeline, double-clicking it or its + button adds an ordinary
//! audio clip ([`EditorApp::place_sound`]).

use crate::app::EditorApp;
use crate::theme::Theme;
use egui::{Color32, Pos2, RichText, Sense};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use void_engine::{SoundEntry, SoundLibrary};

/// Which list the media panel shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MediaTab {
    #[default]
    Media,
    Sounds,
}

/// Drag payload: a library file being dragged towards the timeline.
#[derive(Clone, Debug)]
pub struct SoundDrag(pub PathBuf);

const ROW_H: f32 = 36.0;
const WAVE_W: f32 = 56.0;

/// Everything the tab remembers while the app runs.
#[derive(Default)]
pub struct SoundsState {
    pub tab: MediaTab,
    /// The saved folder has been handed to the scanner.
    opened: bool,
    library: Option<SoundLibrary>,
    entries: Vec<Item>,
    revision: Option<u64>,
    total: usize,
    done: bool,
    query: String,
    favourites_only: bool,
    collapsed: BTreeSet<String>,
    /// The file being previewed (or loading for preview).
    previewing: Option<PathBuf>,
    loading: Option<crossbeam_channel::Receiver<anyhow::Result<Vec<f32>>>>,
}

/// An entry plus its lower-case path for searching.
struct Item {
    entry: SoundEntry,
    lower: String,
}

/// A line of the displayed list.
#[derive(Debug, PartialEq)]
pub enum Row {
    Header(String),
    Entry(usize),
}

impl SoundsState {
    /// Scan `folder` (or nothing). Replaces any scan in progress.
    pub fn set_folder(&mut self, folder: Option<&Path>) {
        self.library = folder.filter(|f| f.is_dir()).map(SoundLibrary::scan);
        self.entries.clear();
        self.revision = None;
        self.total = 0;
        self.done = false;
        self.collapsed.clear();
    }

    pub fn has_library(&self) -> bool {
        self.library.is_some()
    }

    fn refresh(&mut self) {
        let Some(lib) = &self.library else { return };
        if self.revision == Some(lib.revision()) {
            return;
        }
        let snap = lib.snapshot();
        self.entries = snap.entries.into_iter().map(|entry| Item { lower: entry.rel.to_lowercase(), entry }).collect();
        self.revision = Some(snap.revision);
        self.total = snap.total;
        self.done = snap.done;
    }

    /// Stop any preview that is sounding or loading.
    pub fn stop_preview(&mut self, app_player: &void_engine::Player) {
        self.loading = None;
        if self.previewing.take().is_some() {
            app_player.play_sound(&[]);
        }
    }
}

/// The folder part of a library-relative path ("" at the top).
pub fn folder_of(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// The list to draw: entries matching `query` (every word must appear in the
/// path) and, if asked, only favourites; grouped by folder (top-level files
/// first, no header) with a header per folder. Folders in `collapsed` show only
/// the header, unless a search is active.
pub fn rows(
    entries: &[(String, String)], // (relative path, lower-case relative path)
    favourite: impl Fn(usize) -> bool,
    query: &str,
    favourites_only: bool,
    collapsed: &BTreeSet<String>,
) -> Vec<Row> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut by_folder: std::collections::BTreeMap<&str, Vec<usize>> = Default::default();
    for (i, (rel, lower)) in entries.iter().enumerate() {
        if (!favourites_only || favourite(i)) && words.iter().all(|w| lower.contains(w.as_str())) {
            by_folder.entry(folder_of(rel)).or_default().push(i);
        }
    }
    let searching = !words.is_empty();
    let mut out = vec![];
    for (folder, idx) in by_folder {
        if !folder.is_empty() {
            out.push(Row::Header(folder.to_string()));
        }
        if folder.is_empty() || searching || !collapsed.contains(folder) {
            out.extend(idx.into_iter().map(Row::Entry));
        }
    }
    out
}

/// "0:03.2" style length.
pub fn length_label(secs: f64) -> String {
    if secs >= 60.0 { format!("{}:{:02}", (secs / 60.0) as u64, (secs % 60.0) as u64) } else { format!("{secs:.1} s") }
}

/// Draw the tab body (below the tab strip).
pub fn show(app: &mut EditorApp, ui: &mut egui::Ui) {
    let theme = app.theme.clone();
    let r = theme.roles.clone();
    // The saved folder is scanned the first time the tab is shown, not at start-up.
    if !app.panels.sounds.opened {
        app.panels.sounds.opened = true;
        let folder = app.settings.sounds_folder.clone();
        app.panels.sounds.set_folder(folder.as_deref());
    }
    app.panels.sounds.refresh();
    poll_preview(app);
    if !app.panels.sounds.has_library() {
        ui.add_space(crate::style::S12);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Pick a folder of sound effects").color(r.text_hint));
            ui.add_space(crate::style::S4);
            if crate::widgets::primary_button(ui, &theme, "Choose folder…").clicked() {
                choose_folder(app);
            }
        });
        return;
    }
    // Folder line.
    let folder = app.panels.sounds.library.as_ref().map(|l| l.folder().to_path_buf()).unwrap_or_default();
    ui.horizontal(|ui| {
        let name = folder.file_name().map_or_else(|| folder.display().to_string(), |n| n.to_string_lossy().into());
        ui.add(egui::Label::new(RichText::new(name).color(r.text_secondary)).truncate())
            .on_hover_text(folder.display().to_string());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("Change folder").clicked() {
                choose_folder(app);
            }
        });
    });
    // Search and the favourites filter.
    ui.horizontal(|ui| {
        let on = app.panels.sounds.favourites_only;
        if star_button(ui, &theme, on, "Show only favourites").clicked() {
            app.panels.sounds.favourites_only = !on;
        }
        ui.add(
            egui::TextEdit::singleline(&mut app.panels.sounds.query)
                .hint_text("Search sounds")
                .desired_width(ui.available_width()),
        );
    });
    let status = if app.panels.sounds.done {
        format!("{} sounds", app.panels.sounds.entries.len())
    } else {
        format!("Scanning… {} of {}", app.panels.sounds.entries.len(), app.panels.sounds.total)
    };
    crate::widgets::hint(ui, &theme, status);
    ui.add_space(crate::style::S2);

    let keys: Vec<(String, String)> =
        app.panels.sounds.entries.iter().map(|i| (i.entry.rel.clone(), i.lower.clone())).collect();
    let favs = &app.settings.sound_favourites;
    let list = rows(
        &keys,
        |i| favs.iter().any(|f| Path::new(f) == app.panels.sounds.entries[i].entry.path),
        &app.panels.sounds.query,
        app.panels.sounds.favourites_only,
        &app.panels.sounds.collapsed,
    );
    if list.is_empty() && app.panels.sounds.done {
        let msg =
            if app.panels.sounds.entries.is_empty() { "No sound files in this folder" } else { "Nothing matches" };
        ui.label(RichText::new(msg).color(r.text_hint));
        return;
    }
    let mut toggle_folder: Option<String> = None;
    let mut toggle_star: Option<PathBuf> = None;
    let mut click: Option<PathBuf> = None;
    let mut add: Option<PathBuf> = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, ROW_H, list.len(), |ui, range| {
        for row in &list[range] {
            match row {
                Row::Header(folder) => {
                    let open =
                        app.panels.sounds.query.trim().is_empty() && !app.panels.sounds.collapsed.contains(folder);
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW_H), Sense::click());
                    let c = Pos2::new(rect.left() + 8.0, rect.center().y);
                    let (a, b) = if open { (3.5, 2.5) } else { (2.5, 3.5) };
                    let tri = if open {
                        vec![c + egui::vec2(-a, -b), c + egui::vec2(a, -b), c + egui::vec2(0.0, b)]
                    } else {
                        vec![c + egui::vec2(-b, -a), c + egui::vec2(b, 0.0), c + egui::vec2(-b, a)]
                    };
                    ui.painter().add(egui::Shape::convex_polygon(tri, r.text_hint, egui::Stroke::NONE));
                    ui.painter().text(
                        Pos2::new(rect.left() + 20.0, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        folder,
                        crate::style::semibold(crate::style::TEXT_SMALL),
                        if resp.hovered() { r.text } else { r.text_secondary },
                    );
                    if resp.clicked() {
                        toggle_folder = Some(folder.clone());
                    }
                }
                Row::Entry(i) => {
                    let e = &app.panels.sounds.entries[*i].entry;
                    let fav = favs.iter().any(|f| Path::new(f) == e.path);
                    let playing = app.panels.sounds.previewing.as_deref() == Some(e.path.as_path());
                    let id = ui.make_persistent_id(("sound", &e.path));
                    let bg = ui.painter().add(egui::Shape::Noop);
                    let star_w = 22.0;
                    let slot_w = star_w + crate::style::ICON_BUTTON + ui.spacing().item_spacing.x;
                    let row_rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), ROW_H));
                    let show_add = add_visible(ui.rect_contains_pointer(row_rect), playing);
                    let inner = ui.horizontal(|ui| {
                        ui.set_height(ROW_H);
                        let drag = ui
                            .dnd_drag_source(id, SoundDrag(e.path.clone()), |ui| {
                                ui.set_width(ui.available_width() - slot_w - ui.spacing().item_spacing.x);
                                ui.horizontal(|ui| {
                                    wave(ui, &theme, &e.wave, playing);
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        let name = e.rel.rsplit('/').next().unwrap_or(&e.rel);
                                        ui.add(egui::Label::new(RichText::new(name).color(r.text)).truncate());
                                        ui.label(
                                            RichText::new(length_label(e.duration_secs))
                                                .size(crate::style::TEXT_MICRO)
                                                .color(r.text_hint),
                                        );
                                    });
                                });
                            })
                            .response;
                        if show_add {
                            if crate::widgets::icon_button(ui, &theme, crate::icons::Icon::Plus, || {
                                "Add at playhead".to_string()
                            })
                            .clicked()
                            {
                                add = Some(e.path.clone());
                            }
                        } else {
                            // Keep the slot so the name doesn't shift on hover.
                            ui.allocate_exact_size(egui::Vec2::splat(crate::style::ICON_BUTTON), Sense::hover());
                        }
                        if star_button(ui, &theme, fav, if fav { "Remove favourite" } else { "Add favourite" })
                            .clicked()
                        {
                            toggle_star = Some(e.path.clone());
                        }
                        drag
                    });
                    let resp = ui.interact(inner.inner.rect, id.with("click"), Sense::click());
                    let rect = resp.rect.expand2(egui::vec2(crate::style::S4, 0.0));
                    if playing {
                        ui.painter()
                            .set(bg, egui::Shape::rect_filled(rect, crate::style::RADIUS_SMALL, theme.accent_fill()));
                    } else if resp.hovered() {
                        ui.painter().set(bg, egui::Shape::rect_filled(rect, crate::style::RADIUS_SMALL, r.widget));
                    }
                    if resp.double_clicked() {
                        add = Some(e.path.clone());
                    } else if resp.clicked() {
                        click = Some(e.path.clone());
                    }
                    resp.on_hover_text(format!(
                        "{}\nClick to preview, drag onto an audio track, or double-click (or +) to add at the playhead",
                        e.rel
                    ));
                }
            }
        }
    });
    if let Some(f) = toggle_folder
        && !app.panels.sounds.collapsed.remove(&f)
    {
        app.panels.sounds.collapsed.insert(f);
    }
    if let Some(p) = toggle_star {
        let key = p.to_string_lossy().into_owned();
        let favs = &mut app.settings.sound_favourites;
        match favs.iter().position(|f| *f == key) {
            Some(i) => {
                favs.remove(i);
            }
            None => favs.push(key),
        }
        app.settings.save();
    }
    if let Some(p) = add {
        app.panels.sounds.stop_preview(&app.player);
        app.place_sound(&p, app.player.position(), 0);
    } else if let Some(p) = click {
        toggle_preview(app, p, ui.ctx());
    }
    if app.panels.sounds.previewing.is_some() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
}

pub(crate) fn choose_folder(app: &mut EditorApp) {
    let start = app.settings.sounds_folder.clone();
    app.dialogs.show(crate::file_dialog::Purpose::SoundsFolder, move || {
        crate::file_dialog::pick_folder("Sound effects folder", start.as_deref()).into_iter().collect()
    });
}

impl EditorApp {
    /// Screenshot runs: open the Sounds tab on `$VOID_SOUNDS_DIR` (not saved to settings).
    pub fn show_sounds_for_screenshot(&mut self) {
        self.panels.sounds.tab = MediaTab::Sounds;
        self.panels.sounds.opened = true;
        self.settings.sound_favourites.clear();
        let dir = std::env::var_os("VOID_SOUNDS_DIR").map(PathBuf::from);
        self.panels.sounds.set_folder(dir.as_deref());
    }
}

/// A new folder was chosen: remember it and rescan.
pub fn folder_chosen(app: &mut EditorApp, folder: &Path) {
    app.settings.sounds_folder = Some(folder.to_path_buf());
    app.settings.save();
    app.panels.sounds.stop_preview(&app.player);
    app.panels.sounds.set_folder(Some(folder));
}

/// Click on an entry: stop it if it is the one sounding, else start it.
fn toggle_preview(app: &mut EditorApp, path: PathBuf, ctx: &egui::Context) {
    if app.panels.sounds.previewing.as_deref() == Some(path.as_path()) {
        app.panels.sounds.stop_preview(&app.player);
        return;
    }
    app.panels.sounds.stop_preview(&app.player);
    if app.player.is_playing() {
        app.status = Some("Pause playback to preview a sound".into());
        return;
    }
    let Some(rate) = app.player.output_rate() else {
        app.status = Some("No audio device to preview on".into());
        return;
    };
    let (tx, rx) = crossbeam_channel::bounded(1);
    let (p, c) = (path.clone(), ctx.clone());
    let _ = void_media::guard::spawn("sound-preview", "the sound preview", move || {
        let r = void_media::guard::catch("the sound preview", || void_engine::decode_sound_preview(&p, rate))
            .unwrap_or_else(|e| Err(e.into()));
        let _ = tx.send(r);
        c.request_repaint();
    });
    app.panels.sounds.previewing = Some(path);
    app.panels.sounds.loading = Some(rx);
}

/// Start the decoded preview when it arrives; forget it when it ends or
/// playback starts.
fn poll_preview(app: &mut EditorApp) {
    if let Some(rx) = app.panels.sounds.loading.take() {
        match rx.try_recv() {
            Ok(Ok(samples)) => {
                if !app.player.play_sound(&samples) {
                    app.panels.sounds.previewing = None;
                }
            }
            Ok(Err(e)) => {
                app.status = Some(format!("Preview failed: {e:#}"));
                app.panels.sounds.previewing = None;
            }
            Err(crossbeam_channel::TryRecvError::Empty) => app.panels.sounds.loading = Some(rx),
            Err(_) => app.panels.sounds.previewing = None,
        }
    } else if app.panels.sounds.previewing.is_some() && !app.player.sound_playing() {
        app.panels.sounds.previewing = None;
    }
}

/// The small waveform: one bar per peak byte, loudness-compressed with a square root.
fn wave(ui: &mut egui::Ui, theme: &Theme, peaks: &[u8], playing: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(WAVE_W, 24.0), Sense::hover());
    let r = &theme.roles;
    ui.painter().rect_filled(rect, crate::style::RADIUS_SMALL, r.lanes);
    let colour = if playing { r.accent } else { r.clip_audio };
    let step = rect.width() / peaks.len().max(1) as f32;
    for (i, &p) in peaks.iter().enumerate() {
        let h = ((p as f32 / 255.0).sqrt() * rect.height()).max(1.0);
        let x = rect.left() + (i as f32 + 0.5) * step;
        ui.painter().line_segment(
            [Pos2::new(x, rect.center().y - h / 2.0), Pos2::new(x, rect.center().y + h / 2.0)],
            egui::Stroke::new((step - 0.5).max(1.0), colour),
        );
    }
}

/// A star toggle: filled in the warning colour when on, an outline when off.
/// The row's "+" button shows while the pointer is over the row and on the
/// selected (previewing) row.
fn add_visible(row_hovered: bool, selected: bool) -> bool {
    row_hovered || selected
}

fn star_button(ui: &mut egui::Ui, theme: &Theme, on: bool, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::Vec2::splat(22.0), Sense::click());
    let r = &theme.roles;
    let colour = if on {
        r.warning
    } else if resp.hovered() {
        r.text_secondary
    } else {
        r.text_disabled
    };
    paint_star(ui.painter(), rect.center(), rect.width() * 0.34, colour, on);
    resp.on_hover_text(tip)
}

/// Five-pointed star: a triangle fan when filled, a closed outline otherwise.
pub fn paint_star(painter: &egui::Painter, c: Pos2, radius: f32, colour: Color32, filled: bool) {
    let pts: Vec<Pos2> = (0..10)
        .map(|i| {
            let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
            let rad = if i % 2 == 0 { radius } else { radius * 0.42 };
            c + egui::vec2(a.cos(), a.sin()) * rad
        })
        .collect();
    if filled {
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(c, colour);
        for p in &pts {
            mesh.colored_vertex(*p, colour);
        }
        for i in 0..10u32 {
            mesh.add_triangle(0, 1 + i, 1 + (i + 1) % 10);
        }
        painter.add(egui::Shape::mesh(mesh));
    } else {
        painter.add(egui::Shape::closed_line(pts, egui::Stroke::new(1.25, colour)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_button_shows_on_hover_and_on_the_selected_row() {
        assert!(!add_visible(false, false));
        assert!(add_visible(true, false));
        assert!(add_visible(false, true));
    }

    fn keys(rels: &[&str]) -> Vec<(String, String)> {
        rels.iter().map(|r| (r.to_string(), r.to_lowercase())).collect()
    }

    #[test]
    fn rows_group_by_folder_and_collapse() {
        let k = keys(&["boom.wav", "drums/Kick.wav", "drums/snare.wav", "fx/air/whoosh.ogg"]);
        let none = BTreeSet::new();
        let all = rows(&k, |_| false, "", false, &none);
        assert_eq!(
            all,
            [
                Row::Entry(0),
                Row::Header("drums".into()),
                Row::Entry(1),
                Row::Entry(2),
                Row::Header("fx/air".into()),
                Row::Entry(3)
            ]
        );
        let collapsed: BTreeSet<String> = ["drums".to_string()].into();
        let some = rows(&k, |_| false, "", false, &collapsed);
        assert_eq!(some.len(), 4, "drums shows only its header");
        assert!(!some.contains(&Row::Entry(1)));
    }

    #[test]
    fn search_matches_every_word_and_opens_collapsed_folders() {
        let k = keys(&["drums/Kick Big.wav", "drums/snare.wav", "kick.wav"]);
        let collapsed: BTreeSet<String> = ["drums".to_string()].into();
        let hits = rows(&k, |_| false, "KICK  big", false, &collapsed);
        assert_eq!(hits, [Row::Header("drums".into()), Row::Entry(0)]);
        assert_eq!(rows(&k, |_| false, "nothing", false, &collapsed), []);
        let kick = rows(&k, |_| false, "kick", false, &collapsed);
        assert_eq!(kick, [Row::Entry(2), Row::Header("drums".into()), Row::Entry(0)]);
    }

    #[test]
    fn favourites_filter() {
        let k = keys(&["a.wav", "d/b.wav", "d/c.wav"]);
        let none = BTreeSet::new();
        let favs = rows(&k, |i| i == 2, "", true, &none);
        assert_eq!(favs, [Row::Header("d".into()), Row::Entry(2)]);
        assert_eq!(rows(&k, |_| false, "", true, &none), []);
    }

    #[test]
    fn lengths_read_naturally() {
        assert_eq!(length_label(0.25), "0.2 s");
        assert_eq!(length_label(3.04), "3.0 s");
        assert_eq!(length_label(75.0), "1:15");
    }
}
