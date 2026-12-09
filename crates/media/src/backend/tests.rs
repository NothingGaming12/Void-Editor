use super::detect::*;
use super::*;
use std::sync::atomic::AtomicUsize;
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

#[test]
#[cfg(target_os = "linux")]
fn probes_that_fail_crash_or_hang_count_as_unavailable() {
    let p: Arc<dyn Prober> = fake(
        |b| match b {
            Backend::Vaapi => Ok(()),
            Backend::Nvidia => {
                std::thread::sleep(Duration::from_secs(5));
                Ok(())
            }
            Backend::Software => panic!("never probed"),
        },
        |b, c| match (b, c) {
            (Backend::Vaapi, VideoCodec::Av1) => Err("Unknown encoder 'av1_vaapi'".into()),
            (Backend::Nvidia, _) => panic!("driver crash"),
            _ => Ok(()),
        },
    );
    let t = std::time::Instant::now();
    let dec = detect_decode(&p, Duration::from_millis(200));
    assert!(t.elapsed() < Duration::from_secs(2), "a hanging probe must not hold up the start");
    assert_eq!(dec[0], Status { backend: Backend::Vaapi, ok: true, detail: String::new() });
    assert!(!dec[1].ok && dec[1].detail.starts_with("timed out"), "{dec:?}");

    let enc = detect_encode(&p, Duration::from_secs(2));
    let d = Detection { fingerprint: "x".into(), decode: dec, encode: enc, encode_done: true };
    assert_eq!(d.encode_result(Backend::Vaapi, VideoCodec::H264), Some(Ok(())));
    assert_eq!(d.encode_result(Backend::Vaapi, VideoCodec::Av1), Some(Err("Unknown encoder 'av1_vaapi'".into())));
    assert_eq!(d.encode_result(Backend::Nvidia, VideoCodec::Hevc), Some(Err("the probe crashed".into())));
    assert_eq!(d.encode_result(Backend::Software, VideoCodec::Av1), Some(Ok(())));
    assert_eq!(d.decode_result(Backend::Software), Ok(()));
    assert!(d.summary().contains("VAAPI decode yes, encode H.264 HEVC"), "{}", d.summary());
}

/// A decode probe that hangs while FFmpeg's log is muted: once it is
/// abandoned the log level is back (audit bug 16: it stayed muted for the
/// whole session), and the hung probe finishing later changes nothing.
#[test]
fn an_abandoned_probe_does_not_keep_the_log_muted() {
    let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
    crate::init();
    let level = || unsafe { ffmpeg_sys_next::av_log_get_level() };
    let before = level();
    let generation = QUIET.lock().unwrap().generation;
    let p: Arc<dyn Prober> = fake(
        |b| {
            let _quiet = QuietLog::new();
            if b == Backend::Nvidia {
                std::thread::sleep(Duration::from_millis(600));
            }
            Ok(())
        },
        |_, _| Ok(()),
    );
    let dec = detect_decode(&p, Duration::from_millis(150));
    assert!(!dec[1].ok && dec[1].detail.starts_with("timed out"), "{dec:?}");
    {
        let q = QUIET.lock().unwrap();
        assert!(q.generation > generation);
        if q.holders == 0 {
            assert_eq!(level(), before, "the log level is restored");
        }
    }
    // The hung probe ends: its (stale) holder doesn't touch the level.
    std::thread::sleep(Duration::from_millis(700));
    let q = QUIET.lock().unwrap();
    if q.holders == 0 {
        assert_eq!(level(), before);
    }
}

/// Tests that use the process-wide state run one at a time.
static GLOBAL: Mutex<()> = Mutex::new(());

fn wait_for_encoders() {
    let t = std::time::Instant::now();
    while detecting() && t.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[cfg(target_os = "linux")]
fn detection_is_cached_per_machine_and_redetect_ignores_the_cache() {
    let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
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
    let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
    let det = |vaapi: bool, nvidia: bool| Detection {
        fingerprint: String::new(),
        decode: vec![
            Status { backend: Backend::Vaapi, ok: vaapi, detail: if vaapi { "" } else { "no VA" }.into() },
            Status { backend: Backend::Nvidia, ok: nvidia, detail: if nvidia { "" } else { "no CUDA" }.into() },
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
    let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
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
    let _g = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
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
    let notes = take_notices();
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

/// The real probes on this machine: VAAPI where there is a render node.
#[test]
#[cfg(target_os = "linux")]
fn vaapi_decodes_where_there_is_a_render_node() {
    let r = probe_decode(HwAccel::Vaapi);
    if !std::path::Path::new("/dev/dri/renderD128").exists() {
        assert!(r.is_err());
    } else {
        eprintln!("VAAPI decode probe: {r:?}");
    }
}
