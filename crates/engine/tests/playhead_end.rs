//! The playhead at the end of the timeline: it stands exactly at the end of
//! the last clip while the picture stays on the last frame, and editing,
//! stepping and playing work from there. The tests that need a picture skip
//! themselves without ffmpeg (or, for text, without fonts).

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};
use void_core::{Edge, Project, Rational, Source, SourceVideo, TextClip, Time};
use void_engine::{Player, probe_source};

const FPS: Rational = Rational { num: 30, den: 1 };

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn frame(n: i64) -> Time {
    Time::from_frame(n, FPS)
}

fn player(p: &Project) -> Player {
    let mut player = Player::new(void_media::HwAccel::Software, || {}).unwrap();
    player.set_project(Arc::new(p.clone()));
    player
}

/// A project with a clip of `length` whose file does not exist: enough for
/// everything but the picture.
fn offline(length: Time) -> Project {
    let mut p = Project::new(FPS, 320, 180);
    let video = SourceVideo {
        width: 320,
        height: 180,
        frame_rate: FPS,
        codec: "h264".into(),
        bit_rate: 0,
        kind: Default::default(),
    };
    let s = p.add_source(Source {
        id: 0,
        path: "/nonexistent.mp4".into(),
        name: "a".into(),
        duration: Time::from_seconds(10.0),
        video: Some(video),
        audio: vec![],
        fingerprint: None,
    });
    let clip = p.append_source(s)[0];
    p.trim(clip, Edge::End, length, false);
    p
}

/// Two seconds of moving test picture; `None` without ffmpeg.
fn moving(name: &str) -> Option<(Dir, Project)> {
    let dir = Dir(std::env::temp_dir().join(format!("void-playhead-end-{name}-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let file = dir.0.join("a.mp4");
    let made = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=320x180:r=30:d=2"])
        .args(["-c:v", "mpeg4", "-q:v", "3"])
        .arg(&file)
        .status()
        .is_ok_and(|s| s.success());
    if !made {
        eprintln!("SKIPPED: no ffmpeg");
        return None;
    }
    let mut p = Project::new(FPS, 320, 180);
    let s = p.add_source(probe_source(&file).expect("probe"));
    p.append_source(s);
    Some((dir, p))
}

fn wait(player: &mut Player, what: &str, done: impl Fn(&Player) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        player.update();
        if done(player) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(3));
    }
}

/// The first plane of the only layer on screen.
fn picture(player: &Player) -> Vec<u8> {
    let layers = player.layers();
    assert_eq!(layers.len(), 1, "never black");
    layers[0].frame.plane_refs()[0].0.to_vec()
}

#[test]
fn the_end_is_the_end_of_the_last_clip_and_shows_the_last_frame() {
    let Some((_dir, p)) = moving("seek") else { return };
    let end = p.duration();
    let last = frame(end.to_frame(FPS) - 1);
    let mut player = player(&p);
    player.seek(last);
    wait(&mut player, "the last frame", Player::settled);
    let expected = picture(&player);
    player.seek(last - frame(1));
    wait(&mut player, "the frame before it", Player::settled);
    assert_ne!(picture(&player), expected, "the picture moves");
    for beyond in [end, end + Time::from_seconds(5.0)] {
        player.seek(Time::ZERO);
        wait(&mut player, "the start", Player::settled);
        player.seek(beyond);
        assert_eq!((player.position(), player.picture_time()), (end, last));
        assert_eq!(player.position().to_string(), player.duration().to_string(), "the timecode is the full length");
        wait(&mut player, "the end", Player::settled);
        assert_eq!(player.shown_time(), Some(last));
        assert!(picture(&player) == expected, "the end shows the last frame");
    }
    // An edit while the playhead is there keeps both.
    player.set_project(Arc::new(p));
    wait(&mut player, "the end after an edit", Player::settled);
    assert_eq!(player.position(), end);
    assert!(picture(&player) == expected);
}

#[test]
fn playing_stops_at_the_exact_end_on_the_last_frame() {
    let Some((_dir, p)) = moving("play") else { return };
    let end = p.duration();
    let last = frame(end.to_frame(FPS) - 1);
    let mut player = player(&p);
    player.seek(last);
    wait(&mut player, "the last frame", Player::settled);
    let expected = picture(&player);
    player.seek(end - frame(12));
    player.play();
    wait(&mut player, "the end of playback", |p| !p.is_playing());
    assert_eq!(player.position(), end);
    wait(&mut player, "the last frame after playing", Player::settled);
    assert_eq!((player.position(), player.shown_time()), (end, Some(last)));
    assert!(picture(&player) == expected);
    // Playing again from there starts over.
    player.play();
    assert!(player.is_playing());
    assert_eq!(player.position(), Time::ZERO);
    // Jumping to the end while playing stops there.
    player.seek(end);
    assert!(!player.is_playing());
    assert_eq!(player.position(), end);
    wait(&mut player, "the end after a jump", Player::settled);
    assert!(picture(&player) == expected);
}

#[test]
fn text_stays_on_screen_at_the_end() {
    if !void_text::fonts_available() {
        eprintln!("SKIPPED: no fonts installed");
        return;
    }
    let mut p = Project::new(FPS, 320, 180);
    p.add_text(TextClip::new("The end"), Time::ZERO, frame(30), 0);
    let mut player = player(&p);
    player.seek(p.duration());
    wait(&mut player, "the text", |p| !p.layers().is_empty());
    assert_eq!(player.position(), p.duration());
}

#[test]
fn stepping_to_and_from_the_end() {
    let p = offline(frame(60));
    let mut player = player(&p);
    player.seek(frame(58));
    for at in [59, 60, 60] {
        player.step(1);
        assert_eq!(player.position(), frame(at));
    }
    assert_eq!(player.picture_time(), frame(59));
    player.step(-1);
    assert_eq!((player.position(), player.picture_time()), (frame(59), frame(59)));
    player.seek(p.duration());
    player.step(-30);
    assert_eq!(player.position(), frame(30));
    // From the last frame, play goes on from there; it does not start over.
    player.seek(frame(59));
    player.play();
    assert!(player.position() >= frame(59));
}

/// A last clip that ends partway through a frame (sound often does): the
/// export leaves that part out, and the playhead has no stop inside it.
#[test]
fn an_end_partway_through_a_frame() {
    let end = frame(60) + Time(frame(1).0 / 3);
    let mut p = offline(frame(60));
    p.tracks.iter_mut().flat_map(|t| t.clips.iter_mut()).for_each(|c| c.duration = end);
    assert_eq!(p.duration(), end);
    let mut player = player(&p);
    player.seek(frame(59));
    player.step(1);
    assert_eq!((player.position(), player.picture_time()), (end, frame(59)));
    player.step(-1);
    assert_eq!(player.position(), frame(59));
}

#[test]
fn an_empty_timeline_stays_at_zero() {
    let mut player = player(&Project::new(FPS, 320, 180));
    player.seek(Time::from_seconds(3.0));
    player.step(1);
    player.play();
    assert_eq!((player.position(), player.picture_time(), player.is_playing()), (Time::ZERO, Time::ZERO, false));
}

#[test]
fn editing_at_the_end() {
    let p = offline(frame(60));
    let mut player = player(&p);
    player.seek(p.duration());
    let at = player.position();
    // Splitting: nothing to cut, and no one-frame piece.
    let mut q = p.clone();
    assert!(q.split_all_at(at).is_empty());
    assert_eq!(q, p);
    // Adding: flush against the last clip, which stays whole.
    let source = q.sources[0].id;
    let added = q.place_source_at(source, at, 0)[0];
    assert_eq!(q.clip(added).unwrap().1.start, frame(60));
    assert_eq!(q.tracks.iter().flat_map(|t| &t.clips).map(|c| c.start).min(), Some(Time::ZERO));
    player.set_project(Arc::new(q));
    assert_eq!((player.position(), player.picture_time()), (at, at), "now the new clip's first frame");
    // Marks: out at the end is the whole timeline, in there is its last frame.
    player.set_project(Arc::new(p.clone()));
    let mut m = p.clone();
    m.out_point = Some(player.position());
    assert_eq!(m.marked_range(), Some((Time::ZERO, frame(60))));
    m.in_point = Some(player.picture_time());
    assert_eq!(m.marked_range(), Some((frame(59), frame(60))));
}
