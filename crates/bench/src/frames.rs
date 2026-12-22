//! `void-bench frames <file.void>... [--count N] [--at 1.5,2] [--size WxH] [--dump DIR]`:
//! composite single frames exactly as export does and print a hash of each
//! project's raw pixels (no encoder in between), so two builds can be
//! compared for identical output. `--dump` also writes the frames as PNG.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use void_core::Time;
use void_core::file::{self, Fnv64};
use void_engine::export::{Framing, render_frame};

pub fn run(files: &[PathBuf], count: usize, at: &[f64], size: Option<&str>, dump: Option<&Path>) -> Result<()> {
    for path in files {
        let mut f = file::load(path)?;
        let (issues, _) = void_engine::media_link::resolve_media(&mut f, Some(path));
        if !issues.is_empty() {
            bail!("media missing: {issues:?}");
        }
        let p = f.project;
        let (w, h) = match size {
            Some(s) => {
                let (w, h) = s.split_once('x').context("--size WxH")?;
                (w.parse()?, h.parse()?)
            }
            None => (p.width, p.height),
        };
        let total = p.duration().to_frame(p.frame_rate).max(1);
        let frames: Vec<i64> = if at.is_empty() {
            (0..count as i64).map(|i| (2 * i + 1) * total / (2 * count as i64)).collect()
        } else {
            at.iter().map(|s| Time::from_seconds(*s).to_frame(p.frame_rate)).collect()
        };
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let mut all = Fnv64::new();
        for n in frames {
            let img = render_frame(&p, Time::from_frame(n, p.frame_rate), w, h, Framing::Crop { offset: 0.0 })?;
            all.write(&img.rgba);
            if let Some(dir) = dump {
                std::fs::create_dir_all(dir)?;
                img.write_png(&dir.join(format!("{name}-{n:05}.png")))?;
            }
        }
        println!("{:016x} {}", all.finish(), path.display());
    }
    Ok(())
}
