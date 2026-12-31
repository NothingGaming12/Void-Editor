//! Void Editor — a fast, native video editor.
//!
//! `void-editor [files...] [--fps N] [--sw] [--bench-play SECS | --bench-scrub SECS]
//!   [--bench-start SECS] [--bench-log] [--bench-twice] [--max-audio-streams N] [--no-proxies]
//!   [--bench-export PATH]  (export the timeline while the bench runs)
//!   [--bench-autosave]     (autosave every second while the bench runs)
//!   [--bench-captions MODEL.bin]  (auto captions of the first audio track while the bench runs;
//!                          the job is still running when the bench closes the window)
//! `void-editor project.void` opens a project. `void-editor --version` prints the version.
//!   [--proxy-res 540p|720p|1080p]` (`--proxy-res` overrides the setting for this run)
//!   [--screenshot PATH.ppm [--screenshot-ui WHAT] [--screenshot-size WxH] [--screenshot-at SECS]] [--zoom F]  (see `screenshot`)
//!   [--look default|liquid-glass]  (this run only, see `looks`)
//! Files given on the command line are imported and appended to the timeline.

// Windows release builds open no console window; `main` attaches to the
// parent terminal's console when there is one.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

// Windows: whisper's Vulkan loader is delay-loaded; a PC without one still runs.
void_captions::vulkan_delay_load_hook!();

mod actions;
mod app;
mod bench;
mod bleep;
mod blur_ui;
mod camera_ui;
mod caption_styles_ui;
mod captions_ui;
mod color_props;
mod crash;
mod crop_props;
mod design;
mod discord;
mod ducking_ui;
mod effects_props;
mod export_progress;
mod export_ui;
mod file_dialog;
mod fill_props;
mod frames;
mod fs_util;
mod guides;
mod history;
#[cfg(test)]
mod history_tests;
mod history_ui;
mod icons;
mod key_props;
mod keymap;
mod keymap_presets;
mod logo;
mod looks;
mod markers_ui;
mod new_project;
mod notices;
mod onboarding;
mod online;
mod opener;
mod panels;
mod pixels;
mod prefs_ui;
mod preview;
mod preview_handles;
mod queue_ui;
mod ramp_ui;
mod report;
mod report_ui;
mod screenshot;
mod session;
mod settings;
mod shake_ui;
mod shape_props;
mod shape_ui;
mod shortcuts_ui;
mod silence_ui;
mod sounds_ui;
mod state;
mod stats;
mod stats_ui;
mod style;
mod templates;
mod templates_ui;
mod text_props;
mod theme;
mod themes;
mod thumbs;
mod timeline;
mod titlebar;
mod transition_ui;
mod tts;
mod update;
mod update_ui;
mod versions;
mod versions_ui;
mod widgets;
mod zoom_ui;

use anyhow::Result;
use std::path::PathBuf;
use void_media::HwAccel;

/// A `.void` argument opens as the project. Windows file names ignore case
/// (Explorer may pass `Show.VOID`); Linux keeps its exact match.
fn is_project_arg(arg: &str) -> bool {
    let ext = format!(".{}", void_core::file::EXTENSION);
    if cfg!(windows) {
        arg.len() >= ext.len()
            && arg.is_char_boundary(arg.len() - ext.len())
            && arg[arg.len() - ext.len()..].eq_ignore_ascii_case(&ext)
    } else {
        arg.ends_with(&ext)
    }
}
fn main() -> Result<()> {
    void_media::process::attach_parent_console();
    // Windows: the Job Object that ties ffmpeg children to the editor's life.
    void_media::process::init();
    // The logger also keeps the last lines for bug reports; the hook writes a crash report (never sent).
    report::init_logging();
    crash::install();

    let mut files = vec![];
    let mut accel = HwAccel::platform_default();
    let mut bench = None;
    let mut fps = None;
    let mut bench_opts = bench::Options::default();
    let mut max_audio_streams = None;
    let mut no_proxies = false;
    let mut bench_export = None;
    let mut bench_captions = None;
    let mut bench_autosave = false;
    let mut project = None;
    let mut proxy_res = None;
    let mut screenshot = None;
    let mut screenshot_ui = None;
    let mut screenshot_size = None;
    let mut screenshot_at = None;
    let mut screenshot_input = screenshot::Script::default();
    let mut zoom = None;
    let mut effects = state::EffectsOverride::default();
    let mut bench_ui = None;
    let mut icon_sheet = None;
    let mut sheet_zoom = 4;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let secs = |a: Option<String>| a.and_then(|s| s.parse().ok()).unwrap_or(10.0);
        match arg.as_str() {
            // Also how the updater tries a new AppImage before installing it.
            "--version" => {
                println!("void-editor {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--sw" => accel = HwAccel::Software,
            "--no-proxies" => no_proxies = true,
            "--proxy-res" => proxy_res = args.next().and_then(|s| void_engine::ProxyResolution::parse(&s)),
            "--bench-start" => bench_opts.start = args.next().and_then(|s| s.parse().ok()),
            "--bench-log" => bench_opts.log = true,
            "--bench-twice" => bench_opts.twice = true,
            "--max-audio-streams" => max_audio_streams = args.next().and_then(|s| s.parse().ok()),
            "--fps" => fps = args.next().and_then(|s| s.parse::<i64>().ok()),
            "--bench-play" => bench = Some(bench::Kind::Play(secs(args.next()))),
            "--bench-scrub" => bench = Some(bench::Kind::Scrub(secs(args.next()))),
            "--bench-export" => bench_export = args.next().map(PathBuf::from),
            "--bench-autosave" => bench_autosave = true,
            "--bench-captions" => bench_captions = args.next().map(PathBuf::from),
            "--screenshot" => screenshot = args.next().map(PathBuf::from),
            "--screenshot-ui" => screenshot_ui = args.next(),
            "--screenshot-size" => {
                screenshot_size = args.next().and_then(|s| {
                    let (w, h) = s.split_once('x')?;
                    Some([w.parse().ok()?, h.parse().ok()?])
                })
            }
            "--screenshot-at" => screenshot_at = args.next().and_then(|s| s.parse::<f64>().ok()),
            "--screenshot-input" => {
                screenshot_input = args.next().map(|s| screenshot::Script::parse(&s)).unwrap_or_default()
            }
            "--zoom" => zoom = args.next().and_then(|s| s.parse::<f32>().ok()),
            "--effects" => effects.quality = args.next().and_then(|s| design::Quality::parse(&s)),
            // Read by `looks::Looks::new`: the first frame already needs it.
            "--look" => drop(args.next()),
            "--reduce-motion" => effects.reduce_motion = Some(true),
            "--bench-ui" => bench_ui = args.next(),
            "--icon-sheet" => icon_sheet = args.next().map(PathBuf::from),
            "--sheet-zoom" => sheet_zoom = args.next().and_then(|s| s.parse().ok()).unwrap_or(4),
            _ if is_project_arg(&arg) && project.is_none() => project = Some(PathBuf::from(arg)),
            _ => files.push(PathBuf::from(arg)),
        }
    }

    // The installer is replacing this program's files: say so and end.
    if bench.is_none() && screenshot.is_none() && icon_sheet.is_none() {
        update::restart::stop_while_updating();
    }

    if let Some(out) = icon_sheet {
        // Every icon at every UI size, enlarged, for judging crispness (no window).
        let settings = settings::Settings::load();
        icons::sheet::write(&themes::store::choose(&settings).theme, &out, sheet_zoom)?;
        println!("wrote {}", out.display());
        return Ok(());
    }

    // After an update: open the project again, say how it went, or put the old version back.
    let mut updated = update::restart::Startup::default();
    if bench.is_none() && screenshot.is_none() {
        updated = update::restart::startup();
        if project.is_none() && files.is_empty() {
            project = updated.reopen.take();
        }
    }

    // The title bar mode and the window as it was at the last exit (bench
    // and screenshot runs open at the default size, so runs compare).
    let settings = settings::Settings::load();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Void Editor")
        .with_app_id("void-editor")
        .with_inner_size(titlebar::DEFAULT_SIZE)
        .with_min_inner_size(titlebar::MIN_SIZE)
        .with_decorations(settings.title_bar().decorations())
        .with_drag_and_drop(true);
    if let Some(icon) = logo::window_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    if bench.is_none() && screenshot.is_none() {
        viewport = settings.window.apply(viewport);
    }
    // eframe's own backends on purpose, OpenGL included: without it, scrub UI
    // frames were 0.5-1.5 ms slower at p95 on Windows (W7, docs/windows-port.md).
    // The system's fonts are looked up by `style::install_fonts` instead, when first needed.
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport,
        system_font_fallback: false,
        ..Default::default()
    };
    eframe::run_native(
        "void-editor",
        options,
        Box::new(move |cc| {
            Ok(Box::new({
                let mut app = app::EditorApp::new(
                    cc,
                    files,
                    project,
                    accel,
                    bench.map(|k| (k, bench_opts)),
                    fps,
                    max_audio_streams,
                    proxy_res,
                )?;
                if no_proxies {
                    app.jobs.use_proxies = false;
                }
                if updated.message.is_some() {
                    app.status = updated.message;
                }
                if let Some(failed) = updated.failed {
                    update_ui::show_failure(&mut app, failed);
                }
                if let Some(tag) = updated.skip {
                    app.settings.update_skipped = tag;
                    app.settings.save();
                }
                app.launch.confirm_update = updated.confirm.then(std::time::Instant::now);
                app.launch.bench_export = bench_export;
                app.launch.bench_captions = bench_captions;
                app.launch.bench_autosave = bench_autosave;
                app.launch.effects_override = effects;
                app.launch.bench_ui = bench_ui;
                app.launch.screenshot = screenshot.map(|p| {
                    let mut shot = screenshot::Shot::new(p, screenshot_ui, screenshot_size);
                    shot.at = screenshot_at;
                    shot.script = screenshot_input;
                    shot
                });
                if app.launch.screenshot.is_some() {
                    // A throwaway run: no recovery offer, no autosaves, no prompts.
                    app.session.recovery.clear();
                }
                if let Some(z) = zoom {
                    cc.egui_ctx.set_zoom_factor(z);
                }
                app
            }))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    // An update was put in place: start it, now that this window is gone.
    update::restart::relaunch();
    Ok(())
}
