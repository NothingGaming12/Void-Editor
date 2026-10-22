//! `cargo run -p void-text --example dump -- out.rgba [text]` writes a
//! rasterized sample (premultiplied RGBA) and prints its size and timing.
use void_core::{TextAlign, TextClip};

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().expect("output path");
    let text = args.next().unwrap_or_else(|| "Void Editor\nsecond line, wider than the first ✓".into());
    let t = std::time::Instant::now();
    void_text::warm_up();
    while void_text::families().is_none() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    println!("fonts: {} families in {:?}", void_text::families().unwrap().len(), t.elapsed());
    let mut clip = TextClip::new(text);
    clip.style.outline_width = 6.0;
    clip.style.shadow_distance = 8.0;
    clip.style.shadow_blur = 10.0;
    clip.style.box_color = [30, 30, 80, 200];
    clip.style.color = [255, 230, 120, 255];
    clip.style.align = TextAlign::Center;
    let t = std::time::Instant::now();
    let r = void_text::rasterize(&clip, [1920, 1080], 1.0).expect("drawn");
    println!("{}×{} (canvas {:?}) in {:?}", r.width, r.height, r.size, t.elapsed());
    let t = std::time::Instant::now();
    void_text::rasterize(&clip, [1920, 1080], 1.0).unwrap();
    println!("second call {:?}", t.elapsed());
    std::fs::write(out, &r.rgba).unwrap();
}
