//! Void Editor — a fast, native video editor.
//!
//! `void-editor [files...] [--fps N] [--sw] [--bench-play SECS | --bench-scrub SECS]
//!   [--bench-start SECS] [--bench-log] [--max-audio-streams N] [--no-proxies]`
//! Files given on the command line are imported and appended to the timeline.

mod app;
mod bench;
mod history;
mod keymap;
mod panels;
mod theme;
mod thumbs;
mod timeline;

use anyhow::Result;
use std::path::PathBuf;
use void_media::HwAccel;

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info,wgpu=warn,naga=warn")).init();

    let mut files = vec![];
    let mut accel = HwAccel::platform_default();
    let mut bench = None;
    let mut fps = None;
    let mut bench_opts = bench::Options::default();
    let mut max_audio_streams = None;
    let mut no_proxies = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let secs = |a: Option<String>| a.and_then(|s| s.parse().ok()).unwrap_or(10.0);
        match arg.as_str() {
            "--sw" => accel = HwAccel::Software,
            "--no-proxies" => no_proxies = true,
            "--bench-start" => bench_opts.start = args.next().and_then(|s| s.parse().ok()),
            "--bench-log" => bench_opts.log = true,
            "--max-audio-streams" => max_audio_streams = args.next().and_then(|s| s.parse().ok()),
            "--fps" => fps = args.next().and_then(|s| s.parse::<i64>().ok()),
            "--bench-play" => bench = Some(bench::Kind::Play(secs(args.next()))),
            "--bench-scrub" => bench = Some(bench::Kind::Scrub(secs(args.next()))),
            _ => files.push(PathBuf::from(arg)),
        }
    }

    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport: egui::ViewportBuilder::default()
            .with_title("Void Editor")
            .with_app_id("void-editor")
            .with_inner_size([1600.0, 950.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "void-editor",
        options,
        Box::new(move |cc| {
            Ok(Box::new({
                let mut app =
                    app::EditorApp::new(cc, files, accel, bench.map(|k| (k, bench_opts)), fps, max_audio_streams)?;
                app.use_proxies = !no_proxies;
                app
            }))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
