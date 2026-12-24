// Some helpers serve only the Linux-gated (VAAPI) tests below.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use super::detect::*;
use super::*;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

const LINUX: &[Backend] = &[Backend::Vaapi, Backend::Nvidia];

fn works_only(ok: &'static [Backend]) -> impl FnMut(Backend) -> Result<(), String> {
    move |b| if ok.contains(&b) || b == Backend::Software { Ok(()) } else { Err(format!("{} broken", b.id())) }
}

#[test]
fn choices_round_trip_through_their_settings_values() {
    for c in Choice::ALL {
        assert_eq!(Choice::parse(c.id()), c);
    }
    assert_eq!(Choice::parse(""), Choice::Auto);
    assert_eq!(Choice::parse("something-new"), Choice::Auto);
    assert_eq!(Choice::parse("NVENC"), Choice::Prefer(Backend::Nvidia));
    for c in VideoCodec::ALL {
        assert_eq!(VideoCodec::parse(c.id()), c);
    }
    assert_eq!(VideoCodec::parse("whatever"), VideoCodec::H264);
}

#[test]
fn order_is_choice_then_other_hardware_then_software() {
    use Backend::*;
    assert_eq!(order(Choice::Auto, LINUX, true), vec![Vaapi, Nvidia, Software]);
    assert_eq!(order(Choice::Auto, LINUX, false), vec![Vaapi, Nvidia]);
    assert_eq!(order(Choice::Prefer(Nvidia), LINUX, true), vec![Nvidia, Vaapi, Software]);
    assert_eq!(order(Choice::Prefer(Vaapi), LINUX, true), vec![Vaapi, Nvidia, Software]);
    assert_eq!(order(Choice::Prefer(Software), LINUX, false), vec![Software]);
    assert_eq!(order(Choice::Auto, &[], true), vec![Software]);
}

#[test]
fn auto_never_picks_nvidia_over_a_working_vaapi() {
    use Backend::*;
    let r = resolve(Choice::Auto, LINUX, true, "decoding", works_only(&[Vaapi, Nvidia])).unwrap();
    assert_eq!((r.backend, r.fallback), (Vaapi, None));
    // NVIDIA-only machine: Auto may use it, and that isn't a fallback message.
    let r = resolve(Choice::Auto, LINUX, true, "decoding", works_only(&[Nvidia])).unwrap();
    assert_eq!((r.backend, r.fallback.clone()), (Nvidia, None));
    assert_eq!(r.skipped, vec![(Vaapi, "vaapi broken".to_string())]);
    // Neither: software, quietly.
    let r = resolve(Choice::Auto, LINUX, true, "decoding", works_only(&[])).unwrap();
    assert_eq!((r.backend, r.fallback), (Software, None));
}

#[test]
fn an_explicit_choice_falls_back_with_a_message() {
    use Backend::*;
    let r = resolve(Choice::Prefer(Nvidia), LINUX, true, "decoding", works_only(&[Vaapi])).unwrap();
    assert_eq!(r.backend, Vaapi);
    assert_eq!(r.fallback.as_deref(), Some("NVIDIA decoding unavailable (nvidia broken); using VAAPI"));
    let r = resolve(Choice::Prefer(Vaapi), LINUX, true, "encoding", works_only(&[])).unwrap();
    assert_eq!(r.backend, Software);
    assert_eq!(r.fallback.as_deref(), Some("VAAPI encoding unavailable (vaapi broken); using software"));
    // The choice works: no message.
    let r = resolve(Choice::Prefer(Nvidia), LINUX, true, "decoding", works_only(&[Nvidia, Vaapi])).unwrap();
    assert_eq!((r.backend, r.fallback), (Nvidia, None));
    // Software chosen: software, never hardware.
    let r = resolve(Choice::Prefer(Software), LINUX, false, "encoding", works_only(&[Vaapi])).unwrap();
    assert_eq!(r.backend, Software);
}

#[test]
fn nothing_works_without_software_is_an_error_naming_every_reason() {
    let e = resolve(Choice::Auto, LINUX, false, "encoding", works_only(&[])).unwrap_err();
    assert_eq!(e, "VAAPI: vaapi broken; NVIDIA: nvidia broken");
}

#[test]
fn a_backend_this_platform_lacks_is_skipped_without_probing() {
    let mut probed = vec![];
    let r = resolve(Choice::Prefer(Backend::Vaapi), &[Backend::Nvidia], true, "decoding", |b| {
        probed.push(b);
        Ok(())
    })
    .unwrap();
    assert_eq!(r.backend, Backend::Nvidia);
    assert_eq!(probed, vec![Backend::Nvidia]);
    assert_eq!(
        r.fallback.as_deref(),
        Some("VAAPI decoding unavailable (not available on this platform); using NVIDIA")
    );
}

/// A prober whose answers are scripted per backend.
struct Fake {
    decode: fn(Backend) -> Result<(), String>,
    encode: fn(Backend, VideoCodec) -> Result<(), String>,
    fingerprint: String,
    calls: AtomicUsize,
}

impl Prober for Fake {
    fn decode(&self, b: Backend) -> Result<(), String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        (self.decode)(b)
    }
    fn encode(&self, b: Backend, c: VideoCodec) -> Result<(), String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        (self.encode)(b, c)
    }
    fn fingerprint(&self) -> String {
        self.fingerprint.clone()
    }
}

fn fake(decode: fn(Backend) -> Result<(), String>, encode: fn(Backend, VideoCodec) -> Result<(), String>) -> Arc<Fake> {
    Arc::new(Fake { decode, encode, fingerprint: "machine-1".into(), calls: AtomicUsize::new(0) })
}

/// A prober whose NVIDIA decoder probe hangs until the test lets it go. With
/// `quiet`, both probes mute FFmpeg's log as the real ones do.
struct Hanging {
    quiet: bool,
    /// The NVIDIA probe has started (and muted the log).
    started: Sender<()>,
    release: Mutex<Receiver<()>>,
    /// The NVIDIA probe is over: its hold on the log is gone.
    finished: Sender<()>,
}

/// The test's ends of a [`Hanging`] prober.
struct Hung {
    started: Receiver<()>,
    release: Sender<()>,
    finished: Receiver<()>,
}

/// Only a broken test or implementation waits this long.
const STUCK: Duration = Duration::from_secs(60);

fn hanging(quiet: bool) -> (Arc<dyn Prober>, Hung) {
    let (started_tx, started) = channel();
    let (release, release_rx) = channel();
    let (finished_tx, finished) = channel();
    let p = Hanging { quiet, started: started_tx, release: Mutex::new(release_rx), finished: finished_tx };
    (Arc::new(p), Hung { started, release, finished })
}

impl Prober for Hanging {
    fn decode(&self, b: Backend) -> Result<(), String> {
        let held = self.quiet.then(QuietLog::new);
        if b == Backend::Nvidia {
            let _ = self.started.send(());
            let _ = self.release.lock().unwrap().recv_timeout(STUCK);
            drop(held);
            let _ = self.finished.send(());
        }
        Ok(())
    }
    fn encode(&self, _: Backend, _: VideoCodec) -> Result<(), String> {
        Ok(())
    }
    fn fingerprint(&self) -> String {
        "hanging".into()
    }
}

/// [`detect_decode_until`] where the time is up exactly when every probe but
/// the hung one has answered and the hung one is inside its probe.
fn detect_with_a_hung_probe(p: &Arc<dyn Prober>, hung: &Hung) -> Vec<Status> {
    let mut answered = 0;
    detect_decode_until(p, Duration::from_secs(2), |rx| {
        if answered + 1 < Backend::decoders().len() {
            answered += 1;
            return rx.recv_timeout(STUCK).ok();
        }
        hung.started.recv_timeout(STUCK).expect("the hanging probe started");
        None
    })
}

#[test]
#[cfg(target_os = "linux")]
fn probes_that_fail_crash_or_hang_count_as_unavailable() {
    let (p, hung) = hanging(false);
    let dec = detect_with_a_hung_probe(&p, &hung);
    assert_eq!(dec[0], Status { backend: Backend::Vaapi, ok: true, detail: String::new(), codecs: vec![] });
    assert!(!dec[1].ok && dec[1].detail.starts_with("timed out"), "{dec:?}");
    drop(hung);

    let p: Arc<dyn Prober> = fake(
        |_| Ok(()),
        |b, c| match (b, c) {
            (Backend::Vaapi, VideoCodec::Av1) => Err("Unknown encoder 'av1_vaapi'".into()),
            (Backend::Nvidia, _) => panic!("driver crash"),
            _ => Ok(()),
        },
    );
    // These probes all answer at once, so the timeout only has to be generous.
    let enc = detect_encode(&p, STUCK);
    let d = Detection { fingerprint: "x".into(), decode: dec, encode: enc, encode_done: true };
    assert_eq!(d.encode_result(Backend::Vaapi, VideoCodec::H264), Some(Ok(())));
    assert_eq!(d.encode_result(Backend::Vaapi, VideoCodec::Av1), Some(Err("Unknown encoder 'av1_vaapi'".into())));
    assert_eq!(d.encode_result(Backend::Nvidia, VideoCodec::Hevc), Some(Err("the probe crashed".into())));
    assert_eq!(d.encode_result(Backend::Software, VideoCodec::Av1), Some(Ok(())));
    assert_eq!(d.decode_result(Backend::Software), Ok(()));
    assert!(d.summary().contains("VAAPI decode yes, encode H.264 HEVC"), "{}", d.summary());
}

/// The real clock: a probe that never answers is given up on. Nothing here
/// depends on how fast the machine is (the hung probe stays hung).
#[test]
fn the_decode_timeout_gives_up_on_a_hung_probe() {
    let (p, hung) = hanging(false);
    let dec = detect_decode(&p, Duration::from_millis(10));
    let nvidia = dec.iter().find(|s| s.backend == Backend::Nvidia);
    if let Some(s) = nvidia {
        assert!(!s.ok && s.detail.starts_with("timed out"), "{dec:?}");
    }
    drop(hung);
}

/// A decode probe that hangs while FFmpeg's log is muted: once it is
/// abandoned the log level is back (audit bug 16: it stayed muted for the
/// whole session), and the hung probe finishing later changes nothing.
#[test]
#[cfg(target_os = "linux")]
fn an_abandoned_probe_does_not_keep_the_log_muted() {
    // Every test that mutes the log holds this, so the level is ours alone.
    let _g = global();
    crate::init();
    let level = || unsafe { ffmpeg_sys_next::av_log_get_level() };
    let holders = || QUIET.lock().unwrap().holders;
    let before = level();
    assert_ne!(before, ffmpeg_sys_next::AV_LOG_QUIET);
    let generation = QUIET.lock().unwrap().generation;
    let (p, hung) = hanging(true);
    let dec = detect_with_a_hung_probe(&p, &hung);
    assert!(!dec[1].ok && dec[1].detail.starts_with("timed out"), "{dec:?}");
    // The hung probe is still running and still has its hold, which no
    // longer counts.
    assert!(QUIET.lock().unwrap().generation > generation);
    assert_eq!(holders(), 0);
    assert_eq!(level(), before, "the log level is restored");
    // It ends while a newer holder has the log muted: its stale hold doesn't
    // touch the level or the count.
    let newer = QuietLog::new();
    hung.release.send(()).unwrap();
    hung.finished.recv_timeout(STUCK).expect("the hung probe ended");
    assert_eq!((level(), holders()), (ffmpeg_sys_next::AV_LOG_QUIET, 1));
    drop(newer);
    assert_eq!(level(), before);
}

/// Tests that use the process-wide state run one at a time.
static GLOBAL: Mutex<()> = Mutex::new(());

fn global() -> std::sync::MutexGuard<'static, ()> {
    GLOBAL.lock().unwrap_or_else(|e| e.into_inner())
}

fn wait_for_encoders() {
    let t = std::time::Instant::now();
    while detecting() && t.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[cfg(target_os = "linux")]
fn detection_is_cached_per_machine_and_redetect_ignores_the_cache() {
    let _g = global();
    let dir = std::env::temp_dir().join(format!("void-hw-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cache = cache_file(&dir);
    let p = fake(
        |b| if b == Backend::Vaapi { Ok(()) } else { Err("no driver".into()) },
        |b, _| {
            if b == Backend::Nvidia { Err("no driver".into()) } else { Ok(()) }
        },
    );
    start_detection(p.clone(), Some(cache.clone()), false);
    wait_for_encoders();
    let first = detection().unwrap();
    assert!(first.encode_done && cache.exists());
    let probes = p.calls.load(Ordering::SeqCst);
    assert_eq!(probes, 2 + 9, "two decoders, three backends × three codecs");

    // Same machine: the cache answers, nothing is probed.
    start_detection(p.clone(), Some(cache.clone()), false);
    assert_eq!(p.calls.load(Ordering::SeqCst), probes);
    assert_eq!(detection().unwrap(), first);

    // Re-detect probes again even though the cache is valid.
    start_detection(p.clone(), Some(cache.clone()), true);
    wait_for_encoders();
    assert_eq!(p.calls.load(Ordering::SeqCst), probes * 2);

    // Another machine state (driver update): the cache is ignored.
    let other = Arc::new(Fake {
        decode: |_| Err("gone".into()),
        encode: |_, _| Err("gone".into()),
        fingerprint: "machine-2".into(),
        calls: AtomicUsize::new(0),
    });
    start_detection(other.clone(), Some(cache.clone()), false);
    wait_for_encoders();
    assert!(other.calls.load(Ordering::SeqCst) > 0);
    assert_eq!(decode_backend().backend, Backend::Software);
    // A half-written or incomplete cache isn't used either.
    std::fs::write(&cache, "garbage").unwrap();
    assert!(load_cache(&cache, "machine-2").is_none());
    let mut incomplete = first.clone();
    incomplete.encode_done = false;
    save_cache(&cache, &incomplete);
    assert!(load_cache(&cache, "machine-1").is_none());
    let _ = std::fs::remove_dir_all(&dir);
    set_detection(None);
}

#[test]
#[cfg(target_os = "linux")]
fn the_global_selection_follows_choice_and_detection() {
    let _g = global();
    let det = |vaapi: bool, nvidia: bool| Detection {
        fingerprint: String::new(),
        decode: vec![
            Status {
                backend: Backend::Vaapi,
                ok: vaapi,
                detail: if vaapi { "" } else { "no VA" }.into(),
                codecs: vec![],
            },
            Status {
                backend: Backend::Nvidia,
                ok: nvidia,
                detail: if nvidia { "" } else { "no CUDA" }.into(),
                codecs: vec![],
            },
        ],
        encode: [Backend::Vaapi, Backend::Nvidia, Backend::Software]
            .into_iter()
            .flat_map(|b| {
                VideoCodec::ALL.into_iter().map(move |codec| EncodeStatus {
                    backend: b,
                    codec,
                    ok: match b {
                        Backend::Vaapi => vaapi,
                        Backend::Nvidia => nvidia,
                        Backend::Software => true,
                        Backend::D3d11va | Backend::Amf => false,
                    },
                    detail: "no".into(),
                })
            })
            .collect(),
        encode_done: true,
    };
    // No detection (tests, benches): VAAPI, as before the backend layer.
    set_detection(None);
    configure(Choice::Auto, Choice::Auto);
    assert_eq!(decode_accel(), HwAccel::Vaapi);
    assert_eq!(intra_encoder(), Some(Backend::Vaapi));

    set_detection(Some(det(true, true)));
    assert_eq!(decode_accel(), HwAccel::Vaapi);
    assert_eq!(intra_encoder(), Some(Backend::Vaapi));
    configure(Choice::Prefer(Backend::Nvidia), Choice::Prefer(Backend::Nvidia));
    assert_eq!(decode_accel(), HwAccel::Nvdec);
    assert_eq!(intra_encoder(), Some(Backend::Nvidia));
    assert_eq!(expected_encoder(VideoCodec::Av1, true).unwrap().backend, Backend::Nvidia);

    set_detection(Some(det(true, false)));
    let r = decode_backend();
    assert_eq!(r.backend, Backend::Vaapi);
    assert_eq!(r.fallback.as_deref(), Some("NVIDIA decoding unavailable (no CUDA); using VAAPI"));
    assert_eq!(intra_encoder(), Some(Backend::Vaapi));

    set_detection(Some(det(false, false)));
    configure(Choice::Auto, Choice::Auto);
    assert_eq!(decode_accel(), HwAccel::Software);
    assert_eq!(intra_encoder(), None);
    assert_eq!(expected_encoder(VideoCodec::Hevc, true).unwrap().backend, Backend::Software);
    assert!(expected_encoder(VideoCodec::Hevc, false).is_none());
    // A known-bad encoder isn't probed at the export size: straight to software.
    assert_eq!(choose_encoder(VideoCodec::H264, 1920, 1080, true).unwrap().backend, Backend::Software);
    assert!(choose_encoder(VideoCodec::H264, 1920, 1080, false).is_err());
    configure(Choice::Prefer(Backend::Software), Choice::Prefer(Backend::Software));
    set_detection(Some(det(true, true)));
    assert_eq!(decode_accel(), HwAccel::Software);
    assert_eq!(intra_encoder(), None);
    configure(Choice::Auto, Choice::Auto);
    set_detection(None);
}

#[test]
fn notices_are_queued_once_and_drained() {
    let _g = global();
    let _ = take_notices();
    assert!(take_notices().is_empty());
    push_notice("a");
    push_notice("a");
    push_notice("b");
    assert_eq!(take_notices(), vec!["a".to_string(), "b".to_string()]);
    assert!(take_notices().is_empty());
}

#[test]
fn vaapi_and_software_arguments_are_unchanged() {
    let s = |v: Vec<String>| v.join(" ");
    let va = backend(Backend::Vaapi);
    let node = render_node();
    assert_eq!(s(va.device_args()), format!("-init_hw_device vaapi=va:{node} -filter_hw_device va"));
    assert_eq!(
        s(va.export_args(&EncodeParams { codec: VideoCodec::H264, cbr: false })),
        "-vf format=nv12,hwupload -c:v h264_vaapi -profile:v high -rc_mode VBR"
    );
    assert_eq!(
        s(va.export_args(&EncodeParams { codec: VideoCodec::Hevc, cbr: true })),
        "-vf format=nv12,hwupload -c:v hevc_vaapi -profile:v main -rc_mode CBR"
    );
    assert_eq!(s(va.intra_args(34).unwrap()), "-c:v h264_vaapi -rc_mode CQP -qp 34 -g 1 -bf 0");
    assert_eq!(s(va.cli_decode_args(true)), "-hwaccel vaapi -hwaccel_device va -hwaccel_output_format vaapi");
    assert_eq!(s(va.cli_decode_args(false)), "-hwaccel vaapi -hwaccel_device va");
    let sw = backend(Backend::Software);
    assert_eq!(
        s(sw.export_args(&EncodeParams { codec: VideoCodec::H264, cbr: false })),
        "-c:v libx264 -preset medium -pix_fmt yuv420p -profile:v high"
    );
    assert_eq!(
        s(sw.export_args(&EncodeParams { codec: VideoCodec::Hevc, cbr: false })),
        "-c:v libx265 -preset medium -pix_fmt yuv420p -tag:v hvc1"
    );
    assert!(sw.intra_args(30).is_none());
    // Devices: VAAPI when either side uses it, once; nothing for NVIDIA.
    use Backend::*;
    assert_eq!(cli_devices(Vaapi, Vaapi), va.device_args());
    assert_eq!(cli_devices(Vaapi, Software), va.device_args());
    assert_eq!(cli_devices(Software, Vaapi), va.device_args());
    assert_eq!(cli_devices(Nvidia, Vaapi), va.device_args());
    assert!(cli_devices(Nvidia, Nvidia).is_empty() && cli_devices(Software, Software).is_empty());
    assert!(cli_devices(Vaapi, Nvidia) == va.device_args());
}

#[test]
fn nvidia_limits_are_reported_before_an_export_fails() {
    let nv = backend(Backend::Nvidia);
    assert!(nv.size_note(VideoCodec::H264, 3840, 2160).is_none());
    assert!(nv.size_note(VideoCodec::H264, 4320, 7680).unwrap().contains("4096"));
    assert!(nv.size_note(VideoCodec::Hevc, 4320, 7680).is_none());
}

fn ffmpeg_has(encoder: &str) -> bool {
    std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(encoder))
}

/// The NVENC arguments are accepted by FFmpeg's option parser: it reaches
/// the point of loading the driver (which fails here, with no NVIDIA GPU) or
/// encodes, instead of rejecting an option. Skipped when FFmpeg was built
/// without NVENC.
#[test]
fn nvenc_arguments_parse() {
    if !ffmpeg_has("h264_nvenc") {
        eprintln!("skipped: ffmpeg has no NVENC");
        return;
    }
    let nv = backend(Backend::Nvidia);
    let mut cases: Vec<Vec<String>> = vec![nv.intra_args(34).unwrap()];
    for codec in VideoCodec::ALL {
        for cbr in [false, true] {
            if codec == VideoCodec::Av1 && !ffmpeg_has("av1_nvenc") {
                continue;
            }
            let mut a = nv.export_args(&EncodeParams { codec, cbr });
            a.extend(["-b:v", "8000k", "-maxrate", "10000k", "-bufsize", "20000k", "-g", "120"].map(String::from));
            cases.push(a);
        }
    }
    for args in cases {
        let out = std::process::Command::new("ffmpeg")
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
            .arg("color=black:s=1280x720:d=0.1")
            .args(&args)
            .args(["-f", "null", "-"])
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !(err.contains("Unable to parse") || err.contains("Error setting option") || err.contains("Unrecognized")),
            "{args:?}: {err}"
        );
        assert!(
            out.status.success() || err.contains("libcuda") || err.contains("CUDA") || err.contains("nvenc"),
            "{err}"
        );
    }
}

/// On a machine without an NVIDIA driver (this one, and CI), the NVIDIA
/// probes answer "unavailable" quickly and quietly; they never crash.
#[test]
fn nvidia_probes_are_safe_without_a_driver() {
    // The probe mutes FFmpeg's process-wide log: not beside the tests of that.
    let _g = global();
    let t = std::time::Instant::now();
    let dec = probe_decode(HwAccel::Nvdec);
    assert!(t.elapsed() < DECODE_TIMEOUT, "{:?}", t.elapsed());
    if let Err(why) = &dec {
        assert!(!why.is_empty());
    }
    if ffmpeg_has("h264_nvenc") {
        let r = probe_encode(Backend::Nvidia, VideoCodec::H264, 1280, 720, ENCODE_TIMEOUT);
        if let Err(why) = r {
            assert!(!why.starts_with('['), "log prefixes are stripped: {why}");
        }
    }
}

/// A clip with distinct frames (frame number drawn by `testsrc`), or `None`
/// without the ffmpeg program.
fn test_clip(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::temp_dir().join(format!("void-backend-{}-{name}.mp4", std::process::id()));
    let ok = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=320x180:r=30:d=4"])
        .args(["-c:v", "libx264", "-g", "30", "-pix_fmt", "yuv420p"])
        .arg(&path)
        .status()
        .is_ok_and(|s| s.success());
    ok.then_some(path)
}

fn frames(dec: &mut crate::VideoDecoder, n: usize) -> Vec<(i64, u64)> {
    let mut out = vec![];
    while out.len() < n {
        let Some(f) = dec.next_frame().unwrap() else { break };
        let data = dec.download().unwrap().data(0);
        let sum = data.iter().fold(0u64, |a, b| a.wrapping_mul(31).wrapping_add(*b as u64));
        out.push((f.pts, sum));
    }
    out
}

#[test]
fn a_decoder_failing_mid_file_continues_in_software_with_no_frame_lost_or_repeated() {
    let _g = global();
    let Some(clip) = test_clip("failover") else {
        eprintln!("skipped: no ffmpeg");
        return;
    };
    let mut plain = crate::VideoDecoder::open(&clip, HwAccel::Software).unwrap();
    let want = frames(&mut plain, 70);
    assert_eq!(want.len(), 70);

    // Fails after 45 frames (mid-GOP): the next frames come from software.
    let _ = take_notices();
    let mut dec = crate::VideoDecoder::open(&clip, HwAccel::Software).unwrap();
    dec.fail_after = Some(45);
    assert_eq!(frames(&mut dec, 70), want);
    // Only the decoder's own: the guard tests, which run beside this one, push
    // notices about their panics into the same queue.
    let mut notes = take_notices();
    notes.retain(|n| !n.contains("stopped after an internal error"));
    assert!(notes.len() == 1 && notes[0].contains("continuing in software"), "{notes:?}");

    // Right after a seek: resumes at the seek's keyframe.
    let mut plain = crate::VideoDecoder::open(&clip, HwAccel::Software).unwrap();
    plain.seek_keyframe(void_core::Time::from_seconds(2.5)).unwrap();
    let want = frames(&mut plain, 20);
    let mut dec = crate::VideoDecoder::open(&clip, HwAccel::Software).unwrap();
    dec.seek_keyframe(void_core::Time::from_seconds(2.5)).unwrap();
    dec.fail_after = Some(0);
    assert_eq!(frames(&mut dec, 20), want);
    let _ = take_notices();
    let _ = std::fs::remove_file(clip);
}

/// VAAPI AV1 (8- and 10-bit) runs on FFmpeg's own `av1` decoder with
/// hardware frames, not libdav1d, and its frames equal libdav1d's exactly.
/// Skips without a VAAPI AV1 decoder or an AV1 encoder in `ffmpeg`.
#[test]
#[cfg(target_os = "linux")]
fn vaapi_av1_uses_the_hardware_decoder_and_matches_software() {
    let _g = global();
    match crate::backend::detect::probe_decode_codecs(HwAccel::Vaapi) {
        Ok(c) if c.contains(&DecodeCodec::Av1) => {}
        r => {
            eprintln!("skipped: no VAAPI AV1 decoding here ({r:?})");
            return;
        }
    }
    set_detection(None);
    let _ = take_notices();
    let svt = |pix: &'static str| ["-c:v", "libsvtav1", "-preset", "12", "-g", "30", "-pix_fmt", pix];
    let Some(av1) = clip_with("av1", "640x360", &svt("yuv420p")) else {
        eprintln!("skipped: no ffmpeg with libsvtav1");
        return;
    };
    let dec = crate::VideoDecoder::open(&av1, HwAccel::Vaapi).unwrap();
    assert_eq!(dec.decoder_label(), "VAAPI av1");
    drop(dec);
    assert_eq!(assert_matches_software(&av1, HwAccel::Vaapi), HwAccel::Vaapi);
    assert_eq!(crate::VideoDecoder::open(&av1, HwAccel::Software).unwrap().decoder_label(), "software libdav1d");
    if let Some(av1_10) = clip_with("av1-10", "640x360", &svt("yuv420p10le")) {
        assert_eq!(assert_matches_software(&av1_10, HwAccel::Vaapi), HwAccel::Vaapi);
        let _ = std::fs::remove_file(av1_10);
    }
    assert!(take_notices().is_empty(), "no failures to report");
    // H.264 on VAAPI is unchanged: FFmpeg's default decoder, as before.
    if let Some(h264) = clip_with("vaapi-h264", "320x180", &["-c:v", "libx264", "-pix_fmt", "yuv420p"]) {
        let dec = crate::VideoDecoder::open(&h264, HwAccel::Vaapi).unwrap();
        assert_eq!(dec.decoder_label(), "VAAPI h264");
        let _ = std::fs::remove_file(h264);
    }
    let _ = std::fs::remove_file(av1);
}

/// An AV1 stream VAAPI can't decode (4:4:4, the High profile) reopens on
/// libdav1d before its first frame, quietly, with every frame intact.
#[test]
#[cfg(target_os = "linux")]
fn vaapi_av1_it_cannot_decode_falls_back_to_libdav1d_quietly() {
    let _g = global();
    if probe_decode(HwAccel::Vaapi).is_err() {
        eprintln!("skipped: no VAAPI here");
        return;
    }
    set_detection(None);
    let _ = take_notices();
    let args = ["-c:v", "libaom-av1", "-cpu-used", "8", "-row-mt", "1", "-pix_fmt", "yuv444p"];
    let Some(clip) = clip_with("av1-444", "320x180", &args) else {
        eprintln!("skipped: no ffmpeg with libaom-av1");
        return;
    };
    assert_eq!(assert_matches_software(&clip, HwAccel::Vaapi), HwAccel::Software);
    assert!(take_notices().is_empty(), "an unsupported stream is not a failure");
    let _ = std::fs::remove_file(clip);
}

/// The real probes on this machine: VAAPI where there is a render node.
#[test]
#[cfg(target_os = "linux")]
fn vaapi_decodes_where_there_is_a_render_node() {
    // The probe mutes FFmpeg's process-wide log: not beside the tests of that.
    let _g = global();
    let r = probe_decode(HwAccel::Vaapi);
    if !std::path::Path::new("/dev/dri/renderD128").exists() {
        assert!(r.is_err());
    } else {
        eprintln!("VAAPI decode probe: {r:?}");
    }
}

// ---------------------------------------------------------------------------
// D3D11VA (Windows). The selection and fallback rules are pure and tested on
// every machine with Windows' backend list; the real decode tests need
// Windows, the `ffmpeg` program and a GPU with D3D11VA, and skip otherwise.

const WINDOWS: &[Backend] = &[Backend::D3d11va, Backend::Amf, Backend::Nvidia];
const WINDOWS_DECODERS: &[Backend] = &[Backend::D3d11va, Backend::Nvidia];

#[test]
fn windows_auto_prefers_d3d11va_then_nvidia_then_software() {
    use Backend::*;
    assert_eq!(order(Choice::Auto, WINDOWS_DECODERS, true), vec![D3d11va, Nvidia, Software]);
    let r = resolve(Choice::Auto, WINDOWS_DECODERS, true, "decoding", works_only(&[D3d11va, Nvidia])).unwrap();
    assert_eq!((r.backend, r.fallback), (D3d11va, None));
    let r = resolve(Choice::Auto, WINDOWS_DECODERS, true, "decoding", works_only(&[Nvidia])).unwrap();
    assert_eq!((r.backend, r.fallback), (Nvidia, None));
    let r = resolve(Choice::Auto, WINDOWS_DECODERS, true, "decoding", works_only(&[])).unwrap();
    assert_eq!((r.backend, r.fallback), (Software, None));
    // Software chosen: never hardware.
    let r = resolve(Choice::Prefer(Software), WINDOWS_DECODERS, true, "decoding", works_only(&[D3d11va])).unwrap();
    assert_eq!(r.backend, Software);
    // D3D11VA chosen but broken: the next one, with a message.
    let r = resolve(Choice::Prefer(D3d11va), WINDOWS_DECODERS, true, "decoding", works_only(&[])).unwrap();
    assert_eq!(r.backend, Software);
    assert_eq!(r.fallback.as_deref(), Some("D3D11VA decoding unavailable (d3d11va broken); using software"));
    // A Linux setting on Windows (or the reverse) is skipped without probing.
    let r = resolve(Choice::Prefer(Vaapi), WINDOWS_DECODERS, true, "decoding", works_only(&[D3d11va])).unwrap();
    assert_eq!(r.backend, D3d11va);
    let r = resolve(Choice::Prefer(D3d11va), LINUX, true, "decoding", works_only(&[Vaapi])).unwrap();
    assert_eq!(r.backend, Vaapi);
}

#[test]
fn d3d11va_decodes_only_and_each_menu_lists_what_can_do_its_job() {
    use Backend::*;
    assert!(!D3d11va.encodes() && Vaapi.encodes() && Nvidia.encodes() && Software.encodes());
    assert!(!Amf.decodes() && Amf.encodes() && Vaapi.decodes() && Nvidia.decodes() && D3d11va.decodes());
    assert!(!Backend::encoders().contains(&D3d11va) && !Backend::decoders().contains(&Amf));
    for list in [Backend::encoders(), Backend::decoders()] {
        assert!(list.iter().all(|b| Backend::hardware().contains(b)));
    }
    let p = |c: Vec<Choice>| c.iter().map(|c| c.id()).collect::<Vec<_>>().join(" ");
    assert_eq!(p(Choice::options_for(WINDOWS, true)), "auto d3d11va nvidia software");
    assert_eq!(p(Choice::options_for(WINDOWS, false)), "auto amf nvidia software");
    // Linux menus are what they were (Choice::ALL before D3D11VA).
    assert_eq!(p(Choice::options_for(LINUX, true)), "auto vaapi nvidia software");
    assert_eq!(p(Choice::options_for(LINUX, false)), "auto vaapi nvidia software");
    assert_eq!(Choice::parse("D3D11VA"), Choice::Prefer(D3d11va));
    assert_eq!(Choice::parse("d3d11"), Choice::Prefer(D3d11va));
    assert_eq!(Choice::Prefer(D3d11va).label(), "D3D11VA");
    assert_eq!(Choice::parse("AMF"), Choice::Prefer(Amf));
    assert_eq!(Choice::Prefer(Amf).label(), "AMD AMF");
    // Never an encoder, so an encoder choice of it is skipped.
    let r = resolve(Choice::Prefer(D3d11va), &[Nvidia], true, "encoding", works_only(&[])).unwrap();
    assert_eq!(r.backend, Software);
}

fn d3d11va_status(ok: bool, codecs: Vec<DecodeCodec>) -> Status {
    Status { backend: Backend::D3d11va, ok, detail: if ok { "" } else { "no device" }.into(), codecs }
}

#[test]
fn per_codec_decode_support_decides_which_files_use_the_gpu() {
    use DecodeCodec::*;
    let d = Detection {
        fingerprint: String::new(),
        decode: vec![
            d3d11va_status(true, vec![H264, Hevc]),
            Status { backend: Backend::Nvidia, ok: true, detail: String::new(), codecs: vec![] },
        ],
        encode: vec![],
        encode_done: true,
    };
    assert!(d.decodes_codec(Backend::D3d11va, H264) && d.decodes_codec(Backend::D3d11va, Hevc));
    assert!(!d.decodes_codec(Backend::D3d11va, Av1) && !d.decodes_codec(Backend::D3d11va, Vp9));
    // No per-codec probe (VAAPI, NVDEC): tried on every codec, as before.
    assert!(DecodeCodec::ALL.iter().all(|c| d.decodes_codec(Backend::Nvidia, *c)));
    assert!(DecodeCodec::ALL.iter().all(|c| d.decodes_codec(Backend::Software, *c)));
    // Not detected, or not working: nothing.
    assert!(!d.decodes_codec(Backend::Vaapi, H264));
    let broken = Detection { decode: vec![d3d11va_status(false, vec![])], ..d.clone() };
    assert!(!broken.decodes_codec(Backend::D3d11va, H264));
    assert_eq!(DecodeCodec::of(ffmpeg_next::codec::Id::HEVC), Some(Hevc));
    assert_eq!(DecodeCodec::of(ffmpeg_next::codec::Id::PRORES), None);
}

/// Statuses without codecs serialize as before, so a Linux detection cache
/// written by this build is byte for byte what the previous one wrote, and
/// old caches load.
#[test]
fn the_codec_list_is_left_out_when_empty() {
    let s = Status { backend: Backend::Vaapi, ok: true, detail: String::new(), codecs: vec![] };
    let text = ron::to_string(&s).unwrap();
    assert_eq!(text, r#"(backend:Vaapi,ok:true,detail:"")"#);
    assert_eq!(ron::from_str::<Status>(&text).unwrap(), s);
    let s = d3d11va_status(true, vec![DecodeCodec::H264, DecodeCodec::Av1]);
    assert_eq!(ron::from_str::<Status>(&ron::to_string(&s).unwrap()).unwrap(), s);
}

/// A prober that reports codecs for the first hardware backend.
struct PerCodec;

impl Prober for PerCodec {
    fn decode(&self, _: Backend) -> Result<(), String> {
        Ok(())
    }
    fn decode_codecs(&self, b: Backend) -> Result<Vec<DecodeCodec>, String> {
        if b == Backend::hardware()[0] { Ok(vec![DecodeCodec::H264, DecodeCodec::Vp9]) } else { Err("none".into()) }
    }
    fn encode(&self, _: Backend, _: VideoCodec) -> Result<(), String> {
        Ok(())
    }
    fn fingerprint(&self) -> String {
        "per-codec".into()
    }
}

#[test]
fn detection_records_the_codecs_each_probe_found() {
    if Backend::hardware().is_empty() {
        return;
    }
    let p: Arc<dyn Prober> = Arc::new(PerCodec);
    let dec = detect_decode(&p, STUCK);
    assert_eq!(dec[0].codecs, vec![DecodeCodec::H264, DecodeCodec::Vp9]);
    assert!(dec[0].ok);
    assert!(dec[1..].iter().all(|s| !s.ok && s.codecs.is_empty()));
}

#[test]
#[cfg(windows)]
fn the_windows_selection_follows_choice_and_detection() {
    let _g = global();
    let det = |d3d: bool, nvidia: bool| Detection {
        fingerprint: String::new(),
        decode: vec![
            d3d11va_status(d3d, if d3d { DecodeCodec::ALL.to_vec() } else { vec![] }),
            Status { backend: Backend::Nvidia, ok: nvidia, detail: "no CUDA".into(), codecs: vec![] },
        ],
        encode: [Backend::Amf, Backend::Nvidia, Backend::Software]
            .into_iter()
            .flat_map(|b| {
                VideoCodec::ALL.into_iter().map(move |codec| EncodeStatus {
                    backend: b,
                    codec,
                    ok: b == Backend::Software || b == Backend::Nvidia && nvidia,
                    detail: "no".into(),
                })
            })
            .collect(),
        encode_done: true,
    };
    // No detection (tests, benches): D3D11VA, the platform default.
    set_detection(None);
    configure(Choice::Auto, Choice::Auto);
    assert_eq!(decode_accel(), HwAccel::D3d11va);
    assert_eq!(cli_decode_backend(), Backend::Software, "the ffmpeg program decodes on the CPU");
    assert_eq!(intra_encoder(), None);

    set_detection(Some(det(true, false)));
    assert_eq!(decode_backend().backend, Backend::D3d11va);
    assert_eq!(expected_encoder(VideoCodec::H264, true).unwrap().backend, Backend::Software);
    assert!(
        detection()
            .unwrap()
            .summary()
            .starts_with("D3D11VA decode yes (H.264 HEVC AV1 VP9); AMD AMF encode none; NVIDIA decode no")
    );

    set_detection(Some(det(false, true)));
    configure(Choice::Prefer(Backend::D3d11va), Choice::Auto);
    let r = decode_backend();
    assert_eq!(r.backend, Backend::Nvidia);
    assert_eq!(r.fallback.as_deref(), Some("D3D11VA decoding unavailable (no device); using NVIDIA"));

    configure(Choice::Prefer(Backend::Software), Choice::Auto);
    set_detection(Some(det(true, true)));
    assert_eq!(decode_accel(), HwAccel::Software);
    configure(Choice::Auto, Choice::Auto);
    set_detection(None);
}

/// Unpacked Y, U, V of a 4:2:0 frame, NV12 or planar.
#[cfg(any(windows, target_os = "linux"))]
fn yuv(f: &crate::VideoFrame) -> [Vec<u8>; 3] {
    let (w, h) = (f.width as usize, f.height as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let rows = |(d, s): &(Vec<u8>, usize), width: usize, height: usize| -> Vec<u8> {
        (0..height).flat_map(|y| d[y * s..y * s + width].to_vec()).collect()
    };
    match f.layout {
        void_core::PixelLayout::Nv12 => {
            let uv = rows(&f.planes[1], cw * 2, ch);
            [
                rows(&f.planes[0], w, h),
                uv.iter().step_by(2).copied().collect(),
                uv.iter().skip(1).step_by(2).copied().collect(),
            ]
        }
        _ => [rows(&f.planes[0], w, h), rows(&f.planes[1], cw, ch), rows(&f.planes[2], cw, ch)],
    }
}

/// A short clip made by the `ffmpeg` program with `args` (encoder and pixel
/// format), or `None` when that fails (no ffmpeg, or no such encoder).
#[cfg(any(windows, target_os = "linux"))]
fn clip_with(name: &str, size: &str, args: &[&str]) -> Option<std::path::PathBuf> {
    let path = std::env::temp_dir().join(format!("void-hwdec-{}-{name}.mkv", std::process::id()));
    let ok = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=s={size}:r=30:d=3"))
        .args(args)
        .arg(&path)
        .status()
        .is_ok_and(|s| s.success());
    ok.then_some(path)
}

/// Whether this machine decodes with D3D11VA at all (else the test skips).
#[cfg(windows)]
fn d3d11va_here() -> bool {
    match probe_decode(HwAccel::D3d11va) {
        Ok(()) => true,
        Err(why) => {
            eprintln!("skipped: no D3D11VA decoding here ({why})");
            false
        }
    }
}

/// Every frame of `clip` through `accel` equals software's: same count,
/// same timestamps, same samples, same colour; seeks too, including after
/// the end of the stream. Returns the decoder's final accel.
#[cfg(any(windows, target_os = "linux"))]
fn assert_matches_software(clip: &std::path::Path, accel: HwAccel) -> HwAccel {
    let mut hw = crate::VideoDecoder::open(clip, accel).unwrap();
    let mut sw = crate::VideoDecoder::open(clip, HwAccel::Software).unwrap();
    let mut n = 0;
    loop {
        let a = hw.next_frame().unwrap().map(|f| hw.take_frame(f).unwrap());
        let b = sw.next_frame().unwrap().map(|f| sw.take_frame(f).unwrap());
        match (a, b) {
            (None, None) => break,
            (Some(a), Some(b)) => {
                assert_eq!(a.time, b.time, "frame {n}");
                assert_eq!(a.color, b.color, "frame {n}");
                assert!(yuv(&a) == yuv(&b), "frame {n} differs");
                n += 1;
            }
            _ => panic!("frame {n}: one decoder ended first"),
        }
    }
    assert!(n > 60, "{n} frames");
    // After the end of the stream, then forwards and backwards.
    for s in [1.5, 0.4, 2.9, 0.0, 1.0] {
        let t = void_core::Time::from_seconds(s);
        let a = hw.seek_exact(t).unwrap().map(|f| hw.take_frame(f).unwrap()).unwrap();
        let b = sw.seek_exact(t).unwrap().map(|f| sw.take_frame(f).unwrap()).unwrap();
        assert_eq!(a.time, b.time, "seek to {s}");
        assert!(yuv(&a) == yuv(&b), "seek to {s}: frames differ");
    }
    hw.accel()
}

#[test]
#[cfg(windows)]
fn d3d11va_frames_equal_software_frames() {
    let _g = global();
    if !d3d11va_here() {
        return;
    }
    set_detection(None);
    let _ = take_notices();
    // 8-bit H.264 with B-frames, a size that isn't a multiple of 16.
    let Some(h264) = clip_with("h264", "1278x718", &["-c:v", "libx264", "-pix_fmt", "yuv420p", "-bf", "3"]) else {
        eprintln!("skipped: no ffmpeg with libx264");
        return;
    };
    assert_eq!(assert_matches_software(&h264, HwAccel::D3d11va), HwAccel::D3d11va);
    // 10-bit HEVC (P010 from the GPU, yuv420p10 from software).
    if let Some(hevc10) = clip_with(
        "hevc10",
        "640x360",
        &["-c:v", "libx265", "-pix_fmt", "yuv420p10le", "-x265-params", "log-level=error"],
    ) {
        if crate::backend::detect::probe_decode_codecs(HwAccel::D3d11va).is_ok_and(|c| c.contains(&DecodeCodec::Hevc)) {
            let accel = assert_matches_software(&hevc10, HwAccel::D3d11va);
            eprintln!("10-bit HEVC decoded with {accel:?}");
        }
        let _ = std::fs::remove_file(hevc10);
    }
    assert!(take_notices().is_empty(), "no failures to report");
    let _ = std::fs::remove_file(h264);
}

/// A stream the GPU can't decode (H.264 4:4:4) falls back to software with
/// every thread, quietly (logged, no status-bar notice), frames intact.
#[test]
#[cfg(windows)]
fn unsupported_streams_fall_back_to_software_quietly() {
    let _g = global();
    if !d3d11va_here() {
        return;
    }
    set_detection(None);
    let _ = take_notices();
    let Some(clip) = clip_with("h264-444", "320x180", &["-c:v", "libx264", "-pix_fmt", "yuv444p"]) else {
        eprintln!("skipped: no ffmpeg with libx264");
        return;
    };
    let mut dec = crate::VideoDecoder::open(&clip, HwAccel::D3d11va).unwrap();
    let mut sw = crate::VideoDecoder::open(&clip, HwAccel::Software).unwrap();
    for i in 0..40 {
        let a = dec.next_frame().unwrap().unwrap();
        let b = sw.next_frame().unwrap().unwrap();
        assert_eq!(a.pts, b.pts, "frame {i}");
        assert_eq!(dec.download().unwrap().data(0), sw.download().unwrap().data(0), "frame {i}");
    }
    assert_eq!(dec.accel(), HwAccel::Software);
    assert!(take_notices().is_empty(), "an unsupported stream is not a failure");
    let _ = std::fs::remove_file(clip);
}

/// A codec the detection says this GPU doesn't decode opens in software
/// straight away; one it does opens on the GPU.
#[test]
#[cfg(windows)]
fn the_detection_decides_per_codec_at_open() {
    let _g = global();
    if !d3d11va_here() {
        return;
    }
    let Some(clip) = clip_with("h264-gate", "320x180", &["-c:v", "libx264", "-pix_fmt", "yuv420p"]) else {
        eprintln!("skipped: no ffmpeg with libx264");
        return;
    };
    let with = |codecs: Vec<DecodeCodec>| Detection {
        fingerprint: String::new(),
        decode: vec![d3d11va_status(true, codecs)],
        encode: vec![],
        encode_done: true,
    };
    set_detection(Some(with(vec![DecodeCodec::Hevc])));
    assert_eq!(crate::VideoDecoder::open(&clip, HwAccel::D3d11va).unwrap().accel(), HwAccel::Software);
    set_detection(Some(with(vec![DecodeCodec::H264])));
    assert_eq!(crate::VideoDecoder::open(&clip, HwAccel::D3d11va).unwrap().accel(), HwAccel::D3d11va);
    set_detection(None);
    // Images and other codecs without D3D11VA support never get a device.
    let png = std::env::temp_dir().join(format!("void-d3d11va-{}.png", std::process::id()));
    let made = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=64x64:d=1", "-frames:v", "1"])
        .arg(&png)
        .status()
        .is_ok_and(|s| s.success());
    if made {
        assert_eq!(crate::VideoDecoder::open(&png, HwAccel::D3d11va).unwrap().accel(), HwAccel::Software);
        let _ = std::fs::remove_file(png);
    }
    let _ = std::fs::remove_file(clip);
}

/// The real probe on this machine names the codecs it found.
#[test]
#[cfg(windows)]
fn the_d3d11va_probe_lists_codecs() {
    let _g = global();
    match probe_decode_codecs(HwAccel::D3d11va) {
        Ok(codecs) => {
            eprintln!("D3D11VA decodes {codecs:?}");
            assert!(!codecs.is_empty());
        }
        Err(why) => eprintln!("D3D11VA unavailable here: {why}"),
    }
}

// ---------------------------------------------------------------------------
// AMF encoding (Windows). Selection, arguments and limits are pure and tested
// on every machine; the real encodes skip without AMF.

/// An encode detection: `amf` / `nvidia` work for every codec, software too.
fn encode_detection(amf: bool, nvidia: bool) -> Detection {
    Detection {
        fingerprint: String::new(),
        decode: vec![],
        encode: [(Backend::Amf, amf), (Backend::Nvidia, nvidia), (Backend::Software, true)]
            .into_iter()
            .flat_map(|(backend, ok)| {
                VideoCodec::ALL.into_iter().map(move |codec| EncodeStatus {
                    backend,
                    codec,
                    ok,
                    detail: if ok { String::new() } else { "no driver".into() },
                })
            })
            .collect(),
        encode_done: true,
    }
}

#[test]
fn windows_encodes_with_amf_then_software_and_nvenc_only_on_request() {
    use Backend::*;
    let encoders = &[Amf, Nvidia];
    let list = |c| encoder_candidates(c, encoders, true);
    assert_eq!(list(Choice::Auto), [Amf]);
    assert_eq!(list(Choice::Prefer(Amf)), [Amf]);
    assert_eq!(list(Choice::Prefer(Nvidia)), [Amf, Nvidia]);
    // Linux keeps every backend for every choice, as before.
    for c in Choice::ALL {
        assert_eq!(encoder_candidates(c, LINUX, false), LINUX);
    }
    let pick = |c, ok| resolve(c, &list(c), true, "encoding", works_only(ok)).unwrap();
    assert_eq!(pick(Choice::Auto, &[Amf, Nvidia]).backend, Amf);
    // No AMF: software even where NVENC would work, quietly.
    let r = pick(Choice::Auto, &[Nvidia]);
    assert_eq!((r.backend, r.fallback), (Software, None));
    let r = pick(Choice::Prefer(Amf), &[Nvidia]);
    assert_eq!(r.backend, Software);
    assert_eq!(r.fallback.as_deref(), Some("AMD AMF encoding unavailable (amf broken); using software"));
    // NVENC when asked for; AMF stands in for it.
    assert_eq!(pick(Choice::Prefer(Nvidia), &[Amf, Nvidia]).backend, Nvidia);
    let r = pick(Choice::Prefer(Nvidia), &[Amf]);
    assert_eq!(r.backend, Amf);
    assert_eq!(r.fallback.as_deref(), Some("NVIDIA encoding unavailable (nvidia broken); using AMD AMF"));
    assert_eq!(pick(Choice::Prefer(Software), &[Amf, Nvidia]).backend, Software);
}

#[test]
fn an_export_amf_refuses_is_announced_and_a_machine_without_it_is_not() {
    let skipped = |why: &str| Resolved {
        backend: Backend::Software,
        fallback: None,
        skipped: vec![(Backend::Amf, why.to_string())],
    };
    let r = note_rejected_export(skipped("too wide"), Some(&encode_detection(true, false)), VideoCodec::H264);
    assert_eq!(r.fallback.as_deref(), Some("AMD AMF can't encode this export (too wide); using software"));
    let r = note_rejected_export(skipped("no driver"), Some(&encode_detection(false, false)), VideoCodec::H264);
    assert_eq!(r.fallback, None);
    let why = rejection(Backend::Amf, VideoCodec::Hevc, 320, 180, "Init() failed".into());
    assert_eq!(why, "HEVC at 320x180 was rejected: Init() failed");
    assert_eq!(rejection(Backend::Vaapi, VideoCodec::Hevc, 320, 180, "as it was".into()), "as it was");
}

#[test]
fn amf_arguments() {
    let s = |v: Vec<String>| v.join(" ");
    let amf = backend(Backend::Amf);
    let p = |codec, cbr| EncodeParams { codec, cbr };
    assert_eq!(
        s(amf.export_args(&p(VideoCodec::H264, false))),
        "-c:v h264_amf -usage transcoding -quality quality -profile:v high -frame_skipping 0 -rc vbr_peak"
    );
    assert_eq!(
        s(amf.export_args(&p(VideoCodec::Hevc, true))),
        "-c:v hevc_amf -usage transcoding -quality quality -profile:v main -skip_frame 0 -tag:v hvc1 -rc cbr"
    );
    assert_eq!(
        s(amf.export_args(&p(VideoCodec::Av1, false))),
        "-c:v av1_amf -usage transcoding -quality quality -skip_frame 0 -rc vbr_peak"
    );
    assert_eq!(s(amf.rate_args(&p(VideoCodec::H264, false), 8000)), "-b:v 8000k -maxrate 10000k -bufsize 8000k");
    assert_eq!(s(amf.rate_args(&p(VideoCodec::H264, true), 8000)), "-b:v 8000k -maxrate 8000k -bufsize 8000k");
    assert_eq!(amf.fit_params(&p(VideoCodec::Av1, false)), p(VideoCodec::Av1, true));
    // Exports only, and nothing for the `ffmpeg` program to open first.
    assert!(amf.intra_args(30).is_none() && amf.device_args().is_empty() && amf.cli_decode_args(true).is_empty());
}

#[test]
fn amf_sizes_it_cannot_write_are_named() {
    let note = |c, w, h| backend(Backend::Amf).size_note(c, w, h);
    for c in VideoCodec::ALL {
        for (w, h) in [(1920, 1080), (1080, 1920), (3840, 2160), (608, 1080)] {
            assert_eq!(note(c, w, h), None, "{c:?} {w}x{h}");
        }
    }
    assert!(note(VideoCodec::H264, 7680, 4320).unwrap().contains("4096×4096"));
    assert_eq!(note(VideoCodec::Hevc, 7680, 4320), None);
    assert!(note(VideoCodec::Hevc, 4320, 7680).unwrap().contains("8192×4352"));
    // av1_amf pads such widths without an error.
    assert!(note(VideoCodec::Av1, 1918, 1080).unwrap().contains("multiple of 8"));
    assert_eq!(note(VideoCodec::Av1, 1920, 1078), None);
    assert_eq!(note(VideoCodec::Hevc, 1918, 1078), None);
}

/// The selection with AMF detected, a size it can't do, and a stale cache.
#[test]
#[cfg(windows)]
fn the_windows_encoder_follows_choice_and_detection() {
    let _g = global();
    let expected = |c| expected_encoder(c, true).unwrap().backend;
    configure(Choice::Auto, Choice::Auto);
    set_detection(Some(encode_detection(true, true)));
    for c in VideoCodec::ALL {
        assert_eq!(expected(c), Backend::Amf);
    }
    assert_eq!(detection().unwrap().summary().split("; ").nth(1), Some("AMD AMF encode H.264 HEVC AV1"));
    // Proxies and reversed renders stay on x264.
    assert_eq!(intra_encoder(), None);
    // Refused before any probe: software with the reason, or an error.
    let r = choose_encoder(VideoCodec::Av1, 1918, 1080, true).unwrap();
    assert_eq!(r.backend, Backend::Software);
    assert!(r.fallback.unwrap().contains("multiple of 8"));
    assert!(choose_encoder(VideoCodec::H264, 8192, 4096, false).unwrap_err().contains("limited to"));
    // NVENC only when chosen.
    set_detection(Some(encode_detection(false, true)));
    assert_eq!(expected(VideoCodec::H264), Backend::Software);
    configure(Choice::Auto, Choice::Prefer(Backend::Nvidia));
    assert_eq!(expected(VideoCodec::H264), Backend::Nvidia);
    assert_eq!(intra_encoder(), Some(Backend::Nvidia));
    configure(Choice::Auto, Choice::Prefer(Backend::Software));
    set_detection(Some(encode_detection(true, false)));
    assert_eq!(expected(VideoCodec::H264), Backend::Software);
    configure(Choice::Auto, Choice::Auto);
    set_detection(None);
}

#[test]
#[cfg(windows)]
fn the_windows_detection_probes_amf_and_its_cache_follows_the_machine() {
    let _g = global();
    let dir = std::env::temp_dir().join(format!("void-hw-cache-amf-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cache = cache_file(&dir);
    let encode: fn(Backend, VideoCodec) -> Result<(), String> = |b, c| match (b, c) {
        (Backend::Amf, VideoCodec::Av1) | (Backend::Nvidia, _) => Err("no".into()),
        _ => Ok(()),
    };
    let p = fake(|_| Ok(()), encode);
    start_detection(p.clone(), Some(cache.clone()), false);
    wait_for_encoders();
    let d = detection().unwrap();
    assert_eq!(p.calls.load(Ordering::SeqCst), 2 + 9, "two decoders (not AMF), three encoders × three codecs");
    assert!(d.decode.iter().all(|s| s.backend != Backend::Amf));
    assert!(d.summary().contains("; AMD AMF encode H.264 HEVC; "), "{}", d.summary());
    start_detection(p.clone(), Some(cache.clone()), false);
    assert_eq!(p.calls.load(Ordering::SeqCst), 11, "cached");
    // Another driver or GPU: probed again.
    let other = Arc::new(Fake {
        decode: |_| Ok(()),
        encode: |_, _| Ok(()),
        fingerprint: "machine-2".into(),
        calls: AtomicUsize::new(0),
    });
    start_detection(other.clone(), Some(cache), false);
    wait_for_encoders();
    assert_eq!(other.calls.load(Ordering::SeqCst), 11);
    // The real fingerprint names the display driver's version.
    assert!(system_fingerprint().starts_with("v3|"));
    let _ = std::fs::remove_dir_all(&dir);
    set_detection(None);
}

/// Every AMF argument list really encodes: the right codec, size and frame
/// count, and a stream that decodes.
#[test]
fn amf_encodes_every_codec_and_rate_mode() {
    let amf = backend(Backend::Amf);
    for codec in VideoCodec::ALL {
        if let Err(why) = probe_encode(Backend::Amf, codec, 1280, 720, ENCODE_TIMEOUT) {
            eprintln!("skipped: no AMF {} here ({why})", codec.label());
            continue;
        }
        for cbr in [false, true] {
            let p = EncodeParams { codec, cbr };
            let out = std::env::temp_dir().join(format!("void-amf-{}-{codec:?}-{cbr}.mp4", std::process::id()));
            let made = std::process::Command::new("ffmpeg")
                .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=1278x718:r=120:d=1"])
                .args(["-vf", if codec == VideoCodec::Av1 { "scale=1280:718,format=nv12" } else { "format=nv12" }])
                .args(amf.export_args(&p))
                .args(amf.rate_args(&p, 8000))
                .args(["-g", "240"])
                .arg(&out)
                .output()
                .unwrap();
            assert!(made.status.success(), "{codec:?} cbr={cbr}: {}", String::from_utf8_lossy(&made.stderr));
            assert!(made.stderr.is_empty(), "{codec:?}: {}", String::from_utf8_lossy(&made.stderr));
            let mut dec = crate::VideoDecoder::open(&out, HwAccel::Software).unwrap();
            let mut n = 0;
            while let Some(f) = dec.next_frame().unwrap() {
                let f = dec.take_frame(f).unwrap();
                let width = if codec == VideoCodec::Av1 { 1280 } else { 1278 };
                assert_eq!((f.width, f.height), (width, 718), "{codec:?}");
                n += 1;
            }
            assert_eq!(n, 120, "{codec:?} cbr={cbr}");
            let _ = std::fs::remove_file(out);
        }
    }
}

/// A program that ignores the time limit is given up on promptly, even while
/// something it started still holds its error output open.
#[cfg(unix)]
#[test]
fn a_hung_program_is_given_up_on() {
    let started = std::time::Instant::now();
    let mut cmd = crate::process::command("sh");
    cmd.args(["-c", "sleep 6 & sleep 6"]);
    let r = super::detect::run_with_timeout(cmd, Duration::from_millis(200));
    assert!(r.unwrap_err().contains("timed out"));
    assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
}
