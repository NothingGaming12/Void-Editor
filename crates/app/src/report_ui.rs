//! The "Report a bug" dialog and the "crashed last time" dialog.
//!
//! Both show the exact report text in an editable box. **Nothing is sent by
//! the program**: "Open GitHub issue" opens the browser on a prefilled
//! new-issue page (the user reviews and submits it there) and "Copy report"
//! puts the text on the clipboard.

use crate::app::EditorApp;
use crate::report::{self, Kind, Redactor, ReportInput, SysInfo};
use std::path::PathBuf;

/// State of both dialogs (only one is open at a time).
#[derive(Default)]
pub struct ReportDialog {
    pub open: bool,
    kind: Option<Kind>,
    /// The report, as edited.
    pub text: String,
    /// The crash file a crash dialog shows.
    crash_file: Option<PathBuf>,
    /// The link last built and the text it was built from (hash).
    link: Option<(u64, report::IssueLink)>,
    /// The crash dialog shows a background thread's panic from this run
    /// (the program kept going), not the last run's crash.
    live: bool,
    /// Worker panics already looked at ([`void_media::guard::panic_count`]).
    seen_panics: u64,
    /// A live report was offered this run (once is enough).
    offered_live: bool,
}

fn hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// A fresh bug report: the facts and the last log lines, redacted.
pub fn bug_report_text() -> String {
    let input = ReportInput {
        description: String::new(),
        sys: SysInfo::gather(),
        crash: None,
        log: report::recent_log(report::REPORT_LOG_LINES),
    };
    report::assemble(&input, &Redactor::system())
}

impl ReportDialog {
    /// Help > Report a bug.
    pub fn open_bug(&mut self) {
        self.open = true;
        self.kind = Some(Kind::Bug);
        self.text = bug_report_text();
        self.crash_file = None;
        self.link = None;
    }

    /// The crash file from the last run (the newest unseen one).
    pub fn open_crash(&mut self, file: PathBuf) -> bool {
        let Ok(text) = std::fs::read_to_string(&file) else { return false };
        self.open = true;
        self.kind = Some(Kind::Crash);
        self.text = text;
        self.crash_file = Some(file);
        self.link = None;
        self.live = false;
        true
    }

    fn kind(&self) -> Kind {
        self.kind.unwrap_or(Kind::Bug)
    }

    /// The prefilled issue link for the current text (cached per text).
    fn link(&mut self) -> &report::IssueLink {
        let h = hash(&self.text);
        if self.link.as_ref().is_none_or(|(k, _)| *k != h) {
            let title = report::title_for(self.kind(), &self.text);
            self.link = Some((h, report::issue_url(&title, &self.text)));
        }
        &self.link.as_ref().unwrap().1
    }
}

/// At start-up: offer the crash report of the last run, if there is a new one
/// and the user hasn't switched the question off. Reads one small folder.
pub fn offer_last_crash(settings: &crate::settings::Settings, report: &mut ReportDialog) {
    if !settings.crash_ask {
        return;
    }
    let Some(dir) = crate::crash::dir() else { return };
    let pending = crate::crash::pending(&dir);
    if let Some(newest) = pending.first()
        && !report.open_crash(newest.clone())
    {
        crate::crash::mark_seen(newest);
    }
}

/// Every frame (one atomic load): when a background thread panicked this run
/// (audit bug 3; the guard already put the error in the status bar), offer
/// the crash report the panic hook just wrote, once per run, unless the user
/// switched crash questions off or a dialog is already open.
pub fn check_worker_panics(settings: &crate::settings::Settings, report: &mut ReportDialog) {
    let n = void_media::guard::panic_count();
    if n == report.seen_panics {
        return;
    }
    report.seen_panics = n;
    if report.offered_live || report.open || !settings.crash_ask {
        return;
    }
    let Some(dir) = crate::crash::dir() else { return };
    if let Some(newest) = crate::crash::pending(&dir).first()
        && report.open_crash(newest.clone())
    {
        report.live = true;
        report.offered_live = true;
    }
}

/// Draw the dialog (call every frame; cheap when closed).
pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.windows.report.open {
        return;
    }
    let theme = app.theme.clone();
    let r = theme.roles.clone();
    let crash = app.windows.report.kind() == Kind::Crash;
    let live = crash && app.windows.report.live;
    let title = match (crash, live) {
        (true, true) => "A background task failed",
        (true, false) => "Void Editor crashed last time",
        _ => "Report a bug",
    };
    let (mut open_issue, mut copy, mut reset, mut dismiss, mut never, mut folder) =
        (false, false, false, false, false, false);
    let mut keep_open = true;
    let link = app.windows.report.link().clone();
    let crash_dir = app.windows.report.crash_file.as_ref().and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let mut text = std::mem::take(&mut app.windows.report.text);
    crate::widgets::dialog_window(ctx, title, 680.0).title_bar(false).show(ctx, |ui| {
        // The width first: set after the title row, it widened the window
        // past the row, leaving the close button short of the corner.
        ui.set_width(660.0);
        crate::widgets::window_title(ui, title, &mut keep_open);
        crate::widgets::dialog_spacing(ui);
        let hint = |t: String| egui::RichText::new(t).size(crate::style::TEXT_SMALL).color(r.text_hint);
        let intro = if live {
            "A background task stopped after an internal error; Void Editor kept running and the status bar says \
             which. This report was written on your computer when it happened. Nothing has been sent."
        } else if crash {
            "Sorry about that. This report was written on your computer when the crash happened. Nothing has been sent."
        } else {
            "This report is built on your computer from the facts below and the last log lines."
        };
        ui.add(egui::Label::new(hint(intro.into())).wrap());
        ui.add(
            egui::Label::new(hint(
                "Void Editor never sends it: you choose below, and the text below is exactly what goes. Edit it or \
                 delete any part you don't want to share. Your home folder and user name are already hidden."
                    .into(),
            ))
            .wrap(),
        );
        ui.add_space(crate::style::S4);
        // The buttons under the text stay in the window.
        let room = crate::widgets::dialog_area(ctx).bottom() - ui.cursor().top() - 72.0;
        let room = room.min(crate::widgets::dialog_area(ctx).height() - 250.0).clamp(80.0, 360.0);
        egui::ScrollArea::vertical().min_scrolled_height(room).max_height(room).show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut text)
                    .font(crate::style::mono(crate::style::TEXT_SMALL))
                    .desired_rows(16)
                    .desired_width(f32::INFINITY)
                    .lock_focus(true),
            );
        });
        if link.truncated {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(
                        "Too long for a web link: \"Open GitHub issue\" will carry the start of the report and the \
                         newest log lines (the cut is noted in it), and the full report goes to your clipboard so you \
                         can paste it into the issue.",
                    )
                    .size(crate::style::TEXT_SMALL)
                    .color(r.warning),
                )
                .wrap(),
            );
        }
        crate::widgets::dialog_footer(ui, &theme, |ui| {
            if crate::widgets::primary_button(ui, &theme, "Open GitHub issue").clicked() {
                open_issue = true;
            }
            if crate::widgets::button(ui, "Copy report").clicked() {
                copy = true;
            }
            if link.truncated && crate::widgets::button(ui, "Copy full report").clicked() {
                copy = true;
            }
            if crash {
                if ui
                    .button("Don't ask again")
                    .on_hover_text("Crash files are still written; this only stops this prompt")
                    .clicked()
                {
                    never = true;
                }
                if crate::widgets::button(ui, "Dismiss").clicked() {
                    dismiss = true;
                }
                if crash_dir.is_some() && crate::widgets::small_button(ui, "Open folder").clicked() {
                    folder = true;
                }
            } else {
                if crate::widgets::button(ui, "Close").clicked() {
                    dismiss = true;
                }
                if crate::widgets::button(ui, "Start over")
                    .on_hover_text("Rebuild the report, discarding your edits")
                    .clicked()
                {
                    reset = true;
                }
            }
        });
    });
    app.windows.report.text = text;
    if open_issue {
        let link = app.windows.report.link().clone();
        app.opener.open_url(&link.url);
        if link.truncated {
            crate::opener::copy_text(ctx, app.windows.report.text.clone());
            app.status = Some("Opened the issue page; the full report is on your clipboard".into());
        } else {
            app.status = Some("Opened the issue page. Review it in the browser before submitting.".into());
        }
    }
    if copy {
        crate::opener::copy_text(ctx, app.windows.report.text.clone());
        app.status = Some("Report copied to the clipboard".into());
    }
    if folder && let Some(d) = app.windows.report.crash_file.as_ref().and_then(|p| p.parent()) {
        app.opener.open_folder(d);
    }
    if reset {
        app.windows.report.open_bug();
    }
    if never {
        app.settings.crash_ask = false;
        app.settings.save();
    }
    if !keep_open || dismiss || never {
        if crash && let Some(dir) = crate::crash::dir() {
            // Seen: not offered again (the files stay until they age out).
            crate::crash::mark_all_seen(&dir);
        }
        app.windows.report.open = false;
        app.windows.report.crash_file = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bug_report_shows_the_facts_and_an_editable_description() {
        let t = bug_report_text();
        assert!(t.starts_with("## What happened"));
        assert!(t.contains(report::DESCRIPTION_HINT));
        assert!(t.contains(&format!("Void Editor: {}", env!("CARGO_PKG_VERSION"))));
        for h in ["## Environment", "- OS:", "- GPU:", "- Hardware backends:", report::LOG_HEADING] {
            assert!(t.contains(h), "{h}");
        }
        if let Some(home) = dirs::home_dir() {
            let home = home.to_string_lossy().to_string();
            if home.len() > 1 {
                assert!(!t.contains(&home), "the home folder is hidden by default");
            }
        }
    }

    #[test]
    fn the_link_follows_the_edited_text_and_is_cached_per_text() {
        let mut d = ReportDialog::default();
        d.open_bug();
        d.text = "## What happened\n\nIt crashed when I exported\n\n## Environment\n".into();
        let a = d.link().clone();
        assert!(a.url.contains("It%20crashed%20when%20I%20exported") && !a.truncated);
        d.text.push_str(&"line\n".repeat(5000));
        let b = d.link().clone();
        assert!(b.truncated && b.url.len() <= report::MAX_URL);
        d.text = "short".into();
        assert!(!d.link().truncated);
    }

    #[test]
    fn a_crash_dialog_loads_the_file_and_a_missing_file_is_skipped() {
        let dir = std::env::temp_dir().join(format!("void-report-ui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("crash-1.txt");
        std::fs::write(&f, "## What happened\n\nVoid Editor crashed.\n").unwrap();
        let mut d = ReportDialog::default();
        assert!(d.open_crash(f) && d.open && d.kind() == Kind::Crash && d.text.contains("crashed"));
        assert!(!ReportDialog::default().open_crash(dir.join("nope.txt")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
