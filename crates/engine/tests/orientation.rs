//! Videos and photos that say how to turn them (phones) come in upright:
//! the size, the preview's and export's picture, the proxy and the
//! thumbnail agree. Skips itself without the `ffmpeg` CLI.

use std::path::{Path, PathBuf};
use std::process::Command;
use void_core::{Project, Rational, Time};
use void_media::{HwAccel, VideoDecoder, VideoFrame};

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ffmpeg(args: &[&str], out: &Path) -> bool {
    Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y"])
        .args(args)
        .arg(out)
        .status()
        .is_ok_and(|s| s.success())
}

/// Mean brightness of the four quarters: top left, top right, bottom left, bottom right.
fn quarters(f: &VideoFrame) -> [u8; 4] {
    let (w, h) = (f.width as usize, f.height as usize);
    let (data, stride) = &f.planes[0];
    let bytes = if f.layout == void_core::PixelLayout::Rgba { 4 } else { 1 };
    [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, j)| {
        let (cx, cy) = (w / 4 + i * w / 2, h / 4 + j * h / 2);
        data[cy * stride + cx * bytes]
    })
}

fn first(path: &Path) -> VideoFrame {
    let mut dec = VideoDecoder::open(path, HwAccel::Software).unwrap();
    let f = dec.next_frame().unwrap().unwrap();
    dec.take_frame(f).unwrap()
}

#[test]
fn turned_videos_come_in_upright() {
    let dir = Dir(std::env::temp_dir().join(format!("void-orientation-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let base = dir.0.join("base.mp4");
    // Four grey quarters: 40 at the top left, 100 top right, 160 bottom left, 220 bottom right.
    let picture = "color=black:s=320x180:r=30:d=1,format=yuv420p,\
                   geq=lum='40+60*gte(X,160)+120*gte(Y,90)':cb=128:cr=128";
    if !ffmpeg(&["-f", "lavfi", "-i", picture, "-c:v", "libx264", "-crf", "10"], &base) {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    }
    let near = |a: [u8; 4], b: [u8; 4], what: &str| {
        assert!(a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 8), "{what}: {a:?}, expected {b:?}");
    };
    near(quarters(&first(&base)), [40, 100, 160, 220], "as recorded");

    // What `ffmpeg` itself shows for each is the reference.
    for (angle, size) in [("90", (180, 320)), ("180", (320, 180)), ("270", (180, 320))] {
        let turned = dir.0.join(format!("turned{angle}.mp4"));
        assert!(ffmpeg(&["-display_rotation", angle, "-i", base.to_str().unwrap(), "-c", "copy"], &turned));
        let shown = dir.0.join(format!("shown{angle}.mkv"));
        assert!(ffmpeg(&["-i", turned.to_str().unwrap(), "-c:v", "libx264", "-crf", "10"], &shown));
        let want = quarters(&first(&shown));

        let s = void_engine::probe_source(&turned).unwrap();
        let v = s.video.as_ref().unwrap();
        assert_eq!((v.width, v.height), size, "{angle}");
        let f = first(&turned);
        assert_eq!((f.width, f.height), size, "{angle}");
        near(quarters(&f), want, angle);

        let mut dec = VideoDecoder::open(&turned, HwAccel::Software).unwrap();
        dec.next_frame().unwrap().unwrap();
        let thumb = dec.thumbnail(size.0, size.1).unwrap();
        let at = |x: u32, y: u32| thumb[((y * size.0 + x) * 4) as usize];
        let corners = [at(20, 20), at(size.0 - 20, 20), at(20, size.1 - 20), at(size.0 - 20, size.1 - 20)];
        let order = |q: [u8; 4]| {
            let mut i = [0, 1, 2, 3];
            i.sort_by_key(|&i| q[i]);
            i
        };
        assert_eq!(order(corners), order(want), "{angle}: thumbnail {corners:?}");
    }
}

/// A project saved with the recorded size of a portrait video gets the size it is shown at.
#[test]
fn an_older_project_learns_the_upright_size() {
    let dir = Dir(std::env::temp_dir().join(format!("void-orientation-old-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let (base, turned) = (dir.0.join("base.mp4"), dir.0.join("turned.mp4"));
    if !ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=1", "-c:v", "libx264"], &base) {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    }
    assert!(ffmpeg(&["-display_rotation", "90", "-i", base.to_str().unwrap(), "-c", "copy"], &turned));
    let mut p = Project::new(Rational::new(30, 1), 180, 320);
    let mut s = void_engine::probe_source(&turned).unwrap();
    let v = s.video.as_mut().unwrap();
    (v.width, v.height) = (v.height, v.width);
    let id = p.add_source(s);
    p.place_source(id, Time::ZERO);
    let mut f = void_core::ProjectFile::new(p);
    let (issues, changed) = void_engine::media_link::resolve_media(&mut f, None);
    assert!(issues.is_empty() && !changed);
    let v = f.project.source(id).unwrap().video.as_ref().unwrap();
    assert_eq!((v.width, v.height), (180, 320));
}

/// A photo's EXIF orientation counts too.
#[test]
fn a_turned_photo_comes_in_upright() {
    let dir = Dir(std::env::temp_dir().join(format!("void-orientation-photo-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let base = dir.0.join("base.jpg");
    let picture = "color=black:s=320x180,format=yuvj420p,geq=lum='40+60*gte(X,160)+120*gte(Y,90)':cb=128:cr=128";
    if !ffmpeg(&["-f", "lavfi", "-i", picture, "-frames:v", "1", "-q:v", "2"], &base) {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    }
    // Orientation 6 ("turn a quarter clockwise to view"), a big-endian EXIF block right after the start marker.
    let mut exif = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0".to_vec();
    let mut app1 = vec![0xff, 0xe1];
    app1.extend(((exif.len() + 2) as u16).to_be_bytes());
    app1.append(&mut exif);
    let mut jpeg = std::fs::read(&base).unwrap();
    jpeg.splice(2..2, app1);
    let photo = dir.0.join("photo.jpg");
    std::fs::write(&photo, jpeg).unwrap();

    let s = void_engine::probe_source(&photo).unwrap();
    let v = s.video.as_ref().unwrap();
    assert_eq!((v.width, v.height), (180, 320));
    let q = quarters(&void_engine::decode_still(&photo).unwrap());
    assert!(q[0] > 145 && q[1] < 55 && q[2] > 205 && q[3].abs_diff(100) < 15, "{q:?}");
}

/// A reversed clip of a file whose sound starts after its picture hears it at the right place.
#[test]
fn late_sound_reverses_in_sync() {
    let dir = Dir(std::env::temp_dir().join(format!("void-late-reverse-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    // 6 s of picture, sound from 2 s on: a tone from 4 s to 5 s.
    let file = dir.0.join("late.mkv");
    let ok = ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=160x90:r=30:d=6",
            "-f",
            "lavfi",
            "-i",
            "aevalsrc='0.8*sin(2000*t)*between(t,4,5)':d=6:s=48000",
            "-filter_complex",
            "[1:a]aselect='gte(t,2)'[a]",
            "-map",
            "0:v",
            "-map",
            "[a]",
            "-c:v",
            "libx264",
            "-c:a",
            "flac",
        ],
        &file,
    );
    if !ok {
        eprintln!("SKIPPED: no ffmpeg");
        return;
    }
    let mut p = Project::new(Rational::new(30, 1), 160, 90);
    let id = p.add_source(void_engine::probe_source(&file).unwrap());
    let clips = p.place_source(id, Time::ZERO);
    assert!(p.set_reverse(&clips, true));
    let ready = void_engine::reverse::render_all_in(&dir.0.join("cache"), &p, &|| false, &|_| {}).unwrap();
    let sound = ready.iter().find(|r| r.path.extension().is_some_and(|e| e == "flac")).expect("reversed sound");
    let mut dec = void_media::AudioDecoder::open(&sound.path, None, 48000, 1).unwrap();
    let mut all = vec![];
    while let Some(c) = dec.next_chunk().unwrap() {
        all.extend(c.samples);
    }
    let first = all.iter().position(|s| s.abs() > 0.3).unwrap() as f64 / 48000.0;
    // Source time 5 s is `hi - 5` from the start of the render.
    let want = sound.need.hi.as_seconds() - 5.0;
    assert!((first - want).abs() < 0.05, "the tone is at {first}, expected {want}");
}
