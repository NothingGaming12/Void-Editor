//! The whole pipeline with a real model: speech synthesised by `espeak-ng`,
//! decoded from the source file, transcribed by whisper.cpp, laid out and mapped
//! onto the timeline through speed, gain, mute and reverse.
//!
//! Skipped (with a message) unless `espeak-ng` is installed and a model is on
//! disk: `$VOID_WHISPER_MODEL`, else any model in the models folder
//! (`void-bench captions-model tiny` fetches the smallest).
//!
//! The tests run in parallel on purpose: two of them load a model on the GPU
//! at the same time, which segfaulted in ggml's Vulkan device set-up until
//! `Transcriber::load` created contexts one at a time (about 4 runs in 10
//! crashed before; keep them parallel so that stays covered).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use void_captions::{CaptionJob, JobState, Model, Request, plan::Scope};
use void_core::{CaptionItem, Project, Rational, Source, SourceAudio, Time, TrackId, TrackKind};

const TEXT: &str =
    "Welcome to the channel. Today we are testing automatic captions. They should appear at the right time.";

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn model() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("VOID_WHISPER_MODEL") {
        return Some(p.into());
    }
    Model::ALL.into_iter().find(|m| m.installed()).map(|m| m.path())
}

fn speech(dir: &Path) -> Option<(PathBuf, f64)> {
    let wav = dir.join("speech.wav");
    let mut child = Command::new("espeak-ng")
        .args(["-v", "en-us", "-s", "140", "--stdin", "-w"])
        .arg(&wav)
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    use std::io::Write;
    child.stdin.take()?.write_all(TEXT.as_bytes()).ok()?;
    child.wait().ok()?.success().then_some(())?;
    // 16-bit mono 22.05 kHz after the 44-byte header.
    let seconds = (std::fs::metadata(&wav).ok()?.len() - 44) as f64 / 2.0 / 22_050.0;
    Some((wav, seconds))
}

/// Speech on A1 at 10 s, plus a second track with the same file (so "only that
/// track" is observable).
fn project(wav: &Path, seconds: f64) -> (Project, TrackId, TrackId) {
    let mut p = Project::new(Rational::new(60, 1), 1920, 1080);
    let src = p.add_source(Source {
        id: 0,
        path: wav.into(),
        name: "speech.wav".into(),
        duration: Time::from_seconds(seconds),
        video: None,
        audio: vec![SourceAudio { stream: 0, channels: 1, sample_rate: 22_050, title: None }],
        fingerprint: None,
    });
    let a = p.place_source_at(src, Time::from_seconds(10.0), 0)[0];
    let b = p.place_source_at(src, Time::from_seconds(10.0), 0)[0];
    let (ta, tb) = (p.clip(a).unwrap().0.id, p.clip(b).unwrap().0.id);
    assert_ne!(ta, tb);
    (p, ta, tb)
}

fn run(p: &Project, track: TrackId, model: &Path) -> (Vec<CaptionItem>, Option<bool>) {
    run_with(p, track, model, Default::default())
}

fn run_with(
    p: &Project,
    track: TrackId,
    model: &Path,
    vocabulary: void_captions::Vocabulary,
) -> (Vec<CaptionItem>, Option<bool>) {
    let job = CaptionJob::start(Request {
        project: Arc::new(p.clone()),
        scope: Scope { track, clips: None, range: None },
        model: model.into(),
        language: "en".into(),
        // VOID_CAPTIONS_CPU=1 forces the processor.
        prefer_gpu: std::env::var_os("VOID_CAPTIONS_CPU").is_none(),
        vocabulary,
    });
    let t0 = Instant::now();
    while !job.finished() {
        assert!(t0.elapsed() < Duration::from_secs(300), "timed out");
        std::thread::sleep(Duration::from_millis(50));
    }
    let g = job.progress.lock().clone();
    assert_eq!(g.state, JobState::Done, "{:?}", g.state);
    let items = job.take_result().unwrap();
    // The live counters reached the end: every word in a caption was counted
    // as it was transcribed, and all the audio is marked done.
    assert!(g.words >= words(&items).len(), "{} words counted, {} in captions", g.words, words(&items).len());
    assert!((g.done_seconds - g.total_seconds).abs() < 1e-6 && g.fraction == 1.0, "{g:?}");
    (items, g.gpu)
}

fn words(items: &[CaptionItem]) -> Vec<String> {
    items
        .iter()
        .flat_map(|i| i.text.split_whitespace())
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|w| !w.is_empty())
        .collect()
}

/// How many of the spoken words were found.
fn recall(items: &[CaptionItem]) -> f64 {
    let heard = words(items);
    let want: Vec<String> =
        TEXT.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).collect();
    want.iter().filter(|w| heard.contains(w)).count() as f64 / want.len() as f64
}

#[test]
fn speech_becomes_timed_captions_through_speed_gain_mute_and_reverse() {
    let Some(model) = model() else {
        eprintln!("SKIPPED: no whisper model on disk (void-bench captions-model tiny)");
        return;
    };
    let dir = Dir(std::env::temp_dir().join(format!("void-captions-e2e-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let Some((wav, seconds)) = speech(&dir.0) else {
        eprintln!("SKIPPED: espeak-ng isn't installed");
        return;
    };
    let (mut p, a1, a2) = project(&wav, seconds);
    let end = 10.0 + seconds;

    // Plain: found, in order, inside the clip, on whole frames.
    let (plain, gpu) = run(&p, a1, &model);
    eprintln!("device: {}", if gpu == Some(true) { "GPU (Vulkan)" } else { "CPU" });
    for c in &plain {
        eprintln!("{:7.2} +{:4.2}  {}", c.start.as_seconds(), c.duration.as_seconds(), c.text.replace('\n', " / "));
    }
    assert!(recall(&plain) >= 0.6, "recall {:.2}: {:?}", recall(&plain), words(&plain));
    assert!(plain.len() >= 2, "short phrases, not one block");
    assert!(plain[0].start.as_seconds() >= 10.0 && plain[0].start.as_seconds() < 11.5, "{:?}", plain[0].start);
    let last = plain.last().unwrap();
    assert!((last.start + last.duration).as_seconds() <= end + 0.05);
    assert!(plain.windows(2).all(|w| w[0].start + w[0].duration <= w[1].start), "no overlaps");
    assert!(plain.iter().all(|c| c.text.lines().count() <= 2 && c.duration.as_seconds() <= 5.2));
    // Whole frames.
    let fps = p.frame_rate;
    assert!(plain.iter().all(|c| Time::from_frame(c.start.to_frame(fps), fps) == c.start));

    // Clip volume, fades, track mute and track volume change nothing heard by whisper.
    let id = p.tracks.iter().find(|t| t.id == a1).unwrap().clips[0].id;
    p.set_clip_gain(&[id], void_core::edit::MIN_GAIN_DB);
    p.set_track_mute(a1, true);
    p.set_track_volume(a1, -60.0);
    p.set_fade(id, void_core::Edge::Start, Time::from_seconds(1.0));
    let (muted, _) = run(&p, a1, &model);
    assert_eq!(words(&muted), words(&plain), "gain / mute / fade don't reach the transcription");
    assert_eq!(muted, plain, "and the times are identical");
    p.set_clip_gain(&[id], 0.0);
    p.set_track_mute(a1, false);
    p.set_track_volume(a1, 0.0);
    p.set_fade(id, void_core::Edge::Start, Time::ZERO);

    // Only the chosen track: with the other clip made silent-by-removal the result is the same.
    let (other, _) = run(&p, a2, &model);
    assert_eq!(words(&other), words(&plain));

    // 2x speed: the same words in half the time.
    assert!(p.set_speed(&[id], void_core::Speed::from_f64(2.0)));
    let (fast, _) = run(&p, a1, &model);
    assert!(recall(&fast) >= 0.4, "faster speech is harder for the model: {:?}", words(&fast));
    let fast_end = (fast.last().unwrap().start + fast.last().unwrap().duration).as_seconds();
    assert!(fast_end <= 10.0 + seconds / 2.0 + 0.05, "{fast_end}");
    assert!(fast_end > 10.0 + seconds / 2.0 - 1.5, "{fast_end}");
    assert!(p.set_speed(&[id], void_core::Speed::from_f64(1.0)));

    // Reversed clip: the transcription is of the forward audio; each caption
    // sits where its phrase is heard (the last sentence first).
    p.set_reverse(&[id], true);
    let (rev, _) = run(&p, a1, &model);
    assert!(!rev.is_empty());
    let first_heard = rev[0].text.to_lowercase();
    assert!(
        first_heard.contains("time") || first_heard.contains("appear") || first_heard.contains("right"),
        "the last sentence plays first: {first_heard:?}"
    );
    assert!(rev.windows(2).all(|w| w[0].start + w[0].duration <= w[1].start));
    let tracks_with_audio = p.tracks_of(TrackKind::Audio).count();
    assert_eq!(tracks_with_audio, 2);
}

#[test]
fn cancel_stops_the_job_quickly() {
    let Some(model) = model() else {
        eprintln!("SKIPPED: no whisper model on disk");
        return;
    };
    let dir = Dir(std::env::temp_dir().join(format!("void-captions-cancel-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let Some((wav, seconds)) = speech(&dir.0) else {
        eprintln!("SKIPPED: espeak-ng isn't installed");
        return;
    };
    let (p, a1, _) = project(&wav, seconds);
    let job = CaptionJob::start(Request {
        project: Arc::new(p),
        scope: Scope { track: a1, clips: None, range: None },
        model,
        language: "en".into(),
        prefer_gpu: false,
        vocabulary: Default::default(),
    });
    job.cancel();
    let t0 = Instant::now();
    while !job.finished() {
        assert!(t0.elapsed() < Duration::from_secs(20), "cancel took too long");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(job.state(), JobState::Cancelled);
    assert!(job.take_result().is_none());
}

/// The app's sequence behind the polish-1 crash, repeated: a job is cancelled
/// or dropped (another project opened) while its model is still loading, and
/// the next one starts at once, so loads overlap. Every job must end, the last
/// one must finish, and the process must exit cleanly afterwards (on Windows
/// it once aborted at exit with 0xc0000409). Needs a model, not espeak-ng
/// (the audio is a tone): set `VOID_WHISPER_MODEL` to a large model to cover
/// the slow GPU load.
#[test]
fn jobs_cancelled_while_their_model_loads_leave_the_next_one_working() {
    let Some(model) = model() else {
        eprintln!("SKIPPED: no whisper model on disk");
        return;
    };
    let dir = Dir(std::env::temp_dir().join(format!("void-captions-reload-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let wav = dir.0.join("tone.wav");
    let tone: Vec<i16> = (0..22_050 * 3)
        .map(|i| ((i as f32 * 440.0 * std::f32::consts::TAU / 22_050.0).sin() * 8000.0) as i16)
        .collect();
    write_wav(&wav, &tone);
    let (p, a1, _) = project(&wav, 3.0);
    let p = Arc::new(p);
    let start = || {
        CaptionJob::start(Request {
            project: p.clone(),
            scope: Scope { track: a1, clips: None, range: None },
            model: model.clone(),
            language: "en".into(),
            prefer_gpu: std::env::var_os("VOID_CAPTIONS_CPU").is_none(),
            vocabulary: Default::default(),
        })
    };
    let mut dropped = vec![];
    for round in 0..10u64 {
        let job = start();
        // Somewhere inside the load (the first GPU load takes seconds).
        std::thread::sleep(Duration::from_millis(round * 37 % 300));
        if round % 2 == 0 {
            job.cancel();
            dropped.push(job);
        } else {
            drop(job); // what `reset_media` does when another project opens
        }
    }
    let last = start();
    let t0 = Instant::now();
    while !last.finished() || !dropped.iter().all(|j| j.finished()) {
        assert!(t0.elapsed() < Duration::from_secs(300), "timed out");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(dropped.iter().all(|j| j.state() == JobState::Cancelled));
    assert_eq!(last.state(), JobState::Done, "{:?}", last.state());
}

/// 16-bit mono 22.05 kHz samples of `text` said by espeak-ng `voice`.
fn say(dir: &Path, name: &str, voice: &str, text: &str) -> Option<Vec<i16>> {
    let wav = dir.join(name);
    let ok = Command::new("espeak-ng")
        .args(["-v", voice, "-s", "150", "-w"])
        .arg(&wav)
        .arg(text)
        .stderr(Stdio::null())
        .status()
        .ok()?
        .success();
    let bytes = std::fs::read(&wav).ok().filter(|_| ok)?;
    Some(bytes[44..].as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect())
}

/// A WAV file of 16-bit mono 22.05 kHz `samples`.
fn write_wav(path: &Path, samples: &[i16]) {
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&22_050u32.to_le_bytes());
    out.extend_from_slice(&44_100u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, out).unwrap();
}

/// Seconds from the start of `samples` to the first loud one.
fn onset(samples: &[i16]) -> f64 {
    samples.iter().position(|s| s.unsigned_abs() > 1500).unwrap_or(0) as f64 / 22_050.0
}

/// The bug report's recording, in miniature: two voices taking turns with long
/// pauses, the last line said right at the end of the file. whisper's word
/// spans cover the pauses, so before the fix the first word after a pause was
/// shown alone seconds before it was said, and the last line ended up before
/// its speech.
#[test]
fn lines_after_a_pause_and_at_the_very_end_are_captioned_where_they_are_said() {
    let Some(model) = model() else {
        eprintln!("SKIPPED: no whisper model on disk (void-bench captions-model tiny)");
        return;
    };
    let dir = Dir(std::env::temp_dir().join(format!("void-captions-turns-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let lines =
        [("en-us", "I said up and down."), ("en-gb+m3", "The legend was wrong."), ("en-us", "What are you doing?")];
    let mut said = vec![];
    for (i, (voice, text)) in lines.iter().enumerate() {
        let Some(s) = say(&dir.0, &format!("{i}.wav"), voice, text) else {
            eprintln!("SKIPPED: espeak-ng isn't installed");
            return;
        };
        said.push(s);
    }
    // Line, 3 s of silence, line, 2 s, line, and the file ends as the last
    // word does (espeak's own trailing silence trimmed).
    let silence = |s: f64| vec![0i16; (s * 22_050.0) as usize];
    let last = &said[2];
    let end = last.iter().rposition(|s| s.unsigned_abs() > 1500).unwrap_or(last.len()) + 400;
    let parts: Vec<Vec<i16>> =
        vec![said[0].clone(), silence(3.0), said[1].clone(), silence(2.0), last[..end.min(last.len())].to_vec()];
    let mut starts = vec![];
    let mut all = vec![];
    for (i, part) in parts.iter().enumerate() {
        if i % 2 == 0 {
            starts.push(all.len() as f64 / 22_050.0 + onset(part));
        }
        all.extend_from_slice(part);
    }
    let wav = dir.0.join("turns.wav");
    write_wav(&wav, &all);
    let seconds = all.len() as f64 / 22_050.0;
    let (p, a1, _) = project(&wav, seconds);
    let (caps, _) = run(&p, a1, &model);
    for c in &caps {
        eprintln!(
            "{:7.2} +{:4.2}  {}",
            c.start.as_seconds() - 10.0,
            c.duration.as_seconds(),
            c.text.replace('\n', " / ")
        );
    }
    eprintln!("lines start at {starts:?}, file ends at {seconds:.2}");
    // Each line's caption starts when the line is heard (the clip is at 10 s),
    // not up to seconds early over the pause before it.
    for (line, key) in starts.iter().zip(["down", "legend", "doing"]) {
        let c = caps.iter().find(|c| c.text.to_lowercase().contains(key)).unwrap_or_else(|| panic!("no {key}"));
        // The caption holding the line starts at most a little before it...
        let first =
            caps.iter().find(|x| x.start + x.duration > c.start - Time::from_seconds(0.01) && x.start <= c.start);
        let at = first.unwrap().start.as_seconds() - 10.0;
        assert!((line - 0.35..line + 0.6).contains(&at), "{key}: caption at {at:.2}, said at {line:.2}");
    }
    // ...no single word is stranded on its own, nothing overlaps...
    assert!(caps.iter().all(|c| c.text.split_whitespace().count() > 1), "one-word fragments: {caps:?}");
    assert!(caps.windows(2).all(|w| w[0].start + w[0].duration <= w[1].start));
    // ...and the last line, said right up to the end of the file, is shown.
    let tail = caps.last().unwrap();
    assert!(tail.text.to_lowercase().contains("doing"), "{tail:?}");
    assert!((tail.start + tail.duration).as_seconds() - 10.0 > starts[2] + 0.5);
}

/// The user's words and corrections reach the captions, and the timing of the
/// words stays that of the plain run.
#[test]
fn own_words_and_corrections_are_used() {
    let Some(model) = model() else {
        eprintln!("SKIPPED: no whisper model on disk");
        return;
    };
    let dir = Dir(std::env::temp_dir().join(format!("void-captions-words-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let Some((wav, seconds)) = speech(&dir.0) else {
        eprintln!("SKIPPED: espeak-ng isn't installed");
        return;
    };
    let (p, a1, _) = project(&wav, seconds);
    let v = void_captions::Vocabulary::new(&["CHANNEL".into()], &[["captions".into(), "Sub Titles".into()]]);
    let (items, _) = run_with(&p, a1, &model, v);
    let text: String = items.iter().map(|i| i.text.replace('\n', " ") + " ").collect();
    eprintln!("{text}");
    assert!(text.contains("CHANNEL") && text.contains("Sub Titles"), "{text}");
    assert!(!text.to_lowercase().contains("captions") && !text.contains("Glossary"), "{text}");
    for i in &items {
        assert!(i.start.as_seconds() >= 10.0 && (i.start + i.duration).as_seconds() <= 10.0 + seconds + 0.02);
    }
    assert!(items.windows(2).all(|w| w[0].start + w[0].duration <= w[1].start));
}
