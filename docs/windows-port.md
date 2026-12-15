# Windows port plan

Void Editor ships on Windows in 1.0, alongside Linux. This document is the plan: what is Linux-only today, what replaces it on Windows, how to set up a Windows build machine, the order of PRs, CI, and the open questions.

Audited at `862b679` (main, 2026-12-10). Line numbers are from that commit. Where this document is unsure it says so, with how to find out. Related: the older, shorter blocker table in [audit-code.md §8](audit-code.md#8-windows-port-blockers) (R13 and R14 there map onto W5 and W3 here) and [history/hardware-backends.md](history/hardware-backends.md).

**Target machine:** the owner's PC (Ryzen 7 5800X, RX 9070 XT), dual-booting Artix and Windows 11. Claude Code runs on both, so every Windows slice is built and tested natively on the same hardware as the Linux benches.

**Ground rules for every slice:**
- **Linux stays byte-identical.** Windows code goes behind `#[cfg(windows)]` / `cfg(target_os = "windows")`. Linux `ffmpeg` command lines stay pinned by the existing tests (`backend::tests`, `export::process` tests, the proxy and reverse command tests). VAAPI H.264 exports still `cmp` equal against `origin/main`.
- **Benches unchanged on Linux.** Any slice touching decode, render or playback runs `--bench-play 20 --bench-start 0` and `--bench-scrub 8` on Linux before and after, as CLAUDE.md requires, and the same benches on Windows once it runs there.
- Platform code stays in the existing chokepoints: `void_media::process` (children, threads, priorities), `void_media::backend` + `void_media::hwaccel` (hardware), `app::opener` (links, folders, clipboard), `app::file_dialog`, `app::titlebar::platform` (window operations). Nothing outside them names Windows APIs.

---

## 1. Linux/Unix-specific pieces and their Windows replacements

### 1.1 Summary table

| # | Area | Today (Linux) | Where | Windows replacement | Slice |
|---|---|---|---|---|---|
| 1 | In-process hardware decode | VAAPI `AVHWDeviceType` / `AV_PIX_FMT_VAAPI`, cfg-gated | `media/src/hwaccel.rs:18-50` | `HwAccel::D3d11va` (`AV_HWDEVICE_TYPE_D3D11VA`, `AV_PIX_FMT_D3D11`); NVDEC (`CUDA`) already exists and works on Windows | W6 (**done in W4**) |
| 2 | Backend list | `Backend { Vaapi, Nvidia, Software }`; Windows order `[Nvidia]` | `media/src/backend/mod.rs:42-110` | Add `Amf` (AMD: D3D11VA decode + AMF encode) and `Qsv` (Intel: D3D11VA/QSV decode + QSV encode); Windows order `[Amf, Nvidia, Qsv]`, filtered by detection | W6, W7, W8 |
| 3 | `ffmpeg` CLI devices / encoders | `-init_hw_device vaapi=va:/dev/dri/renderD128`, `*_vaapi`, `scale_vaapi`, `hwupload` | `media/src/backend/args.rs:94-160` | AMF: no device needed for system-memory input (`-c:v h264_amf`), GPU path `-hwaccel d3d11va -hwaccel_output_format d3d11` + a D3D11 scaler; see 1.2 | W7 |
| 4 | Render node | `/dev/dri/renderD128..135` | `backend/args.rs:94-100` | Not needed. `cfg(target_os = "linux")` it | W1 |
| 5 | Detection fingerprint | `/proc/sys/kernel/osrelease`, `/proc/driver/nvidia/version`, `/dev/dri`, `*_drv_video.so`, `libcuda.so.1`, `ffmpeg` on PATH | `media/src/backend/detect.rs:402-440` | OS build number, each DXGI adapter's description + driver version, the `ffmpeg.exe` actually used (mtime), the FFmpeg DLLs' version | W6 |
| 6 | Low-priority children | `nice -n 15 ionice -c 3 <program>` | `media/src/process.rs:14-26` | `CommandExt::creation_flags(IDLE_PRIORITY_CLASS or BELOW_NORMAL_PRIORITY_CLASS \| CREATE_NO_WINDOW)`; see 1.3 | W3 |
| 7 | Children die with the app | `prctl(PR_SET_PDEATHSIG, SIGKILL)` in `pre_exec` | `process.rs:31-49` | A Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`; see 1.3 | W3 |
| 8 | Process alive | `/proc/<pid>` exists | `process.rs:53-55`, also `core/src/file.rs:537-542` (no `void-media` dep allowed there) | `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` + `GetExitCodeProcess == STILL_ACTIVE`; with start time (`GetProcessTimes`) against pid reuse (audit bug 17; pids are reused fast on Windows) | W1 (basic), W3 (start time) |
| 9 | Suspend / resume a child | `kill(pid, SIGSTOP/SIGCONT)` (proxy builder pauses while playing) | `process.rs:61-80`, used by `engine/src/proxy.rs:139-167` | `NtSuspendProcess` / `NtResumeProcess` from `ntdll.dll`; see 1.3 | W3 |
| 10 | Thread priority | `setpriority(PRIO_PROCESS, gettid(), 10)` | `process.rs:84-91`, called from `waveform.rs:95`, `sounds.rs:84` | `SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN)` (also lowers that thread's I/O and memory priority, which matches the intent) | W3 |
| 11 | Console windows for children | n/a | every `Command::new` (about 20 call sites) | `CREATE_NO_WINDOW` on every child, or each `ffmpeg`/`curl` run flashes a console window once the app is a GUI-subsystem exe. Route all through one `void_media::process::command(program)` helper | W1 |
| 12 | Which `ffmpeg` runs | `Command::new("ffmpeg")` from `PATH` | `export/process.rs:203`, `export/audio.rs:104,119`, `export/verify.rs:154`, `proxy.rs:721,794`, `reverse.rs:694,834`, `detect.rs:340`, `prefs_ui.rs:675`, `frames.rs:431` | A resolver `void_media::tools::ffmpeg()`: next to `void-editor.exe` first, then `PATH`. (Rust's `Command` on Windows already searches the exe's folder before `PATH`, so a bundled `ffmpeg.exe` works with no change; the resolver makes it explicit and lets the fingerprint and the About page name the real file) | W1 |
| 13 | File locks | `flock(LOCK_EX[\|LOCK_NB])`; off Unix: always granted | `engine/src/lock.rs:40-62` | `std::fs::File::lock` / `try_lock` (stable since Rust 1.89; `flock` on Linux, `LockFileEx` on Windows). Check that std uses `flock` and not `fcntl` on Linux before swapping (the lock-test `fork_guard` depends on `flock` semantics); otherwise `cfg(windows)` `LockFileEx` only | W1 |
| 14 | Free disk space | `statvfs`; off Unix `None` | `engine/src/disk_cache.rs:165-183` | `GetDiskFreeSpaceExW`. The test `disk_cache.rs:305` asserts `Some` and fails on Windows until then | W1 |
| 15 | Opening folders / URLs | `xdg-open`, `gio open`; Windows path exists but uses `cmd /C start "" <arg>` and `explorer` | `app/src/opener.rs:52-110` | `ShellExecuteW(NULL, "open", target)`. Two bugs in the current Windows path: `cmd` treats `&`, `^`, `%` in URLs and paths as syntax, and **`explorer.exe` exits with code 1 even on success**, so `launch()` (`opener.rs:133`) would report a failure every time | W4 |
| 16 | Clipboard | egui's copy is off (`clipboard` feature off); `wl-copy`, `xclip`, `xsel` | `opener.rs:140-195` | Either `OpenClipboard` + `SetClipboardData(CF_UNICODETEXT)` (`windows-sys`), or turn on eframe's `clipboard` feature for Windows only (a `[target.'cfg(windows)'.dependencies]` entry; resolver 3 leaves Linux untouched). Not `clip.exe` (it mangles non-ASCII text) | W4 |
| 17 | File dialogs | rfd only when an XDG portal is on D-Bus (`dbus-send`), else `zenity`, `kdialog` | `app/src/file_dialog.rs:11-165` | On Windows `portal_available()` is false and zenity/kdialog are missing, so **every dialog returns `None` today**. `cfg(windows)`: call rfd directly (native `IFileDialog`) | W1 |
| 18 | Text to speech | `espeak-ng` program on `PATH` | `app/src/tts.rs:19-130`, `keymap.rs:91`, `captions/tests/end_to_end.rs:36` | WinRT `Windows.Media.SpeechSynthesis` (renders to a WAV stream, uses the installed Windows voices) behind the same `installed` / `list_voices` / `render` functions; keep espeak-ng as a second engine if found (its MSI installs to `C:\Program Files\eSpeak NG\` and does **not** add itself to `PATH`) | W10 |
| 19 | Update check | system `curl` | `app/src/update.rs:197` | Windows 10 1803+ ships `C:\Windows\System32\curl.exe` (Schannel TLS). Same arguments; add `CREATE_NO_WINDOW`; call it by full path to avoid a `curl.exe` planted in the working folder | W1 |
| 20 | Model download | `curl` + `die_with_parent` | `captions/src/model.rs:233-240` | Same as 19 | W1 |
| 21 | Config / data / cache dirs | `dirs::config_dir()` (`~/.config`), `data_dir()` (`~/.local/share`), `cache_dir()` (`~/.cache`) | `settings.rs:235`, `keymap.rs:286`, `theme.rs:154`, `session.rs:34`, `crash.rs:24`, `captions/model.rs:126`, `tts.rs:135`, engine caches | `dirs` maps config **and** data to `%APPDATA%` (Roaming), cache to `%LOCALAPPDATA%`. Whisper models (up to ~1.5 GB) and autosaves must not live in Roaming: use `dirs::data_local_dir()` on Windows for models, TTS scratch, autosave, crashes. Settings, keymap, theme stay in Roaming. Caches already land in `%LOCALAPPDATA%\void-editor\` | W5 |
| 22 | Atomic save | temp + `rename` + fsync of the folder; dead temps swept by `/proc` check | `core/src/file.rs:495-542` | `rename` replaces an existing file on Windows (std uses `MoveFileExW(REPLACE_EXISTING)` or POSIX-semantics rename; which one depends on the Rust and Windows versions: check `library/std/src/sys/pal/windows/fs.rs`). It fails with a sharing violation while another process (antivirus, a backup tool, Dropbox) has the target open without `FILE_SHARE_DELETE`: retry a few times with a short sleep. The folder fsync is already skipped silently (`File::open(dir)` fails on Windows). `temp_owner_alive` treats every temp as alive off Linux (safe). `core` may not depend on `void-media`, so pass a liveness function in or keep the safe default | W5 |
| 23 | Relative media paths in `.void` | `MediaRef::relative: PathBuf`, serialized with the OS separator | `core/src/file.rs:342-370` | A project saved on Windows stores `media\clip.mp4`, which Linux treats as a file name with a backslash. This matters for the owner: **dual boot means the same project opens on both systems.** Write `/`-separated strings (Windows accepts `/`); on load accept both. Linux writes exactly what it writes today, so no `VERSION` bump (an older Linux build reads `/` paths fine). Absolute paths (`C:\...` vs `/home/...`) can't be shared; relink already handles that | W5 |
| 24 | Case sensitivity | `e != file::EXTENSION` (case-sensitive) | `session.rs:295,374` (others already use `eq_ignore_ascii_case`) | Compare extensions ignoring ASCII case; dedupe sources by content fingerprint, not path equality (`C:\Clips\A.mp4` and `c:\clips\a.mp4` are one file) | W5 |
| 25 | Deleting files in use | works on Linux | `prefs_ui` Clear cache, proxy/reverse resets, export partial cleanup | Windows refuses to delete a file a decoder still has open (FFmpeg opens without `FILE_SHARE_DELETE`). `disk_cache::hold` already guards in-use files; make every delete tolerate `ERROR_SHARING_VIOLATION` and retry or report | W5 |
| 26 | Long paths | n/a | everywhere | Rust std adds `\\?\` itself. Add `longPathAware` to the app manifest. FFmpeg converts UTF-8 to wide paths and handles long ones on recent versions (`libavutil/wchar_filename.h`); verify with a 300-character path test | W12 |
| 27 | Non-ASCII paths in C libraries | UTF-8 everywhere | whisper.cpp model load (`whisper_init_from_file` opens with a narrow `std::ifstream` path) | A user name like `Jöhn` puts the model under `C:\Users\Jöhn\AppData\...`, which a narrow-path C++ open reads in the ANSI code page and fails. Fix: `<activeCodePage>UTF-8</activeCodePage>` in the app manifest (Windows 10 1903+), or load the model from a buffer. Test both captions and `--sw` decode with a non-ASCII folder | W11, W12 |
| 28 | Crash/bug reports | `/etc/os-release`, `/proc/sys/kernel/osrelease`; the redactor already handles `\` | `app/src/report.rs:137-147` | OS from the registry (`HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion`: `DisplayVersion`, `CurrentBuild`; note `ProductName` still says "Windows 10" on Windows 11, so use build ≥ 22000), GPU from DXGI. The crash test (`crash.rs:289-296`) redirects data with `XDG_DATA_HOME`, which `dirs` ignores on Windows (it uses `SHGetKnownFolderPath`): add a `VOID_DATA_DIR` / `VOID_CONFIG_DIR` / `VOID_CACHE_DIR` override for tests (Linux-neutral when unset) | W4 |
| 29 | Console | none (a Linux binary) | `app/src/main.rs` | `#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]` so no console opens with the window; at start, `AttachConsole(ATTACH_PARENT_PROCESS)` so `--bench-play`, `--screenshot`, `--help` still print when run from a terminal | W1 |
| 30 | Exe icon, manifest | TODO in `app/build.rs:21-25` | `assets/logo/void-editor-windows.ico` (hand-made, never regenerate) | `embed-resource` (MIT/Apache) or `winresource` in `build.rs` when `CARGO_CFG_TARGET_OS == "windows"`: icon, version info, manifest (per-monitor-v2 DPI, `longPathAware`, UTF-8 code page, Common Controls 6 for rfd) | W12 |
| 31 | Window decorations / title bar | Custom bar via egui `StartDrag` / `BeginResize`; System mode | `app/src/titlebar/platform.rs` | winit implements both on Windows. Unknowns to test: drop shadow and Windows 11 rounded corners on an undecorated window (winit has `with_undecorated_shadow`, egui's `ViewportBuilder` may not expose it: check egui 0.37), Snap Layouts on the maximise button (needs `WM_NCHITTEST` returning `HTMAXBUTTON`, not available through egui; acceptable to lack), Aero snap by dragging (works with `StartDrag`), Alt+Space system menu, F10 / Alt activating a menu | W12 |
| 32 | IME | winit + egui IME events | text fields, text clips | Should work (winit's Windows IME support is mature). Test with the Japanese IME on a text clip and the search fields | W12 |
| 33 | wgpu backend | wgpu default; eframe picks | `app/src/main.rs:164` (no backend set), `render/src/headless.rs:7` | Measure DX12 vs Vulkan on Windows with `WGPU_BACKEND=dx12` / `vulkan` and `--bench-play`; pin the winner in eframe's `WgpuConfiguration` for Windows only. See 1.4 | W9 |
| 34 | Fonts | UI fonts embedded (Inter, JetBrains Mono); text clips use system fonts through cosmic-text/fontdb | `app/src/style.rs:110`, `text/src/lib.rs:38`, `core/src/text.rs:20` (`DEFAULT_FONT = "JetBrains Mono"`) | fontdb 0.23 reads `%WINDIR%\Fonts` and the per-user font folders (checked in its source). But the default text-clip font is not installed on stock Windows, so text clips would fall back and **render differently from Linux**. Load the embedded JetBrains Mono into the cosmic-text database when the system lacks it (Linux keeps its system copy, so its output is unchanged) | W13 |
| 35 | Audio output | cpal default host (ALSA/PipeWire) | `audio/src/lib.rs:59-106` | cpal's default on Windows is WASAPI shared mode; `default_output_config()` returns the mix format (usually 48 kHz f32), which the mixer already adapts to. Measure the device-clock interpolation (audio is the master clock) with `--bench-play`; WASAPI callback sizes differ from PipeWire's | W1 (works), W9 (measure) |
| 36 | Sleep granularity | Linux sleeps are ~precise | `player.rs:1123` (`sleep(5 ms)`), `recv_timeout` in the workers | Windows timers default to a 15.6 ms tick. Recent Rust std uses high-resolution waitable timers for `thread::sleep` where available (check the Rust 1.100 source, `sys/pal/windows/thread.rs`); `recv_timeout` (crossbeam parking) may not. If the bench shows LATE frames or a jittery clock, call `timeBeginPeriod(1)` while playing | W9 |
| 37 | Pipes into `ffmpeg` | export streams NV12 frames into `ffmpeg -i pipe:0` | `export/process.rs:194-212` | Works on Windows (anonymous pipes). Throughput is the question: 1080p NV12 is 3.1 MB a frame, 1080p120 ~373 MB/s. Measure `void-bench export-project` on both systems; if Windows is slower, enlarge the pipe or write from a dedicated thread | W1 (works), W7 (measure) |
| 38 | Line endings | no `.gitattributes` | repo root | Git for Windows defaults to `core.autocrlf=true`, turning `.rs`, `.wgsl`, `.ron`, `.toml` and `.void` fixtures into CRLF. RON and TOML parse CRLF, but tests that compare text, `include_str!` assets and the migration fixtures can change. Add `.gitattributes`: `* text=auto eol=lf`, and `*.png *.ico *.ttf binary` | W1 (first commit) |
| 39 | Tests that assume Linux | `sleep` program, `/proc/<pid>/stat`, `/tmp/...` literals, `which`, `gio`, `wl-copy` | `process.rs:106-134` and `proxy.rs:985` (already `cfg(linux)`), `opener.rs:300-345` (not gated), `file.rs:776` (guarded by `/proc` exists), `export_ui.rs:1517+` and `settings.rs:564` (`/tmp` strings only, no file I/O, so fine), `crash.rs:289` (see 28) | Gate the Linux-specific ones; add Windows twins for the process tests (spawn `cmd /C timeout` or `ping -n 6 127.0.0.1`, check suspension with `NtQuerySystemInformation` or by sampling CPU time) | W1, W3 |
| 40 | Bench tooling | `/proc/self/status` (peak RSS), `/proc` scan for `ffmpeg` children | `bench/src/export.rs:115-125, 276-290` | `GetProcessMemoryInfo` (`PeakWorkingSetSize`); children via the Job Object's process list (`QueryInformationJobObject(JobObjectBasicProcessIdList)`) or Toolhelp32 | W2 |
| 41 | Screenshot tool | writes `.ppm` | `app/src/screenshot.rs` | Portable already; only the fonts (34) and the window frame (31) differ | — |
| 42 | Build script | `git rev-parse` | `app/build.rs:8` | Works with Git for Windows on `PATH` (falls back to "unknown" otherwise) | — |
| 43 | Shell scripts | none in tests; `scripts/make-icons.py` (Python + Pillow, optional) | — | Nothing to do. Tests spawn `ffmpeg`/`ffprobe` directly, never a shell | — |
| 44 | Signals | none handled (no SIGINT/SIGTERM handler); panics go through `guard` and the crash hook | — | Nothing to do. Log-off/shutdown arrives as a window close or a kill; autosave covers it. Ctrl+C in the terminal running a bench kills it, as on Linux | — |
| 45 | Symlinks | sound library scan walks folders | `engine/src/sounds.rs:124-150` | Test with a junction and a symlinked folder (Windows symlinks need Developer Mode); the loop guard must hold | W5 |
| 46 | Permissions | no `PermissionsExt`/`set_mode` anywhere (checked) | — | Nothing to do | — |
| 47 | `.desktop` file | `packaging/linux/void-editor.desktop` | — | Start-menu shortcut and `.void` file association from the installer | W14 |
| 48 | `libc` dependency | unconditional in `void-media` | `media/Cargo.toml` | `libc` builds on Windows (mostly empty); move it under `[target.'cfg(unix)'.dependencies]` for clarity. `void-engine` already does this | W1 |
| 49 | `HwAccel::platform_default()` | VAAPI on Linux, Software elsewhere | `hwaccel.rs:27-33`, used by `main.rs`, `hw_decode_available` | Becomes `D3d11va` on Windows once W6 lands | W6 (**done in W4**) |
| 50 | `vaapi_works` public API | export tests ask for VAAPI by name | `export/process.rs:183`, `engine/tests/size_fit.rs`, `containers.rs` | Rename to `hardware_encoder_works(codec, w, h) -> Option<Backend>` (keeps Linux behaviour) so the same tests exercise AMF on Windows | W7 |

### 1.2 Hardware backend layer on Windows

How the editor uses hardware today (unchanged by the port): **decode** happens in process through `ffmpeg-next` with an `AVHWDeviceContext`; frames are **copied to system memory** (`av_hwframe_transfer_data` + `av_frame_copy_props`, `media/src/decode.rs:526-538`) and uploaded to wgpu as NV12/P010. **Encode** (export, proxies, reversed renders) runs the `ffmpeg` program with backend-specific arguments from `HwBackend` (`backend/args.rs`). Detection probes each backend for real (a tiny decode, a tiny encode per codec), with timeouts, cached per fingerprint.

**What FFmpeg offers on Windows** (verify each on the chosen build with `ffmpeg -hide_banner -hwaccels`, `-encoders`, `-filters`):

| Role | FFmpeg name | Vendors | Notes |
|---|---|---|---|
| Decode hwaccel | `d3d11va` (`AV_HWDEVICE_TYPE_D3D11VA`, `AV_PIX_FMT_D3D11`) | AMD, NVIDIA, Intel | **The default for Windows.** Vendor-neutral, H.264/HEVC/AV1 on RDNA4. Frames are textures in a texture array; `av_hwframe_transfer_data` downloads them to NV12/P010 like VAAPI |
| Decode hwaccel | `d3d12va` | all (D3D12 drivers) | Newer (FFmpeg 7.0+). The route to zero-copy into a wgpu DX12 device later (1.4). Not needed for the first version |
| Decode hwaccel | `dxva2` | all | Legacy (D3D9). Skip |
| Decode hwaccel | `cuda` (NVDEC) | NVIDIA | Already implemented as `HwAccel::Nvdec`; works on Windows through `nvcuda.dll` |
| Decode hwaccel | `qsv` | Intel | D3D11VA covers Intel decode; QSV decode is only worth it if paired with QSV encode on the GPU |
| Encode | `h264_amf`, `hevc_amf`, `av1_amf` | AMD | AMF runtime (`amfrt64.dll`) comes with the Adrenalin driver; FFmpeg loads it at run time. AV1 needs RDNA3+ (the 9070 XT has it) |
| Encode | `h264_nvenc`, `hevc_nvenc`, `av1_nvenc` | NVIDIA | Already implemented (args identical to Linux). Runtime from the driver |
| Encode | `h264_qsv`, `hevc_qsv`, `av1_qsv` | Intel | Needs an FFmpeg built with libvpl (BtbN and gyan builds have it). **No Intel GPU on the owner's machine** (the 5800X has no iGPU): untestable here, ship as experimental like NVIDIA |
| Encode | `h264_mf`, `hevc_mf` | any (Media Foundation) | Generic MFT wrapper; weaker rate control. Not worth a backend |
| Encode | `h264_d3d12va`, `hevc_d3d12va` | any | Recent FFmpeg; vendor-neutral. Unsure how mature: check `-encoders` and compare quality against AMF before considering |
| GPU scale | `scale_d3d11` (FFmpeg 8.0+?), `vpp_amf` (FFmpeg 7.1+?), `scale_cuda`, `vpp_qsv` | — | **Unsure which exist in 9.1 and in which builds.** Check `ffmpeg -filters | findstr "d3d11 amf"`. Needed only for the GPU-only proxy path (decode, scale and encode without touching the CPU, the VAAPI `scale_vaapi` equivalent) |

**Proposed backend model** (keeps the `Backend` = "family of decode + encode hardware" idea, and Auto's "first working in platform order, then software"):

| Backend | Platforms | Decode (`HwAccel`) | Encode | Auto order (Windows) |
|---|---|---|---|---|
| `Vaapi` | Linux | `Vaapi` | `*_vaapi` | — |
| `Amf` (new) | Windows | `D3d11va` (new) | `*_amf` | 1 |
| `Nvidia` | Linux, Windows | `Nvdec` | `*_nvenc` | 2 |
| `Qsv` (new) | Windows (Linux later if wanted) | `D3d11va` | `*_qsv` | 3 |
| `Software` | all | `Software` | libx264 / libx265 / libsvtav1 | last |

Decode and encode are already separate settings (`decoder`, `export_encoder`). On Windows both `Amf` and `Qsv` decode through D3D11VA, so detection of decode is per accel, not per vendor: probe `D3d11va` once and report it for every D3D11VA-based backend. `Choice::ALL` becomes platform-dependent (only backends from `Backend::hardware()` plus Software), so the Preferences menu never offers VAAPI on Windows. Settings files are per OS (different folders), so `"amf"` never reaches a Linux build; unknown values already parse as Auto.

**AMF arguments to start from** (to be pinned by tests once measured, like VAAPI's; every value here needs a real run on the 9070 XT):
- Export: `-vf format=nv12 -c:v hevc_amf -usage transcoding -quality quality -rc cbr|vbr_peak -b:v … -maxrate … -bufsize …`. HEVC: check whether AMF emits a changing in-band PPS like `hevc_vaapi` did (the `hvc1` vs `hev1` tag issue, `export/process.rs:221-226`), and AV1 limits (`size_note`).
- Size-fit exports: measure VBR vs CBR overshoot as was done for VAAPI (`fit_params`, `args.rs:46-50`) at 2 Mbit/s on the owner's footage and on noise.
- Intra proxies / reverse (`intra_args`): `-c:v h264_amf -rc cqp -qp_i 34 -qp_p 34 -g 1 -bf 0` (check AMF accepts `-g 1` and produces all-intra: `ffprobe -show_frames | findstr pict_type`).
- GPU-only proxy path (`cli_decode_args(true)` + `gpu_scale_filter`): `-hwaccel d3d11va -hwaccel_output_format d3d11` then `scale_d3d11` or `vpp_amf` if present; otherwise decode on the GPU, download, scale with `scale=…:flags=area`, encode with AMF (what the VAAPI path does for sources it can't decode).

**Runtime probing / fallback:** unchanged design. `SystemProber::decode(Amf)` opens a `D3d11va` device and decodes 0.1 s of black; `encode(Amf, codec)` runs `ffmpeg … -c:v hevc_amf` on 0.1 s of black with the existing timeout. A missing AMF runtime (no AMD driver) fails the probe with "DLL amfrt64.dll failed to open"; NVENC without a driver fails similarly; both become fallback notices. The fingerprint (1.1 #5) invalidates the cache when the driver updates. A mid-file hardware decode failure falls back to software as today.

**Zero-copy (wgpu interop):** not at first. Linux doesn't do it either (VAAPI frames are downloaded), so a CPU copy keeps parity and benches comparable. If the Windows bench shows the download costing frames (1080p120 HEVC is the hard case: 120 × 3.1 MB downloads a second), the later option (W15) is: create FFmpeg's `d3d12va` device from wgpu's own `ID3D12Device` (wgpu-hal `dx12` exposes the raw device; build the `AVD3D12VADeviceContext` around it), decode into resources on that device, and wrap them as wgpu textures with `wgpu::hal::dx12::Device::texture_from_raw`. That ties wgpu to DX12 on Windows (1.4) and needs `unsafe` hal access. Sharing D3D11VA textures with a D3D12 device through shared NT handles is the other route; FFmpeg's D3D11VA pool uses texture arrays, which complicates sharing. Decide only with numbers.

### 1.3 Process utilities on Windows

All in `void_media::process` (its module doc already says so). Use `windows-sys` (MIT/Apache) for the API.

| Function | Windows implementation | Notes |
|---|---|---|
| `command(program)` (new) | `Command::new(resolved)` + `creation_flags(CREATE_NO_WINDOW)` | Every child goes through it, including `curl`, `ffprobe`, tests' helpers can stay plain |
| `background_command(program)` | `command(program)` + `IDLE_PRIORITY_CLASS` (Linux `nice 15` + `ionice -c 3` idle) | `IDLE_PRIORITY_CLASS` threads also get low I/O priority by default (I/O priority follows "background mode" for threads; **unsure** whether the priority class alone lowers I/O for a child: check with Process Explorer's I/O priority column). If proxies starve completely while editing, try `BELOW_NORMAL_PRIORITY_CLASS` and measure |
| `die_with_parent(cmd)` | No-op per command; instead `process::init()` at start puts the editor itself into a Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE \| JOB_OBJECT_LIMIT_BREAKAWAY_OK`. Children inherit the job automatically (nested jobs, Windows 8+), so there is no window between spawn and assignment. When the editor exits or is killed, the last job handle closes and every child dies | The opener must launch the browser / Explorer with `CREATE_BREAKAWAY_FROM_JOB` (or through `ShellExecuteW`, which hands off to an already-running Explorer), or closing the editor would close a browser it started. Keeps the existing call sites unchanged |
| `process_alive(pid)` | `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)`, `GetExitCodeProcess == STILL_ACTIVE` | Today it returns **false for every pid** off Linux, which on Windows makes another window's autosave look orphaned (`session.rs:306`) and another window's running export partial look stale (`export/process.rs:115`). Fix in W1 |
| pid + start time (bug 17) | `GetProcessTimes` creation time stored next to the pid | Linux: `/proc/<pid>/stat` field 22. Do both in the same slice so the registry format is the same on both |
| `suspend_process` / `resume_process` | `NtSuspendProcess` / `NtResumeProcess` (ntdll; undocumented but stable since XP and used by Process Explorer and Resource Monitor). Declare them with `#[link(name = "ntdll")]` if `windows-sys` doesn't expose them (check its `Wdk` feature) | Alternatives: enumerate threads (Toolhelp32) and `SuspendThread` each (documented, but races with threads created in between); Job Objects have no documented freeze. Test that a suspended `ffmpeg` holding an AMF session resumes cleanly and that the job still kills it while suspended |
| `lower_thread_priority()` | `SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN)` | Lowers CPU, I/O and memory priority of that thread |
| `free_space` (engine) | `GetDiskFreeSpaceExW` | |
| locks (engine) | `std::fs::File::lock` / `try_lock` or `LockFileEx` | Released when the handle closes or the process dies, like `flock` |

### 1.4 GPU backend for wgpu: DX12 or Vulkan

| | DX12 | Vulkan |
|---|---|---|
| Driver quality on RDNA4 | first-class | first-class (AMD's Vulkan driver) |
| Same code path as Linux | no (naga → HLSL → FXC/DXC) | **yes** (naga → SPIR-V, the Linux path) |
| Shader compile at start | FXC is slow on big shaders; DXC (`dxcompiler.dll`, or wgpu's `static-dxc` feature) is faster | fast |
| Presentation | DXGI flip model, best with DWM, HDR later | works through DXGI interop on AMD; occasionally worse with overlays / Alt-Tab on some drivers |
| Zero-copy decode later | natural (D3D12VA, 1.2) | needs Vulkan video or external-memory interop from D3D11 |
| WARP on CI | **yes**: a software DX12 adapter on every Windows runner | needs a software Vulkan ICD (no lavapipe on runners) |

Recommendation: start with wgpu's own default (log `AdapterInfo` at start, as Linux does), then in W9 run `--bench-play 20 --bench-start 0` and `--bench-scrub 8` with `WGPU_BACKEND=dx12` and `WGPU_BACKEND=vulkan` back to back on the same boot, plus the colour regression (`render/tests/known_colors.rs`) on both. Pin the faster one for Windows in eframe's `WgpuConfiguration` (`wgpu_setup` with explicit `Backends`) and in `render::headless`. Keep `WGPU_BACKEND` as an override. `OUTPUT_FORMAT` stays `Rgba8Unorm` (the swapchain on DX12 is `Bgra8Unorm`/`Rgba8Unorm`, never sRGB: check eframe picks a non-sRGB surface format on Windows, or colours will shift; the "too dark" history in [color-pipeline.md](history/color-pipeline.md) applies).

---

## 2. Native dependencies on Windows

### 2.1 Per dependency

| Dependency | Used by | How it builds/links on Linux | Windows: recommended | Licence notes |
|---|---|---|---|---|
| **FFmpeg libraries** (avcodec, avformat, avutil, swscale, swresample, avfilter, avdevice) | `ffmpeg-next` 9.1 / `ffmpeg-sys-next` 9.1.1, in-process decode and probe | system FFmpeg via pkg-config, bindgen at build time | **Prebuilt shared build**, `FFMPEG_DIR` pointing at it. `ffmpeg-sys-next`'s build script (checked: `build.rs:1164-1200`) uses `FFMPEG_DIR/include` and links `FFMPEG_DIR/lib` (or `lib/x64`) with `dylib` import libraries, else tries vcpkg (`vcpkg::find_package("ffmpeg")`), else pkg-config. It needs `.lib` import libraries for MSVC: check the build has `lib\avcodec.lib`; if it only has `.dll.a`, generate `.lib` from the `.def` files with `lib /def:avcodec-NN.def /machine:x64 /out:avcodec.lib` | Use a **GPL** build (x264, x265, SVT-AV1, AMF, NVENC headers, libvpl): GPL-2.0+ is compatible with this project's GPL-3.0-or-later. **Never a "nonfree" build** (libfdk_aac, CUDA NPP filters, `--enable-nonfree`): not redistributable. Shipping it means shipping or offering its exact source (see 5) |
| **`ffmpeg.exe`** (and `ffprobe.exe` for tests/bench) | export, proxies, reverse, probes | `ffmpeg` on PATH | The `bin\` folder of **the same** build as the libraries (same version, same hwaccels), copied next to `void-editor.exe` in releases | same as above |
| Which FFmpeg build | | | Candidates: BtbN `FFmpeg-Builds` (`ffmpeg-n9.1-latest-win64-gpl-shared-9.1.zip` style names, GitHub releases, reproducible scripts in the repo, includes AMF/NVENC/QSV/D3D11VA/D3D12VA), gyan.dev `ffmpeg-release-full-shared`. **Unsure whether either publishes a 9.1 shared build with `.lib` files today**: check their release lists. vcpkg's `ffmpeg` port can also build it (`vcpkg install ffmpeg[core,avcodec,avformat,avfilter,avdevice,swscale,swresample,ffmpeg,ffprobe,gpl,x264,x265,amf,nvcodec,qsv]:x64-windows`, feature names to verify with `vcpkg search ffmpeg`), but its version may lag 9.1 and it takes a long time | Headers must be 9.1 (CLAUDE.md: the current 9.1 crates also build against 9.0 headers, but 9.1 is what Linux tests) |
| Static vs shared | | | **Shared.** The app and `ffmpeg.exe` then run the same DLLs, which keeps detection honest (a probe of `ffmpeg.exe` speaks for the libraries too). Static linking (`ffmpeg-sys-next` feature `static` with a vcpkg `x64-windows-static` triplet) still needs a separate `ffmpeg.exe`, so it saves nothing. The `build` feature (compile FFmpeg from source) needs MSYS2 tools: avoid | |
| **whisper.cpp** | `void-captions` via `whisper-rs` 0.16 / `whisper-rs-sys` 0.15 | cmake + bindgen; Vulkan backend with `vulkan` feature | Same crates; MSVC + CMake build it (the build script adds `/utf-8` and links `advapi32` on Windows, checked). `--no-default-features` builds CPU-only. The `vulkan` feature needs the **LunarG Vulkan SDK** at build time (`VULKAN_SDK` env var, set by its installer; the build script panics without it, checked) for `glslc`; at run time `vulkan-1.dll` comes with the GPU driver | MIT |
| **Rubber Band** | `void-audio::stretch`, `#[link(name = "rubberband")]` | system `librubberband` | **vcpkg** `rubberband` port (`vcpkg install rubberband:x64-windows`; verify the port exists with `vcpkg search rubberband`), plus a small `build.rs` in `void-audio` that adds `cargo:rustc-link-search` from a `RUBBERBAND_DIR` env var (or uses the `vcpkg` crate) on Windows only. Alternative: compile Rubber Band 3.x's single-file build (`single/RubberBandSingle.cpp`, built-in FFT and resampler) with the `cc` crate from a vendored copy; no DLL to ship, but vendoring is a bigger change | GPL-2.0+ (or commercial): compatible |
| **espeak-ng** | TTS (optional program) | `espeak-ng` on PATH | Not a build dependency. Prefer the Windows speech API (1.1 #18). If kept: its MSI (GPL-3.0) installs outside PATH; look in `%ProgramFiles%\eSpeak NG\` | GPL-3.0: bundling allowed, adds ~20 MB of voice data |
| **resvg**, **cosmic-text**, **fontdb**, **egui/eframe/winit**, **wgpu**, **rfd**, **cpal**, **ron/serde/toml** | UI, icons, text, GPU, dialogs, audio | pure Rust or OS APIs | Nothing to install. wgpu DX12 uses the OS's `d3d12.dll`; FXC ships with Windows; DXC optional. cpal uses WASAPI. rfd uses `IFileDialog` (COM; needs Common Controls 6 in the manifest for themed dialogs) | MIT/Apache/zlib |
| **bindgen → libclang** | `ffmpeg-sys-next`, `whisper-rs-sys` | system clang | **LLVM for Windows** (`LIBCLANG_PATH` = `C:\Program Files\LLVM\bin`) | Apache-2.0 with LLVM exception (build tool only) |
| **curl** | update check, model download (run time) | system `curl` | `%SystemRoot%\System32\curl.exe` (Windows 10 1803+) | MIT-like (OS component) |
| **git** | `app/build.rs` commit id; Claude Code on Windows needs Git Bash | system git | Git for Windows | build tool only |

### 2.2 Windows setup checklist (fresh Windows 11)

Run in **PowerShell** unless marked. Package ids are winget's; confirm each with `winget search <name>` first (ids change occasionally). Reboot or open a new terminal after steps that change `PATH`.

1. **Windows Update** fully, and the latest **AMD Adrenalin** driver (it carries the AMF runtime `amfrt64.dll` and `vulkan-1.dll`). Check: `Test-Path C:\Windows\System32\amfrt64.dll`.
2. **Git for Windows** (also gives Git Bash, which Claude Code on Windows uses):
   `winget install --id Git.Git -e`
   then, so the repo stays LF and long paths work:
   `git config --global core.autocrlf false` and `git config --global core.longpaths true`.
3. **Enable long paths** (admin PowerShell):
   `New-ItemProperty -Path HKLM:\SYSTEM\CurrentControlSet\Control\FileSystem -Name LongPathsEnabled -Value 1 -PropertyType DWORD -Force`
4. **Visual Studio 2022 Build Tools** with the C++ workload (MSVC v143, Windows 11 SDK, CMake tools):
   `winget install --id Microsoft.VisualStudio.2022.BuildTools -e --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"`
5. **Rust** (MSVC toolchain):
   `winget install --id Rustlang.Rustup -e`, then `rustup default stable-x86_64-pc-windows-msvc` and `rustup component add rustfmt clippy`. Check `rustc -vV` shows `host: x86_64-pc-windows-msvc` and a version at least the Linux one (1.100).
6. **CMake** (whisper.cpp): `winget install --id Kitware.CMake -e`. Check `cmake --version`.
7. **LLVM** (libclang for bindgen): `winget install --id LLVM.LLVM -e`, then
   `setx LIBCLANG_PATH "C:\Program Files\LLVM\bin"`.
8. **FFmpeg 9.1 shared GPL build**: download the win64 GPL **shared** 9.1 archive (BtbN or gyan, see 2.1), extract so that `C:\ffmpeg\include\libavcodec\avcodec.h`, `C:\ffmpeg\lib\avcodec.lib` and `C:\ffmpeg\bin\ffmpeg.exe` exist. Then
   `setx FFMPEG_DIR "C:\ffmpeg"` and add `C:\ffmpeg\bin` to the user `PATH` (System Properties > Environment Variables, or `[Environment]::SetEnvironmentVariable("Path", $env:Path + ";C:\ffmpeg\bin", "User")`).
   Check in a new terminal: `ffmpeg -hide_banner -hwaccels` lists `d3d11va` and `d3d12va`; `ffmpeg -hide_banner -encoders | findstr amf` lists `h264_amf hevc_amf av1_amf`. If `lib\*.lib` is missing, see 2.1.
9. **vcpkg + Rubber Band**:
   `git clone https://github.com/microsoft/vcpkg C:\vcpkg`, `C:\vcpkg\bootstrap-vcpkg.bat`, `C:\vcpkg\vcpkg install rubberband:x64-windows`, then
   `setx RUBBERBAND_DIR "C:\vcpkg\installed\x64-windows"` and add `C:\vcpkg\installed\x64-windows\bin` to the user `PATH` (for `rubberband*.dll` at run time).
   `RUBBERBAND_DIR` is read by `crates/audio/build.rs` (Windows only; Linux prints nothing and links the system library as before): it names a prefix holding `lib\rubberband.lib` (vcpkg layout) or a folder holding `rubberband.lib` itself, and the script emits the link search path and the link library. No `$env:LIB` workaround is needed. Unset or wrong, the build prints a `cargo:warning` naming the problem and the link fails with LNK1181 "cannot open input file 'rubberband.lib'".
10. **Vulkan SDK** (only for the default `vulkan` feature, GPU captions): `winget install --id KhronosGroup.VulkanSDK -e` (or the LunarG installer). Its installer sets `VULKAN_SDK`. Check `echo $env:VULKAN_SDK` and `glslc --version`. Without it, build with `--no-default-features`.
11. **GitHub CLI** (PRs from Windows): `winget install --id GitHub.cli -e`, `gh auth login`.
12. **Optional:** Python 3 + Pillow only to rerun `scripts/make-icons.py`; espeak-ng MSI only if the espeak engine is kept; a **Dev Drive** (ReFS, Settings > System > Storage > Disks & volumes) for the repo and `CARGO_HOME`, which Defender scans less aggressively, making builds noticeably faster; or a Defender exclusion for the repo's `target\` folder.
13. **Clone and branch** (CLAUDE.md git workflow applies unchanged):
    `git clone https://github.com/NothingGaming12/Void-Editor C:\dev\Void-Editor`, `cd C:\dev\Void-Editor`, `git fetch origin`, `git switch -c <branch> origin/main`.
14. **Test footage:** the Linux `testclips/` folder sits on ext4, which Windows can't read. Copy it to an NTFS or exFAT drive both systems can see (or into the clone; it is gitignored), keeping the same file names so bench commands match.
15. **First build** (from a fresh terminal so every `setx` applies):
    `cargo build --release --no-default-features` first (no Vulkan SDK needed), then `cargo build --release`.
    Expect the first build to take longer than Linux's 4-5 min (whisper.cpp and Defender scanning).
    **The default (`vulkan`) build needs a short target folder.** whisper.cpp's Vulkan shader generator is an
    ExternalProject whose MSBuild tracker files land about 300 characters deep under
    `target\release\build\whisper-rs-sys-<hash>\out\build\ggml\src\ggml-vulkan\vulkan-shaders-gen-prefix\...`;
    MSBuild's FileTracker ignores the long-paths setting, so the build stops with `FTK1011` / `MSB8066`. Use
    `setx CARGO_TARGET_DIR C:\vt` (any short path) for default-feature builds, or clone the repo to a short path.
    `--no-default-features` builds are not affected.
    **Release builds:** dot-source `scripts\windows-env.ps1` first (`. .\scripts\windows-env.ps1`). It sets
    `CARGO_TARGET_DIR=C:\vt` (unless one is set) and pins whisper.cpp's CPU flags to AVX2 with MSVC's `/O2`, as
    the Linux packages do; without it the CPU caption path is several times slower. After changing those
    variables run `cargo clean --release -p whisper-rs-sys` once (whisper-rs-sys does not notice them).
    `scripts\package-windows.ps1 -Verify` builds the portable zip and checks it runs from a clean folder.
16. **Run:** `cargo run --release -- --sw testclips\<clip>.mp4`. FFmpeg DLLs must be on `PATH` (step 8) or next to the exe.
17. **Tests:** `cargo test --locked --no-default-features` and `cargo test --locked`. Since W1 both pass on Windows; Linux-only tests are gated (`cfg(target_os = "linux")`) and the crash-hook test is ignored until W4's `VOID_DATA_DIR`. Run-time DLLs (FFmpeg, `rubberband.dll`) must be on `PATH` for test binaries too.
18. **Claude Code on Windows:** install it per its docs (it needs Git Bash from step 2). It reads the same `CLAUDE.md`; tell it which slice from section 3 to do.

---

## 3. Slices (one PR each, in order)

Each slice keeps Linux byte-identical (cfg gating; pinned command-line tests unchanged; VAAPI H.264 export `cmp` equal) and Linux benches unchanged. "Where" says whether the slice can be done on Linux or needs the Windows machine. "Model" is the suggested Claude model: **Sonnet** for mechanical, well-specified work; **Opus** for design decisions, unsafe FFI, hardware and performance work.

| # | Branch | Scope | Risk | Where | How to test on Windows | Model |
|---|---|---|---|---|---|---|
| W0 | `windows-port-plan` | This document | none | Linux | — | — |
| **W1** | `feat-windows-build` | **Compile and run on Windows, software path only.** `.gitattributes` (first commit); `void-audio/build.rs` (`RUBBERBAND_DIR` on Windows); `libc` to `cfg(unix)` in `void-media`; `cfg(linux)` on `render_node` and other VAAPI-only bits that fail to compile; `process::command()` with `CREATE_NO_WINDOW` used by every child; `tools::ffmpeg()` resolver; `process_alive` via `OpenProcess`; `free_space` via `GetDiskFreeSpaceExW`; locks via `std::fs::File::lock` or `LockFileEx`; file dialogs call rfd directly on Windows; `curl` by full path; `windows_subsystem` + `AttachConsole`; gate Linux-only tests (opener names, crash test env); `HwAccel::platform_default()` stays Software on Windows | Medium (first contact; many small cfgs) | **Windows** (iterate `cargo build` there); the cfg edits can be drafted on Linux | `cargo build --release` both feature forms; `cargo test` both forms green except documented skips; open a project, play, scrub, import via the file dialog, export H.264 with libx264, build proxies, reverse a clip; Task Manager shows no console windows and `ffmpeg.exe` at low priority; first `--bench-play`/`--bench-scrub` numbers recorded as the Windows baseline (software decode) | **Opus** |
| W2 | `ci-windows` | Windows GitHub Actions job (section 4), non-blocking at first; bench tooling's `/proc` helpers get Windows versions (`bench/src/export.rs`) | Low | Linux to write, CI to iterate | the job itself | Sonnet |
| W3 | `feat-windows-process` | Job Object (`process::init`), `IDLE_PRIORITY_CLASS` children, `THREAD_MODE_BACKGROUND_BEGIN`, `NtSuspendProcess`/`NtResumeProcess`, pid + start time in the export registry and autosave info (fixes bug 17 on both systems; on Linux `/proc/<pid>/stat` start time), Windows twins of the process tests | Medium (unsafe FFI; registry format touches both OSes) | **Windows** (Linux half: the start-time part) | kill the editor from Task Manager during an export and during a proxy build: no `ffmpeg.exe` left; play while a proxy builds: the proxy process shows Suspended in Task Manager's Details tab, resumes after; two windows: second window's queue off, registry not corrupted | **Opus** |
| W4 | `feat-windows-desktop` | Opener via `ShellExecuteW` (no `cmd`, no explorer exit-code trap), Windows clipboard, OS/GPU info in reports, `VOID_*_DIR` overrides for tests | Low | **Windows** | About links, "Show in folder" for exports, Copy YouTube chapters with non-ASCII titles, a URL with `&` in it, crash report text | Sonnet |
| W5 | `feat-portable-paths` | `/`-separated relative paths in `.void` (load both), case-insensitive extensions, data-local dir for models / autosave / crashes / TTS on Windows, atomic save retry on sharing violations, deletes tolerant of in-use files, symlink/junction scan test | Low-medium (file format: Linux output must stay identical, check with the project round-trip bench and fixtures) | Linux for the format half (+ a Windows-style path unit test), **Windows** to verify | save a project on Windows, reboot to Linux, open it: media relinks by relative path; and the reverse; Clear cache while a proxy is playing | **Opus** (format), Sonnet (rest) |
| W6 | `feat-d3d11va-decode` | `HwAccel::D3d11va`, `Backend::Amf` (decode half), detection probe, Windows fingerprint, `platform_default()` = D3D11VA on Windows, Preferences shows only Windows backends | Medium-high (top-priority path: playback) | **Windows** | `--bench-play 20 --bench-start 0` on the CBR 80 clip and 1080p120 HEVC, `--bench-scrub 8`, against W1's software baseline, back to back; colour test (`known_colors`) with hardware frames; a mid-file decode failure falls back | **Opus** |
| W7 | `feat-amf-encode` | **Export half done as `windows-w5-amf-encode` (W5 results below); proxies and reverse still open.** AMF `HwBackend` (export, intra proxies, reverse, GPU-only proxy path if a D3D11 scaler exists), pinned argument tests, `fit_params` measured, `hardware_encoder_works` replacing `vaapi_works`, pipe throughput check | Medium-high (export correctness) | **Windows** | `void-bench export-project` speed vs libx264, frame count + `decode_check`, size-fit accuracy table like VAAPI's, `ffprobe` of proxies (all intra), export of 1080p120 and 1080x1920 shorts, HEVC played back in another player | **Opus** |
| W8 | `feat-windows-nvidia-qsv` | Enable `Nvidia` on Windows (exists; check the CUDA device opens) and add `Qsv` (experimental) | Low code, **untestable here** (no NVIDIA or Intel GPU) | Windows (builds and detection-says-unavailable only) | detection reports both unavailable with clear reasons on the AMD machine; argument tests pinned from FFmpeg docs; marked experimental | Sonnet |
| W9 | `perf-windows-gpu` | wgpu DX12 vs Vulkan measured and pinned for Windows; sleep/timer resolution check (`timeBeginPeriod` if needed); WASAPI clock check; surface format non-sRGB check | Medium (performance) | **Windows** | both backends with every bench, 0 UI frames over 20 ms, LATE 0, underruns 0; colours match Linux screenshots | **Opus** |
| W10 | `feat-windows-tts` | Windows speech engine behind `tts.rs`; espeak-ng discovery in Program Files | Low | **Windows** | Shift+T at the playhead with a few voices; WAV lands in `<project>\media` | Sonnet |
| W11 | `feat-windows-captions` | GPU captions (Vulkan feature) on Windows; non-ASCII model path; model download via `curl.exe` | Low-medium | **Windows** | auto captions on a 1-min clip, GPU and CPU; a user folder with `ö` | Sonnet |
| W12 | `feat-windows-window` | `build.rs` icon + version info + manifest (DPI, long paths, UTF-8 code page, Common Controls 6); custom title bar polish (shadow, corners, Aero snap, Alt+Space); IME; 125/150 % scaling; default title-bar mode on Windows decided | Low-medium | **Windows** | `--screenshot` at `--zoom 1.25/1.5`; drag to screen edges; two monitors with different scales; Japanese IME in a text clip | Sonnet (Opus if winit needs patches) |
| W13 | `feat-text-font-fallback` | Load the embedded JetBrains Mono into cosmic-text when the system lacks it, so text clips export the same on both OSes | Low (Linux unchanged if it has the font) | Linux (+ Windows check) | export a text-clip project on both OSes; compare frames visually / with a tolerance | Sonnet |
| W14 | `feat-windows-package` | **Zip done in W2, installer done as `windows-w6-installer` (W6 results below), release workflow in [RELEASING.md](RELEASING.md).** Release layout (`void-editor.exe`, FFmpeg DLLs + `ffmpeg.exe`, `rubberband.dll`, licences, FFmpeg source offer), portable zip, then an installer (Inno Setup per-user, see 5), `.void` association, Start menu entry, release workflow on tags | Low-medium | **Windows** (+ CI) | install on a clean Windows user account (or a VM without dev tools): starts, plays, exports; uninstall keeps user data | Sonnet |
| W15 | `perf-d3d12-zero-copy` (optional) | Decode on wgpu's own D3D12 device, no CPU copy | High | **Windows** | only if W6/W9 benches show the download costing frames | **Opus** |

**Order and parallelism.** W1 first (everything needs it). W2 right after, so every later PR has a Windows check. W3, W4, W5 are independent of each other. W6 before W7 (W7's GPU proxy path uses D3D11VA). W9 can run any time after W6. W10-W13 are independent polish. W14 last; W15 only on evidence.

**Can be done on Linux:** W0, W2 (authoring), W5's format half, W13, and the drafting of W1's cfg gates. `cargo check --target x86_64-pc-windows-msvc -p void-core -p void-text -p void-render` works from Linux after `rustup target add x86_64-pc-windows-msvc` (pure-Rust crates only; the FFmpeg and whisper build scripts need Windows headers and libclang targeting MSVC, so check the rest on Windows or in CI). **Needs the Windows machine:** W1 (to finish), W3, W4, W6-W12, W14, W15.

### W1 results (branch `windows-w1`)

Done as planned: `.gitattributes`; `audio/build.rs` (`RUBBERBAND_DIR`); `libc` under `cfg(unix)` in `void-media`; `process::command()` (`CREATE_NO_WINDOW`) and `background_command()` (`CREATE_NO_WINDOW | IDLE_PRIORITY_CLASS`) used by every app/engine child; `tools::{ffmpeg, ffprobe, curl}` (exe folder, then `PATH`; `curl` from `System32`); `process_alive` via `OpenProcess`; `free_space` via `GetDiskFreeSpaceExW`; locks via std `File::lock`/`try_lock` (`LockFileEx`; Linux keeps `flock`); file dialogs call rfd directly; `windows_subsystem` in release builds + `process::attach_parent_console()`; Linux-only tests gated. Nothing was needed for `render_node` (it compiles everywhere; only its tests are VAAPI-specific).

Pulled forward because they broke Windows use (decisions in the PR):
- **`\\?\` paths.** `canonicalize()` on Windows returns verbatim paths (`\\?\C:\...`); they reached `.void` files, the UI and `ffmpeg` arguments, and broke relative media paths (the prefix component never equals `C:`). `void_core::file::canonical()` strips the prefix when the plain path means the same file (dunce's rules, no new dependency); every `canonicalize` that feeds a path onwards uses it, and loading a `.void` on Windows cleans paths an earlier build saved.
- **Portable `.void` text.** Relative media paths are joined with `/` on every system (Linux output unchanged), and a `\`-separated relative path an early Windows build wrote still resolves on Linux (an extra candidate). RON's pretty printer defaults to `\r\n` on Windows; projects, the queue index and the detection cache now always write `\n`, so a project saved on Windows is what Linux would write. No `VERSION` bump: Linux writes exactly what it wrote.
- **Reverse renders off by one** (shared code, also Linux): the `ffmpeg` program seeks and times frames from the container's start, the editor from the video stream's. When the video starts later than the audio by more than 3/4 of a frame (6.25 ms at 120 fps), every segment picked frames one early and the first segment lost one ("reversed render has 3008 frames, expected 3009"). `VideoStreamInfo::start_offset` now shifts the seek and `trim` limits; a 0 offset gives the same command line as before.

First Windows numbers (software decode, RX 9070 XT, wgpu Vulkan, a generated 1080p120 H.264 40 Mbit/s clip, 60 fps timeline; `origin/main` built the same session, back to back):

| Bench | `origin/main` | W1 |
|---|---|---|
| `--bench-play 20 --bench-start 0` (2 runs) | LATE 0/0, underruns 1/0, UI p95 10.18/10.74 ms | LATE 0/0, underruns 0/0, UI p95 10.31/10.59 ms |
| `--bench-scrub 8` forward / backward p50 | 67 / 50 ms, UI p95 9.05 ms | 67 / 50 ms, UI p95 8.90 ms |
| `--bench-play 15 --fps 120` (120 fps timeline) | LATE 0, 104 skipped (display ~116 Hz) | LATE 0, 130 skipped |

### W2 results (branch `windows-w2`)

Done: the Windows CI job (section 4, with the changes below), the exe icon and version information, the portable zip, whisper.cpp's CPU flags on MSVC, and live caption progress (shared code).

- **whisper.cpp on MSVC was unoptimised and had no AVX.** Two causes: with `GGML_NATIVE` on, ggml's MSVC branch runs `FindSIMD.cmake`, which set nothing here (`GGML_AVX2:BOOL=OFF` in the cache); and cmake-rs replaces `CMAKE_<LANG>_FLAGS_RELEASE` for MSVC with its own flags (`-nologo -MD -Brepro`), dropping CMake's `/O2 /Ob2 /DNDEBUG` (the Release configuration's `<Optimization>` was empty). `scripts/windows-env.ps1` pins the same `GGML_*` list as the Linux packages (x86-64-v3: AVX2 minimum) and sets both flag variables, which cmake-rs then leaves alone. Same mechanism as Linux (environment variables read by whisper-rs-sys), set by the package script and CI rather than `.cargo/config.toml`, whose `[env]` would change Linux builds too. whisper-rs-sys does not rebuild when they change: the package script keeps a stamp in the target folder and cleans `whisper-rs-sys` when it differs.
- **Default features everywhere on Windows**: the zip, the release build and CI use Vulkan. The exe imported `vulkan-1.dll`, so it needed a graphics driver with Vulkan to start; since W3 it delay-loads it and starts without one (see W3 results). CI installs the Vulkan runtime because the test binaries still import it normally.
- **Icon**: `winresource` (MIT; uses toml and version_check, both already in the lock file), a Windows-host build dependency, writes the resource script itself and fills FileVersion/ProductVersion from the package version. `embed-resource` needs a hand-written `.rc` and more dependencies. A missing `rc.exe` only warns; the package script refuses an exe without version information.
- **Zip**: `scripts/package-windows.ps1 [-Verify]`. DLLs are found by walking `dumpbin /dependents` from the shipped programs through the FFmpeg and vcpkg `bin` folders, so nothing is listed by hand; the MSVC C++ runtime is copied app-local from Visual Studio's `VC\Redist`.

Captions on a 6:32 speech clip (Windows SAPI voice, `void-bench captions-run <clip>`), Ryzen 7 5800X, RX 9070 XT:

| Build | `small` | `large-v3-turbo` |
|---|---|---|
| CPU, as on `main` (no AVX2, no `/O2`) | 459 s (0.9x realtime) | not finished: 14 % after 6 min |
| CPU, pinned flags (`--no-default-features`) | 66 s (5.9x) | 205 s (1.9x) |
| CPU, pinned flags, Vulkan build with `--cpu` | 65 s | |
| GPU, Vulkan (default features) | 7.5 s (52x) | 6.8 s (58x) |

### W3 results (branch `windows-w3`)

One branch for W3, W4, the path and model parts of W5 and W11, W2's leftover bench helpers and a delay-loaded Vulkan loader (decisions in the PR).

- **Job Object on the children, not the editor.** `process::spawn_tied` (every ffmpeg and curl child) assigns the child to a kill-on-close job right after spawning it. Putting the editor itself in the job, as 1.3 proposed, would also catch the browser or Explorer that `ShellExecuteW` starts. Suspension uses `NtSuspendProcess`; a suspended child is still killed with the job. Background threads use `THREAD_MODE_BACKGROUND_BEGIN`.
- **pid reuse**: the export in-progress registry writes `<pid>.<creation time>` on Windows; Linux keeps bare pids (no Linux change; its `/proc` start time is still open). The autosave's pid lives in the `.void` and is unchanged.
- **Opener**: `ShellExecuteW` for links and folders, `SHOpenFolderAndSelectItems` to show an export selected, `explorer.exe` as the fallback with its exit code ignored; clipboard through `CF_UNICODETEXT`; OS release and build from the registry.
- **Folders**: `void_media::paths`. Models, autosaves, crash files and TTS scratch live in `%LOCALAPPDATA%` and move over from Roaming on first use. `VOID_CONFIG_DIR` / `VOID_DATA_DIR` / `VOID_CACHE_DIR` redirect them for tests. Models under a non-ASCII path load from a buffer. Saves retry the replace while another program holds the old file (Windows refuses with access denied).
- **Vulkan delay-load**: `/DELAYLOAD:vulkan-1.dll` + `delayimp.lib` on the editor and bench. ggml creates a Vulkan instance whenever whisper starts, even for the CPU, so a failure hook (`void_captions::vulkan`) answers a missing loader with functions returning `VK_ERROR_INITIALIZATION_FAILED`; ggml catches the error and registers only the CPU backend. Checked with a fake `vulkan-1.dll` next to the exe: the editor starts (wgpu on DX12), plays, and transcribes on the CPU; the GPU choice is greyed out.

Benches on `h264_120.mp4` (wgpu Vulkan, `origin/main` built the same session, back to back):

| Bench | `origin/main` | `windows-w3` |
|---|---|---|
| `--bench-play 20 --bench-start 0` (2 runs, alternating) | LATE 0/0, underruns 0/0, UI p95 10.07/10.27 ms, 0/0 frames over 20 ms | LATE 0/0, underruns 0/0, UI p95 10.15/10.06 ms, 0/0 frames over 20 ms |
| `--bench-scrub 8` forward / backward p50, UI p95 | 50 / 50 ms, 8.64 ms | 50 / 50 ms, 8.63 ms |
| `--bench-play 10` with a fake `vulkan-1.dll` (wgpu on DX12) | not run (imports `vulkan-1.dll` at start, so Windows refuses to load it) | LATE 0, underruns 0, UI p95 10.53 ms |

### W4 results (branch `windows-w4-hwdecode`): D3D11VA decoding

The decode half of slice W6, done as W4 (AMF encoding stays for W7). Details of the design: [history/hardware-backends.md](history/hardware-backends.md#d3d11va-decoding-on-windows-windows-w4-hwdecode).

- **`Backend::D3d11va`, decode only**, instead of the `Amf`/`Qsv` pair §1.2 proposed: decoding stays vendor-neutral, and AMF can arrive as an encode-only backend without touching it. Windows' Auto order is D3D11VA, NVIDIA, software; `HwAccel::platform_default()` is D3D11VA. Preferences offer Auto / D3D11VA / NVIDIA / Software for decoding and Auto / NVIDIA / Software for encoding (VAAPI is no longer offered on Windows).
- **Detection** decodes one embedded frame per codec on one D3D11VA device: `hardware backends (cached): D3D11VA decode yes (H.264 HEVC AV1 VP9); NVIDIA decode no (no NVIDIA driver or GPU), encode none; Software decode yes, encode H.264 HEVC AV1` on the RX 9070 XT (88 ms on a cold start). The Windows fingerprint now has the FFmpeg exe and DLLs, the OS build and each display driver's version, and Windows caches are versioned apart from Linux's.
- **Per-file fallback**, never breaking playback or export: codecs the detection didn't find, or with no D3D11VA support in FFmpeg (images, ProRes), open in software; a stream FFmpeg's hwaccel rejects (H.264 4:4:4, unsupported profile or size) is reopened in software with every thread from that frame, logged without a notice; a mid-file failure continues in software with a status-bar notice (unchanged).
- **Frame path: CPU copy** (`av_hwframe_transfer_data` to NV12 / P010, as VAAPI). Zero-copy into wgpu was not attempted: the copy already gives LATE 0 at 4K60 with a quarter of software's CPU, and wgpu runs on Vulkan here, so D3D11/D3D12 texture sharing would need either the DX12 backend (W9 decides that) or external-memory interop, plus unsafe hal access. Not worth the risk without a bench that shows the copy costing frames (W15).
- **Exact frames.** `void-bench decode-compare` (new) on every clip below: same frame count, same timestamps, same colour tags, **max error 0 / mean 0.0000 on Y, U and V** for sequential decode, 40 shuffled `seek_exact`s and 30 frames stepped backwards. Three D3D11VA-only fixes were needed to get there (VAAPI/NVDEC unchanged): seeks after end of stream reopen the decoder (FFmpeg's HEVC hwaccel returned the file's last frame for the first seek after a drain: 10-bit x265 clip), P010 is unpacked losslessly to planar 10-bit before the shared 10-to-8-bit conversion (swscale's P010 path was off by up to 1 on V, mean 0.26), and `get_format`'s fallback picks a software format.

| Clip | Decoder used | Result | decode+download fps, D3D11VA / software (16 threads) |
|---|---|---|---|
| `h264_120.mp4` (1080p120 H.264, a synthetic test pattern; earlier called real footage by mistake) | D3D11VA | exact | 632 / 2039 |
| `hevc_120.mp4` (1080p120 HEVC) | D3D11VA | exact | 637 / 1803 |
| `120fps blur test.mp4` (1080p120 H.264, real) | D3D11VA | exact | 591 / 1849 |
| 1080p120 H.264 / HEVC / AV1, AMF-encoded `testsrc2` | D3D11VA | exact | 302 / 294 / 291 (synthetic content) |
| 4K60 H.264 / HEVC (AMF) | D3D11VA | exact | 93 / 87 |
| 1080p60 HEVC Main 10 (x265, B-frames) | D3D11VA (P010) | exact | 144 / 426 |
| 1278×718 H.264 and HEVC; 1279×719 VP9 | D3D11VA | exact | |
| VFR H.264 (60/30 fps mix, dropped frames) | D3D11VA | exact | |
| 1080p VP9 | D3D11VA | exact | |
| H.264 High 4:4:4 | software (rejected by the GPU, reopened) | exact | |

The decode-only throughput is lower than software's on this 16-thread CPU: one D3D11VA session decodes a frame at a time and the copy waits for it. That doesn't matter for playback (each track has its own decoder, and 4K60 needs 60 fps); the playback policy still switches to software for a source where hardware can't keep up (unchanged).

**Playback** (`--bench-play 20 --bench-start 0`, 60 fps timeline, two alternating rounds per row, `origin/main` and this branch built the same session; CPU = editor process CPU time over wall time, all threads, on 16 logical CPUs):

| Clip | `main` (software) | branch, D3D11VA | branch, `--sw` |
|---|---|---|---|
| `h264_120.mp4` | LATE 0/0, underruns 0/0, UI p95 10.20/10.80 ms, >20 ms 0/1, **2.50/2.63 cores** | LATE 0/0, underruns 0/1, UI p95 8.52/8.64 ms, >20 ms 0/0, **0.39/0.41 cores** | LATE 0/0, UI p95 9.93/10.51 ms, 2.55/2.65 cores |
| `hevc_120.mp4` | LATE 0/0, UI p95 8.70/8.67 ms, 1.14/1.08 cores | LATE 0/0, UI p95 8.66/8.52 ms, **0.35/0.30 cores** | LATE 0/0, UI p95 8.63/8.75 ms, 1.08/1.15 cores |
| 4K60 H.264 (80 Mbit/s) | LATE 0/0, UI p95 8.77/8.59 ms, **>20 ms 20/8**, 2.53/2.21 cores | LATE 0/0, UI p95 8.69/8.69 ms, >20 ms 0/0, **0.62/0.58 cores** | LATE 0/0, >20 ms 14/26, 2.30/2.42 cores |
| 4K60 HEVC (80 Mbit/s) | LATE 0/0, UI p95 8.71/8.69 ms, >20 ms 0/0, 2.42/2.44 cores | LATE 0/0, UI p95 8.95/9.03 ms, >20 ms 0/0, **0.66/0.59 cores** | **LATE 0/14**, >20 ms 1/34, 2.69/2.85 cores |

**Scrubbing** (`--bench-scrub 8`, two rounds; picture behind the playhead p50/p95):

| Clip | `main` (software) | branch, D3D11VA | branch, `--sw` |
|---|---|---|---|
| `h264_120.mp4` forward | 67/417, 67/317 ms; UI p95 13.3/13.5 ms, >20 ms 3/8; 2.75/2.93 cores | **50/100, 50/100 ms**; UI p95 8.45/8.47 ms, >20 ms 0/0; **0.67/0.63 cores** | 83/317, 83/300 ms; >20 ms 5/4; 2.75/2.76 cores |
| `h264_120.mp4` backward | 50/100 ms both | 50/100 ms both | 50/100 ms both |
| 4K60 HEVC, no proxy yet | forward p50 5000/4250 ms, backward 1100/917 ms, 4.4/4.0 cores | forward **1400/1300 ms**, backward **167/200 ms**, 1.36/1.35 cores | forward 5167/4900 ms, 4.3/4.5 cores |

(A fresh 4K clip scrubs from the original until its proxy exists; both decoders lag there, D3D11VA much less.)

**Export.** Export already decodes H.264 sources on the CPU and other codecs with the chosen hardware backend (`export/video.rs`); on Windows that is now D3D11VA for HEVC and AV1. Decoded frames are bit-exact (above), and a 3-layer export (`void-bench layers` with `hevc_120.mp4`, the 10-bit HEVC and the AV1 clip, `export-project`, x264) confirms it: x264 isn't deterministic here, so two software-decoded exports differ from each other, and hardware-decoded exports differ from them by exactly as much. Software vs software: 1584 of 1800 frames identical, the rest mean PSNR 71.8 dB (min 55.8); hardware vs software: 1579 and 1578 identical, mean 71.4 / 72.9 dB (min 55.4). Hardware decoding made the export 2.02-2.08× realtime instead of 1.87-1.92× and cut the editor process's CPU time from 30-31 s to 13-13.5 s (the x264 child not counted). So export keeps the existing rule; nothing export-specific changed. H.264 sources stay on the CPU in export (the rule from VAAPI times); whether D3D11VA should take them on Windows, where x264 competes for the same cores, is a question for W7 once AMF encodes.

**Still open:** (AMF encoding for exports: done in W5, below) proxies and reversed renders on Windows still encode and decode on the CPU (`cli_decode_backend()` maps D3D11VA to software); zero-copy (W15); `d3d12va` (not needed so far); choosing among several GPUs (D3D11VA uses the default adapter).

### W5 results (branch `windows-w5-amf-encode`): AMD AMF export encoding

The export half of slice W7, done as W5. Design: [history/hardware-backends.md](history/hardware-backends.md#amf-encoding-on-windows-windows-w5-amf-encode). Machine: Ryzen 7 5800X, RX 9070 XT.

**What works.** Exports encode with `h264_amf`, `hevc_amf` and `av1_amf`, picked by Auto, with the software encoders as the fallback. The log line reads `AMD AMF encode H.264 HEVC AV1`. Windows NVENC goes through the same layer, runs only when chosen, and is **untested** (no NVIDIA GPU here). No QSV.

**Parameters.**

| Parameter | Value | Why |
|---|---|---|
| `-usage` | `transcoding` | AMF's offline use case; the others trade quality for latency |
| `-quality` | `quality` | `high_quality` gained about 0.1 dB on HEVC and AV1 at about half the speed, and was identical on H.264 |
| `-rc` | `vbr_peak` / `cbr` | The dialog's Variable / Constant. Size-limited exports always use CBR |
| `-maxrate` | 1.25× (VBR), 1× (CBR) | The VBR peak the other encoders use |
| `-bufsize` | one second at the average | With the usual 2.5 seconds, H.264 spent only about 30 of 40 Mbit/s on hard footage |
| frame skipping | off | A skipped frame would fail the export's frame count |
| HEVC tag | `hvc1` | AMF's parameter sets never change within a stream, unlike `hevc_vaapi`'s |
| keyframes, pixel format | every 2 s, 8-bit NV12 | As on every encoder. The dialog has neither a keyframe nor a 10-bit option, so 10-bit was not added |

**Speed and quality.** `void-bench export-project`, same project, same bitrate setting, software then AMF. Time is × realtime; cores are the average busy out of 16 threads, for the whole PC. PSNR and SSIM are luma, every frame, against a near-lossless (400 Mbit/s x264) render of the same timeline. The last column compares the AMF file with the software file directly.

| Clip | Codec | Speed | Cores | Size (MB) | PSNR (dB) | SSIM | AMF vs software |
|---|---|---|---|---|---|---|---|
| OBS gameplay, 1080p120, 20 s | H.264 | 0.60 / **1.54** | 14.2 / 6.3 | 74.4 / 93.4 | 39.59 / 40.75 | .9716 / .9737 | 39.43 dB, .9709 |
| | HEVC | 0.32 / **1.40** | 11.5 / 5.7 | 51.2 / 66.8 | 37.87 / 39.37 | .9583 / .9645 | 38.69 dB, .9657 |
| | AV1 | 0.53 / **1.18** | 12.4 / 5.0 | 69.1 / 63.9 | 38.04 / 39.27 | .9576 / .9634 | 38.79 dB, .9649 |
| `120fps blur test.mp4`, 1080p120 | H.264 | 0.53 / **1.31** | 15.0 / 8.3 | 122.4 / 126.0 | 42.77 / 43.30 | .9854 / .9842 | 42.09 dB, .9840 |
| | HEVC | 0.24 / **1.17** | 10.9 / 7.6 | 83.4 / 85.8 | 42.11 / 42.20 | .9816 / .9812 | 42.01 dB, .9837 |
| | AV1 | 0.56 / **1.11** | 13.1 / 7.2 | 84.4 / 85.3 | 41.76 / 42.40 | .9801 / .9815 | 41.87 dB, .9834 |
| OBS gameplay upscaled to 4K60 | H.264 | 0.20 / **0.56** | 14.4 / 7.8 | 113.7 / 118.0 | 41.97 / 42.66 | .9778 / .9785 | 41.34 dB, .9752 |
| | HEVC | 0.12 / **0.50** | 13.6 / 7.1 | 74.8 / 84.1 | 40.70 / 41.63 | .9695 / .9740 | 40.88 dB, .9720 |
| | AV1 | 0.24 / **0.39** | 12.5 / 5.7 | 81.3 / 83.3 | 40.41 / 41.75 | .9659 / .9745 | 40.67 dB, .9696 |
| 4K60 test pattern | H.264 | 0.40 / **0.77** | 13.2 / 5.5 | 240.5 / 252.0 | 55.31 / 56.26 | .9993 / .9992 | 53.33 dB, .9989 |
| | HEVC | 0.24 / **0.72** | 13.4 / 5.0 | 161.7 / 175.2 | 49.11 / 52.12 | .9978 / .9986 | 48.22 dB, .9977 |
| | AV1 | 0.35 / **0.70** | 12.1 / 4.7 | 167.3 / 175.7 | 46.50 / 52.39 | .9955 / .9986 | 46.09 dB, .9953 |

How to read it:

- **AMF is 1.6× to 4.9× faster** (least for 4K AV1, most for 1080p HEVC) and leaves roughly half of the CPU free.
- **AMF files are often bigger.** x264 and x265 stop below the requested bitrate when they think the picture is good enough; AMF spends it. On the gameplay clip its H.264 file is 26% and its HEVC file 30% larger, so part of its lead there is simply more data.
- **At equal size the lead mostly goes.** AMF re-run at a lower bitrate on the gameplay clip: H.264 73.1 MB, 39.56 dB / .9663 against x264's 74.4 MB, 39.59 / .9716; HEVC 53.0 MB, 38.49 / .9574 against x265's 51.2 MB, 37.87 / .9583. PSNR is equal or better, SSIM slightly lower.
- **At low bitrates SVT-AV1 can be better**: 37.72 against 37.06 dB on the blur clip at 8 Mbit/s.
- **Visible difference:** none found, but that rests on one enlarged HEVC crop looked at side by side, not a blind comparison. For the smallest file at a given quality, software is still the safer choice.
- There is no real 4K60 recording on this PC: the 4K60 clips are upscaled 1080p gameplay and a synthetic pattern. `testclips/h264_120.mp4` is a synthetic pattern too.

**Correctness.** All 24 files had the right frame count, frame rate, BT.709 tags, start time and matching audio and video durations. A 45 s edit with cuts of the OBS recording (1080p120) came out at 5400 of 5400 frames, 0 timestamp mismatches and 0.00 ms audio lag in each codec. Five AMF exports played in the editor with LATE 0, underruns 0 and A/V offset within 6 ms. A 1.5 MB size limit gave 1.49 / 1.42 / 1.44 MB (H.264 / HEVC / AV1; HEVC needed its second attempt).

**Fallback.** Killing the AMF `ffmpeg` mid-export showed the notice, restarted in x265 and finished with all 2401 frames and no partial file. Sizes AMF can't write go to software up front with a notice. `av1_amf` pads a width that isn't a multiple of 8 **without an error** (1918 became 1920), so those are refused before probing and the finished file's dimensions are checked.

**Limits on the RX 9070 XT** (found by encoding):

| | Smallest accepted in the tests | Largest |
|---|---|---|
| H.264 | 96×128, 384×64 (64×64 fails) | 4096×4096 |
| HEVC | 384×128 | 8192×4352 |
| AV1 | 320×128, width a multiple of 8 | 8192×4352 |

**GPU decoding for H.264 sources in export** (the question W4 left): with AMF, D3D11VA decoding gave 1.34× instead of 1.43× at 1080p120 and 0.61× instead of 0.51× at 4K60. Mixed, so H.264 sources stay on the CPU.

**Left:** AMF for proxies and reversed clips (still x264), 10-bit export (needs a dialog option and a 10-bit pipe on every platform), D3D11VA for 4K H.264 sources in export, NVENC on real hardware, and other AMD generations.

### W6 results (branch `windows-w6-installer`): the installer

The installer half of slice W14. `scripts\package-windows.ps1 -Installer` builds the zip, then `void-editor-<version>-windows-x64-setup.exe` from the same staging folder, with a `.sha256` next to each. No application code changed: the `.VOID` argument handling from W3 already works through the shell.

| File in `scripts/installer/` | What it is |
|---|---|
| `void-editor.iss` | the installer; the version comes from `Cargo.toml` through the package script, the files from the staging folder |
| `versions.pas` | version comparison (Semantic Versioning order, so `1.0.0-rc.1` is older than `1.0.0`) |
| `inno-setup.ps1` | fetches Inno Setup **6.7.3**, pinned by SHA-256, into `<target>\tools` with `/PORTABLE=1`: no admin rights, no registry entries. `INNO_SETUP_DIR` points at another copy of the same version |
| `test-installer.ps1` | the tests below, for real, in the current user's profile |

**What it writes**, all per user: the install folder, the Start menu shortcut (and a desktop one if ticked), its Apps & features entry, and under `HKCU\Software\Classes` `.void`, `VoidEditor.Project` and `Applications\void-editor.exe`. If another program already owns `.void`, its default stays and the editor is only added to "Open with".

**Choices worth knowing**
- **Setup and the uninstaller refuse while the editor is open**, and ask the user to save and close it (a silent run stops with exit code 1 and changes nothing). Letting Windows' Restart Manager close it was tried and dropped: it couldn't close the editor, and unsaved work shouldn't depend on it.
- **No `.void` file is ever deleted**, even with "remove my data": the data folder's `autosave` can hold the only copy of a project that was never saved. Links inside the data folders are removed, not followed.
- The uninstaller reads the same `VOID_*_DIR` overrides as `void_media::paths`, only when they end in `void-editor`. The tests depend on this: the real folders are never touched.
- Windows notes file types and programs by itself once they are used (`FileExts`, `ApplicationAssociationToasts`, `MuiCache`). The uninstaller removes the entries that name Void Editor. A choice made with "Open with > Always" is protected by Windows and can stay behind.
- An upgrade deletes the old version's DLLs first, since FFmpeg's DLL names change with its version.

**Test results** (`test-installer.ps1`, Windows 11 26200, RX 9070 XT, run from an ordinary terminal): all checks pass.

| Step | Result |
|---|---|
| Silent install to a throwaway folder | 33 of 33 files identical to the zip's; shortcuts, Apps & features entry and association correct |
| Play a 1080p120 clip, PATH without FFmpeg and vcpkg | LATE 0, 0 skipped, underruns 0 (1 in an earlier run), its own `ffmpeg.exe`, D3D11VA |
| Open `My project.void` and `UPPER CASE.VOID` with the shell's open verb | the installed editor opens the project |
| Upgrade to a test build numbered 999.0.0-rc.2 | in place, one uninstaller, a stale DLL removed |
| Upgrade or uninstall while the editor runs | refused, nothing changed |
| Downgrade | refused, exit code 1 |
| Uninstall | everything gone, settings, models and projects kept |
| Uninstall with `/REMOVEDATA=1` | data gone, autosaved project kept, content behind a junction untouched |
| Snapshot of HKCU (classes, uninstall, Explorer file types, Run, App Paths), Start menu, desktop and the real data folders | 27307 lines before and after, 0 different |

The first run found a real bug: the downgrade was let through, because Inno's Pascal returns strings by reference and `A := NextPart(A, '.')` emptied `A`. The version comparison now has its own test table. The wizard and uninstaller were also clicked through by hand (dark mode, icon, licence, folder, shortcut, finish and the two uninstall questions).

**Not tested:** a PC without developer tools, Windows 10, a standard (non-administrator) account, the SmartScreen prompt (the file has to be downloaded for Windows to show it), an antivirus scan, and a literal double click (the test uses the open verb a double click runs).

**Left:** code signing (owner's decision, section 5), a winget manifest. The release workflow and the FFmpeg source that goes with each release are in [RELEASING.md](RELEASING.md); the sources of the libraries compiled into that FFmpeg are still not archived.

### W7 results (branch `windows-w7-fixes`): exit abort, cancel while loading, the unsaved dot

**1. The 0xc0000409 abort at exit.** A test process sometimes ends with `STATUS_STACK_BUFFER_OVERRUN` (a fail-fast) after every test passed.
- **Reproduced 3 times in about 2,100 test-process exits**: engine `shapes` 2 of 8 in a run of every engine, render and captions test binary 8 times, 8 at a time, while whisper.cpp was compiling; then 1 of 150 runs of `shapes` with four `libx264` encodes loading the CPU. Never otherwise: `color` 0 of 210 (up to 14 at once), `shapes` 0 of 100 alone, `shapes`/`color`/`look`/`crop` 0 of 160 at 16 at once, `shapes` 0 of 600 under load (the same build that aborted before). Stderr was empty every time, so it is not a Rust runtime abort (those print `fatal runtime error`), not a panic in a `Drop`, and not an FFmpeg assert (FFmpeg logs at error level, and asserts print).
- **Tools.** No cdb or WinDbg on this machine, and Windows Error Reporting writes nothing (no Application events, no dumps; the system has WER switched off). A small Win32 debugger (Python ctypes: `WaitForDebugEvent`, `StackWalk64`, `MiniDumpWriteDump`) catches a fail-fast as a first-chance `0xC0000409` with the fail-fast code and symbolised stacks (checked on a program that calls `abort`). Under it, `shapes` ran **240 times under load without a single abort**: the timing change hides it, so no stack of the real abort was captured.
- **What runs at exit** in those processes: no `Player` (`shapes` has none), no captions, no hardware detection (tests never start it). The export joins its layer decoders (scoped threads) and drops its GPU device before reporting Done; only the ffmpeg log reader (reading a closed pipe) may be left. What is left at exit is driver state: wgpu's default instance enables **every** backend, so each test process (and the editor) loads AMD's Vulkan, D3D12 **and OpenGL** drivers, the last only to list an adapter that is never chosen.
- **Change (hardening, cause not proven):** on Windows, `headless_device` (export and every GPU test) creates its instance with `void_render::windows_backends()`: Vulkan and DX12, `WGPU_BACKEND` still overrides. One driver fewer is loaded and torn down at exit. With so low a rate the effect can't be measured here (0 of 600 runs of `shapes` under load before and after). Exports are unchanged: `void-bench export-project` of a 30 s 1080p60 project with AMF H.264 took 12.1 / 12.6 s on main and 11.7 / 12.1 s on the branch, and the files are byte-identical. Linux is unchanged.
- **Not applied to the editor's window**, although the plan in 1.4 means to pin those backends later: leaving OpenGL out of eframe's instance made scrub UI frames slower at p95 (11.3-12.6 ms against main's 10.7-11.2 ms over four alternating runs; the branch with `WGPU_BACKEND=vulkan,dx12,gl` gave 10.75 / 10.43 ms again). The adapter chosen is Vulkan either way, so it is a side effect of loading AMD's OpenGL driver (timer resolution is a guess, not checked). Whoever pins the backends in W9 should bench scrub with and without GL.
- **The real editor:** 20 cycles of open (the 1080p120 H.264 clip), play (`--bench-play`, 1.5 s or 5 s), start auto captions with large-v3-turbo on the GPU (`--bench-captions MODEL`, new), and close through the normal close path (the bench sends `ViewportCommand::Close`), each under the debugger with the CPU loaded: **20 of 20 exited 0**, no exception. In 16 of them the whisper job was still loading or transcribing when the window closed.

**2. Cancel while loading (Vulkan build).** New test `captions/tests/end_to_end.rs::jobs_cancelled_while_their_model_loads_leave_the_next_one_working`: 10 jobs started and cancelled, or dropped as `reset_media` does when another project opens, 0-300 ms into the model load, each followed at once by the next; then one job that must finish. It needs a model but not espeak-ng (the audio is a tone), so it is the one whisper test that runs on Windows here. With `VOID_WHISPER_MODEL` = large-v3-turbo q5_0 on Vulkan0: passes (debug build 106 s: 10 model loads for 11 jobs, so 9 cancelled jobs were already loading and overlapped the next start; every one ended Cancelled, the last Done). The 20 editor cycles above close with a job loading too. Nothing broke; no code change was needed.

**Benchmarks** (1080p120 H.264 clip, 120 Hz display, `origin/main` and this branch built the same session, alternating, isolated `VOID_*_DIR`): `--bench-play 20 --bench-start 0` LATE 0 in all six runs; UI p95 8.66 / 8.68 / 8.73 ms main, 8.74 / 8.68 / 8.63 ms branch; underruns 1 in one main run, otherwise 0. `--bench-scrub 8` (proxies cached): picture behind the playhead p50 283-367 ms forward on both, UI p95 10.36 / 10.15 ms main, 10.08 / 10.12 ms branch. (Scrub on this Windows machine is far from the Linux target of 67 / 117 ms on main too: not changed here.)

**3. The unsaved dot after opening** is not Windows-specific: see [projects-and-media.md](history/projects-and-media.md) ("Opening a project no longer marks it unsaved").

**Also found:** a `void-bench layers` sample whose clip runs past the end of its 25 s source fails auto captions with "no audio in ... (stream 1)" (the job asks for audio after the file's end). Not changed here.

---

## 4. CI: a Windows job

Add a second job to `.github/workflows/ci.yml`; leave the Linux `check` job exactly as it is.

| Item | Proposal |
|---|---|
| Runner | `windows-latest` (Windows Server 2025 at the time of writing; VS 2022 Build Tools, CMake, LLVM and vcpkg are preinstalled on GitHub's Windows images: confirm in the runner image README before relying on them, and set `LIBCLANG_PATH` explicitly) |
| Rust | `dtolnay/rust-toolchain@stable` with `rustfmt, clippy`; `Swatinem/rust-cache@v2` (works on Windows) |
| FFmpeg | Download the pinned 9.1 GPL shared archive in a step, **check its SHA-256** (pinned in the workflow), extract to `C:\ffmpeg`, set `FFMPEG_DIR`, add `bin` to `GITHUB_PATH`. Cache the archive with `actions/cache` keyed on the version + hash |
| Rubber Band | `vcpkg install rubberband:x64-windows` with the runner's vcpkg; cache `C:\vcpkg\installed` (or vcpkg's binary cache folder) with `actions/cache` keyed on the vcpkg commit. (vcpkg's old `x-gha` binary-cache backend was removed: unsure of the current recommended GitHub cache backend, check vcpkg's binary caching docs) |
| Features | `--no-default-features` (no Vulkan SDK on the runner, same as Linux CI). Optionally a weekly job installing the Vulkan SDK to build the `vulkan` feature |
| Steps | `cargo fmt --check` (Linux already covers it; cheap, keeps CRLF out), `cargo clippy --all-targets --locked --no-default-features -- -D warnings`, `cargo test --locked --no-default-features` |
| GPU tests | No GPU on the runner, but DX12's **WARP** software adapter is there: render tests can request `force_fallback_adapter: true` on Windows CI (or `WGPU_BACKEND=dx12` with WARP) as Linux CI uses lavapipe |
| Audio | No audio device: tests that open cpal output must skip when there is none (check they already do) |
| Hardware | No GPU encoders: AMF/NVENC tests skip as VAAPI tests do on Linux CI. The real hardware checks stay manual on the owner's machine (recorded in each PR) |
| Disk | Windows runners have more free disk than the Arch container, but keep `CARGO_PROFILE_DEV_DEBUG=line-tables-only` and `CARGO_INCREMENTAL=0` as on Linux |
| Gating | `continue-on-error: true` on the Windows job until W1-W3 are in, then make it required in branch protection (the owner's setting) |
| Keeping Linux green | The Linux job is untouched; every Windows change is cfg-gated; PRs keep running both feature forms on Linux locally as CLAUDE.md says. A Windows-only failure never blocks a Linux-only PR while the job is non-blocking |

Expected Windows CI time: probably 20-30 min cold (whisper.cpp + FFmpeg bindgen), less with the caches. Measure on the first run.

---

## 5. Risks and open questions for the owner

| Topic | Risk / question | Recommendation / how to find out |
|---|---|---|
| **FFmpeg licensing** | Shipping FFmpeg DLLs + `ffmpeg.exe` means distributing GPL binaries: the release must include (or offer for 3 years in writing) the exact corresponding source and build scripts of that FFmpeg, x264, x265, SVT-AV1 and the other bundled libraries | Since W6 both packages carry `licenses\FFmpeg-SOURCE-OFFER.txt`, a three-year written offer naming the version, source commit and builder. **The project must be able to honour it: before the first public release, archive the sources of FFmpeg and the libraries in that build.** Original plan: ship a `licenses\` folder with every licence and a `SOURCES.txt` naming the FFmpeg build's tag/commit and its build-script repository; also attach the source archives to the GitHub release. Never use a nonfree build |
| **Codec patents** | H.264/HEVC/AAC are patent-encumbered; AV1 is royalty-free by design. Hardware encoders/decoders are licensed by the GPU vendor for their silicon; x264/x265 software encoding in a free distributed binary is a grey area that most open-source editors (Shotcut, Kdenlive) accept | Not legal advice. If it matters for 1.0, ask a lawyer; otherwise do what Shotcut/Kdenlive do. Decoding through FFmpeg does not need Microsoft's paid "HEVC Video Extensions" (that's for Media Foundation): **verify** on a clean Windows install that D3D11VA HEVC decode works without it |
| **Hardware encoder availability** | AMF needs an AMD driver; RDNA1/2 have no AV1 encode; NVENC session limits on consumer NVIDIA cards; QSV/NVIDIA untestable on the owner's machine | Detection already handles absence. Mark NVIDIA and QSV experimental on Windows as on Linux. Ask testers with NVIDIA/Intel for reports |
| **Code signing / SmartScreen** | An unsigned `.exe`/installer shows "Windows protected your PC" until it gains reputation. Since 2024 EV certificates no longer bypass this instantly. Options: Azure Trusted Signing (Microsoft's service, low monthly cost; eligibility for individuals is region-limited: check current rules), an OV certificate (now issued on a hardware token / cloud HSM, ~$200-400 a year), SignPath Foundation (free signing for open-source projects that qualify) | Ship 1.0 unsigned with a README note if needed; apply for SignPath or Trusted Signing in parallel. **Owner's decision** (cost, identity verification) |
| **Antivirus false positives** | Unsigned Rust binaries that spawn processes, suspend them (`NtSuspendProcess`), use Job Objects and call `curl` can trip heuristics | Sign (above); never pack with UPX; submit false positives to Microsoft's Defender submission portal; keep `curl` the only network use |
| **Installer format** | Portable zip: no admin, simplest, no file association. **Inno Setup** (free, permissive licence, per-user install to `%LOCALAPPDATA%\Programs`, file association, uninstaller). **NSIS** (zlib licence, similar, more scripting). **WiX/MSI** (enterprise-friendly, more complex, per-machine by default). **MSIX** (requires signing; app container quirks with spawning `ffmpeg.exe` and file access are manageable but add work) | **Done** (W6 results): portable zip and Inno Setup per-user (no admin prompt, associates `.void`, keeps user data on uninstall). winget manifest after 1.0 |
| **Download size** | A full GPL FFmpeg shared build is large (on the order of 100+ MB unpacked; **measure** the chosen build) | Measured: zip 125 MB, installer 80.5 MB, 327 MB installed. Accept for 1.0; later a slim custom FFmpeg build (only the codecs/formats used) cuts it a lot |
| **Default title bar on Windows** | The custom bar may lack the Windows 11 shadow/corners/Snap Layouts | Decide in W12 after seeing it; System mode is a one-setting fallback |
| **wgpu backend** | DX12 vs Vulkan unknown on this machine | Decided by W9's benches |
| **Bench comparability** | Linux and Windows numbers on the same hardware are not directly comparable (different drivers, schedulers, timers) | Compare within one Windows boot, back to back, as on Linux; record the Windows targets as the same (LATE 0, underruns 0, 0 UI frames over 20 ms) |
| **Projects across the dual boot** | Same project opened on both systems: relative paths fixed by W5; caches are content-keyed per OS (proxies rebuild once per OS unless the cache folder is shared, which is not proposed) | Keep footage and projects on a drive both systems mount (NTFS or exFAT) |
| **Settings migration** | None needed: each OS has its own settings | — |
| **Update checker on Windows** | It links to the release page; no auto-install | Unchanged. An installer-based updater is out of scope for 1.0 |
| Open: FFmpeg 9.1 Windows build | Whether BtbN/gyan publish 9.1 shared builds with MSVC `.lib` import libraries | Check their release pages before W1; fall back to vcpkg or generating `.lib` from `.def` |
| Open: `std::fs::rename` semantics | Whether the Rust 1.100 std rename uses POSIX semantics on Windows 11 (replace even when the target is open) | Read `library/std/src/sys/pal/windows/fs.rs` or test: hold the `.void` open in another process and save |
| Open: priorities | Whether `IDLE_PRIORITY_CLASS` lowers a child's I/O priority | Process Explorer's I/O priority column during a proxy build |
| Open: GPU scale filters | Whether `scale_d3d11` / `vpp_amf` exist in the chosen 9.1 build | `ffmpeg -filters` |

---

## Decisions made in this document (unattended)

- Vendor-named Windows backends (`Amf`, `Qsv`) sharing a vendor-neutral `D3d11va` decoder, instead of a single `D3d11va` backend, because encode is vendor-specific and the existing settings separate decode from encode.
- CPU copy of decoded frames first (parity with Linux); zero-copy only as an optional, evidence-driven slice.
- Shared FFmpeg (DLLs + the same build's `ffmpeg.exe`) rather than static.
- Job Object on the editor's own process (children inherit) rather than per-child assignment, so `die_with_parent`'s call sites stay unchanged.
- `NtSuspendProcess` for the proxy pause, over per-thread `SuspendThread`.
- Windows speech API for TTS on Windows, espeak-ng only as an extra engine.
- `/`-separated relative paths in `.void` with no `VERSION` bump (Linux output unchanged).
- Portable zip then Inno Setup per-user installer.
