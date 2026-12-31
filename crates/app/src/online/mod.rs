//! The media panel's "Online" tab: sounds and themes other people shared on
//! the community site (`community/` in the repository), to listen to, look at
//! and install.
//!
//! **Nothing is asked of the site until the tab is shown**, and then only for
//! what is on it ([`net`]). There is no signing in and no uploading here.
//! Requests run on helper threads; answers come back over one channel, tagged
//! with the list they belong to. A sound goes to `online/` in the cache folder
//! to be heard and to My sounds to be kept; a theme is read by the same strict
//! reader as an imported file and added to the user's themes.

mod json;
pub mod net;

use crate::app::EditorApp;
use crate::icons::Icon;
use crate::style;
use crate::theme::Theme;
use crate::themes::{ThemeData, file as theme_file, store};
use crate::widgets;
use crossbeam_channel::{Receiver, Sender};
use egui::{RichText, Sense, Vec2};
use net::{Ask, Item, Kind, Sort};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The most the listened-to sounds may take in the cache folder.
const CACHE_LIMIT: u64 = 100_000_000;
const ROW_H: f32 = 36.0;

/// Something a helper thread has to say. The number is the list it was for.
enum News {
    List(u32, Result<(Vec<Item>, bool), String>),
    /// Sounds of the list that are in My sounds already.
    Owned(u32, Vec<(String, PathBuf)>),
    Theme(u32, String, Result<Box<ThemeData>, String>),
    /// A sound to listen to is in the cache.
    Heard(String, Result<PathBuf, String>),
    Kept(Item, Result<PathBuf, String>),
}

/// One line of the list.
struct Entry {
    item: Item,
    /// The file in My sounds.
    owned: Option<PathBuf>,
    /// Its colours, once they arrived.
    theme: Option<Result<Box<(ThemeData, Theme)>, String>>,
}

pub struct OnlineState {
    ask: Ask,
    /// What is in the search field.
    query: String,
    entries: Vec<Entry>,
    more: bool,
    error: Option<String>,
    loading: bool,
    /// The server the list came from; `None` until the tab was first shown.
    server: Option<String>,
    /// Counts lists, so that a late answer to an old one is recognised.
    list: u32,
    stop: Arc<AtomicBool>,
    /// Uploads whose file is on its way.
    busy: BTreeSet<String>,
    /// The sound to play when it arrives.
    wanted: Option<String>,
    news: (Sender<News>, Receiver<News>),
    /// Screenshot runs: add and play something once the list is there.
    rehearse: bool,
}

impl Default for OnlineState {
    fn default() -> Self {
        Self {
            ask: Ask { page: 1, ..Default::default() },
            query: String::new(),
            entries: vec![],
            more: false,
            error: None,
            loading: false,
            server: None,
            list: 0,
            stop: Default::default(),
            busy: Default::default(),
            wanted: None,
            news: crossbeam_channel::unbounded(),
            rehearse: false,
        }
    }
}

impl OnlineState {
    /// Whether an answer is still on its way (screenshots wait for it).
    pub fn waiting(&self) -> bool {
        self.loading
            || self.rehearse
            || !self.busy.is_empty()
            || (self.ask.kind == Kind::Theme && self.entries.iter().any(|e| e.theme.is_none()))
    }

    /// Ask `server` for the list anew, or for its next page.
    fn fetch(&mut self, server: &str, more: bool, ctx: &egui::Context) {
        self.stop.store(true, Ordering::SeqCst);
        self.stop = Default::default();
        self.list += 1;
        self.server = Some(server.to_owned());
        self.error = None;
        self.loading = true;
        if more {
            self.ask.page += 1;
        } else {
            self.ask.page = 1;
            self.entries.clear();
        }
        self.more = false;
        // Colours that had not arrived when the list went on.
        let missing: Vec<Item> = self.entries.iter().filter(|e| e.theme.is_none()).map(|e| e.item.clone()).collect();
        let (list, ask, stop, tx) = (self.list, self.ask.clone(), self.stop.clone(), self.news.0.clone());
        let (server, ctx) = (server.to_owned(), ctx.clone());
        let sender = (tx.clone(), ctx.clone());
        let job = move || {
            let say = |n| {
                let _ = tx.send(n);
                ctx.request_repaint();
            };
            let got = net::list(&server, &ask, &stop);
            let mut items = got.as_ref().map(|(i, _)| i.clone()).unwrap_or_default();
            say(News::List(list, got));
            match ask.kind {
                Kind::Sound => {
                    if let Some(dir) = crate::sounds_ui::own_folder() {
                        say(News::Owned(list, owned(&dir, &items)));
                    }
                }
                Kind::Theme => {
                    items.splice(0..0, missing);
                    for item in items {
                        if stop.load(Ordering::SeqCst) {
                            return;
                        }
                        say(News::Theme(list, item.id.clone(), theme_of(&server, &item, false, &stop)));
                    }
                }
            }
        };
        let failed = move |why: void_media::guard::Panicked| {
            let _ = sender.0.send(News::List(list, Err(why.to_string())));
            sender.1.request_repaint();
        };
        if let Err(e) = void_media::guard::spawn_with("online-list", "the online list", job, failed) {
            self.loading = false;
            self.error = Some(e.to_string());
        }
    }

    /// Run `job` for `item` on a helper thread and send what it says.
    fn fetch_file(&mut self, item: &Item, ctx: &egui::Context, job: impl FnOnce() -> News + Send + 'static) {
        if !self.busy.insert(item.id.clone()) {
            return;
        }
        let (tx, ctx) = (self.news.0.clone(), ctx.clone());
        let (gone, id) = ((tx.clone(), ctx.clone()), item.id.clone());
        let send = move |n| {
            let _ = tx.send(n);
            ctx.request_repaint();
        };
        let failed = move |why: void_media::guard::Panicked| {
            let _ = gone.0.send(News::Heard(id, Err(why.to_string())));
            gone.1.request_repaint();
        };
        if void_media::guard::spawn_with("online-file", "the download", move || send(job()), failed).is_err() {
            self.busy.remove(&item.id);
        }
    }

    fn entry(&mut self, id: &str) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.item.id == id)
    }
}

// ------------------------------------------------------------ on the helpers

/// The sounds of `items` that are in `dir`, byte for byte.
fn owned(dir: &Path, items: &[Item]) -> Vec<(String, PathBuf)> {
    let Ok(files) = std::fs::read_dir(dir) else { return vec![] };
    let mut found = vec![];
    for f in files.flatten() {
        let Ok(size) = f.metadata().map(|m| m.len()) else { continue };
        for item in items.iter().filter(|i| i.size == size) {
            if std::fs::read(f.path()).is_ok_and(|d| net::is_file_of(&d, item)) {
                found.push((item.id.clone(), f.path()));
            }
        }
    }
    found
}

fn theme_of(server: &str, item: &Item, install: bool, stop: &AtomicBool) -> Result<Box<ThemeData>, String> {
    let data = net::file(server, item, install, stop)?;
    let mut theme = theme_file::parse(&data)?;
    if theme.author.is_empty() {
        theme.author = item.author.clone();
    }
    Ok(Box::new(theme))
}

/// `data` really is a sound the editor can read.
fn check_sound(path: &Path, data: &[u8]) -> Result<(), String> {
    let heard = net::looks_like_mp3(data)
        && void_media::guard::catch("checking a sound", || void_engine::decode_sound_preview(path, 8_000))
            .is_ok_and(|r| r.is_ok_and(|s| !s.is_empty()));
    if heard { Ok(()) } else { Err("The file is not a sound that can be read.".into()) }
}

/// `item` in the cache folder, from there or from the site.
fn listen(server: &str, item: &Item, install: bool) -> Result<PathBuf, String> {
    let dir = void_media::paths::cache().ok_or("There is no cache folder.")?.join("online");
    let path = dir.join(format!("{}.mp3", item.sha256));
    if !install && std::fs::read(&path).is_ok_and(|d| net::is_file_of(&d, item)) {
        void_engine::disk_cache::touch(&path);
        return Ok(path);
    }
    let data = net::file(server, item, install, &AtomicBool::new(false))?;
    let fail = |e: std::io::Error| format!("The sound can't be saved: {e}.");
    std::fs::create_dir_all(&dir).map_err(fail)?;
    let _held = void_engine::disk_cache::hold(&path);
    void_core::file::write_atomic(&path, &data).map_err(fail)?;
    if let Err(e) = check_sound(&path, &data) {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    void_engine::disk_cache::prune(&dir, CACHE_LIMIT, &|_| false);
    Ok(path)
}

/// A file name from a title: one path component on every system.
fn stem(title: &str) -> String {
    let s = crate::fs_util::safe_file_name(title, true);
    let s = s.trim_start_matches('.').trim();
    if s.is_empty() { "Sound".into() } else { s.into() }
}

/// Put `item` into My sounds (`dir`), and note whom to credit.
fn keep(server: &str, item: &Item, dir: &Path) -> Result<PathBuf, String> {
    let from = listen(server, item, true)?;
    let fail = |e: std::io::Error| format!("The sound can't be added: {e}.");
    let to = crate::sounds_ui::copy_named(&from, dir, &stem(&item.title), "mp3").map_err(fail)?;
    if let Err(e) = note_credit(dir, &to, item, server) {
        log::warn!("noting the credit of {}: {e}", to.display());
    }
    Ok(to)
}

/// The list of whom the downloaded sounds are by, next to them.
pub const CREDITS: &str = "Credits.txt";

fn note_credit(dir: &Path, file: &Path, item: &Item, server: &str) -> std::io::Result<()> {
    let path = dir.join(CREDITS);
    let mut text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            "Sounds from the Online tab: file, title, author, licence, page\n".into()
        }
        Err(e) => return Err(e),
    };
    let file = file.file_name().unwrap_or_default().to_string_lossy();
    let line = format!(
        "{file}: \"{}\" by {}, {}, {}\n",
        item.title,
        item.author,
        item.licence.label(),
        net::page_url(server, item)
    );
    if text.contains(&line) {
        return Ok(());
    }
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&line);
    void_core::file::write_atomic(&path, text.as_bytes())
}

// ------------------------------------------------------------------- the tab

/// Take in what the helpers said.
fn poll(app: &mut EditorApp, ctx: &egui::Context) {
    while let Ok(n) = app.panels.online.news.1.try_recv() {
        let state = &mut app.panels.online;
        match n {
            News::List(list, got) if list == state.list => {
                state.loading = false;
                match got {
                    Ok((items, more)) => {
                        state.more = more;
                        // An upload since the last page moves the pages along.
                        for item in items {
                            if state.entry(&item.id).is_none() {
                                state.entries.push(Entry { item, owned: None, theme: None });
                            }
                        }
                    }
                    Err(e) => {
                        state.error = Some(e);
                        if state.ask.page > 1 {
                            state.ask.page -= 1;
                            state.more = true;
                        }
                    }
                }
            }
            News::Owned(list, found) if list == state.list => {
                for (id, path) in found {
                    if let Some(e) = state.entry(&id) {
                        e.owned = Some(path);
                    }
                }
            }
            News::Theme(list, id, got) if list == state.list => {
                if let Some(e) = state.entry(&id) {
                    e.theme = Some(got.map(|d| {
                        let look = d.resolve();
                        Box::new((*d, look))
                    }));
                }
            }
            News::List(..) | News::Owned(..) | News::Theme(..) => {}
            News::Heard(id, got) => {
                state.busy.remove(&id);
                match got {
                    Ok(path) if state.wanted.as_ref() == Some(&id) => {
                        state.wanted = None;
                        crate::sounds_ui::toggle_preview(app, path, ctx);
                    }
                    Ok(_) => {}
                    Err(e) => {
                        state.wanted = None;
                        app.status = Some(e);
                    }
                }
            }
            News::Kept(item, got) => {
                state.busy.remove(&item.id);
                app.status = Some(match got {
                    Ok(path) => {
                        if let Some(e) = state.entry(&item.id) {
                            e.owned = Some(path);
                        }
                        app.panels.sounds.own_changed();
                        let credit = match item.licence {
                            net::Licence::Cc0 => String::new(),
                            _ => format!(". Credit {} where you publish your video", item.author),
                        };
                        format!("Added \"{}\" to My sounds{credit}", item.title)
                    }
                    Err(e) => e,
                });
            }
        }
    }
}

/// What was clicked in the list.
enum Do {
    Listen(usize),
    Keep(usize),
    Place(PathBuf),
    AddTheme(usize),
    UseTheme(String),
    Open(usize),
    More,
}

/// Draw the tab body (below the tab strip).
pub fn show(app: &mut EditorApp, ui: &mut egui::Ui) {
    let theme = app.theme.clone();
    let r = theme.roles.clone();
    let ctx = ui.ctx().clone();
    poll(app, &ctx);
    crate::sounds_ui::poll_preview(app);
    // A setting that isn't an address any more stands for the usual one.
    let server = net::server(&app.settings.community_server).unwrap_or_else(|| net::DEFAULT_SERVER.into());
    let state = &mut app.panels.online;
    // Opening the tab is what asks for the list; so does another address.
    let mut fetch = state.server.as_deref() != Some(server.as_str());

    let mut kind = state.ask.kind;
    if widgets::segmented(ui, &theme, &mut kind, &[(Kind::Sound, "Sounds"), (Kind::Theme, "Themes")]) {
        state.ask.kind = kind;
        state.wanted = None;
        fetch = true;
    }
    ui.horizontal(|ui| {
        let w = ui.available_width();
        let hint = if kind == Kind::Sound { "Search sounds, then Enter" } else { "Search themes, then Enter" };
        let edit = widgets::text_edit(&mut state.query).hint_text(hint).char_limit(60).desired_width(w);
        let field = ui.add(edit);
        // Only a finished search is sent, not every letter of it.
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let cleared = state.query.is_empty() && field.changed();
        if (entered || cleared) && state.query.trim() != state.ask.query {
            state.ask.query = state.query.trim().to_owned();
            fetch = true;
        }
    });
    ui.horizontal(|ui| {
        let mut sort = state.ask.sort;
        if widgets::segmented(ui, &theme, &mut sort, &[(Sort::New, "New"), (Sort::Popular, "Popular")]) {
            state.ask.sort = sort;
            fetch = true;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if state.loading {
                widgets::spinner(ui, &theme);
            } else if widgets::icon_button(ui, &theme, Icon::Reset, || "Load the list again".into()).clicked() {
                fetch = true;
            }
        });
    });
    if kind == Kind::Sound {
        crate::sounds_ui::preview_volume(app, ui, &theme);
    }
    ui.add_space(style::S2);
    let state = &mut app.panels.online;
    if fetch {
        state.fetch(&server, false, &ctx);
    }

    if state.entries.is_empty() {
        if let Some(why) = state.error.clone() {
            // The invitation takes all the height it is given: leave the footer its line.
            let high = ui.available_height();
            let room = if high.is_finite() { (high - 24.0).max(ROW_H) } else { 5.0 * ROW_H };
            let title = "The community site can't be shown";
            let again = ui.scope(|ui| {
                ui.set_max_height(room);
                crate::sounds_ui::invitation(ui, &theme, title, &why, "Try again", true)
            });
            if again.inner {
                state.fetch(&server, false, &ctx);
            }
        } else if !state.loading {
            let text = if state.ask.query.is_empty() { "Nothing has been shared yet" } else { "Nothing matches" };
            ui.add(egui::Label::new(RichText::new(text).color(r.text_hint)).wrap());
        }
        footer(app, ui, &theme, &server);
        return;
    }
    let mut todo = None;
    let room = (ui.available_height() - 24.0).max(ROW_H);
    egui::ScrollArea::vertical().auto_shrink([false, true]).max_height(room).id_salt(("online", kind)).show(ui, |ui| {
        for i in 0..app.panels.online.entries.len() {
            let done = match kind {
                Kind::Sound => sound_row(app, ui, &theme, i),
                Kind::Theme => theme_row(app, ui, &theme, i),
            };
            todo = done.or(todo.take());
        }
        let state = &app.panels.online;
        if let Some(e) = &state.error {
            ui.add(egui::Label::new(RichText::new(e).size(style::TEXT_SMALL).color(r.warning)).wrap());
        }
        if state.more && !state.loading && widgets::button(ui, "Show more").clicked() {
            todo = Some(Do::More);
        }
    });
    footer(app, ui, &theme, &server);
    if let Some(todo) = todo {
        act(app, &ctx, &server, todo);
    }
    let state = &mut app.panels.online;
    if state.rehearse && !state.loading && state.entries.iter().all(|e| kind == Kind::Sound || e.theme.is_some()) {
        state.rehearse = false;
        match kind {
            Kind::Sound => [Do::Keep(0), Do::Keep(1), Do::Listen(2)].map(|d| act(app, &ctx, &server, d)),
            Kind::Theme => {
                [Do::AddTheme(0), Do::AddTheme(1), Do::UseTheme("Ember".into())].map(|d| act(app, &ctx, &server, d))
            }
        };
    }
    if app.panels.sounds.previewing().is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

/// Whose files these are, and the way to the site.
fn footer(app: &EditorApp, ui: &mut egui::Ui, theme: &Theme, server: &str) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::small_button(ui, "Open website").on_hover_text("Share your own there").clicked() {
                app.opener.open_url(server);
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let from = RichText::new(format!("From {}", net::host(server)));
                ui.add(egui::Label::new(from.size(style::TEXT_MICRO).color(theme.roles.text_hint)).truncate())
                    .on_hover_text(
                        "Shared by other people, not checked by Void Editor. The site is asked only while this tab is \
                         used. It is sent your search and which file you want, and sees your IP address, like any \
                         website.",
                    );
            });
        });
    });
}

fn act(app: &mut EditorApp, ctx: &egui::Context, server: &str, todo: Do) {
    let item = |app: &EditorApp, i: usize| app.panels.online.entries[i].item.clone();
    match todo {
        Do::More => app.panels.online.fetch(server, true, ctx),
        Do::Open(i) => {
            let url = net::page_url(server, &item(app, i));
            app.opener.open_url(&url);
        }
        Do::Listen(i) => {
            let it = item(app, i);
            if is_playing(app, &it) || app.panels.online.wanted.as_ref() == Some(&it.id) {
                app.panels.online.wanted = None;
                app.panels.sounds.stop_preview(&app.player);
                return;
            }
            app.panels.sounds.stop_preview(&app.player);
            app.panels.online.wanted = Some(it.id.clone());
            let (server, job) = (server.to_owned(), it.clone());
            app.panels.online.fetch_file(&it, ctx, move || News::Heard(job.id.clone(), listen(&server, &job, false)));
        }
        Do::Keep(i) => {
            let Some(dir) = crate::sounds_ui::own_folder() else { return };
            let (it, server) = (item(app, i), server.to_owned());
            let job = it.clone();
            app.panels.online.fetch_file(&it, ctx, move || {
                let got = keep(&server, &job, &dir);
                News::Kept(job, got)
            });
        }
        Do::Place(path) => {
            app.panels.sounds.stop_preview(&app.player);
            app.place_sound(&path, app.player.position(), 0);
        }
        Do::AddTheme(i) => {
            let Some(Ok(t)) = &app.panels.online.entries[i].theme else { return };
            let data = t.0.clone();
            app.status = Some(match app.windows.themes.store().add(data) {
                Ok(stem) => {
                    let name = app.windows.themes.store().get(&stem).map_or(stem.clone(), |c| c.data.name.clone());
                    // Its colours are here already: this request is for the site's count.
                    let (it, server) = (item(app, i), server.to_owned());
                    let _ = void_media::guard::spawn("online-count", "counting a download", move || {
                        let _ = net::file(&server, &it, true, &AtomicBool::new(false));
                    });
                    format!("Added the theme \"{name}\". Click Use to switch to it")
                }
                Err(e) => e,
            });
        }
        Do::UseTheme(stem) => {
            crate::themes::ui::select(app, ctx, store::custom_id(&stem));
        }
    }
}

/// `item` is what the preview plays or loads.
fn is_playing(app: &EditorApp, item: &Item) -> bool {
    app.panels.sounds.previewing().and_then(|p| p.file_stem()).is_some_and(|s| s.to_str() == Some(item.sha256.as_str()))
}

/// The name over a smaller second line.
fn two_lines(ui: &mut egui::Ui, theme: &Theme, name: &str, under: &str) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.add_space(1.0);
        ui.add(egui::Label::new(RichText::new(name).color(theme.roles.text)).selectable(false).truncate());
        let under = RichText::new(under).size(style::TEXT_MICRO).color(theme.roles.text_hint);
        ui.add(egui::Label::new(under).selectable(false).truncate());
    });
}

/// What the pointer over an entry tells, and its menu.
fn about(resp: egui::Response, item: &Item, i: usize, todo: &mut Option<Do>) {
    let mut open = false;
    widgets::context_menu(&resp, |ui| {
        if widgets::button(ui, "Open its page (to report it, for example)").clicked() {
            open = true;
            ui.close();
        }
    });
    if open {
        *todo = Some(Do::Open(i));
    }
    let more = if item.description.is_empty() { String::new() } else { format!("\n\n{}", item.description) };
    let licence = item.licence;
    resp.on_hover_text(format!("{} by {}\n{}: {}{more}", item.title, item.author, licence.label(), licence.meaning()));
}

fn sound_row(app: &mut EditorApp, ui: &mut egui::Ui, theme: &Theme, i: usize) -> Option<Do> {
    let mut todo = None;
    let state = &app.panels.online;
    let e = &state.entries[i];
    let playing = is_playing(app, &e.item);
    let coming = state.wanted.as_ref() == Some(&e.item.id);
    let keeping = state.busy.contains(&e.item.id) && !coming;
    let id = ui.make_persistent_id(("online-sound", &e.item.id));
    ui.push_id(id, |ui| {
        ui.horizontal(|ui| {
            ui.set_height(ROW_H);
            let icon = if playing || coming { Icon::Pause } else { Icon::Play };
            let tip = || if playing || coming { "Stop".into() } else { "Listen".into() };
            if widgets::icon_button(ui, theme, icon, tip).clicked() {
                todo = Some(Do::Listen(i));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                match &e.owned {
                    Some(path) => {
                        if widgets::icon_button(ui, theme, Icon::Plus, || "Add at playhead".into()).clicked() {
                            todo = Some(Do::Place(path.clone()));
                        }
                        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(style::icon_button()), Sense::hover());
                        crate::icons::paint(ui.painter(), rect.shrink(4.0), Icon::Check, theme.roles.accent);
                        resp.on_hover_text("In My sounds");
                    }
                    None if keeping || coming => {
                        widgets::spinner(ui, theme);
                    }
                    None => {
                        if widgets::icon_button(ui, theme, Icon::Import, || "Add to My sounds".into()).clicked() {
                            todo = Some(Do::Keep(i));
                        }
                    }
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let it = &e.item;
                    let length = crate::sounds_ui::length_label(it.seconds);
                    let resp = ui
                        .scope(|ui| {
                            two_lines(ui, theme, &it.title, &format!("{length}  {}  {}", it.licence.label(), it.author))
                        })
                        .response
                        .interact(Sense::click());
                    if resp.clicked() {
                        todo = Some(Do::Listen(i));
                    }
                    about(resp, it, i, &mut todo);
                });
            });
        });
    });
    todo
}

fn theme_row(app: &mut EditorApp, ui: &mut egui::Ui, theme: &Theme, i: usize) -> Option<Do> {
    let mut todo = None;
    // The same colours among the user's themes, whatever they are called there.
    let own = match &app.panels.online.entries[i].theme {
        Some(Ok(t)) => app.windows.themes.store().same_colours(&t.0).map(str::to_owned),
        _ => None,
    };
    let e = &app.panels.online.entries[i];
    let id = ui.make_persistent_id(("online-theme", &e.item.id));
    ui.push_id(id, |ui| {
        ui.horizontal(|ui| {
            ui.set_height(ROW_H);
            let (strip, _) = ui.allocate_exact_size(Vec2::new(7.0 * 9.0, 22.0), Sense::hover());
            match &e.theme {
                Some(Ok(t)) => {
                    for (n, c) in crate::themes::swatches(&t.1).into_iter().enumerate() {
                        let at = strip.left_top() + Vec2::new(9.0 * n as f32, 0.0);
                        let cell = egui::Rect::from_min_size(at, Vec2::new(9.0, 22.0));
                        ui.painter().add(crate::looks::real_colour(cell, 0.0, c));
                    }
                }
                _ => {
                    ui.painter().rect_filled(strip, 0.0, theme.roles.widget);
                }
            }
            let edge = egui::Stroke::new(1.0, theme.roles.border);
            ui.painter().rect_stroke(strip, 0.0, edge, egui::StrokeKind::Outside);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                match (&e.theme, own) {
                    (None, _) => {
                        widgets::spinner(ui, theme);
                    }
                    (Some(Err(why)), _) => {
                        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(style::icon_button()), Sense::hover());
                        crate::icons::paint(ui.painter(), rect.shrink(4.0), Icon::Warning, theme.roles.warning);
                        resp.on_hover_text(format!("This theme can't be used. {why}"));
                    }
                    (Some(Ok(_)), None) => {
                        if widgets::button(ui, "Add").on_hover_text("Add it to your themes").clicked() {
                            todo = Some(Do::AddTheme(i));
                        }
                    }
                    (Some(Ok(_)), Some(stem)) if store::custom_id(&stem) == app.settings.theme => {
                        ui.label(RichText::new("In use").size(style::TEXT_SMALL).color(theme.roles.text_hint));
                    }
                    (Some(Ok(_)), Some(stem)) => {
                        let tip = "Switch to it now. Your themes are in Preferences, Appearance";
                        if widgets::button(ui, "Use").on_hover_text(tip).clicked() {
                            todo = Some(Do::UseTheme(stem));
                        }
                    }
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let it = &e.item;
                    let resp = ui
                        .scope(|ui| two_lines(ui, theme, &it.title, &format!("{}  {}", it.licence.label(), it.author)))
                        .response
                        .interact(Sense::click());
                    about(resp, it, i, &mut todo);
                });
            });
        });
    });
    todo
}

impl EditorApp {
    /// Screenshot runs: the Online tab on `$VOID_COMMUNITY_SERVER` (not saved).
    /// `use_it`: with some of it added.
    pub fn show_online_for_screenshot(&mut self, kind: Kind, use_it: bool) {
        self.panels.online.rehearse = use_it;
        self.panels.sounds.tab = crate::sounds_ui::MediaTab::Online;
        self.panels.online.ask.kind = kind;
        if let Ok(s) = std::env::var("VOID_COMMUNITY_SERVER") {
            self.settings.community_server = s;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::net::tests::{item, serve};
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("void-online-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn titles_become_plain_file_names() {
        for (title, name) in [
            ("Whoosh, soft", "Whoosh, soft"),
            ("../../x", "-..-x"),
            ("C:\\Windows\\x", "C--Windows-x"),
            ("CON", "CON_"),
            ("...", "Sound"),
            ("a/b", "a-b"),
        ] {
            assert_eq!(stem(title), name);
            assert_eq!(Path::new(&stem(title)).components().count(), 1);
        }
    }

    #[test]
    fn credits_are_noted_once() {
        let d = dir("credits");
        let it = item(b"x");
        for _ in 0..2 {
            note_credit(&d, &d.join("A.mp3"), &it, "https://a").unwrap();
        }
        note_credit(&d, &d.join("B.mp3"), &it, "https://a").unwrap();
        let text = std::fs::read_to_string(d.join(CREDITS)).unwrap();
        assert_eq!(text.lines().count(), 3);
        assert!(text.contains("A.mp3: \"A\" by B, CC0, https://a/item/0123456789abcdef\n"));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn sounds_already_there_are_recognised_by_content() {
        let d = dir("owned");
        std::fs::write(d.join("renamed.mp3"), b"same").unwrap();
        std::fs::write(d.join("other.mp3"), b"diff").unwrap();
        assert_eq!(owned(&d, &[item(b"same"), item(b"none")]), [("0123456789abcdef".into(), d.join("renamed.mp3"))]);
        assert!(owned(&d.join("missing"), &[item(b"same")]).is_empty());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_download_that_is_no_sound_is_refused() {
        let d = dir("sound");
        for data in [&b"MZ this is a program"[..], b"<script>", b"\xff\xfb\x90\0 not really", b""] {
            let p = d.join("x.mp3");
            std::fs::write(&p, data).unwrap();
            assert!(check_sound(&p, data).is_err());
        }
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn themes_go_through_the_strict_reader() {
        let good = b"theme_version = 1\nname = \"N\"\n[accent]\naccent = \"#112233\"\n".to_vec();
        let bad = b"theme_version = 1\nname = \"N\"\n[accent]\naccent = \"red\"\n".to_vec();
        for (data, ok) in [(good, true), (bad, false), (b"\xff\0\xfe".to_vec(), false)] {
            let it = item(&data);
            let (at, _) = serve(move |_| ("200 OK", data.clone()));
            let got = theme_of(&at, &it, false, &AtomicBool::new(false));
            assert_eq!(got.is_ok(), ok);
            if let Ok(t) = got {
                assert_eq!((t.name.as_str(), t.author.as_str()), ("N", "B"), "credited to who shared it");
            }
        }
    }

    /// The list of colours the site checks themes against is the editor's.
    #[test]
    fn the_site_knows_the_same_theme_format() {
        let j = json::parse(include_str!("../../../../community/src/theme-schema.json")).unwrap();
        let tokens = j.get("groups").unwrap();
        let mut count = 0;
        for t in crate::themes::TOKENS.iter() {
            let json::Json::Object(_) = tokens else { panic!("colours by group") };
            let group = tokens.get(t.group.key()).unwrap_or_else(|| panic!("{} is missing", t.group.key()));
            let json::Json::List(keys) = group else { panic!("a list per group") };
            assert!(keys.contains(&json::Json::Text(t.key.into())), "{}.{} is missing", t.group.key(), t.key);
            count += 1;
        }
        let json::Json::Object(groups) = tokens else { unreachable!() };
        let all: usize = groups.iter().map(|(_, k)| if let json::Json::List(k) = k { k.len() } else { 0 }).sum();
        assert_eq!(all, count, "the site allows a colour the editor doesn't have");
        let json::Json::Object(style) = j.get("style").unwrap() else { panic!("the numbers") };
        assert_eq!(style.len(), crate::themes::STYLE.len());
        for k in crate::themes::STYLE {
            let range = [k.min, k.max].map(|v| json::Json::Number(v.into()));
            assert_eq!(j.get("style").unwrap().get(k.key), Some(&json::Json::List(range.to_vec())), "{}", k.key);
        }
    }
}
