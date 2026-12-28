//! "Update now": the update pop-up's contents (also opened from the status
//! bar notice and Preferences > Privacy), and restarting into the new version.
//!
//! The pop-up shows what `update::install` is doing. The restart happens by
//! itself only when nothing is unsaved, no job runs and the editor is idle;
//! otherwise the pop-up says what it waits for and has a button.

use crate::app::EditorApp;
use crate::notices::UpdateChoice;
use crate::session::Pending;
use crate::update::install::{self, Stage};
use egui::RichText;

/// A job a restart would cut off, in words; `None` when none runs.
pub fn restart_blocker(app: &EditorApp) -> Option<&'static str> {
    let w = &app.windows;
    if app.export.dialog.busy() || app.export.queue.running() {
        Some("An export is running. You can restart when it is done.")
    } else if w.captions.running() {
        Some("Captions are being made. You can restart when they are done.")
    } else if w.silence.running() || w.frame_job.is_some() {
        Some("The editor is still working on something. You can restart when it is done.")
    } else {
        None
    }
}

/// Install the prepared update and close the editor. Does nothing (the
/// pop-up explains) while a job runs or something is unsaved.
pub fn restart(app: &mut EditorApp, ctx: &egui::Context) {
    if restart_blocker(app).is_some() || app.session.dirty() {
        return;
    }
    let Stage::Ready(ready) = app.jobs.installer.stage() else { return };
    let Some(prepared) = ready.lock().take() else { return };
    match crate::update::restart::apply(prepared, app.session.path.clone()) {
        Ok(()) => {
            app.session.quit_confirmed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        Err(e) => app.jobs.installer.fail(e),
    }
}

/// How long the pop-up says what will happen before the editor closes by itself.
const RESTART_AFTER: std::time::Duration = std::time::Duration::from_secs(5);

/// The last update was not installed: open the pop-up with the reason, the
/// release page and the log. It opens for this version only once per start.
pub fn show_failure(app: &mut EditorApp, failed: crate::update::restart::Failed) {
    let url = format!("{}/tag/{}", crate::update::RELEASES_URL, failed.tag);
    app.windows.notices.update.open_now(crate::update::Release { tag: failed.tag, url });
    app.jobs.installer.fail(failed.why);
}

/// Every frame: restart once the update is ready and nothing is in the way.
pub fn step(app: &mut EditorApp, ctx: &egui::Context) {
    // Debug builds: click "Update now" for a test that has no hands.
    #[cfg(debug_assertions)]
    if std::env::var_os("VOID_UPDATE_AUTO").is_some()
        && matches!(app.jobs.installer.stage(), Stage::Idle)
        && let Some(release) = crate::update::notice(&app.settings)
    {
        app.windows.notices.update.open = Some(release.clone());
        app.jobs.installer.start(&release.tag, ctx);
    }
    // The updated version has been up for a while: it works.
    if let Some(since) = app.launch.confirm_update {
        match crate::update::restart::CONFIRM_AFTER.checked_sub(since.elapsed()) {
            Some(left) if !left.is_zero() => ctx.request_repaint_after(left),
            _ => {
                app.launch.confirm_update = None;
                crate::update::restart::confirm();
            }
        }
    }
    if matches!(app.jobs.installer.stage(), Stage::Ready(_)) && !app.session.quit_confirmed {
        let waited = app.jobs.installer.ready_for(std::time::Instant::now()) >= RESTART_AFTER;
        if waited && restart_blocker(app).is_none() && !app.session.dirty() && crate::notices::editor_idle(app, ctx) {
            restart(app, ctx);
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
}

/// The status bar's text while an update is under way.
pub fn status_line(app: &EditorApp) -> Option<String> {
    match app.jobs.installer.stage() {
        Stage::Downloading(done, Some(total)) if total > 0 => {
            Some(format!("Downloading update: {}%", done.min(total) * 100 / total))
        }
        Stage::Downloading(..) => Some("Downloading update".into()),
        Stage::Checking => Some("Checking the update".into()),
        Stage::Ready(_) => Some("Restart to finish the update".into()),
        Stage::Failed(_) => Some("The update failed".into()),
        Stage::Idle => None,
    }
}

/// Open the pop-up for the release the status bar names.
pub fn open(app: &mut EditorApp) {
    if let Some(release) = crate::update::notice(&app.settings) {
        app.windows.notices.update.open = Some(release);
    }
}

/// Draw the pop-up while it is open.
pub fn popup(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(release) = app.windows.notices.update.open.clone() else { return };
    let theme = app.theme.clone();
    let r = &theme.roles;
    let stage = app.jobs.installer.stage();
    let manual = install::kind().manual();
    let blocker = restart_blocker(app);
    let dirty = app.session.dirty();
    let mut open = true;
    let mut choice = None;
    let (mut start, mut cancel, mut restart_now, mut show_log, mut copy) = (false, false, false, false, None);
    let small = |t: String, c| egui::Label::new(RichText::new(t).size(crate::style::TEXT_SMALL).color(c)).wrap();
    let area = crate::widgets::dialog_area(ctx);
    // Wide enough for the four buttons in one row.
    const WIDTH: f32 = 460.0;
    crate::widgets::dialog_window(ctx, "Update available", WIDTH)
        .id(egui::Id::unique("update-popup"))
        .title_bar(false)
        .default_pos(egui::pos2(area.center().x - WIDTH / 2.0, area.top() + crate::style::S16))
        .show(ctx, |ui| {
            crate::widgets::window_title(ui, "Update available", &mut open);
            crate::widgets::dialog_spacing(ui);
            ui.label(
                RichText::new(format!("Void Editor {} is available.", release.tag))
                    .font(crate::style::semibold(crate::style::TEXT_BODY))
                    .color(r.text),
            );
            match &stage {
                Stage::Idle => {
                    let have = format!("You have {}. ", env!("CARGO_PKG_VERSION"));
                    match &manual {
                        None => {
                            let what = "Update now downloads the new version from GitHub, checks it, installs it and \
                                        restarts the editor. Your projects and settings stay as they are.";
                            ui.add(small(have + what, r.text_hint));
                        }
                        Some(m) => {
                            ui.add(small(have + m.text, r.text_hint));
                            if let Some(c) = &m.command {
                                ui.horizontal(|ui| {
                                    let font = crate::style::mono(crate::style::TEXT_BODY);
                                    ui.label(RichText::new(c.as_str()).font(font).color(r.text));
                                    if crate::widgets::button(ui, "Copy").clicked() {
                                        copy = Some(c.clone());
                                    }
                                });
                            }
                        }
                    }
                }
                Stage::Downloading(done, total) => {
                    let mb = |b: u64| b as f64 / 1e6;
                    let text = match total {
                        Some(t) => format!("Downloading: {:.0} of {:.0} MB", mb(*done), mb(*t)),
                        None => format!("Downloading: {:.0} MB", mb(*done)),
                    };
                    ui.add(small(text, r.text_secondary));
                    let f = total.filter(|t| *t > 0).map_or(0.0, |t| *done as f32 / t as f32);
                    ui.add(crate::widgets::progress_bar(ui, &theme, f));
                }
                Stage::Checking => {
                    ui.horizontal(|ui| {
                        crate::widgets::spinner(ui, &theme);
                        ui.add(small("Checking the download…".into(), r.text_secondary));
                    });
                }
                Stage::Ready(_) => {
                    let text = match blocker {
                        Some(b) => format!("The update is ready. {b}"),
                        None if dirty => "The update is ready. Save your project to restart into it.".into(),
                        None => "The update is ready. The editor closes now, and opens again by itself with your \
                                 project when the update is done. You don't have to start it."
                            .into(),
                    };
                    ui.add(small(text, r.text_secondary));
                }
                Stage::Failed(e) => {
                    ui.add(small(e.clone(), r.warning));
                    show_log = crate::widgets::button(ui, "Show the log").clicked();
                }
            }
            crate::widgets::dialog_footer(ui, &theme, |ui| {
                let page = |ui: &mut egui::Ui, primary: bool| {
                    let b = if primary {
                        crate::widgets::primary_button(ui, &theme, "Open release page")
                    } else {
                        crate::widgets::button(ui, "Open release page")
                    };
                    b.on_hover_text(release.url.as_str()).clicked().then_some(UpdateChoice::Open)
                };
                match &stage {
                    Stage::Downloading(..) | Stage::Checking => {
                        cancel = crate::widgets::button(ui, "Cancel").clicked();
                    }
                    Stage::Ready(_) => {
                        ui.add_enabled_ui(blocker.is_none(), |ui| {
                            let label = if dirty { "Save and restart" } else { "Restart now" };
                            restart_now = crate::widgets::primary_button(ui, &theme, label).clicked();
                        });
                        cancel = crate::widgets::button(ui, "Cancel update").clicked();
                    }
                    Stage::Idle | Stage::Failed(_) => {
                        if manual.is_none() {
                            let label = if matches!(stage, Stage::Idle) { "Update now" } else { "Try again" };
                            start = crate::widgets::primary_button(ui, &theme, label).clicked();
                        }
                        choice = page(ui, manual.is_some());
                        if crate::widgets::button(ui, "Later").clicked() {
                            choice = Some(UpdateChoice::Later);
                        }
                        if crate::widgets::button(ui, "Skip this version").clicked() {
                            choice = Some(UpdateChoice::Skip);
                        }
                    }
                }
            });
        });
    if let Some(c) = copy {
        crate::opener::copy_text(ctx, c);
        app.status = Some("Command copied".into());
    }
    if show_log {
        app.opener.show_file(&crate::update::journal::path(&install::downloads_folder()));
    }
    if start {
        app.jobs.installer.start(&release.tag, ctx);
    }
    if cancel {
        app.jobs.installer.cancel();
    }
    if restart_now {
        if app.session.dirty() {
            // An untitled project asks for its file first, then comes back here.
            if app.save(Some(Pending::Update)) {
                restart(app, ctx);
            }
        } else {
            restart(app, ctx);
        }
    }
    let choice = match (choice, open) {
        (Some(c), _) => c,
        // The close button: an update under way goes on, the status bar shows it.
        (None, false) => UpdateChoice::Later,
        (None, true) => return,
    };
    if choice == UpdateChoice::Open {
        // The pop-up stays: only Later (or its close button) and Skip close it.
        app.opener.open_url(&release.url);
    } else if matches!(stage, Stage::Failed(_)) {
        app.jobs.installer.cancel(); // seen
    }
    if let Some(tag) = app.windows.notices.update.close(choice) {
        app.settings.update_skipped = tag;
        app.settings.save();
    }
}
