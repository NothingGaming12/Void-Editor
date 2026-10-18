//! Void Editor — a fast, native video editor.
//!
//! Phase 1: a player window that decodes on the GPU and plays smoothly, with
//! audio as the master clock and a stats overlay to prove it.

mod bench;
mod preview;

use anyhow::Result;
use std::path::PathBuf;
use void_media::HwAccel;

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info,wgpu=warn,naga=warn"))
        .init();

    let mut file = None;
    let mut accel = HwAccel::platform_default();
    let mut bench = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let secs = |a: Option<String>| a.and_then(|s| s.parse().ok()).unwrap_or(10.0);
        match arg.as_str() {
            "--sw" => accel = HwAccel::Software,
            "--bench-play" => bench = Some(bench::Kind::Play(secs(args.next()))),
            "--bench-scrub" => bench = Some(bench::Kind::Scrub(secs(args.next()))),
            _ => file = Some(PathBuf::from(arg)),
        }
    }

    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport: egui::ViewportBuilder::default()
            .with_title("Void Editor")
            .with_app_id("void-editor")
            .with_inner_size([1280.0, 800.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "void-editor",
        options,
        Box::new(move |cc| Ok(Box::new(preview::PlayerApp::new(cc, file, accel, bench)?))),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
