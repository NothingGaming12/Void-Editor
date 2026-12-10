//! The render queue: ordering, persistence across restarts, cancel, retry and
//! real audio-only jobs run one at a time from their snapshots. The running
//! tests generate a tone with the `ffmpeg` CLI and skip without it.

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};
use void_core::{Project, Rational, Time};
use void_engine::export::{AudioFormat, ExportSettings, Framing};
use void_engine::probe_source;
use void_engine::queue::{JobStatus, RenderQueue, with_suffix};

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir(test: &str) -> Dir {
    let d = std::env::temp_dir().join(format!("void-queue-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Dir(d)
}

/// A project with a 2 s tone, if ffmpeg exists.
fn tone(dir: &Dir) -> Option<Project> {
    let wav = dir.0.join("tone.wav");
    let ok = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "sine=f=440:d=2", "-ar", "48000"])
        .arg(&wav)
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        return None;
    }
    let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
    let id = p.add_source(probe_source(&wav).ok()?);
    p.place_source(id, Time::ZERO);
    Some(p)
}

fn wav_job(dir: &Dir, name: &str) -> ExportSettings {
    ExportSettings {
        path: dir.0.join(name),
        audio_only: true,
        audio_format: AudioFormat::Wav,
        framing: Framing::Fit,
        ..Default::default()
    }
}

/// Every test here forks `ffmpeg`, and some check who holds a queue folder's
/// lock. A forked child holds a copy of every open descriptor, the lock's
/// included, until its `exec`, so a folder just released can still look owned
/// by another window while a neighbouring test spawns (as in `lock.rs`).
fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

fn pump(q: &mut RenderQueue, mut until: impl FnMut(&RenderQueue) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !until(q) {
        assert!(Instant::now() < end, "timed out");
        q.update(false, || {});
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn jobs_run_one_at_a_time_in_order_from_their_snapshots() {
    let _one = one_at_a_time();
    let d = dir("order");
    let Some(mut p) = tone(&d) else { return eprintln!("skipped: ffmpeg CLI not available") };
    let mut q = RenderQueue::open(&d.0.join("q"));
    let a = q.add(&p, "one", wav_job(&d, "a.wav"), false).unwrap();
    // Editing afterwards doesn't change the queued job: it is a snapshot.
    p.tracks.iter_mut().for_each(|t| t.clips.clear());
    let b = q.add(&p, "two", wav_job(&d, "b.wav"), false).unwrap();
    assert_eq!(q.chip().as_deref(), Some("Export 1/2 · starting"));
    let mut seen_a_running_alone = false;
    pump(&mut q, |q| {
        let running = q.jobs().iter().filter(|j| j.status == JobStatus::Running).count();
        assert!(running <= 1, "one job at a time");
        seen_a_running_alone |=
            q.job(a).unwrap().status == JobStatus::Running && q.job(b).unwrap().status == JobStatus::Queued;
        q.jobs().iter().all(|j| j.status.finished())
    });
    assert!(seen_a_running_alone, "b waited for a");
    assert_eq!(q.job(a).unwrap().status, JobStatus::Done);
    assert!(d.0.join("a.wav").metadata().unwrap().len() > 100_000, "the 2 s tone");
    // The emptied project has nothing to export: that job fails with its error.
    assert!(matches!(&q.job(b).unwrap().status, JobStatus::Failed(e) if !e.is_empty()));
    assert!(!d.0.join("b.wav").exists() && !d.0.join("b.partial.wav").exists());
    assert_eq!(q.chip().as_deref(), Some("Export 1/2 · 1 failed"));
}

#[test]
fn a_waiting_job_can_be_cancelled_and_retried() {
    let _one = one_at_a_time();
    let d = dir("retry");
    let Some(p) = tone(&d) else { return eprintln!("skipped: ffmpeg CLI not available") };
    let mut q = RenderQueue::open(&d.0.join("q"));
    q.resume();
    let id = q.add(&p, "x", wav_job(&d, "x.wav"), false).unwrap();
    q.cancel(id);
    assert_eq!(q.job(id).unwrap().status, JobStatus::Cancelled);
    q.update(false, || {});
    assert!(!q.running(), "a cancelled job never starts");
    assert!(q.retry(id));
    assert_eq!(q.job(id).unwrap().status, JobStatus::Queued);
    pump(&mut q, |q| q.job(id).unwrap().status.finished());
    assert_eq!(q.job(id).unwrap().status, JobStatus::Done);
    assert!(d.0.join("x.wav").exists());
    assert!(!q.retry(id), "a finished job can't be retried");
    // A done job's snapshot is deleted; Remove clears the list.
    q.remove(id);
    assert!(q.is_empty() && q.chip().is_none());
}

#[test]
fn a_running_job_cancels_and_leaves_no_file() {
    let _one = one_at_a_time();
    let d = dir("cancel");
    let Some(p) = tone(&d) else { return eprintln!("skipped: ffmpeg CLI not available") };
    let mut q = RenderQueue::open(&d.0.join("q"));
    let id = q.add(&p, "x", wav_job(&d, "c.wav"), false).unwrap();
    q.update(false, || {});
    assert_eq!(q.job(id).unwrap().status, JobStatus::Running);
    q.cancel(id);
    pump(&mut q, |q| q.job(id).unwrap().status.finished());
    // Fast machines may finish before the cancel lands; otherwise nothing is left.
    match q.job(id).unwrap().status {
        JobStatus::Cancelled => assert!(!d.0.join("c.wav").exists() && !d.0.join("c.partial.wav").exists()),
        JobStatus::Done => {}
        ref other => panic!("{other:?}"),
    }
}

#[test]
fn blocked_queue_waits_and_duplicates_are_refused() {
    let _one = one_at_a_time();
    let d = dir("blocked");
    let Some(p) = tone(&d) else { return eprintln!("skipped: ffmpeg CLI not available") };
    let mut q = RenderQueue::open(&d.0.join("q"));
    q.add(&p, "x", wav_job(&d, "same.wav"), false).unwrap();
    assert!(q.add(&p, "x", wav_job(&d, "same.wav"), false).is_err(), "same output twice");
    q.update(true, || {});
    assert!(!q.running(), "another export is running: wait");
    q.update(false, || {});
    assert!(q.running());
    pump(&mut q, |q| q.jobs().iter().all(|j| j.status.finished()));
    // Once finished the file name is free again.
    assert!(q.add(&p, "x", wav_job(&d, "same.wav"), false).is_ok());
}

#[test]
fn unfinished_jobs_survive_a_restart_held_until_resumed() {
    let _one = one_at_a_time();
    let d = dir("persist");
    let Some(p) = tone(&d) else { return eprintln!("skipped: ffmpeg CLI not available") };
    let q_dir = d.0.join("q");
    let mut s = wav_job(&d, "p.wav");
    s.range = Some((Time::from_seconds(0.5), Time::from_seconds(1.5)));
    s.framing = Framing::Crop { offset: 0.25 };
    let (kept, failed_id);
    {
        let mut q = RenderQueue::open(&q_dir);
        kept = q.add(&p, "proj", s.clone(), true).unwrap();
        let other = q.add(&p, "proj", wav_job(&d, "q.wav"), false).unwrap();
        q.cancel(other);
        failed_id = other;
        // Quitting while a job is running keeps it queued, with no partial file.
        q.resume();
        q.update(false, || {});
        q.shutdown(Duration::from_secs(5));
    }
    let mut q = RenderQueue::open(&q_dir);
    assert_eq!(q.jobs().len(), 2);
    let j = q.job(kept).unwrap();
    assert_eq!(j.status, JobStatus::Queued);
    assert_eq!(j.project_name, "proj");
    assert!(j.chapters);
    assert_eq!(j.settings.path, s.path);
    assert_eq!(j.settings.range, s.range);
    assert_eq!(j.settings.framing, s.framing);
    assert_eq!(j.settings.audio_format, AudioFormat::Wav);
    assert_eq!(q.job(failed_id).unwrap().status, JobStatus::Cancelled);
    assert!(q.held(), "restored work waits for the user");
    assert_eq!(q.chip().as_deref(), Some("Export 0/2 · paused"));
    q.update(false, || {});
    assert!(!q.running(), "held");
    q.resume();
    pump(&mut q, |q| q.job(kept).unwrap().status.finished());
    assert_eq!(q.job(kept).unwrap().status, JobStatus::Done);
    // Only the 1 s range was exported (48 kHz, 24-bit stereo WAV).
    let bytes = d.0.join("p.wav").metadata().unwrap().len();
    assert!((250_000..400_000).contains(&bytes), "{bytes}");
    // A restart now finds only the cancelled one; discarding drops waiting jobs.
    // (The old queue goes first: two live queues on one folder are two
    // windows, and the second one stays empty.)
    drop(q);
    let mut q = RenderQueue::open(&q_dir);
    assert_eq!(q.jobs().len(), 1);
    assert!(!q.held());
    q.add(&p, "proj", wav_job(&d, "z.wav"), false).unwrap();
    drop(q);
    let mut q = RenderQueue::open(&q_dir);
    assert!(q.held());
    q.discard_waiting();
    assert!(!q.held() && q.jobs().iter().all(|j| j.status == JobStatus::Cancelled));
    q.clear_finished();
    assert!(q.is_empty());
}

#[test]
fn names_get_a_suffix_before_the_extension() {
    let _one = one_at_a_time();
    assert_eq!(with_suffix(std::path::Path::new("/v/clip.mp4"), "-vertical"), PathBuf::from("/v/clip-vertical.mp4"));
    assert_eq!(with_suffix(std::path::Path::new("clip"), "-x"), PathBuf::from("clip-x"));
}
