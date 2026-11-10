# Void Editor

A simple, fast, native video editor in Rust. It's a personal tool for a YouTube creator, built to replace Shotcut/CapCut.
License: GPL-3.0-or-later.

## Top priority
**Smooth scrubbing and playback come first.** Lag while editing is unacceptable. Any change to the decode/render/playback path should be benchmarked (`void-bench`) before and after.

## Requirements (from the owner)
- Native desktop only: Rust, no Electron, no webview, no browser tech.
- Linux first (Artix, Hyprland/Wayland, runit). Windows is a strong want later, so keep platform code (decode hwaccel, encode, audio output, file dialogs) behind abstractions.
- Hardware: Ryzen 7 5800X, RX 9070 XT. VAAPI decodes and encodes H.264, HEVC Main/Main10 and AV1. Render on the GPU with wgpu.
- Footage: OBS recordings, 1080p60 H.264 / 1080p120 HEVC (AV1 later). There can be several audio streams (game and mic), so probe every stream on import. Long-form runs ~1–2 h with few sources and many overlays/SFX. Short-form is vertical 1080×1920 at under 1 min.
- Proxies: generate them automatically in the background (low-res, intra-frame) and switch to them invisibly. Export always uses the originals.
- Editing: Premiere-style single workspace with a multi-track timeline. Edits: split at playhead, trim, ripple delete, speed (keep-pitch by default, toggle per clip), crop, transitions, text/captions, video and audio fades, mixing.
- Audio: each source audio stream becomes its own track, linked to the video but editable on its own. Extra tracks hold SFX and music. Tracks get volume/mute/solo. Clips get volume and fade in/out. Show waveforms and a master meter. Export mixes down to stereo by default, with an option to keep tracks separate.
- Effects for v1: blur and chroma key only (see "Effects").
- Zoom: no keyframes. Zooms live on a **zoom lane** above V1 as blocks with amount, ease in/out and a focus rect. Create one by selecting a range and pressing `Z`, or by holding `Z` and dragging a rectangle on the preview (3 s default). Drag the edges to resize.
- Export: 1080p60 YouTube and 1080×1920 Shorts, up to 120 fps (plain resolution and frame-rate dropdowns, no presets; see "Export redesign"). Encode on the GPU (VAAPI now, AMF on Windows later), H.264 and HEVC. Export runs in the background and never freezes the UI.
- UI: dark and minimal, with four panels: preview, timeline, a small context-sensitive properties panel and a media list. Theming is data-driven from the "nothing" palette (Catppuccin Mocha layout, mauve accent `#c186f9`). See "Theme" below. **No hardcoded colors in UI code.**
- Keyboard-heavy but mouse-friendly. Keybinds are consistent, remappable via `~/.config/void-editor/keymap.toml`, and listed on an in-app cheat sheet generated from the action registry.
- Projects: RON `.void` files with autosave and full undo/redo.
- Nice-to-have after v1: local Whisper captions, silence removal.
- Process: build in phases, each ending in something runnable. Give short, direct updates. Ask before assuming anything important.

## Git workflow (mandatory)
- Repo: https://github.com/NothingGaming12/Void-Editor (`origin`). `main` received the initial history push. **Never push to `main` again**, and never merge PRs; the owner reviews and merges.
- **Always branch from the latest `main`** (`git fetch origin && git switch -c <branch> origin/main`). Every phase or fix gets its own branch: `phase-N-name`, `fix-<short-description>`, `docs-<topic>`. Push it and open a PR with **base `main`** (`gh pr create --base main`).
- **Never stack PRs on another PR's branch.** Stacked PRs (base = another feature branch) get merged into that branch instead of `main`. This happened with #2 and #3, which landed in `docs` and needed a follow-up `docs → main` PR. If work truly depends on an unmerged PR, wait for it to merge, then rebase onto `main`.
- **Before asking for a merge, check every open PR's base is `main`:** `gh pr list --json number,baseRefName,headRefName`. Fix a wrong base with `gh pr edit <n> --base main` and mention it in the PR.
- PR description: what changed, how it was tested (commands and results), and benchmark numbers for anything touching decode/render/playback. End it with the attribution line.
- CI (`.github/workflows/ci.yml`, Arch Linux container) runs `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings` and `cargo test --locked`. Run the same three locally before pushing.
- Formatting: `rustfmt.toml` (120 columns). Run `cargo fmt` before every commit.
- README.md, CONTRIBUTING.md and `docs/screenshot.png` are user-facing. Update the README status table when a phase lands.

## Architecture
| Area | Decision |
|---|---|
| GUI | egui via eframe (wgpu backend). Custom timeline painted directly; preview is a wgpu texture registered with egui. |
| Preview | Own pipeline (decoder workers → GPU frame cache → wgpu compositor), not libmpv. Preview and export share **one compositor** (WYSIWYG). |
| FFmpeg | `ffmpeg-next` / `ffmpeg-sys-next` 9.x against the system FFmpeg 9.0. Raw `sys` calls for hwaccel. |
| HW decode | VAAPI `hw_device_ctx` + `get_format`. Frames reach the GPU via download + upload today; zero-copy is a later option. |
| Time | Integer flicks (`void_core::Time`, 1/705 600 000 s). Never use floats for timeline positions. |
| Audio | `cpal` behind an `AudioOutput` trait. Audio is the master clock during playback. Our own f32 mixer serves both preview and export. |
| Undo | Snapshot-based (`Arc<Project>` per edit). |
| Text | `glyphon`. File dialogs: `rfd`. |

### Crates (`crates/`)
- `core` (`void-core`): `Project` (sources, tracks, clips, linked multi-stream placement, the zoom lane), **edit ops** (`edit.rs`), zoom blocks (`zoom.rs`), transitions (`transition.rs`: the model, its ops and the A/B resolver), time, color descriptors, and the `.void` file format (`file.rs`: versioned RON, migrations, fingerprints, atomic writes). **No media/GPU/GUI deps** (serde + ron only).
- `media` (`void-media`): FFmpeg probe/decode/encode. `HwAccel` enum isolates platform backends (`Vaapi` on Linux; `D3d11va` later).
- `render` (`void-render`): wgpu YUV (NV12/planar) → RGB into an offscreen sRGB texture. Grows into the compositor.
- `audio` (`void-audio`): cpal output, sample queue, the master clock (`heard_seconds`, interpolated between device callbacks), the scrub-snippet path, `mix`: pure mixing math (dB↔gain, equal-power fades, mute/solo rules, peaks, clipping), and `stretch`: pitch-preserving time-stretch (Rubber Band FFI).
- `engine` (`void-engine`): the timeline `Player`. `reverse`: background renders of reversed clips (see "Reverse"). Its video worker resolves timeline → source frame and owns the frame cache, scrub logic, adaptive HW/SW decoder choice (measured, plus a bitrate look-ahead), next-cut pre-roll and drift catch-up. Its audio worker renders all audio tracks summed at unity gain (the Phase 5 mixer extends it). Also the thumbnail worker and `probe_source`.
- `app` (`void-editor`): the eframe window. Modules: `app` (shell, import, action dispatch, edits), `timeline` (widget and gestures, with headless gesture tests), `keymap` (action registry, `keymap.toml`, cheat sheet), `history` (undo/redo), `panels` (media list, properties, transport), `crop_props` (crop fields), `transition_ui` (Ctrl+D targets, properties), `theme`, `thumbs` (filmstrip textures), `bench` (in-window benchmarks).
- `text` (`void-text`): cosmic-text layout (system fonts, shaping, wrapping) and a CPU rasterizer that draws a `TextClip` into a premultiplied RGBA bitmap: box, shadow, outline, fill. See "Text".
- `bench` (`void-bench`): decode/seek benchmarks on real footage.
- The preview and export composite every video track (`void_render::Compositor`, one video worker per track; see "Overlays and layers").

## Build / run
Arch/Artix deps: `rust ffmpeg rubberband libva mesa clang` (bindgen needs clang; rubberband is linked directly for keep-pitch speed). Optional: `espeak-ng` for text to speech.
```
cargo build --release
cargo test
cargo run --release -p void-bench -- probe testclips/*
cargo run --release -p void-bench -- all testclips/* --seconds 30 --count 60
cargo run --release -p void-bench -- color testclips/* --frame 300        # color accuracy vs FFmpeg
cargo run --release -- "testclips/testclip 60fps hevc.mp4"            # player (or drag a file in)
cargo run --release -- <file> --bench-play 15                         # real-window playback bench
cargo run --release -- <file> --bench-scrub 8                         # real-window scrub bench
cargo run --release -p void-bench -- export <files> [--codec hevc] [--preset shorts]   # export + verify
cargo run --release -p void-bench -- project <files> [--long]         # save/load timing, round trip, export identity
cargo run --release -p void-bench -- speed <file> --out DIR           # speed-<pct>.void + speed-mixed.void (speed benches)
cargo run --release -- project.void [--bench-play 20 --bench-autosave] # open a project (autosave hitch bench)
```
App: `void-editor [files...] [--fps N] [--sw] [--bench-play SECS | --bench-scrub SECS]`. Files on the command line are imported and appended to the timeline. The project defaults to 1920×1080 @ 60 fps; `--fps` overrides the rate until project settings exist.

Keys (defaults; remappable, and the full list is in the in-app cheat sheet, F1 or `?`):
- Playback: Space play/pause · ←/→ one frame · Shift+←/→ 1 s · ↑/↓ previous/next edit point · Home/End.
- Zoom: **Z** add a zoom block (marked range, else selected clips, else 3 s at the playhead) · **Shift+Z** edit the focus on the unzoomed frame / review the zoomed result · Delete removes the selected block.
- Transitions: **Ctrl+D** add a cross dissolve (cuts between the selected clips, else the cut nearest the playhead; right-click a cut for the other types; with no cut, a fade from/to black on the free edge nearer the playhead) · Delete removes the selected transition.
- Editing: **Shift+T** text to speech · **Ctrl+Shift+B** bleep dialog · **Shift+B** bleep selection · **S** (or Ctrl+K) split at playhead (selected clips, else all tracks) · **Q / W** ripple-trim the clip start/end to the playhead · Delete/Backspace delete (leaves a gap) · **Shift+Delete** ripple delete · Ctrl+Z undo · Ctrl+Shift+Z / Ctrl+Y redo · Ctrl+A select all · Esc deselect · N toggle snapping · **Ctrl+] / Ctrl+[** clip speed faster/slower (selection, else the clip under the playhead; `speed_reset` and `toggle_keep_pitch` have no default key) · **Ctrl+R** reverse the selection / the clip under the playhead on or off, with its linked audio (**Ctrl+Alt+R**, or Alt on the properties checkbox: that clip only).
- View: `=`/`-` zoom · `\` fit · F3 stats · Shift+F3 reset stats · F5 reload theme + keymap · Ctrl+I import.
- File: Ctrl+S save · Ctrl+Shift+S save as · Ctrl+O open · Ctrl+N new (dialog) · Ctrl+M export. Close project: File menu (no default key: Ctrl+W was too close to W). The top bar has a **File** menu (New, Open, Save, Save as, Import, Export, Close project) and an **Export** button at the right.
- Held keys repeat only playhead stepping, edit-point jumps and zoom (`Action::repeats`); edits fire once per press.

Timeline mouse:
- Drag on the ruler or empty lane space to scrub.
- Click a clip to select it with its links (Shift/Ctrl adds or removes; Alt ignores links).
- **Drag a clip to move it**, including onto other tracks; dragging above the top track creates a new one. Alt moves it without its links. Moves that would overlap show a red outline and are rejected.
- **Drag a clip edge to trim; Ctrl+drag for a ripple trim.**
- **Transitions:** a box across the cut along the bottom of the row. Click selects it (with the linked audio's crossfade; Alt: it alone), **drag either end to change its length**, right-click it or a cut for the menu. The cut above the box still trims.
- **Zoom lane** (top row): drag a block to move it, drag its edges to resize; both snap and never overlap a neighbour (red outline when refused).
- Wheel pans · Ctrl+wheel zooms at the cursor · Shift+wheel scrolls tracks · middle-drag pans.

Gestures preview live and become one undo step on release. Drag a media-list item onto the timeline (snaps to frames and clip edges) or double-click it to append. Overlapping drops go to the next free video track. Dropping files on the window imports them, and appends them if the timeline is empty.
`testclips/` holds the owner's real footage. It is gitignored, so never commit it.

## Benchmarks (RX 9070 XT, 1080p, Phase 0)
| Clip | HW decode | HW + download | SW decode (16 thr) | Exact seek HW p50/p95 | SW p50/p95 |
|---|---|---|---|---|---|
| HEVC 60 fps, 2 s GOP | 890 fps | 357 fps | 523 fps | 86 / 148 ms | 165 / 263 ms |
| H.264 120 fps, 1 s GOP | 981 fps | 411 fps | 1262 fps | 61 / 123 ms | 59 / 111 ms |

Takeaways:
- Sequential playback has a lot of headroom.
- Frame-accurate seeks on the originals take 60–150 ms (decoding up to 119 frames from the keyframe), which is too slow for scrubbing. This confirms the proxy + keyframe-first + cache plan.
- The VAAPI → CPU download (`av_hwframe_transfer_data`) costs ~1.5 ms/frame. Try `av_hwframe_map` or DMA-BUF → Vulkan import before relying on it.

## Benchmarks (Phase 1, real window, 144 Hz display)
- Playback (`--bench-play 15`): **0 late, 0 skipped frames** on both clips with HW and SW decode. A/V offset is within ±5 ms. UI holds a steady 144 Hz (max frame ~8 ms).
- Scrub (`--bench-scrub`, a fast drag moving ~4 source frames per UI frame), measured as frames behind the playhead (p50/p95):
  - HEVC 60 original: 64 / 205
  - H.264 120 original: 47 / 133
  - **540p all-intra proxy: 4 / 7**, so the proxy tracks the mouse within about one UI frame.
- Proxy candidates (60 fps HEVC source, VAAPI encode at ~11× realtime):

| Proxy | GB/hour | Exact seek HW p50/p95 |
|---|---|---|
| 960×540 all-intra, qp 30 | 6.7 | **1.5 / 2.5 ms** ← chosen |
| 960×540 all-intra, qp 24 | 12.7 | 2.2 / 3.1 ms |
| 1280×720 all-intra, qp 24 | 17.7 | 4.2 / 5.2 ms |
| 960×540 GOP 8, qp 24 | 4.3 | 5.3 / 8.7 ms |

**Proxy format decision:** H.264 all-intra 960×540 at qp ~30, VAAPI encode and decode, source fps, no audio, color tags copied from the source (values below are for the OBS clips):
`ffmpeg -vaapi_device /dev/dri/renderD128 -hwaccel vaapi -hwaccel_output_format vaapi -i IN -vf scale_vaapi=w=960:h=540:out_range=tv:out_color_matrix=bt709 -c:v h264_vaapi -g 1 -qp 30 -an -color_range tv -colorspace bt709 -color_primaries bt709 -color_trc bt709 -chroma_sample_location left OUT.mp4`

### Lessons learned
- The audio device clock advances in callback-sized steps (10–20 ms). Interpolate it with wall time, or video frames come due in pairs and get skipped.
- Hold the clock on play/seek until the first frame of the new generation is decoded. Otherwise playback starts with late frames.
- While scrubbing, every UI frame issues a seek. Show any frame *newer than the one on screen*, not only the exact current target, or nothing ever displays mid-drag.
- edition 2024 reserves `gen`, so name it `generation`.
- The F3 overlay shows **UI work time** (inside `ui()`, ≤2 ms measured) and shows the frame interval only while repainting continuously. When paused, egui sleeps until input, so intervals there are idle time, not stalls.
- One HEVC play run showed a stalled clock (356/900 frames presented, 0 late) and it did not reproduce in later runs. The audio callback now logs gaps over 100 ms; watch for `audio callback gap` warnings.

## Color pipeline (decided after the "too dark" bug)
Video is **display-referred**. The YUV→RGB matrix produces gamma-encoded R'G'B', which must reach the screen with **no sRGB decode or encode anywhere**.
- `void_render::OUTPUT_FORMAT` is `Rgba8Unorm` (never `*Srgb`). egui-wgpu 0.37 treats every texture sample as gamma-encoded and expects `Rgba8Unorm` for native textures, so an sRGB view would linearize on sample. That was the bug: the picture averaged 6.4/255 against a 38.6/255 reference.
- Tag resolution per frame: **frame tags → stream (codecpar) tags → defaults** (BT.709 if height ≥ 720, else BT.601; limited range; chroma `left` for MPEG codecs, `center` for JPEG formats). Implemented in `void_media::frame::VideoFrame::from_ffmpeg`.
- `av_hwframe_transfer_data` copies pixels only. Always call `av_frame_copy_props` afterwards, or every VAAPI frame arrives untagged. Before this fix, 540p proxies were silently decoded as BT.601.
- Chroma siting is honored: the shader offsets chroma texture coordinates (`left` = +0.5 luma px horizontally). OBS clips are tagged `left`.
- Plain color/layout types (`PixelLayout`, `ColorMatrix`, `ChromaLocation`, `ColorSpace`) live in `void-core` and are shared by media and render.
- The proxy encode must carry the tags explicitly (`-color_range`, `-colorspace`, `-color_primaries`, `-color_trc`, `-chroma_sample_location`, plus `out_range`/`out_color_matrix` on `scale_vaapi`).

Both OBS test clips report: matrix bt709, range tv, transfer bt709, primaries bt709, chroma left.

**Verification** (`void-bench color <file> [--sw] [--frame N] [--ref ORIGINAL]`): renders a frame through our GPU path, reads it back, models what egui shows (`void_render::displayed_rgb`), and diffs it against FFmpeg swscale (`bilinear+accurate_rnd+full_chroma_int`, explicit matrix/range).
| Case | mean abs diff (R/G/B) | avg level ours/ref |
|---|---|---|
| Before fix (vs zimg ref) | 33.4 / 32.5 / 30.8 | 6.4 / 38.6 |
| After, originals, HW+SW, both clips | 0.02–0.39 | equal within 0.1 |
| After, with chroma forced to `center` (swscale's assumption) | 0.03–0.04, max 1 | equal |
| After, 540p proxy vs scaled original | 1.8–4.9 (qp30 + scaler) | equal within 0.2 |

The remaining max diffs (~30–46) against swscale are only at sharp chroma edges: swscale ignores chroma location and we honor `left`. Don't use zimg/zscale as the reference: with `dither=none` it truncates instead of rounding (Y=100 → 97, exact 97.8).

**Regression test:** `crates/render/tests/known_colors.rs` renders solid frames of 10 known colors (BT.709/601 × limited/full × NV12/planar) on a headless GPU and asserts ≤2 levels error on screen. It skips without a GPU. A mutation check confirmed it fails on the old bug (mid grey 128 → 56).

## Theme
- `crates/app/assets/theme.toml` is embedded as the default. A user override at `~/.config/void-editor/theme.toml` is merged key by key over it; press F5 to reload. A bad reference logs an error and falls back.
- `[palette]` holds named hex colors. `[roles]` maps UI roles to palette names or `#rrggbb`, and `[style]` holds `clip_fill_mix` and `selection_alpha`.
- Approved role mapping (Catppuccin Mocha layout):
  - Backgrounds: crust = letterbox and track gaps, mantle = panels and headers, base = timeline lanes.
  - Widgets: surface0 idle and ruler background, surface1 hover and borders, surface2 pressed and clip borders.
  - Ticks and disabled text: overlay0 and overlay1.
  - Text: subtext0 hints and ruler labels, subtext1 track names, text primary.
  - Accent: mauve for playhead, selection and focus; lavender for accent hover.
  - Clips: video blue, audio teal, text peach, zoom pink, blur sapphire, transition flamingo.
  - Status: red danger/mute, yellow warning/solo/snap, green/peach proxy ready/building.
- Clip body = clip color mixed 30% into `lanes`, with a full-color top stripe. `egui::Visuals` is built from the roles in `Theme::visuals()`.
- UI code uses only `theme.roles.*`. The only literal is `theme::NO_TINT` (a neutral image multiplier). Video black in gaps comes from the renderer (`draw_black`), not the UI.

## Timeline engine (Phase 2)
- `Player::set_project(Arc<Project>)` sends a snapshot to both workers after every change (`EditorApp::commit`, where undo snapshots will hook in).
- **Video worker** (`engine/src/video_thread.rs`): resolves `top_video_at(t)` → source frame. Playback decodes forward (a 120 fps source on a 60 fps timeline decodes and drops every other frame). Gaps send `None`, which shows as black.
- **Scrubbing**, latest-wins, in order:
  1. Exact cache hit.
  2. Nearest cached frame within 0.5 s, shown immediately.
  3. Decode forward only if **no keyframe lies between** the decoder position and the target (`VideoDecoder::can_decode_forward_to`, using the container index). Otherwise seek to the target's keyframe and show it at once.
  4. Preview frames every 30 ms while decoding toward the target. Newer targets *retarget* the running decode when reachable by the same rule.
- **Frame cache**: CPU LRU of `Arc<VideoFrame>` keyed by (source, source frame), 1.5 GB budget, plus an ordered key set for nearest lookups. Only scrub frames are cached; playback frames are not.
- **Frame buffer pool** in `void_media::frame`: 1080p planes exceed the malloc mmap threshold, so per-frame allocation meant mmap/munmap and page faults at 120 fps.
- Decode → UI queue holds 32 frames (533 ms at 60 fps, 266 ms at 120 fps). Player paused-mode shows any frame from the current *or newer* generation.
- **Audio worker**: one `AudioDecoder` reader per clip, re-seeked when its position drifts more than 2 ms. All audio tracks are summed at unity gain, then clamped. It always renders, silence included, so the device clock drives playback.
- **Thumbnails**: a separate worker takes keyframe thumbnails at 128×72, coarse to fine (8, 32, 128 … slots, at most 1000 per source, at least 1 s apart). The UI uploads at most 8 per frame.

## Benchmarks (Phase 2, timeline, 144 Hz display)
Playback (`--bench-play 12`, stats after the first second): **LATE 0, skipped 0, 0 slow decodes, queue full (33), clock rate ×1.0000**:
- 60 fps HEVC, 120 fps H.264 and 120 fps HEVC on a 60 fps timeline.
- Back-to-back clips across a clip boundary.
- **Under full CPU load** (16 busy loops): LATE 0 on 60 and 120 fps timelines.
- 120 fps timeline on a 144 Hz display: LATE 0. 5–15 skips per 11 s are inherent, because 120 fps isn't a divisor of 144 Hz.

Scrub (`--bench-scrub 10`, drag ≈ 67 ms of video per UI frame, 9.6× realtime; forward for half, then back over the same stretch). Values are the picture's distance behind the playhead, p50/p95:
| Source | Forward | Backward |
|---|---|---|
| 540p all-intra proxy (60 or 120 fps) | **67 / 117 ms (1.0 / 1.8 UI frames)** | **67 / 117 ms** |
| HEVC 60 original (2 s GOP) | 233 / 817 ms | 517 / 1800 ms |
| H.264 120 original (1 s GOP) | 375 / 875 ms | 267 / 850 ms |
| HEVC 120 (synthetic, 2 s GOP) | 600 / 1325 ms | 492 / 1767 ms |

Proxies track the mouse within one UI frame. Originals are GOP-bound, especially backward, which is the reason for Phase 4. Keyframe-aware seeking cut original forward lag ~3× (HEVC 60: 750 → 233 ms). Scrubbing originals shows ~1% UI frames over 20 ms, likely VAAPI decode/download contending with present on the same GPU. Proxies show 0.

### HEVC investigation (the 356/900 run)
- 12 repeated runs of the Phase 1 build (6 × 60 fps HEVC, 6 × synthetic 120 fps HEVC): 11 clean. The one failure (120 fps, LATE 174, video 383 ms behind) coincided with a parallel `cargo build`, so the 6-frame queue starved under CPU load.
- **Fixed** with the 32-frame queue plus the buffer pool. HEVC at 60/120 fps now plays with LATE 0 even with all 16 threads busy.
- The original 356/900 run (0 late, clock advancing slowly) never reproduced. `clock_rate` is now measured (×1.0000 in all runs) and audio callback gaps over 100 ms are logged. If it recurs, the overlay (F3) shows `clock ×…`.
- Test clip: `ffmpeg -vaapi_device /dev/dri/renderD128 -hwaccel vaapi -hwaccel_output_format vaapi -i "testclips/testclip h.264 120fps.mp4" -t 120 -c:v hevc_vaapi -b:v 12M -g 240 -c:a copy hevc120.mp4`. Ask for a real 120 fps HEVC OBS clip if one becomes available.

## High-bitrate playback (dual-audio clip investigation)
`testclips/testclip 120fps h.264 dual audio.mp4` is H.264 High 1080p120 with a 1 s GOP, no B-frames and **2 AAC streams**. It is **199 Mbps average** (9.2 GB for 6:08), 33× the other clips. OBS's quality-based rate control tracks scene complexity: **16 Mbps for 0–30 s, 40 Mbps for 30–60 s, then 135–342 Mbps**.

**Symptom:** playback was smooth for about a minute, then laggy, with video drifting further behind audio (9.8 s by the end).

**Root cause:** the hardware decoder's bitstream throughput. VAAPI H.264 on the RX 9070 XT caps at about **21–26 MB/s compressed (~170–210 Mbps)**: HW decode fps × average frame size lands there in every window. At 60 fps timeline speed the decoder must still decode all 120 source frames per second (P-frames are references), so above ~200 Mbps it falls behind. Ruled out:
- Disk: 2.9 GB/s direct reads, file already in page cache.
- The second audio stream: identical with `--max-audio-streams 1`, clock rate 1.0000.
- Frame cache and memory: the cache is idle during playback.
- UI work: ≤ 4 ms.

Thumbnails (VAAPI at the time) added UI hitches but did not cause the slowdown.

Full clip, 60 fps timeline (`--bench-play 368 --bench-start 0 --bench-log`):
| Decoder | Late frames | Timeline fps decoded in heavy windows | A/V at end |
|---|---|---|---|
| VAAPI (before fix) | 13,426 | 45–67 (needs 60) | −9.8 s |
| Software, 16 threads | 0 | 60, queue ~30 | −2 ms |
| **Adaptive (fix)** | **0** | 60 | −6 ms |

Decode throughput, heavy section 60–120 s (needs 120 fps):
| Source | VAAPI | Software |
|---|---|---|
| H.264 original (~270 Mbps) | 92 fps | **351 fps** |
| HEVC 168 Mbps (re-encode) | 128 fps | 145 fps |
| HEVC 343 Mbps (re-encode) | 72 fps | 101 fps (neither keeps up) |

**Fixes (pipeline bugs):**
1. **Adaptive decoder per source** (`DecoderPolicy` in `engine/src/video_thread.rs`). After a 120-frame warm-up, playback measures decode cost over 120-frame windows. If hardware uses more than 80% of the frame budget *and* the queue drops below half, it tries software, measures again and keeps the faster one. The choice is remembered per source (`decoder switches` in the stats). `VOID_NO_ADAPT=1` pins the initial choice.
2. **Drift catch-up.** The player publishes its clock. If production falls more than 3 frames behind, the worker skips to clock + 250 ms instead of showing every frame late, so A/V can't drift (−1.8 ms instead of −10.5 s with VAAPI pinned; `catch-ups` in the stats).
3. **Thumbnails use software decode, capped at 2 threads.** Keyframes only, so they're cheap. This keeps the hardware decoder and the CPU free for playback.

**Recording guidance (OBS):** use CBR or VBR with a cap rather than low-QP CQP, which spikes past 300 Mbps in busy scenes.
- **H.264: 50–100 Mbps** recommended. Up to ~150 Mbps stays on hardware decode. Higher still plays via the software fallback (~350 fps at 270 Mbps), at a cost of several CPU cores.
- **HEVC: 40–80 Mbps** recommended, **≤ ~120 Mbps** to play originals. Above ~150 Mbps neither decoder sustains 1080p120.
- For YouTube, 1080p60/120 masters above ~100 Mbps add no visible quality after YouTube re-encodes.

Proxies (Phase 4, 540p all-intra) remove the dependence on source bitrate for playback and scrubbing. Proxy generation should decode with the faster decoder: software for high-bitrate H.264.

Diagnostics added: `--bench-start SECS`, `--bench-log` (per-second: position, shown/s, late, skipped, decode/s, decode max, queue min, UI work max), `--max-audio-streams N`, and a per-30 s window breakdown in `void-bench decode`.

## Editing model (Phase 3)
- **Edit ops** live in `void_core::edit` as pure functions on `Project`, unit-tested: `split`, `split_all_at`, `trim(edge, to, ripple)`, `delete`, `ripple_delete`, `move_clips(ids, Δt, video_tracks, audio_tracks)`, `shift_after`, `with_links`, `edit_points`.
- **Links:** operations expand to link groups (video plus its audio streams), so trims and splits keep them in sync. Split halves get a *new* shared link id.
- **Ripple = sync-lock:** ripple edits shift clips after the edit point on **all** tracks, so overlays and SFX stay aligned. A ripple that would collide on any track is reduced to the largest amount that fits; it never overwrites.
- **Ripple start** (Q, or Ctrl+drag on a start edge) keeps the clip's position and trims its head; later clips shift left.
- **Normal trims** stop at neighbours and at source media bounds, with a minimum of 1 frame.
- **Moves** never overwrite. Overlapping drops are rejected (red ghost outline), and dragging above the top track adds a new one. Overwrite/insert edit modes may come later.
- **Snapping** (N to toggle) targets clip edges, the playhead and 0, within 8 px. Trims and moves are always frame-quantised.
- **Undo** (`app::history`): whole-project snapshots before each edit, with a 500-step limit and labels shown in the status line. All edits go through `EditorApp::edit(label, f)` or `apply_edited` (timeline gestures), then `commit()` pushes the snapshot to the engine.
- **Keymap** (`app::keymap`): the `actions!` table holds id, group, label and default bindings. `~/.config/void-editor/keymap.toml` uses `[bindings] split = ["S", "Ctrl+K"]` and replaces an action's bindings. Matching uses exact modifiers. Conflicts and parse errors are logged. The cheat sheet is generated from the same table.
- **Gesture tests** (`timeline::gesture_tests`) drive the real widget headlessly with synthetic pointer events: trim, ripple trim, move with snapping, overlap rejection, drag onto a new track, click select/seek.

## Proxies (Phase 4)
**Format:** H.264 all-intra, **QP 34**, long side 960 px, source fps, source colour tags, no audio, VAAPI encode (libx264 fallback). QP 34 instead of 30 cuts size 37% (heavy 1080p120: 20.1 → 12.6 GB/hour), and seeks are slightly faster (1.7 ms p50). Paused frames come from the original anyway (below), so proxy quality only matters while moving.

**Generation** (`engine/src/proxy.rs`, `ProxyManager`):
- **Runs the `ffmpeg` CLI** as child processes (`nice -n 15 ionice -c 3`), not the libraries in-process. That's battle-tested (VAAPI filter graphs, muxing), cancellable, crash-isolated and easy to parallelise. Shotcut and Kdenlive do the same.
- Children get `PR_SET_PDEATHSIG` (Linux) so they die with the app, even on SIGKILL. Windows needs a job object (Phase 9).
- **Two parallel segments** for sources of 60 s or more, split just before a keyframe:
  - The first part is decoded in hardware, the rest in software. The HW share is a per-codec prior: HEVC 0.42, H.264 0.2.
  - Segments are concatenated with `-c copy`, which is exact because every proxy frame is a keyframe.
  - Heavy HEVC builds at 1.3× realtime this way, against 0.6–0.85× for either decoder alone.
- **Cache:** `~/.cache/void-editor/proxies/<stem>-<fnv64(canonical path, size, mtime, PROXY_VERSION)>.mp4`. Files are written as `.partial` and renamed; stale partials are removed at startup. Bump `PROXY_VERSION` when the format changes.
- **Queue order:** `playback_risk(codec, bitrate, fps)` = bitrate × √(fps/60) / real-time capacity (HEVC 150, AV1 150, H.264 600 Mbit/s, others 100). Highest risk goes first. Risk above 1 shows **"heavy, may stutter until ready"** in the media list.

**Playback/scrub integration** (`video_thread.rs`):
- Decoders, decoder policy and cache entries are keyed by (source, proxy?).
- `Player::set_proxies(ready, enabled)` is pushed whenever `ProxyManager::changes()` moves. Decoders whose choice changed are dropped.
- **At rest, the original replaces the proxy.** After a proxy frame for an exact paused target, the worker waits `REFINE_DELAY` (120 ms) for new commands, then decodes the original frame. The decode checks for new commands between frames and aborts, so it never blocks a new scrub.
- **Fixed-size output:** the renderer draws into a project-size output (`draw_into`) and keeps plane textures for two frame sizes, so proxy ↔ original swaps don't recreate textures.
- **Catch-up lands on the next keyframe** (`keyframe_at_or_after`) instead of clock + 250 ms. That's 4× smoother raw playback of heavy originals while their proxy builds.
- **UI:** media-list status (ready / % / queued / failed / heavy), right-click to rebuild or delete a proxy, **P** or the transport chip toggles proxies, and the F3 overlay shows whether the frame on screen is a proxy or the original.

**Benchmarks** (all four proxies are frame-exact: frame counts and timestamps match the source; there's no visual offset at the segment boundary):
| Source | Proxy build | Proxy size |
|---|---|---|
| HEVC 1080p120 335 Mbit/s, 3:00 (synthetic heavy) | 141 s, **1.3× realtime** | 12.6 GB/hour |
| H.264 1080p120 199 Mbit/s dual audio, 6:08 | 103 s, 3.6× | 10.7 GB/hour |
| HEVC 1080p60 6 Mbit/s, 1:52 | 9.4 s, 12× | 4.6 GB/hour |
| H.264 1080p120 6 Mbit/s, 4:08 | 35 s, 7× | 8.2 GB/hour |

Heavy HEVC 120 fps (`--bench-play 30 --bench-start 20`, `--bench-scrub`):
| | Raw | With proxy |
|---|---|---|
| Playback, 60 fps timeline | 218/1740 frames shown, A/V −458 ms (870 frames / −74 ms after the keyframe catch-up) | **1740/1740, LATE 0**, decode max 14 ms |
| Playback, 120 fps timeline | 481/3481, A/V −1274 ms | **3480/3481, LATE 0** |
| Scrub forward (p50/p95 behind playhead) | 1108 / 1608 ms, UI 91 Hz | **67 / 117 ms (1 UI frame)**, 144 Hz |
| Original shown at rest | — | ~1.5 s, the real cost of one exact frame of this original; the proxy shows meanwhile |

- **Other clips with proxies:** scrubbing is 67/100–117 ms behind the playhead (forward and backward). The original frame appears 194 ms after the playhead rests. Playback has LATE 0 with decode max 3–4 ms, against up to 27 ms from originals.
- **Known:** a single ~42 ms UI frame occurs while the heavy HEVC original decodes for the at-rest frame (VAAPI contention). The picture is static at that moment, so it isn't visible.

## Proxy quality and playback source policy (fix-playback-quality)
**Why:** playing from 540p proxies upscaled to 1080p was visibly soft. Playback should be full quality whenever the hardware can manage it.

**Playback source policy** (`video_thread.rs`: `playback_media`, `DecoderPolicy::too_slow`):
- **Playback** decodes the **original** unless the source is *heavy* (`playback_risk` > 1, e.g. HEVC 1080p120 above ~150 Mbit/s) or *too slow*. Too slow means the HW/SW trial settled and even the faster decoder's cost stayed over 80% of the frame budget while the queue drained. In both cases playback uses the proxy, if ready; otherwise the original with keyframe catch-up.
- **Scrubbing** uses the proxy as before. The original replaces it after the playhead rests (`REFINE_DELAY`, interruptible).
- **Play start:** the clock is held until the first original frame decodes (measured 6–23 ms), so there's no A/V drift and no hitch.
- **Pause** keeps the full-quality frame on screen (no re-seek through the proxy). Only if the frame on screen is a proxy frame (heavy sources) does it seek, so the at-rest swap happens.
- Once settled, the policy only watches for "too slow". It no longer re-trials HW/SW, which had looped: 35 switches in one run before the fix.
- **Indicators:** every `VideoFrame` carries `proxy: bool`. The preview shows a **"proxy <res>"** badge for proxy frames. F3 shows `playback: original (hardware decode)` / `original (software decode)` / `proxy (heavy source)` / `proxy (original too slow)`.

**Proxy resolution setting** (`ProxyResolution`, default **720p**):
- Stored as `proxy_resolution` in `~/.config/void-editor/settings.toml` (`app::settings`). Change it in the properties panel (nothing selected) or with `--proxy-res` for one run.
- Resolution is part of the cache key and the file name (`<stem>-720p-<hash>.mp4`, `PROXY_VERSION` 2). At startup and on change, `remove_other_resolutions` deletes proxies at other resolutions and pre-v2 files. A change also aborts the running build and re-queues every known source.

Benchmarks on the four 1080p120 clips (`void-bench proxy` with `VOID_PROXY_RES`, `void-bench decode/seek` on the proxy, `--bench-scrub 8` with `--proxy-res`):
| | 540p | **720p** | 1080p |
|---|---|---|---|
| Decode (HW + download), ms/frame | 1.2–1.9 | 1.8–2.2 | 3.7–5.5 |
| Exact seek p50 / p95, ms | 1.2–2.0 / 2.5–2.7 | 2.0–3.0 / 2.8–3.5 | 3.2–6.0 / 4.5–9.1 |
| Scrub lag p50 / p95 (fwd) | 67 / 117 ms (1.0 / 1.8 UI frames) | **67 / 117 ms (1.0 / 1.8)** | 83–100 / 200–283 ms (1.2–1.5 / 3.0–4.2) |
| Build speed (heavy HEVC / 199 Mbit/s H.264 / CBR 80 / 6 Mbit/s) | 1.3× / 3.6× / 5.7× / 7.9× | 1.3× / 3.6× / 5.5× / 7.0× | 1.2× / 3.2× / 4.1× / 4.7× |
| Disk, GB/hour (same order) | 12.6 / 10.7 / 9.3 / 8.2 | 17.3 / 14.4 / 12.8 / 10.7 | 37.0 / 30.9 / 26.2 / 18.7 |

**Decision: 720p.** Scrubbing is identical to 540p and builds are just as fast; disk use is about +37%. 1080p roughly doubles size again and noticeably hurts scrubbing at the p95. All 720p proxies are frame-exact (frame counts and timestamps match the source).

**OBS CBR 80 Mbit/s clip** (`testclip 120fps cbr80.mp4`): H.264 High L5.0, 1080p120, 1 s GOP, no B-frames, 2 AAC streams. Per-second bitrate is 69–91 Mbit/s (mean 80.0, σ 4.1), so it's steady. Decode: HW 232 fps, SW 775 fps. Raw HW playback (adaptation pinned): 3/3 runs with LATE 0 and the queue full. One earlier run had a 16-frame burst, right after the file was copied in (cold cache).

**Playback with the new policy** (40 s from 20 s, 60 / 120 fps timelines, 720p proxies): **LATE 0 in all 8 runs.**
- 6 Mbit/s HEVC 60: original (HW).
- 199 Mbit/s H.264 dual audio: original. HW on the 60 fps timeline. On the 120 fps timeline the decoder trial picks SW, with one switch.
- CBR 80: original (HW).
- Heavy HEVC 335 Mbit/s: proxy 720p.

A/V offset stayed within ±7 ms, play-start latency was 6–23 ms, and there were 0 UI frames over 20 ms. Pausing original-played clips kept the full-quality frame (no proxy flash). Heavy HEVC swaps to the original ~2.4 s after pausing.

**Scrubbing unchanged vs Phase 4:** 67 / 100–117 ms behind the playhead on every clip. The original appears 146–181 ms after the playhead rests, or ~1.9 s for heavy HEVC.

## Audio (Phase 5)
- **Model** (`void-core`):
  - `Track { volume_db, mute, solo }` and `Clip { gain_db, fade_in, fade_out }`.
  - Ops: `set_track_volume/mute/solo`, `set_clip_gain`, `set_fade`, with clamping so `fade_in + fade_out <= duration`.
  - Split gives the cut point no fade; each half keeps its outer fade. Trims shrink fades to fit.
  - Volume range is −60…+12 dB (`MIN_GAIN_DB`/`MAX_GAIN_DB`); −60 means silent.
- **Mixing math** (`void_audio::mix`, unit-tested):
  - `db_to_gain` and `ClipEnvelope` (gain × sine/equal-power fades).
  - `mix_clip` adds clip × envelope × track gain, with a fast path for chunks without fades.
  - `audible`: solo silences the other tracks, and mute wins.
  - `peaks` and `clip_to_unit`.
- **Renderer** (`engine::TimelineAudio`, public):
  - Renders any range of the timeline to stereo f32, per chunk: audible tracks → clips → reader → `mix_clip` → meter peaks → clamp.
  - Clip readers stay open across seeks and re-seek only on a position mismatch. Before, every seek reopened all decoders.
  - **Export (Phase 6) uses this same type.** It's already exercised offline by `void-bench mix` and `crates/engine/tests/mixer.rs`.
- **Realtime worker** (`audio_thread.rs`):
  - Keeps 0.15 s queued (was 0.25), so mixer changes are heard within 0.15 s.
  - `MeterHistory` stores chunk levels by timeline time, so the meter shows what's being *heard*, not what's queued.
  - Scrub snippets: 80 ms with 5 ms fades, via `AudioOutput::play_snippet`. They play only while paused, never count toward the clock, and a new one replaces the old.
  - `Player::seek` sends at most one snippet per 40 ms, toggled with `set_audio_scrub` (Shift+S / transport chip, default on).
- **Edits during playback:** `Player::set_project` no longer pauses and re-seeks while playing. Volume/mute/solo/fade changes are heard live.
- **Continuous edits:** volume drags in headers and properties go through `TimelineAction::Live` / `EditorApp::apply_live`. Applied live, they become one undo step on release.
- **Waveforms** (`engine::WaveformCache`):
  - Background low-priority thread (`setpriority` +10). It decodes each audio stream once at 48 kHz and writes a peak file (`VEPK` v1: one byte per 256 frames = max |L|,|R|) to `~/.cache/void-editor/peaks/<stem>-s<stream>-<hash>.peaks`, using the same `cache_key` as proxies.
  - Partial results are published every 250 ms. `Peaks` builds 4× mip levels for O(1)-ish lookups per pixel column. The UI draws them dB-scaled over the top 48 dB.
- **UI:**
  - Track headers are 132 px wide, with M (danger colour when on), S (warning colour) and a dB `DragValue`.
  - Fade handles sit at the top corners of audio clips (`Drag::Fade`, priority over trim edges), with an equal-power shaded overlay. Clips on inaudible tracks are dimmed, and a clip-gain label shows when ≠ 0 dB.
  - The master meter (L/R bars, −60…0 dBFS, 20 dB/s fall, 1 s peak hold, 1.5 s clip light) sits in the transport bar. Clip volume and fades are in the properties panel.
- **Fixed along the way:**
  - (1) PCM/WAV audio decoded to *silence*. Frames have an unspecified channel order, which the resampler rejected ("Input changed"); the layout is now normalised in `AudioDecoder::convert`. There's a regression test.
  - (2) The reader's "no position" sentinel (`Time(i64::MIN)`) overflowed on subtraction (debug panic, wrong first read in release). It's an `Option` now.

**Benchmarks** (dual-audio 199 Mbit/s clip and CBR 80 clip):
- **Waveforms:**
  - First load: 6:08 of audio in 2.1 s + 1.3 s (two streams; the 9 GB file has to be demuxed) and 1:27 in 0.2 s + 0.2 s.
  - Cached load: < 0.1 ms. Files are ~69 KB per stream for 6 minutes.
- **Mixer CPU during playback:** 0.46–0.69% of one core (2 streams, AAC decode included). Offline (`void-bench mix`, 60 s, gain + fades): 2 tracks 316× realtime (0.3% of a core in real time), 8 tracks 94× (1.1%), 32 tracks 25× (4.0%).
- **A/V sync unchanged:** LATE 0, A/V offset −0.2…−5.4 ms, 0 underruns, clock ×1.0000, 0 UI frames over 20 ms, on both clips at 60 and 120 fps.
- **Note:** the CBR test clip's first audio track is digital silence (−91 dB peak). That's in the recording (OBS track routing), not a decode problem.

## Export (Phase 6)
- **Pipeline** (`engine::export`, worker thread per job):
  1. Range = whole timeline or in/out marks (I / O, Alt+X clears), snapped to output frames.
  2. Audio: `TimelineAudio` renders the range offline to raw f32 files in `~/.cache/void-editor/export/<pid>-<n>/`. Mixdown = one stereo file. Separate = one file per audible track, rendered with that track soloed (its volume, mute rules and fades apply).
  3. Video: own headless wgpu device, own decoders on the **originals** (never proxies). `VideoRenderer::draw_cropped` (same shader as preview) → `Nv12Converter` (`rgb2nv12.wgsl`: BT.709 limited, left-sited 4:2:0) → readback → `ffmpeg` stdin as rawvideo NV12.
  4. `ffmpeg` child (`PR_SET_PDEATHSIG`) encodes `h264_vaapi`/`hevc_vaapi` (VBR) or libx264/libx265 (`-preset medium`), AAC 48 kHz (320k stereo, 256k per track when separate), MP4 `+faststart`, tagged bt709/tv/left.
  5. Accept only if: ffmpeg exits 0, the frame count equals the expected total, and `decode_check` (decode 2 s at start/middle/end, any decoder error fails) passes. Then `x.partial.mp4` → `x.mp4`.
- **Quit during export:** the window asks first (`export_ui::guard_close`, skipped in bench mode); `on_exit` calls `ExportJob::cancel_and_wait(5 s)` so the partial is gone before the process exits.
- **Safety:** output goes to `<name>.partial.<ext>`, registered as `<pid>\t<path>` in `~/.cache/void-editor/export/in-progress.txt`. Cancel/failure deletes it; a killed process leaves it, and `cleanup_stale()` at the next start removes entries whose pid is dead (other running instances are left alone). The dialog asks before replacing an existing file.
- **Encoder choice:** `vaapi_works` probes a 1-frame encode **at the export size** (hevc_vaapi needs width ≥ 384, so a small probe gave false negatives). If VAAPI is unavailable, software is used when "software fallback" is on; otherwise the export fails with a clear message.
- **hevc_vaapi + `hvc1` = corrupt file.** hevc_vaapi changes its PPS between GOPs. Under the `hvc1` tag the MP4 muxer keeps parameter sets only in `hvcC` and drops the in-band ones, so decoders use a wrong init QP ("cu_qp_delta outside [-26, 25]", picture garbage, right frame count). VAAPI HEVC uses the default `hev1` tag; libx265 (constant parameter sets) keeps `hvc1`. Guarded by the `encoder_arguments` test and by `decode_check`.
- **Default bitrates** (`Preset` is now only the internal size/rate/bitrate struct; the UI has no presets). VBR, maxrate 1.25×, bufsize 2.5×, GOP 2 s:

  | Preset | Size | H.264 | HEVC |
  |---|---|---|---|
  | YouTube 1080p60 | 1920×1080 @ 60 | 24 Mbit/s | 16 Mbit/s |
  | Shorts | 1080×1920 @ 60 | 24 Mbit/s | 16 Mbit/s |
  | 1080p120 | 1920×1080 @ 120 | 40 Mbit/s | 28 Mbit/s |

  Why: YouTube re-encodes everything, so the upload should be high enough that its encoder works from a clean source. Its recommended 1080p60 SDR upload is 12 Mbit/s; 2× that leaves headroom for fast game motion, where hardware encoders need more bits than x264 for the same quality. HEVC is ~⅔ of H.264 for similar quality. 120 fps gets ~1.7× (not 2×: frames are closer together and predict better). All are editable in the dialog.
- **Shorts framing:** default **centre crop** (fills the 9:16 frame; offset slider −1…+1 moves the window left/right). Alternative **fit** (whole 16:9 frame, black bars). Implemented as a source-UV window (`crop` in the YUV shader params; outside [0,1] is black), so it's exact and free.
- **App:** Ctrl+M or "Export…" in the transport bar. Progress bar with fps/ETA, Cancel, and a status link in the transport bar while the dialog is closed. File dialogs: `file_dialog.rs` uses rfd when `org.freedesktop.portal.Desktop` is on the session bus, else zenity, else kdialog, else typing the path.
- **Bench:** `void-bench export <files> [--preset 1080p60|shorts|1080p120] [--codec hevc] [--software] [--separate] [--fit|--offset X] [--mute-a1] [--long] [--cancel-after S] [--out PATH]` builds a cut-up edit (15 clips from 2 sources, fades, +3 dB clip, −6 dB track), exports, then verifies: ffprobe tags, frame count and timestamps, frames vs ffmpeg's decode of the source and vs the preview renderer, audio vs a `TimelineAudio` render (lag + error). In-app: `void-editor <files> --bench-play 30 --bench-export PATH` exports while measuring playback.

**Results** (dual-audio 199 Mbit/s + CBR 80 clips, 45 s cut-up timeline):
- Frames: exact count (2700 at 60 fps, 5400 at 120 fps), 0 timestamp mismatches, A/V offset 0.00 ms. Tags bt709 / tv / left on every output.
- Picture: export vs ffmpeg decode of the source, mean abs error 0.4–1.5 levels (H.264 up to ~6 on 270 Mbit/s source sections at 24 Mbit/s output); export vs preview 0.2–1.5; brightness shift ≤ 0.25 levels (not darker, not washed out). Crop with offset 0.3: preview vs the ffmpeg reference 1.4, because ffmpeg crops at whole pixels and the shader samples sub-pixel; export vs preview 0.6–1.0.
- Audio: exact sample count, lag 0, AAC error 40.5 dB below the signal (35 dB with A1 muted). The native AAC encoder uses ~137 kbit/s on this quiet game audio (−41 dBFS RMS) despite 320k; it spends bits on demand.
- Speed (× realtime, VAAPI): H.264 1080p60 2.4–2.6×, H.264 1080p120 1.9×, Shorts 2.3–2.55×, HEVC 1080p60 2.2×, HEVC 1080p120 1.5×, HEVC Shorts 2.2×. x264 1.13×. The limit is decoding the 199 Mbit/s original, not encoding.
- Memory: peak RSS ~520 MB, VRAM +230–290 MB. **22.5 min timeline** (450 clips, `--long`): 81000 frames exact, audio exact with lag 0, 2.4× realtime, 4.1 GB file, peak RSS 546 MB, flat through the video phase (540 / 546 / 547 MB at 10 / 50 / 90%), VRAM +312 MB. Before `render_audio` called `TimelineAudio::prune` it kept one decoder per clip open, and peaked at 1.6 GB.
- UI during export (`--bench-play 25 --bench-export`, CBR clip playing from the original while it exports): LATE 0, 0 UI frames over 20 ms (max 15 ms, p95 8 ms), underruns 0; the export ran at 124 fps (2.1× realtime) at the same time.
- Cancel: stopped in 0.2 s, no output, no partial, 0 ffmpeg children. `kill -9` mid-export: ffmpeg dies with it (0 orphans), the partial is removed at the next start. Killing the encoder mid-export: "the encoder stopped accepting frames … The VAAPI H.264 encoder quit (signal 9); nothing was written", no files left.

## Export redesign (PR D, phase-d-export)
The encode/composite/verify pipeline is unchanged; this is the dialog, the settings and new outputs.
- **Engine** (`engine::export`): `ExportSettings` gained `rate_mode` (`Vbr` | `Cbr`), `audio_format` (`AudioFormat`: Aac, Mp3, Opus, Flac, Wav), `audio_kbps` (`None` = codec default: AAC 320 / 256 per stream when separate, as before), `audio_only`; it has a `Default` (YouTube 1080p60 H.264, AAC), so use `..Default::default()` in literals. `Container` (Mp4/Mkv/Mov, `supports(AudioFormat)`: MP4/MOV hold AAC and MP3, MKV adds Opus and FLAC) is still picked by the output extension. `Quality` (Small 0.5× / Balanced 1× / High 2× of the size-based default bitrate; audio tiers per codec). `estimate_size(settings, seconds, audio_streams)` = bitrate × length + audio (+1 % container; WAV 24-bit PCM rate, FLAC about 60 % of it).
- **Audio-only** (`audio_only: true`): `render_audio` (the same `TimelineAudio` offline mix as video export, always one mixdown) → `encode_audio_only` (ffmpeg from the raw f32: `libmp3lame`, `libopus`, `flac` 24-bit, `pcm_s24le`, `aac` in `.m4a`) → accepted only if the duration is within 0.1 s and it decodes without errors; same `.partial.<ext>` + registry + cleanup as video. The progress fraction is the mix progress (`ExportProgress::audio_done`).
- **CBR:** `-rc_mode CBR` (VAAPI) and min = max = target rate (software).
- **Dialog** (`app::export_ui`): **Simple** (quality dropdown by file size, always H.264 / MP4 / AAC, no bitrate numbers) or **Advanced** (container, codec, variable/constant + Mbit/s, audio codec + kbit/s, separate tracks, software fallback). Resolution (`SIZES`: 4K … 480p, vertical, square) and frame rate (`FRAME_RATES`) are dropdowns defaulting to *Match project*; bitrate follows `Preset::matching`. Type: Video or Audio only. Separate **Folder** (+ Browse… via `pick_folder`, `Purpose::ExportFolder`) and **File name** fields (empty = the project name, a typed matching extension is not doubled, a missing folder or a slash blocks Export). Live estimate line (`ExportDialog::estimate`). The "In to out" range is disabled without marks, with a note and a tooltip. **Never use `→`/`←` in UI strings**: the bundled font lacks them (`labels_use_renderable_text` checks the dialog's fixed strings).
- **Persistence:** the dialog's state is `void_core::file::ExportPrefs` (new defaulted fields; no file version bump, an older build just ignores them). It is saved in `settings.toml` under `[export]` (global last folder, name and options, written when the dialog closes, a folder is picked, an export starts, or on exit) and per project in the `.void` file. Opening a project applies its prefs, except that a saved folder that no longer exists keeps the current one, so the path never resets to a default. Old files carry only `preset`; `apply_prefs` maps the old preset names to size and rate.
- **Menu:** `panels::menu_bar` (top panel): File menu with each action's first keybinding, Export button right. The Export button left the transport bar and the exit icon left the media panel (`Icon::Exit` removed).
- **Bench:** `void-bench export` takes `--audio-only FMT`, `--audio-codec`, `--mkv`, `--cbr`, `--size WxH`, `--fps N`; audio-only runs verify the decoded file against the live mixer and print the size estimate against the actual size.
- **Tests:** `export_ui::tests` (settings from the form, simple tiers, advanced fields, names and problems, estimate, prefs round trip through TOML, old files, glyphs), `export::tests::{rate_modes, soundtrack_codecs_in_videos, audio_only_encoders, size_estimates, quality_tiers}`, `settings::tests::export_settings_persist_and_old_files_load`, `crates/engine/tests/audio_export.rs` (all five formats vs the mixer for a range inside a fade, whole timeline exact, cancel leaves nothing).

**Results** (dual-audio 199 Mbit/s + CBR 80 clips, the 45 s cut-up timeline; same `void-bench export` as Phase 6):
- **No regression vs `origin/main`**, same machine and clips: 1080p60 H.264 VAAPI 2.44× realtime on both (18.4 s), 2700/2700 frames, 0 timestamp mismatches, A/V offset 0.00 ms, audio error 40.5 dB below signal, picture error vs ffmpeg / vs preview mean 5.84 / 5.89 and brightness shift 0.75 levels on both (the same high-bitrate source sections as Phase 6's "up to ~6"). 1080p120 H.264 1.70× (5400/5400), HEVC Shorts 2.34× (2700/2700), all exact with lag 0. Peak RSS 571–589 MB.
- **New paths:** MKV + Opus + CBR, 1280×720 @ 30: 1350/1350 frames (the bench's per-frame timestamp check reports 450 "mismatches" only because MKV stores millisecond timestamps, 33/34 ms apart), 3.46× realtime.
- **Audio-only** (45 s, vs the live mixer's render of the same range): WAV and FLAC 102 dB below signal (24-bit quantization), exact 2,160,000 samples, lag 0; MP3 48.5 dB, AAC 40.5 dB, Opus 28.6 dB (low bitrate on quiet audio); 20–56× realtime; no video stream in the output.
- **Size estimate vs actual:** H.264 1080p60 138 vs 142 MB (+3 %), 1080p120 229 vs 237 MB, HEVC Shorts 93 vs 91 MB, MKV CBR 36.4 vs 35.7 MB, WAV 13.0 vs 13.0 MB, MP3 192k 1.8 vs 1.8 MB. Lossy audio-only and FLAC overestimate (estimate = target bitrate; this quiet game audio compresses well: FLAC 7.8 vs 2.1 MB, AAC 1.8 vs 0.8 MB, Opus 0.9 vs 0.6 MB). Treat it as an upper bound for audio.
- **UI** (`--bench-play 5` with the new menu bar): LATE 0, 0 UI frames over 20 ms (avg 8.33, max 8.76 ms).


## Projects (Phase 8)
- **File format** (`void_core::file`): `ProjectFile { version, project, media, view, export, proxy_resolution, autosave }` serialized with ron 0.12 (pretty, two-space indent, a comment header). Model types derive serde directly; `Time` is `#[serde(transparent)]` (integer flicks). `Project::next_id` is saved, so ids continue exactly; `Project::repair()` re-sorts clips and bumps `next_id` past every id in use (hand-edited files can't cause id reuse).
- **Versions and migrations:** `VERSION = 11` (v3 = clip speed … v7 = blur sub-lanes, v8 = crop, v9 = transitions, v10 = reverse, v11 = black box; each phase's section says what its version added). Each old version is a frozen struct module (`v1`) with `migrate() -> ProjectFile`; `from_str` dispatches on the version. Files from a newer version are refused ("saved by a newer Void Editor"). v1 = the model as of Phase 4 (no mixer fields, no marks, absolute paths only, no view/export state); `crates/core/tests/fixtures/v1.void` proves the path. No v1 file was ever released: the fixture exists so the migration machinery is exercised from day one. Adding a field with a neutral default needs only `#[serde(default)]`; renames or meaning changes need a new version.
- **Version peek:** `peek_version` reads the leading `version:` by hand. Deserializing a version-only header struct makes ron skip every other field through its slow `ignored_any` path (79 ms for a 450-clip file vs 1.2 ms for the typed parse).
- **Media identity:** `Source::path` is absolute (canonicalized on import); `media[].relative` is relative to the project file. Load tries relative first (project moved with its footage), then absolute, accepting a file only if its `Fingerprint` (size + FNV-1a of size and the first/last 2 MB; `mtime` stored but ignored for matching) matches. A file at the old path with different content is reported as *replaced*, never used silently. `engine::media_link::{resolve_media, find_siblings}`.
- **Relink:** missing sources stay in the project; the playback workers see a copy without their clips (`engine::without_offline`), so they play as gaps instead of stopping playback, while the timeline (which edits the real project) keeps them and draws them "offline". The relink window locates one file; `find_siblings` then offers the other missing files at the same relative layout or with the same name in the new folder (content-checked). Relinking is an undoable edit. Export refuses while anything is offline.
- **Caches survive moves:** proxy and peak cache keys are now content-based (fingerprint + parameters, `proxy::cache_key`), not path-based. `adopt_cached` renames a cached file found under another stem with the same hash (renamed source) or under the pre-Phase-8 path key (`legacy_cache_key`), so existing caches were adopted, not rebuilt. Fingerprints are memoized per (path, size, mtime).
- **Saving:** `write_atomic`: temp file `.<name>.tmp-<pid>` in the same folder, `fsync`, rename, `fsync` the folder; stale temp files of that name are removed first. Explicit saves are synchronous on the UI thread (12 ms for the 450-clip project, mostly the fsyncs).
- **Autosave** (`app::session`): revision counter bumped by every `commit()`; dirty = revision ≠ saved. Due 2 s after the last change (`AUTOSAVE_IDLE`) or 30 s since the last autosave (`AUTOSAVE_INTERVAL`); `request_repaint_after` wakes the idle UI for it. A writer thread serializes and writes `~/.local/share/void-editor/autosave/session-<unix>-<pid>.void` (with `autosave: { project_path, pid, written }`). Deletes go through the same queue, so a delete after a save can't be overtaken by an older pending write. The autosave is deleted after a save, on New/Open (after the prompt), and on exit (`on_exit` → `Session::shutdown`, which flushes the writer).
- **Recovery:** at startup (not in bench mode) `scan_recoverable` deletes stale temp files, skips autosaves whose pid is alive (another window), deletes ones older than their project file, and offers the rest (newest first). Restore loads it with the original project path, marks it unsaved, and deletes the autosave.
- **Prompts:** one modal for unsaved changes (Save / Don't save / Cancel) covering Quit, New and Open, and the export-in-progress warning on Quit (replaces Phase 6's export-only prompt). Untitled + Save opens the save dialog and carries the pending action through its answer. Modals focus their default button so Space/Enter answers them; the (non-modal) relink window focuses Locate once.
- **File dialogs run off the UI thread** (`file_dialog::Dialogs`): a worker thread runs rfd/zenity and the answer comes back through a channel (`EditorApp::on_dialog`). Before, the blocking dialog froze repaint and Hyprland showed "Void Editor is not responding" after a few seconds (also for Import and export Browse).
- **Window title** `name • — Void Editor` via `ViewportCommand::Title` when it changes. **Start screen** (empty untitled project): New / Open / Import and the last 10 projects (`recent.txt`).
- **Loading resets per-project state:** undo history, selection, the proxy manager (`ProxyManager::reset`, keeps cached files), and new thumbnail/waveform workers (ids are per project, so stale results must not land on a reused id). A dropped `WaveformCache` stops its worker instead of draining the old queue.
- **Not stored:** undo history (by design).

**Results** (`void-bench project`, dual-audio + CBR clips; `cargo test`):
- 450-clip, 22.5-minute project (the long export timeline): file 142 KB. Save: serialize 0.5 ms + atomic write 12 ms. Load: read + parse 1.2 ms (79 ms before the version peek), fingerprinting both sources from disk 8 ms, media check memoized 0.01 ms. Opening in the app: 21 ms including resolve.
- Round trip: loaded `ProjectFile` == saved (project with 450 clips, view, export settings, proxy resolution); also `complex_project_round_trips_exactly` (cuts, ripple delete, trims, gains, fades, mute/solo, marks, three sources incl. unicode titles) and ids continue identically after load.
- Export identity: the in/out range 10–14 s (crosses a cut) exported from the original and from the loaded project with VAAPI H.264: 240/240 video frames, 0 of 428 frame/packet hashes differ, files byte-identical. libx264 isn't deterministic here (the same raw input encoded twice differs in 477/480 frames: VBV + frame threads), so it can't show identity.
- Migration: `version_1_file_migrates`. Relink: `crates/engine/tests/relink.rs` (one file moved, whole folder moved incl. a subfolder, file replaced with same name/size, project moved together with media).
- Crash safety: `kill -9` of a loop rewriting the 450-clip file, 30 times at random moments (14 landed mid-write): the file parsed every time. `kill -9` of the app 6 times while autosaving every second: all 6 autosaves parsed, no temp files left, 0 orphan ffmpeg. Real flow: edit → `kill -9` → restart offers "edit.void · 18 clips · autosaved 22 s ago" → Restore → title `edit •` → Ctrl+S → file has the edit, autosave gone.
- Autosave never hitches the UI: `--bench-play 20 --bench-autosave` on the 450-clip project (an autosave every second, 13–21 ms each on the writer thread): UI max 7.5–10 ms, 0 frames over 20 ms, same as without autosave (UI max 7.7–11 ms).
- **Found here, fixed separately:** cut-heavy timelines between the two high-bitrate sources stuttered (late frames, audio underruns). See "Cut-heavy playback" below.

## Cut-heavy playback (fix-cut-playback-stutter)
**Symptom:** `short.void` / `long.void` from `void-bench project` (the dual-audio 199 Mbit/s clip and the CBR 80 clip alternating, a cut every 6–12 s) played with late frames, catch-ups (video skipping ahead, 115–200 frames never shown per 30 s), the frame queue running empty and audio underruns. Single clips played clean from 0 s. Three causes, all measured:
1. **Video, main cause: cuts land in sections hardware can't decode in real time.** The dual-audio clip's 120 s section is ~430 KB/frame, ~440 Mbit/s, against a VAAPI bitstream ceiling of ~170–210 Mbit/s. A single clip ramps into heavy sections gradually, and the measured `DecoderPolicy` switched to software in time. A cut jumps straight in, and the policy needs 120 warm-up + 120 measured frames: 4–5 s of catch-ups first. The perf window also still held cheap frames from the clip's earlier stretch.
2. **Video: clip entry costs a keyframe seek plus up to a GOP of decoding** (119 frames at 120 fps with a 1 s GOP): measured 400–520 ms entering the heavy section mid-GOP on software, against a 533 ms frame queue.
3. **Audio: every cut opened two `AudioDecoder`s on the realtime audio thread**, 15–45 ms each on the 9 GB file (92 ms worst chunk), with only 150 ms queued. Separately, the first callback after Play found an empty queue: the device started on the first video frame, before the audio thread had rendered (it acknowledged the seek before rendering).

**Fixes:**
- **Bitrate look-ahead** (`check_bitrate`, `video_thread.rs`): on clip entry, on the next clip's pre-roll, and once per second while playing on an undecided hardware choice, `VideoDecoder::bitrate_between` sums packet sizes for the next 2 s from the container index (no I/O). Above `HW_BITSTREAM_LIMIT` (150 Mbit/s, under the measured ceiling) the source moves to software *before* the heavy stretch. A measured `DecoderPolicy` decision is never overridden, and the measured policy still catches slower hardware. The perf window restarts on clip entry, but not on catch-up seeks: resetting there kept the measurement from ever completing (single clip from 100 s: LATE 52 during development).
- **Pre-roll** (`Preroll`, `preroll_step`): whenever the frame queue is full, the worker spends the spare time positioning the next cut's decoder (`next_cut`, within 3 s): open, keyframe seek, then one frame per step up to the entry frame. A different media's decoder is positioned in place. The same media (a cut within one recording) gets its own second decoder instance, swapped in at the cut. Errors are logged and fall back to the normal seek.
- **Audio prefetch** (`TimelineAudio::enable_prefetch`/`prefetch`, realtime worker only): a helper thread opens readers for audio clips starting within 2 s, seeks them to the clip start and pre-decodes 0.25 s. The test `prefetched_cut_matches_direct_render` checks they produce bit-identical samples (a 10 ms mis-seek fails it). Export renders offline and doesn't use it.
- **Play start waits for audio:** the audio thread acknowledges a seek only once its queue is primed, and the player starts the device once the first frame is decoded *and* the ack is in.
- New stat: `worst chunk` (worst audio chunk render time) next to mixer CPU in the bench report.

**Results** (60 fps timeline, `--bench-play`, before → after; "mid-GOP" variants move every in-point +0.9 s so each entry decodes ~108 frames; "same-media" is short-midgop with all clips from the dual-audio clip):
| Timeline | Late | Frames shown / due | Catch-ups | Queue min | Decode max | Underruns |
|---|---|---|---|---|---|---|
| short.void, 30 s (×2) | 7–9 → **0** | 1572–1625 → **1740** / 1740 | 4–5 → **0** | 0 → **29** | 616–849 → **64–70 ms** | 2 → **0** |
| short mid-GOP, 40 s | 2 → **0** | 2215 → **2340** / 2340 | 2 → **0** | 0 → **30** | 1284 → **71 ms** | 0 → 0 |
| short same-media mid-GOP, 40 s | 4 → **0** | 2142 → **2340** / 2340 | 4 → **0** | 0 → **23** | 1219 → **123 ms** | 0 → 0 |
| long.void 0–180 s | 9 → **0** | 10590 → **10740** / 10740 | 5 → **0** | 0 → **29** | 792 → **70 ms** | 0 → 0 |
| long.void 600–720 s | 9 → **0** | 6952 → **7140** / 7140 | 6 → **0** | 0 → **30** | 837 → **74 ms** | 1 → **0** |
| long mid-GOP 0–180 s | 4 → **0** | 10540 → **10739** / 10740 | 4 → **0** | 0 → **29** | 1192 → **74 ms** | 0 → 0 |
| dual-audio clip alone from 100 s, 20 s | 0 → 0 | 1140 / 1140 | 0 | 3 → **29** | 65 → 67 ms | 4 → **0** |
| dual-audio clip alone 0–120 s (ramp) | 0 → 0 | 7140 / 7140 | 0 | 0 → **24** | 61 → 58 ms | 1 → **0** |

- Worst audio chunk: 92 ms → **12–24 ms** (the queue holds 150 ms). Mixer CPU 1.2–1.6% → 0.6–0.8% of a core (decoder opens moved to the helper thread). A/V offset within ±7 ms throughout.
- Remaining decode max (~60–70 ms) is single heavy software frames on the 440 Mbit/s section. The queue absorbs them.
- Every test clip alone (`--bench-play 15`): LATE 0, queue min 32–33, 0 underruns, decode max 8–29 ms, 0 decoder switches (they stay on hardware).
- The bench's `decode max` in `--bench-log` runs covers only the last second (the per-second log resets it). Read the per-second column there.

## Projects and media (feedback PR A1, fix-projects-media)
- **New Project dialog** (`app::new_project`): name, folder (`file_dialog::pick_folder`, portal/zenity/kdialog), resolution presets + custom (even, 16–8192), frame rate presets + custom (1–240). Create → `Pending::Create(NewProjectSpec)` through the unsaved-changes prompt → `create_project`: `<folder>/<name>/<name>.void`, refuses an existing file (offers to open it), saves the empty project and opens it; remembers the folder (`settings.project_folder`). The same dialog in Settings mode edits the open project's size/rate as an undoable edit. Unit tests: `new_project::tests`.
- **Close project** (exit icon top left, `Pending::Close`; the `close_project` action has no default key) loads an empty untitled project, which shows the start screen.
- **Export follows the project:** `Preset::matching(w, h, fps)` ("Match project", the default) with bitrate scaled from 24/16 Mbit/s at 1080p60 by pixel count × (fps/60)^0.77. Saved as preset name "Match project".
- **Remove media:** `Project::remove_source` / `clips_using`; media rows are selectable (click), Delete removes the selected media when no timeline clip is selected, right-click → Remove from project. Used media asks first ("Remove media and its N clips"). Ids are never reused, so undo restores both and caches need no reset.
- **Media types:** import filters in `file_dialog::{VIDEO,AUDIO,IMAGE}_EXTS`. Probe skips `AV_DISPOSITION_ATTACHED_PIC` streams (MP3/M4A cover art would otherwise make audio files look like images). `SourceVideo.kind: Video | Still | Animated` (`#[serde(default)]` = Video, no schema bump): image codecs with ≤ 1 frame are stills, GIF/WebP/APNG with more are animated (`engine::video_kind`).
- **RGBA path:** `PixelLayout::Rgba` (straight alpha). `VideoDecoder::take_frame` converts formats with the ALPHA/RGB/PAL descriptor flag to RGBA (others to YUV420P as before). `VideoRenderer` uploads one `Rgba8Unorm` plane; `fs_rgba` composites over black (`rgb * a`) until the A2 compositor blends layers. Test: `rgba_images_reach_the_screen` (opaque, 50% and 0% alpha, pillarbox; 0 levels error).
- **Placement:** every source is fitted (letterboxed, centred) into the project canvas: `void_render::source_rect(src, canvas, window)`, used by the preview (`window = FULL_FRAME`) and export (`window = framing_rect(project → output)`). Before, the preview stretched sources with another aspect ratio while export letterboxed them. Same-aspect sources are unchanged.
- **Stills:** decoded once (`engine::decode_still`, software) and cached per source in the video worker (keyed by path, so relinks re-decode) and in export's `SourceFrames`. No proxy, no bitrate check, no pre-roll decoder, one thumbnail. `Source.duration` of a still = `settings.image_seconds` at import; trims ignore source bounds and keep `source_in = 0` (`Project::is_still`, `UNLIMITED`). Animated GIFs decode like video (the VAAPI default falls back to software; RGBA frames).
- **Results:** a 1080×1920 @ 30 project with JPEG, alpha PNG, animated GIF, MKV, FLAC and cover-art MP3: preview letterboxes each correctly; export 1080×1920 @ 30, 690/690 frames, alpha PNG centre (126, 0, 0) vs 128 expected, bars black. Benches unchanged: LATE 0 on all four test clips (decode max 15–21 ms), scrub 67 / 100–117 ms behind the playhead, cut-heavy short.void LATE 0 / 0 underruns, project round trip and export identity still exact. Tests: `crates/engine/tests/media_types.rs` (generated with the ffmpeg CLI; skipped without it), `files_without_kind_load_as_video`, `remove_source_takes_its_clips`, `held_keys_repeat_only_navigation`, `matching_preset_scales_bitrate`, `source_rects`.

## Overlays and layers (feedback PR A2, phase-7-overlays)
- **Engine: one video worker per video track** (`Player` lanes). A lane is spawned for each video track that has clips (`Player::sync_lanes` on every `set_project`; removed when the track empties or goes). The worker's project is `engine::only_track(..)`: the other video tracks' clips removed, so all of its logic (scrub, cache, refine, pre-roll, decoder policy, catch-up) runs unchanged per layer. It keeps the whole timeline's `duration` so it plays gaps to the end (otherwise a short overlay's last frame would stick). Every command (seek, play, pause, project, proxies) goes to every lane; play starts when every lane has its first frame and the audio is primed. Each UI frame every lane advances to its frame due now; `Player::layers()` returns them bottom to top with the clip's transform. `presented`/`late`/`skipped` count composite updates; `queue_min` is the emptiest lane. A new lane mid-playback restarts playback from the playhead.
- **Compositor** (`void_render::Compositor`): layers draw into one project-size `Rgba8Unorm` output; the first clears to opaque black, each blends with `PREMULTIPLIED_ALPHA_BLENDING` at its opacity. One `VideoRenderer` per slot (track id) keeps plane textures; `VideoFrame::id` (unique per decoded picture) skips re-uploading unchanged layers (stills, paused layers). Shaders output premultiplied colour and transparent outside the layer (letterbox, moved/scaled layers). RGBA frames are premultiplied at decode (`frame.rs`), so GPU filtering of edges is right.
- **Placement:** `placed_rect(src, canvas, transform)` = `fit_rect` scaled about its centre by `scale` and offset by (`x`, `y`) in canvas fractions; `layer_rect(src, canvas, window, transform)` is the shader rect. Preview: `window = FULL_FRAME`; export: `window = framing_rect(project → output)`. `Clip.transform: Transform { x, y, scale, opacity }`, `#[serde(default, skip_serializing_if = identity)]` (no schema bump; untransformed clips write nothing), clamped (`Transform::clamped`). Splits keep it.
- **Tracks:** `Project::remove_track` (renumbers V1…/A1…), `place_source_at(source, at, video_min)` (a drop on a video row targets that track or above). Timeline corner: **+ Video / + Audio**; header right-click → Delete track (confirm if it has clips; the last track of a kind stays).
- **Preview handles** (`app::preview_handles`): click selects the topmost visible layer under the pointer (with links); the selected layer at the playhead gets an outline + corner handles; drag inside = move, corner = scale about the centre; `apply_live` makes a drag one undo step. Drag maths is pure (`dragged`, `screen_rect`) and unit-tested. Properties panel: X / Y / Scale / Opacity (%) fields and Reset.
- **Export** composites the same layers: decoders keyed by (track, source), `SourceFrames::prepare` then `get` per frame. `void-bench export-project file.void --out x.mp4` exports a saved project and reports speed; `void-bench layers <clips…> --count N --out DIR` writes `layers1..N.void` (V1 full frame, V2/V3 picture-in-picture).
- **Media list:** painter-drawn icons (`app::icons`: trash, exit, audio; no icon font). Row = 64×36 thumbnail (video: a frame at duration/16; image: the picture; audio: speaker) + name + info (images: "W×H · image", no fps) + status + trash button. Thumbnails are letterboxed into 128×72 now (`decode::fit_size`), not stretched. Exit icon (top left) closes the project; the `close_project` action has no default key (Ctrl+W sat next to W).

**Results** (120 Hz display; CBR 80 full frame + 60 fps HEVC + 120 fps H.264 picture-in-picture, `--bench-play 25 --bench-start 0`, two runs each):
| Layers | Late | Decode slow / max | Queue min | Underruns | UI avg / max |
|---|---|---|---|---|---|
| 1 | **0** | 0–1 / 15–18 ms | 32–33 | 0 | 8.33 / 10–14 ms |
| 2 | **0** | 7–10 / 20–23 ms | 33 | 0 | 8.33 / 13–17 ms |
| 3 | **0** | 158–186 / 25–27 ms | 23–26 | 0 | 8.40–8.46 / 18–20 ms |

- Scrub (`--bench-scrub 8`): 1 layer 50/100 ms forward, 67/100 ms backward behind the playhead; 3 layers identical; 0 UI frames over 20 ms.
- Three original streams share the GPU's decoder, so per-frame decode passes the frame interval more often with 3 layers; the 32-frame queues absorb it (min 23). UI work p95 2.4–2.7 ms (uploading three 1080p layers per frame).
- Export (`export-project`, 30 s): 1800/1800 frames, layout identical to the preview. **Each video track decodes on its own thread** (`export::decode_layer`, one decoder per source per track, 8 frames ahead in a bounded queue); the export thread composites in track order, converts to NV12 and pipes to ffmpeg. Output is byte-identical to the old sequential path (same per-track decode order; `ffmpeg -f framemd5` equal and `cmp` identical for 1–3 layers).

  | Layers | Sequential (before) | Per-track threads |
  |---|---|---|
  | 1 | 2.36–2.43× | **2.44–2.53×** |
  | 2 | 1.31–1.36× | **1.53–1.74×** |
  | 3 | 1.01–1.02× | **1.23–1.26×** |

  With 3 layers the machine is saturated, not one thread: two software H.264 1080p120 decodes (the 80 Mbit/s CBR clip alone costs ~2.4 CPU-seconds per second of video), VAAPI HEVC decode + download, readback and the encoder share 8 cores, the memory bus and the GPU. Measured and rejected: every mix of hardware/software decoders (all hardware: the export thread waits on the shared VAAPI decoder; all software: CPU contention), lower worker priority, fewer decoder threads, a separate pipe-writer thread, and staging uploads on the decode threads (export thread draw cost 7 → 1 ms/frame, but the readback and the decoders slow down by as much). Each landed at 1.2–1.3× with 3 layers.
- Exporting while playing 3 layers (6 decodes at once) drops playback to LATE 26 and export to 28 fps: don't benchmark that as normal use.
- Tests: `compositor_blends_layers` (premultiplied overlay 192, 50% opacity 191, empty = black), `transformed_layers`, `tracks_add_remove_renumber`, `transforms_are_clamped_and_survive_splits`, round trip with a transformed overlay, `image_layer_screen_rect_and_drags`, `topmost_visible_layer_first`, `thumbnails_fit`.

## Clip speed (PR B1, phase-7-speed)
- **Model** (`void-core`): `Clip.speed: Speed` (an exact `Rational`, source seconds per timeline second, 0.1×–10×; `Speed::from_f64` quantises to 1/1000) and `Clip.keep_pitch: bool` (default true). `duration` stays the *timeline* length; the clip plays `duration × speed` of source. `source_time(t) = source_in + speed.source_span(t − start)` (i128 floor, integer flicks, no drift); `timeline_time` is the inverse, `source_end()` the end of the range.
- **Edit ops:** `set_speed(ids, speed)` expands to link groups and keeps each clip's start and source range: new duration = range / speed (≥ 1 frame), later clips ripple on all tracks (`shift_after`, sync-lock like ripple trims), fades re-clamped. It works on a copy and refuses (returns false, nothing changes) if any track would overlap, e.g. a linked clip trimmed shorter than its partner growing into a neighbour. Stills are skipped. `set_keep_pitch` toggles link groups. `split` (`source_in = source_time(at)`), `trim` (source limits via `timeline_span`, start trims move `source_in` by `source_span(grow)`) and the waveform/thumbnail drawing all go through the speed mapping.
- **File format v3:** `speed`/`keep_pitch` are skipped when default. v2 → v3 parses with the current structs (the only change is the two defaulted fields), but the version still bumps so a v2 build refuses v3 files instead of silently playing sped-up clips at 1× (serde ignores unknown fields). Fixture `crates/core/tests/fixtures/v2.void` was written by the real v2 build (main at 720671b). `repair()` resets invalid or out-of-range speeds (`Speed::checked`).
- **Audio** (`engine::audio_render::ClipReader`, shared by playback, scrub snippets, prefetch and export):
  - keep pitch → decoder at speed 1 → `void_audio::stretch::Stretcher` (Rubber Band 4, R3 "finer" engine, real-time mode, no threads, channels together; FFI declared by hand, `#[link(name = "rubberband")]`). Reset after every seek: pad with `get_preferred_start_pad` zeros and drop `get_start_delay` output frames, so output lines up with the seek point.
  - no keep pitch → `AudioDecoder::set_speed`: swresample runs at the exact ratio `out_rate / (source_rate × speed)` (`speed_rates`, gcd-reduced to fit `int` rates), so the pitch follows the speed with proper anti-alias filtering.
  - Reader position advances `speed.source_span(played)`; a speed or keep-pitch change re-seeks the reader (no reopen). Prefetch requests carry speed and keep-pitch.
  - Rubber Band cost per stereo stream (`bench_engines`, ignored test): R3 2–8.5% of a core across 0.25×–10× (it plateaus), R3 short window 1.3–5.5%, R2 1.6–15% (R2 grows with speed). R3 was kept for quality.
- **Video worker:** frame *n* shows `source_time(n)`, so slow motion repeats frames and a speed-up decodes `speed ×` as many. **Clips faster than `PROXY_SPEED` (2×) play from the proxy** (when ready; F3 shows `proxy (300% speed)`), and the at-rest swap to the original still applies. Speed-changed clips don't feed `DecoderPolicy` measurement (it describes 1× playback; a fast clip mustn't mark a source too slow for good). The bitrate look-ahead scans `speed.source_span(2 s)` and scales the bitrate by `min(speed, 2)`. Catch-up and scrub preview times use `timeline_time`.
- **UI:** Ctrl+] / Ctrl+[ step through `Speed::STEPS` (10…1000%) on the selection, else the top clip at the playhead; properties panel Speed (%) field (live, one undo step) + **100%** + **Keep pitch**; `speed_reset` and `toggle_keep_pitch` actions without default keys. Clips show "200%" ("· resampled" on audio without keep pitch). A refused change says "no room, it would overlap another clip".
- **Bench:** `void-bench speed <clip> --out DIR` writes `speed-{25,50,150,200,300,400}.void` (one 20 s clip from the 10 s mark) and `speed-mixed.void` (6 s source stretches at 100, 50, 200, 400, 150 resampled, 25, 300%; 52.5 s).

**Results** (120 Hz display, 60 fps timeline, 720p proxies ready; CBR 80 = 120 fps H.264 80 Mbit/s, HEVC 60 = 6 Mbit/s, dual-audio = 199 Mbit/s with 2 audio streams):
- Playback (`--bench-play 15 --bench-start 0`, mixed 50 s), all 21 runs: **LATE 0, skipped 0, catch-ups 0, underruns 0**, A/V −0.3…−8.3 ms, 0 UI frames over 20 ms. 25–200% play the original (CBR 80 at 200% moves to software via the scaled bitrate check, 1 switch); 300/400% play the proxy (decode max 4–12 ms). Tightest: dual-audio original at 150/200% (queue min 13–17, decode max 38–51 ms) and mixed cuts (decode max 50–115 ms, queue min 13–23).
- Mixer CPU (realtime audio thread, includes decoding source audio at speed): 1 stream 3–13% of a core, 2 streams 5–24% (e.g. 400% dual-audio 23.7%), worst chunk ≤ 16 ms against 150 ms queued. 1× clips cost the same as before (0.25–0.56%).
- Scrub (`--bench-scrub 3` on the 20 s projects, 8 on mixed): 67–83 / 117 ms behind the playhead forward and backward at 50/200/400% and mixed (main at 1×: 67 / 117), 0 UI frames over 20 ms. At rest the original shows 133–358 ms after stopping.
- Normal speed vs main (`--bench-play 15`, 4 test clips; `--bench-scrub 8`, 2 clips): identical: LATE 0, decode max 12–18 ms both, scrub 67 / 100–117 ms both, at-rest 375–417 ms both on CBR 80 (varies run to run).
- Export of `speed-mixed.void` (CBR 80, VAAPI H.264): 3150/3150 frames, 52.5 s audio, 2.67× realtime. Exported frames vs ffmpeg's decode of the expected source frame (`source_time(t)`) at each speed: mean abs 0.1–0.7 levels at the exact frame vs 3–24 for frames ±1…4 away.
- Tests: `edit::tests::{speed_changes_length_and_ripples, split_and_trim_follow_speed, speed_rejects_collisions_and_skips_stills, speed_values}`, `version_2_file_migrates`, `bad_speeds_are_repaired`, speed in `complex_project_round_trips_exactly`, `stretch::tests` (pitch 440 Hz kept at 0.5/1.5/2×, click alignment ±10 ms, chunking-independent), `audio::tests::speed_rates_keep_the_ratio`, `crates/engine/tests/speed_audio.rs` (resampled ramp reads 2× faster, pitch kept vs ×2/×½, alignment after seeks at 2× and 0.5×, chunk-size independence for both modes, prefetched stretched clip = direct).

## Text (PR B2, phase-7-text)
- **Model** (`void_core::text`): a text clip is an ordinary `Clip` on a video track with `stream: StreamRef::Text`, `source: NO_SOURCE` (0, never a real id) and `text: Option<TextClip { text, style: TextStyle }>`. `TextStyle`: family (default `JetBrains Mono`), size (project-frame px), bold/italic, colour, outline width+colour, shadow distance/blur/colour, box colour (alpha 0 = off)/padding/radius, align, `max_width` (wrap, fraction of frame width). Colours are straight sRGB RGBA `[u8; 4]`; every field `#[serde(default)]`. `Project::add_text(text, at, duration, video_min)` (first free video track at or above `video_min`; the UI passes 1 so V1 stays for footage) and `set_text` (clamps). `Project::is_still` is true for text, so trims are unbounded and speed is skipped. Position/scale/opacity reuse `Clip.transform`; `fade_in`/`fade_out` are **linear opacity** ramps (`Clip::fade_opacity`).
- **File format v4**: only adds `Clip::text` (absent by default) and `StreamRef::Text`; v2/v3 parse with the current structs. Fixture `crates/core/tests/fixtures/v3.void` was written by the real v3 build.
- **Rasterizer** (`void_text::rasterize(clip, canvas, scale)`): cosmic-text lays out at `size × scale` px (wrap at `max_width`, re-laid out at the block width so alignment is within the block). The bitmap has **symmetric margins** (room for outline, shadow, box), so centring it centres the words. Outline = exact Euclidean distance transform; shadow = outline∪fill, offset, 3 box-blur passes; box = rounded-rect SDF. Fonts load on a background thread (`warm_up`, ~16 ms here, 248 families); `families()` is `None` until ready. Missing family falls back to the default font, then generic sans.
- **Placement**: text is drawn 1:1, not fitted. `void_render::native_rect(size, canvas, transform)` (centre = frame centre + x/y, scaled by `scale`) and `native_layer_rect(.., window, output, ..)`, which snaps the top left to a whole output pixel (half-pixel sampling smeared the text). The picture's canvas size comes from the rasterizer (`TextPicture::size`).
- **Preview** (`engine::TextPictures`, used by `Player`): no lane for text. `Player::layers()` walks the video tracks bottom to top; a text clip at the playhead becomes a `ShownLayer` (slot `TEXT_SLOT_BASE + track`, `native_size: Some`, opacity × fade). Pictures are rasterized on a `text-raster` thread, prefetched for clips within 3 s of the playhead; the last picture of a clip stays up while an edited one is drawn (no flicker when typing). Lanes exist only for tracks with footage; `only_track` strips text clips from lane projects. While playing with text in the project the picture is recomposited every UI frame (fades, clip boundaries).
- **Export** (`encode_video`): same `render_picture`, synchronous, through a `PictureCache` (64 pictures), rasterized at `scale = output_width / (window_width × project_width)` so text is as sharp as the output. Same slots, placement and fade as the preview.
- **UI**: `T` / Text button / `Action::AddText`; `app::text_props` (live edit, one undo step per gesture via `finish_live`); preview handles use `native_rect` with the drawn size (`TextSizes`), so drag/resize/pick work like any layer; timeline draws text clips in the peach role with the first line as label and linear fade shading.
- **Bench**: `void-bench text <clip> --out DIR` writes `text-few.void` (5 styled captions with fades) and `text-many.void` (a caption every 0.5 s on V2/V3, 120 captions).
- **Results** (120 Hz display, 60 fps timeline, CBR 80 clip, `--bench-play 25`): footage alone, text-few, text-many all **LATE 0, skipped 0, queue min 32–33, underruns 0, 0 UI frames over 20 ms** (UI work p95 0.94 / 1.20 / 1.12 ms; max 13.9 / 15.2 / 10.1 ms frame). Raster time per picture 9 ms median, 30 ms max (background thread). Scrub on text-many (`--bench-scrub 8`): 67 / 117 ms behind the playhead, unchanged. Export (`export-project`, 60 s, VAAPI H.264): text-few 2.69×, text-many 2.55× realtime. Tests: `void-text` (geometry, margins, outline/box/shadow, wrap, alignment, scale), `engine/tests/text.rs` (compositor placement within 2 levels, fades, export vs preview mean error 1.3 vs 2.2 for a 2 px shift), `version_3_file_migrates`, `text_clips_are_unbounded_and_split_with_their_text`, `fades_ramp_opacity_linearly`, `text_layer_screen_rect_and_drag`.

## Zoom lane (PR B3, phase-7-zoom)
- **Model** (`void_core::zoom`): `Project::zooms: Vec<ZoomBlock>`, sorted by start and non-overlapping, `#[serde(default, skip_serializing_if = empty)]`. `ZoomBlock { id, start, duration, amount 1–4×, ease_in, ease_out, focus [x, y] (frame fractions) }`; ids come from the project's one id counter, so a block id never equals a clip id and **the selection set holds both** (`zoom_ui::selected` = a selected block when no clip is selected). Ops on `Project`: `add_zoom` (cut short at the next block, refused if the start is inside one), `set_zoom` (clamped; id and position kept), `move_zoom` / `trim_zoom` (never overlap, ≥ 1 frame, eases re-fit), `delete_zooms`, `zoom_view_at(t)`. Ripple edits go through `shift_after`, which also shifts blocks (`shift_zooms`, sync-lock like clips) and then cuts the head off any block a shift made overlap its predecessor. `repair()` re-fits blocks and bumps `next_id` past their ids.
- **Curve:** progress `e` = smootherstep over the ease lengths (min of the in and out ramps; 0 outside the block). Zoom factor = `amount^e` (equal perceived speed). The window scales about a fixed *pivot* chosen so the full-zoom window is centred on the focus (clamped to stay inside the frame), so it never leaves the frame at any `e` (tested). `ZoomBlock::view(t)` is a normalised canvas rectangle `[x, y, w, h]`; `focus_rect()` is the full-zoom window (the rectangle on the preview); `from_rect` turns a dragged rectangle into focus + amount.
- **Rendering: one function for preview and export.** The zoom is a *window*: `void_render::zoom_window(window, project.zoom_view_at(t))` is the `window` argument that `layer_rect` / `native_layer_rect` already take (preview: `FULL_FRAME`; export: the framing rectangle). Every layer is therefore sampled straight from its source at the zoomed placement (no resampling of a finished 1080p composite, so a 2× zoom of 1080p footage is as sharp as the footage), and no extra pass or texture exists, so playback cost is unchanged. Preview and export both evaluate it at the timeline-frame time (the preview quantises the playhead to a frame). Export draws **text** at `round(zoom)`× its normal raster scale so captions stay sharp (preview rasterizes text at 1×, which looks fine on a window-sized preview).
- **Preview app** (`EditorApp::zoom_view`): the compositor is redrawn when a new frame is due *or* the zoom window changed (an ease while playing, an edit or focus drag while paused). Layer handles/picking use `preview_handles::virtual_canvas`, the whole canvas laid out so the visible window fills the preview.
- **Focus editor** (`app::zoom_ui`): while a block is selected and playback is paused, the preview shows the **unzoomed** frame (`zoom_edit_view`, default on, Shift+Z or the properties checkbox) with the focus rectangle: drag inside = move the focus, drag a corner = amount, drag outside = draw a new rectangle (focus + amount), click = focus point. Drags are pure (`zoom_ui::dragged`, unit-tested) and applied live (`apply_live`, one undo step). Playing always shows the zoomed result.
- **Timeline:** the zoom lane is the top row (`RowLayout.track == None`, also the corner with the + Video / + Audio buttons). Blocks draw the ease curve and amount; `Drag::ZoomMove` / `ZoomTrim` snap to clip edges, the playhead and other blocks, and a refused move shows a red outline. **Z** (`Action::AddZoom`): marked range, else the span of the selected clips, else 3 s at the playhead (`zoom_ui::new_block_range`). Delete removes selected blocks. Actions `add_zoom`, `toggle_zoom_edit_view`, in the cheat sheet under "Zoom" and remappable.
- **File format v5:** only adds `Project::zooms` (absent when empty). v2–v4 parse with the current structs; the version bumps so a v4 build refuses v5 files instead of silently dropping the blocks. Fixture `crates/core/tests/fixtures/v4.void` was written by the real v4 build (main at ec50616).
- **Bench:** `void-bench zoom <clip> --out DIR` writes `zoom-few.void` (six 5 s blocks, 1.5–4×, varied focus and eases), `zoom-many.void` (29 blocks of 1.5 s, zoomed or easing nearly all the time) and `zoom-text.void` (few + captions).
- **Not done:** holding Z and dragging on the preview to create a block (the Z press already creates one; to place a zoom visually, create it and draw its rectangle on the preview); splitting a block at the playhead; zooms that outlast the last clip aren't exported (the timeline ends at the last clip).

**Results** (120 Hz display, 60 fps timeline, `--bench-play 25 --bench-start 0`, zoom vs the same clip without zooms; every run: **LATE 0, skipped 0, catch-ups 0, underruns 0, 0 UI frames over 20 ms**):
| Clip / project | Queue min | Decode max | UI work p95 | A/V offset |
|---|---|---|---|---|
| CBR 80, no zoom | 33 | 18.8 ms | 0.94 ms | −0.5 ms |
| CBR 80, zoom-few / zoom-many / zoom-text | 32 / 32 / 33 | 18.2 / 17.7 / 19.8 ms | 1.00 / 0.95 / 1.26 ms | −8.0 / −7.0 / −0.2 ms |
| HEVC 60, no zoom → zoom-few / zoom-many | 32 → 33 / 33 | 36.4 → 13.5 / 15.2 ms | 0.83 → 0.85 / 0.86 ms | within ±6 ms |
| dual-audio 199 Mbit/s, no zoom → zoom-few / zoom-many | 24 → 25 / 26 | 28.7 → 27.6 / 26.7 ms | 0.97 → 0.91 / 0.97 ms | within ±8 ms |
- Scrub (`--bench-scrub 8`): CBR 80 alone 67 / 117 ms behind the playhead forward and backward; with zoom-many 67 / 117 forward, 67 / 100 backward; HEVC 60 zoom-many 67 / 117. 0 UI frames over 20 ms.
- Export (`export-project`, 60 s, VAAPI H.264): zoom-few 2.73× realtime, zoom-text 2.65× (text-few without zoom was 2.69×); 3600/3600 frames. Frame at full zoom (t = 4 s, 1.5× on the CBR 80 clip) vs ffmpeg `crop=1280:720:320:180,scale=1920:1080` of the source frame: PSNR 39.4 dB (the unzoomed frame vs the same reference: 12.9 dB).
- Tests: `zoom::tests` (focus centring, edge clamping, ease shape, clamping, drawn rectangle), add/move/trim/ripple op tests, `version_4_file_migrates`, `zoom_blocks_round_trip_and_repair`, `crates/engine/tests/zoom.rs` (compositor shows the zoom window on a quadrant image; ease-out mirrors ease-in; export vs zoomed preview mean error under 2 levels and clearly different from the unzoomed preview), timeline gesture tests (select, move, refused overlap, resize both edges, empty lane click), `zoom_ui::tests` (focus drags, new block range), `zoomed_preview_maps_layers_through_the_window`.

## Effects (PR C part 1, phase-7-effects)
- **Model** (`void_core::effects`): `Clip.chroma_key: Option<ChromaKey { color [u8;3], tolerance, softness, spill }>` (video clips; splits keep it) and `Project::blurs: Vec<BlurBlock>` on the **blur lane** (row under the zoom lane). A block = `{ id, start, duration, kind: Gaussian | Mosaic, strength 0..1, regions: Vec<BlurRegion { shape: Rectangle | Ellipse, rect [x,y,w,h] canvas fractions }>, lane, blur_text }`. Ops as for zoom (`add_blur`, `set_blur`, `move_blur(id, Δt, lane)`, `trim_blur`, `delete_blurs`, ripple via `shift_blurs`), ids share the clip id space, and the selection holds both. A block always keeps ≥ 1 region (several regions share its type and strength). `set_chroma_key(ids, Option)` skips text and audio.
- **Blur sub-lanes** (blocks may overlap; zoom blocks still may not): the blur lane stacks into up to `MAX_BLUR_LANES` (8) sub-lanes. `BlurBlock.lane` (0 = top); blocks of one sub-lane never overlap, blocks of different ones may. `Project::blurs` is sorted by (lane, start); `blurs_at(t)` yields every block under `t` in lane order, which is the order they are applied in (each sees the result of the ones above). `add_blur` takes the first sub-lane with room for the *whole* range (it no longer cuts a block short), or a new one; `None` only when 8 already overlap there or the range is under a frame. `move_blur` to lane = `blur_lanes()` makes a new sub-lane; an emptied sub-lane closes up (`close_blur_lanes`, so lanes have no holes). Trims and ripple cuts are limited by neighbours in the same sub-lane only. `repair()` → `fit_blurs` cuts same-lane overlaps and renumbers.
- **Text is not blurred by default.** `Compositor::compose(layers, blurs, window, canvas, w, h)` is the one ordering function, called by the preview (`app::upload`) and export (`encode_video`): (1) layers up to the topmost footage/overlay layer, (2) blur passes of blocks with `blur_text` off, (3) the text layers above all footage (`Layer.text`), (4) passes of blocks with `blur_text` on ("Blur text too" in the properties panel, default off). Within each group passes run in lane order. **Stacking order is never changed**: text on a track *under* an overlay is part of the picture the overlay covers and is blurred with it; only text with no footage above it is drawn after the blur.
- **File format v7**: adds `BlurBlock::lane` and `blur_text` (both omitted at their defaults). v6 files parse with the current structs: blocks load in sub-lane 0 with `blur_text` off, so **a v6 project that blurred a caption now shows the caption sharp** (tick "Blur text too" to get the old look). A v6 build would put every block in one lane and blur text again, so it refuses v7. Fixture `crates/core/tests/fixtures/v6.void` was written by the real v6 build (700c8bb).
- **File format v6**: adds `blurs` and `chroma_key` (both omitted when empty); a v5 build would drop them, so it refuses v6. Fixture `crates/core/tests/fixtures/v5.void` (zoom block, no effects; generated with the current serializer at version 5, byte-identical to what v5 writes for such a project). v2–v5 parse with the current structs.
- **Rendering, one path for preview and export.** Chroma key is in `yuv.wgsl` (`key_pixel`): chroma (Cb, Cr, BT.709) distance to the key colour, `smoothstep(tol/2, tol/2 + soft/2)` alpha, spill limits the dominant key channel towards the mean of the other two; output stays premultiplied; RGBA layers are un-premultiplied for keying. `Layer.key` / `ShownLayer.key`. Blur: `void_render::BlurRenderer` (`blur.wgsl`), run by `Compositor::compose` (see "Text is not blurred by default") in the same output texture as the layers. Gaussian = scissored horizontal pass (region padded vertically by the radius) into a scratch texture + vertical pass blended through the shape mask (1 px anti-aliased); mosaic = copy of the region (padded one cell) + one pass, cells on a **canvas** pixel grid. Sigma = (0.002 + 0.03·strength)·canvas height, taps spaced out above 32 per side; mosaic cell = (0.004 + 0.056·strength)·canvas height. Regions are canvas fractions mapped through the same zoom/framing `window` as layers, so they follow the content under a zoom and in Shorts crops. Blur applies to the composite of footage and overlays; text on top is drawn over it unless the block blurs text too.
- **UI**: `B` (`add_blur`: marked range, else selected clips, else 3 s) and `Shift+K` (`toggle_chroma_key`) in the cheat sheet under "Effects" and `keymap.toml`. `app::blur_ui`: with a block selected and paused the preview shows its regions: drag inside = move, corner of the active region = resize, elsewhere = draw a new region (same shape as the active one), click = make active (pure maths `dragged`, tested). Properties: type, strength, **Blur text too**, the block's lane (when stacked), region list with shape toggles, add/remove. Timeline: the blur row is `BLUR_LANE_H` × sub-lanes tall; a block is picked in its own sub-lane, drags left/right and up/down between sub-lanes (`blur_lane_at`; below the last = a new sub-lane, which is how two blocks are reordered), and a refused move shows a red outline in the target sub-lane. `app::key_props`: key toggle, colour, **eyedropper** (draws the preview without keys and blurs, reads the clicked pixel back through `pick_key_colour`), tolerance, softness, spill. Theme role `clip_blur` (sapphire).
- **Bench**: `void-bench effects <clip> --out DIR` writes `blur-few.void`, `blur-heavy.void` (30 blocks back to back, 6 large regions each at full strength, Gaussian and mosaic alternating), `key.void` (keyed half-size copy over V1), `key-blur.void` and `blur-stack.void` (blur-heavy plus two more sub-lanes: 3 blocks / 9 regions active at all times, a caption on V2 throughout, the third lane set to blur text).
- **Results** (120 Hz display, 60 fps timeline, CBR 80 clip, `--bench-play 25 --bench-start 0`): plain / blur-few / **blur-heavy** / key (2 layers) / key-blur all **LATE 0, skipped 0, underruns 0, 0 UI frames over 20 ms** (UI work p95 0.88 / 0.96 / 1.20 / 1.55 / 1.61 ms; decode max 15 / 13 / 12 / 24 / 24 ms, queue min 33 / 33 / 33 / 25 / 25; the 2-layer cases decode two streams like the A2 two-layer numbers). Scrub (`--bench-scrub 8`): plain, blur-heavy and key-blur all 67 / 117 ms behind the playhead, 0 UI frames over 20 ms. Export (`export-project`, 60 s, VAAPI H.264): zoom-few 2.75×, blur-few 2.73×, **blur-heavy 2.69×**, key-blur (2 layers) 1.72×; 3600/3600 frames. Exported blur frames: inside regions detail drops 4.4 → 0.4 (Gaussian), outside within encoder noise of the source.
- **Results after sub-lanes and the text ordering** (same setup, CBR 80 clip): `--bench-play 25` plain / blur-heavy / **blur-stack**: all **LATE 0, skipped 0, underruns 0, 0 UI frames over 20 ms**; queue min 33 / 32 / 33, decode max 19 / 28 / 20 ms, UI work p95 0.96 / 1.23 / 1.40 ms (max 2.3 ms). Scrub (`--bench-scrub 8`): blur-heavy 67 / 117 ms forward, 67 / 100 backward; blur-stack 67 / 117 both ways; 0 UI frames over 20 ms. Export (60 s, VAAPI H.264): blur-heavy 2.56×, blur-stack (text layer + 3 lanes) 2.51×; 3600/3600 frames; the exported blur-stack frame shows the caption sharp over the mosaic and blurred only inside the "blur text too" region. Tests: `effects::tests::{blocks_add_move_trim_within_a_lane, overlapping_blocks_stack_into_lanes, ripple_shifts_blocks_and_cuts_overlaps_per_lane}`, `version_6_file_migrates`, `blur_lanes_round_trip_and_repair`, render `text_on_top_is_drawn_over_the_blur_unless_the_block_blurs_text` and `overlapping_blocks_all_apply_in_lane_order`, timeline `overlapping_blur_blocks_stack_and_drag_between_lanes`.
- **Found by looking at the export**: mosaic cells on a region's border read from a cell centre outside the copied area (dark crescents); the copy is now padded by one cell (`mosaic_cells_on_the_region_border_see_the_whole_cell` fails without it).
- **Not done**: keeping text sharp when it sits *under* an overlay (needs a separate text pass), blur/key keyframes, feathered region edges, separate strengths per region, rotated shapes, drawing a region by holding B.

## Black box (phase-7-blackbox)
- **Model:** a third `BlurKind`, `BlackBox`: a solid, opaque black fill over the block's regions. Everything else about a blur block is shared: rectangle/ellipse regions, sub-lanes, time range, `blur_text` and the ordering rules from "Effects". `strength` is stored but ignored (the properties panel hides the slider for this type). **File format v11** (only the new enum variant); a v10 build can't read it, so it refuses v11. Fixture `crates/core/tests/fixtures/v10.void` was written by the real v10 build (main at 929fbbb, `void-bench effects` blur-stack, paths rewritten to `/clips/`).
- **Rendering, one path for preview and export:** `BlurPass.black` -> `fs_fill` in `blur.wgsl`: the region's anti-aliased shape mask (the same `mask()` as the blurs) premultiplied-blended black, so edges get one pixel of coverage and the output stays opaque. One pass, no taps, no scratch texture, no copy; the pass is scissored to the region. It follows zoom windows and Shorts framing like every region.
- **UI:** "Black box" next to Gaussian and Mosaic in the properties panel; the timeline label says "Black box".
- **Bench:** `void-bench effects` also writes `blur-black.void` (blur-heavy with 30 blocks of 6 large black boxes).
- **Results** (120 Hz display, CBR 80 clip, `--bench-play 20 --bench-start 0`): blur-black and blur-heavy both **LATE 0, skipped 0, underruns 0, queue min 33**, UI work p95 1.06 / 1.18 ms (max 1.58 / 1.57 ms).
- **Tests:** render `black_box_fills_the_region_with_black_and_leaves_the_rest`, `black_box_edges_are_antialiased_and_ellipses_leave_the_corners` (half-covered pixel at a fractional edge, rim of an ellipse), `black_box_follows_the_zoom_window_and_ignores_strength`, `black_box_hides_the_picture_but_text_on_top_stays_unless_the_block_covers_text`; `crates/engine/tests/blackbox.rs` (a rectangle and an ellipse in two sub-lanes under a zoom ease, exported in a Shorts crop: export vs the preview compositor 1.15 / 0.57 levels mean error, interior box pixels black in the file); core `version_10_file_migrates`.

## Bleep (phase-7-bleep)
- **Contained in `app::bleep`** (engine, compositor and file format untouched; no version bump; old projects load as before). `tone(freq, seconds, db)` generates a mono 48 kHz 16-bit sine (100–8000 Hz, -40…0 dBFS, 4 ms edge fades so it never clicks); `write_wav` writes it as a WAV into `tts::media_dir` (`<project folder>/media/bleep-<hz>hz-<ms>ms[-N].wav`); after that it is an ordinary imported audio file (`probe_source`, `register_media`).
- **Actions** (Editing, remappable, in the F1 cheat sheet): `add_bleep` (**Ctrl+Shift+B**, also the **Bleep** button in the media panel) opens a dialog with length, frequency and volume; Add places the tone at the playhead on the first free audio track (`place_source_at(.., 0)`), one undo step "Add bleep". `bleep_selection` (**Shift+B**) uses the dialog's frequency and volume.
- **Bleep selection** (`plan` then `apply`, one `EditorApp::edit`, one undo step): targets = the selected audio clips (a click selects a whole link group, Alt-click one stream; with only video selected, its linked audio); range = the marked in/out range, else the span of the targets, shortened to what the targets cover. `apply` splits at the range edges per target track (`Project::split` as everywhere, so a linked video and the other audio streams are cut at the same points but **only the selected clips' middle parts are muted**), sets the middle's clip volume to `MIN_GAIN_DB` (-60 dB = silent), then places a tone of exactly the range length (the WAV is generated at that length, the clip is trimmed to the range end) on the first free audio track. Muting is clip volume, so it shows in the properties panel and can be undone or raised by hand.
- **Playback:** untouched code paths; `--bench-play 15` on the CBR 80 clip: LATE 0, skipped 0, underruns 0, UI work p95 0.94 ms.
- **Tests** (`bleep::tests`): tone length, pitch (zero crossings), level, edge fades and clamping; the WAV probes back as one mono 48 kHz stream of the right length, unique names; `plan` (marks, selection, linked video, nothing selected, marks outside); `apply` (three pieces per track, only the target's middle muted, the other stream and the video untouched, tone on a third track at exactly the range, timeline length unchanged); a range at the clip head; and through the real `TimelineAudio` mixer: speech either side of the range, the tone (2 kHz, -12 dB) and no speech inside it.

## Crop (phase-7-crop)
- **Model:** `Clip.crop: Crop { left, top, right, bottom }`, fractions of the source frame cut off each edge (video and image clips; `set_crop(ids, crop)` skips text and audio). `Crop::clamped`: every edge 0…1, at least `MIN_VISIBLE` (1 %) left per axis (opposite edges that cut too much give way in proportion; non-finite = 0). `Crop::of_rect(r)` = the visible part of a rectangle showing the whole frame. Splits keep it; `repair()` clamps it. `#[serde(default, skip_serializing_if = is_none)]`.
- **Cropping never moves or rescales the rest.** The layer keeps its placed rectangle (`placed_rect`, transform included); the cut parts are transparent, so layers below show through. Scaling (corner drag, Scale field) still pivots on the *whole* picture's centre, the transform's.
- **File format v8:** only adds `Clip::crop`; v2–v7 parse with the current structs. A v7 build would show cropped clips whole, so it refuses v8. Fixture `crates/core/tests/fixtures/v7.void` was written by the real v7 build (main at 3b3f23a: keyed + transformed overlay, a zoom, two blur lanes with blur text).
- **Rendering, one path for preview and export:** `Layer.crop` / `ShownLayer.crop` → `VideoRenderer::render(.., edges)` → uniform row `bounds` = `crop_bounds(edges)`, the visible source area in texture coordinates. `yuv.wgsl` `crop_coverage` multiplies the premultiplied output by the pixel's coverage: a linear ramp one output pixel wide across a cut edge (`fwidth` of the source coordinate), so edges are anti-aliased at any position. A side that isn't cut gets a bound far outside 0…1, so uncropped layers render byte-identically to before (tested). Because the crop is in source space it composes with transforms, the zoom window, Shorts framing and blur with no special cases; chroma key still applies inside.
- **UI:** properties panel (`app::crop_props`, video clips): Left / Right / Top / Bottom % fields (live, one undo step per gesture) and Reset. Preview (`app::preview_handles`): the selected video/image layer's outline is the *visible* rectangle; bar handles at each edge's midpoint (`Side`, `DragMode::Crop`) crop that edge by the pointer's movement as a fraction of the whole picture (`cropped`, pure, tested), stopping 1 % before the opposite edge; the whole frame is outlined faintly while dragging; corners still scale. Picking ignores the cut parts. Text has no crop handles.
- **Bench:** `void-bench crop <clip> --out DIR` writes `crop.void` (top and bottom 12 % cut, letterbox style), `crop-cam.void` (V1 full frame + V2 copy cropped to its lower right corner, moved and scaled as a facecam: 2 layers) and `crop-all.void` (crop-cam, V1 cut 2 % at the sides, zoom blocks, blur blocks, captions on V3).

**Results** (120 Hz display, 60 fps timeline, CBR 80 clip; `main` = 3b3f23a built from a worktree on the same machine):
| `--bench-play 25 --bench-start 0` | Late / skipped | Decode slow / max | Queue min | Underruns | UI work p95 / max | UI frames > 20 ms |
|---|---|---|---|---|---|---|
| clip alone, main | 0 / 0 | 0 / 14.4 ms | 33 | 0 | 0.90 / 1.80 ms | 0 |
| clip alone, this branch | 0 / 0 | 0 / 15.8 ms | 33 | 0 | 0.91 / 1.27 ms | 0 |
| crop.void | 0 / 0 | 0 / 12.4 ms | 33 | 0 | 0.91 / 1.22 ms | 0 |
| crop-cam.void (2 layers) | 0 / 0 | 91 / 24.3 ms | 25 | 0 | 1.56 / 3.60 ms | 0 |
| crop-all.void (2 layers + zoom, blur, text) | 0 / 0 | 104 / 25.3 ms | 25 | 0 | 1.59 / 3.63 ms | 0 |
- The two-layer runs match the Effects two-layer case (`key.void`: queue min 25, decode max 24 ms): two streams of the 80 Mbit/s original share the decoder, not the crop.
- Scrub (`--bench-scrub 8`): main and this branch on the clip alone, and crop-all, all 67 / 117 ms behind the playhead forward and backward (main backward 67 / 100), 0 UI frames over 20 ms.
- Export (`export-project`, 60 s, VAAPI H.264): main vs this branch on the same v7 projects: blur-few 2.70× vs 2.71×, key (2 layers) 1.71× vs 1.71×. Crop projects: crop 2.73×, crop-cam 1.70×, crop-all 1.69×; 3600/3600 frames each. The exported frames show the cut edges black (letterbox) or showing V1 (facecam).
- Tests: `crops_are_clamped_video_only_and_survive_splits`, `version_7_file_migrates`, `crops_round_trip_and_repair`, render `crop_cuts_edges_without_moving_the_picture` (cut parts show the layer below, the rest is pixel-identical in place, a half-pixel edge is blended 50 %, crop + transform maps source pixels to the placed spot, uncropped output unchanged), `crop_handles_cut_edges_and_leave_the_picture_in_place`, and `crates/engine/tests/crop.rs` (cropped + moved + scaled still under a zoom ease and a Gaussian blur region, exported 360×640 from a 640×360 project with an offset Shorts crop: export vs the preview compositor 0.99 / 1.18 levels mean error at mid-ease / full zoom, against 38.3 / 22.3 vs the uncropped preview).
- **Not done:** crop for text clips, crop keyframes, a "crop to fill" that rescales the visible part, snapping crop edges.

## Transitions (phase-7-transitions)
- **Model** (`void_core::transition`): a transition belongs to a *cut*. It is stored on the incoming clip, `Clip.transition_in: Option<Transition { id, kind, duration }>` (`#[serde(default, skip_serializing_if = none)]`), and exists only while the previous clip on the same track ends exactly at that clip's start. `TransitionKind`: `CrossDissolve | DipToBlack | WipeLeft | WipeRight | WipeUp | WipeDown`. `duration` is the total length, centred on the cut: two halves of whole frames, at least a frame each, at most `MAX_TRANSITION_SECONDS` (10 s). Ids come from the project's one id counter, so **the selection set holds transitions too**. Text clips take none (they have fades).
- **Clips never overlap in the model and the timeline keeps its length.** The overlap comes from *handles*: for half the duration before the cut the incoming clip already plays (source from before its `source_in`), and for half after it the outgoing one still does. **No handle = hold:** where a clip runs to the very start or end of its file, video holds the edge frame (`Source::held`, used by `top_video_at` and export) and audio is silent. So a transition is always possible; its length is limited only by the clips: each half must fit in its clip next to that clip's other transition (`transition_limit`).
- **Ops:** `add_transition(incoming, kind, duration, links)` (with `links` the linked clips sharing the cut get one too, all of one length: the audio crossfade of a video transition; re-adding replaces and keeps the id), `set_transition(ids, kind, duration)` (clamped), `remove_transitions(ids)`, `with_linked_transitions`, `cut_before`, `transitions()` / `transition(id)` (`PlacedTransition`: track, both clips, the cut), and `fit_transitions()`, which every edit op and `repair()` call: a transition whose cut is gone is dropped, one that no longer fits is shortened, one with under a frame per side is dropped.
- **Edits:** split keeps the incoming transition on the left half (the new cut has none). Ripple trims, ripple delete of *other* clips and `set_speed` keep the cut, so the transition stays (re-fitted). A normal trim or a move that opens a gap drops it; a move keeps it only when both clips move together. Deleting either clip removes it, also when the gap is rippled shut (`delete` clears it on the clip after a deleted one, so a new neighbour doesn't inherit it).
- **One resolver for video, audio and export:** `Track::resolved_lanes() -> [Vec<Clip>; 2]` turns a track into an A/B roll: clips joined by a transition alternate between two sub-lanes, each extended over its transitions (`start`, `duration`, `source_in` through the speed mapping), so each sub-lane is ordinary non-overlapping clips. On audio tracks the extended clips get `fade_in` / `fade_out` as long as the transition, replacing the clip's own fade on that edge. A track without transitions resolves to itself. `Track::transition_at(t)` gives the active transition and its progress.
- **Engine:** a video track with transitions gets a **second lane worker** (`Lane.sub`, `only_track(project, track, sub)` feeds each worker its sub-lane), so scrub, cache, refine, pre-roll, decoder policy and catch-up all run unchanged per sub-lane; outside transitions the second worker plays gaps. `engine::transitions::parts(track, lanes, t, canvas)` is the one function that says which pictures a track shows at `t` (one clip, or outgoing then incoming with their weights); `Player::layers()` and export's `encode_video` both call it. Export decodes each sub-lane on its own thread (`decode_layer` takes a sub-lane's clips). Progress is evaluated at the timeline-frame time in both.
- **Compositor:** `Layer.mix: Option<(group, Mix)>`; `void_render::transition_mix(kind, progress, incoming, canvas)` gives each side's `Mix { weight, dim, wipe }` (`None` = that side isn't drawn). Two consecutive layers of one group are a pair: each is drawn times its weight with **additive** blending into a transparent scratch texture, and that one blended picture is composited over the layers below (`PairBlend`, `blit.wgsl`). Drawing B over A straight into the output would let the layers below show through mid-blend (up to 25 % darker on V1); the pair texture gives exactly `(1 − p)·A + p·B`, wherever each side is placed. Cross dissolve: weights `1 − p`, `p`. Dip to black: the outgoing colour ramps to black over the first half, the incoming ramps up over the second, alpha kept (an overlay dips to a black shape, not to transparent). Wipes: a mask in **canvas space** (`Mix::rows` folds the zoom/framing window in), `smoothstep` over `WIPE_FEATHER_PX` (8 canvas px), wholly off the canvas at 0 and 1. `yuv.wgsl` gained two uniform rows (`mix`, `wipe`); neutral values multiply by exactly 1, so layers without a transition render bit-identically (tested).
- **Set-up ahead of playback:** `Compositor::prepare_pairs(device, Player::transition_slots())` builds the sub-lane renderers, the additive pipelines and the scratch texture when a project with transitions is first drawn. Building them at the first transition during playback cost one ~19 ms UI frame.
- **Audio:** `TimelineAudio::render` (playback, scrub snippets, prefetch and export) iterates `playing_clips(track)`: the track's clips, or with crossfades both resolved sub-lanes, which overlap and are summed by the mixer. The mixer's fades are the sine (equal-power) curve, so the pair keeps constant loudness. A clip extended before the start of its file starts at source 0 (silent before).
- **Other features:** each side keeps its own speed (handles go through `source_span`), keep-pitch, crop, transform, opacity and chroma key. The pair goes through the same zoom/framing `window` as every layer, and blur runs after the footage layers, so both apply to the blended picture.
- **File format v9:** only adds `Clip::transition_in`; v2–v8 parse with the current structs. A v8 build would play hard cuts instead, so it refuses v9. Fixture `crates/core/tests/fixtures/v8.void` was written by the real v8 build (main at f373591: three linked cuts, a sped-up clip, crops, a keyed and transformed overlay, a zoom, two blur lanes).
- **UI:** `Ctrl+D` (`add_transition`, "Editing" in the cheat sheet, remappable): cuts between selected clips, else the cut nearest the playhead on the topmost video track that has one (`transition_ui::targets`, tested); always a cross dissolve of `settings.transition_seconds` (default 0.5, "Transition length" in the properties panel with nothing selected). Timeline (`timeline`): a box across the cut in a band along the bottom of the row (`transition_band`, at least 14 px wide), with a diagonal and the kind's name ("Crossfade" on audio), theme role `clip_transition` (flamingo). `transition_hit`: click selects (with the linked crossfade; Alt: alone), an end starts `Drag::Transition` (the pointer's distance from the cut is half the length, frame-quantised, clamped, live, one undo step "Transition length"). The cut above the band trims as before. Right-click a cut or a box (`CutMenu`): the six kinds, and Remove. Properties (`transition_ui::properties`): type, length, Remove. Delete removes selected transitions.
- **Bench:** `void-bench transitions <clip> [<clip2>] --out DIR` writes `trans-few.void` (6 s shots, one transition of each kind, crossfades), `trans-many.void` (3 s shots for 63 s, a transition on all 19 cuts, 0.5–1.5 s, with 200 % and 50 % shots: 18.5 s of blending), `trans-cuts.void` (trans-many without transitions, the baseline) and `trans-all.void` (trans-few with crops, a scaled shot, zoom blocks across the cuts, blur blocks and captions).
- **Not done:** transitions for text clips, a fade from or to black at a clip edge with no neighbour (a transition needs two clips that touch), alignment other than centred on the cut, per-transition easing, other wipe shapes, a different length for the audio crossfade than for the picture (Alt-select one side to change it alone), snapping the box ends to other edit points.

**Results** (120 Hz display, 60 fps timeline; CBR 80 = 120 fps H.264 80 Mbit/s with 2 audio streams, alternating with the 6 Mbit/s 120 fps H.264 clip unless noted; `main` = f373591 built from a worktree on the same machine; `--bench-play 25 --bench-start 0`):
| Project | Late / skipped | Decode slow / max | Queue min | Underruns | Mixer CPU | UI work p95 / max | UI frames > 20 ms |
|---|---|---|---|---|---|---|---|
| CBR 80 alone, main | 0 / 0 | 1 / 16.7 ms | 33 | 0 | 0.61 % | 0.96 / 1.38 ms | 0 |
| CBR 80 alone, this branch | 0 / 0 | 0 / 15.2 ms | 33 | 0 | 0.60 % | 0.98 / 1.44 ms | 0 |
| trans-cuts (no transitions), main | 0 / 0 | 10 / 27.1 ms | 30 | 0 | 2.28 % | 1.03 / 3.51 ms | 0 |
| trans-cuts, this branch | 0 / 0 | 14 / 27.2 ms | 30 | 0 | 2.30 % | 1.04 / 5.06 ms | 0 |
| trans-few | 0 / 0 | 19 / 32.9 ms | 28 | 0 | 0.69 % | 1.17 / 2.13 ms | 0 |
| trans-all (crop, zoom, blur, text) | 0 / 0 | 16 / 30.1 ms | 28 | 0 | 0.52 % | 1.24 / 3.13 ms | 0 |
| trans-many (3 runs) | 0 / 0–2 | 35–41 / 79–84 ms | 25 | 0 | 3.4 % | 1.56–1.59 / 5.1 ms | 1 (20.5–21.9 ms) |
| trans-few, CBR 80 only (cuts within one recording) | 0 / 0 | 54 / 33.2 ms | 24 | 0 | 0.73 % | 1.20 / 2.03 ms | 0 |
| trans-many, CBR 80 only | 0 / 0 | 29 / 87.7 ms | 26 | 0 | 5.75 % | 2.76 / 8.74 ms | 0 (max 17.7 ms) |
| trans-few, dual-audio 199 Mbit/s + HEVC 60 | 0 / 0 | 8 / 18.9 ms | 31 | 0 | 0.62 % | 1.21 / 2.14 ms | 0 |
| trans-many, dual-audio + HEVC 60 | 0 / 0 | 14 / 70.3 ms | 26 | 0 | 3.56 % | 1.61 / 4.78 ms | 0 (max 16.5 ms) |
| trans-cuts, dual-audio + HEVC 60 | 0 / 0 | 0 / 13.9 ms | 30 | 0 | 2.26 % | 1.07 / 2.58 ms | 0 |
- **LATE 0 in every run**, catch-ups 0, underruns 0, A/V offset −0.4…−8.1 ms, clock ×1.0000. Without transitions nothing changed against main.
- **Known:** trans-many (two sources) shows one UI frame of 20–22 ms per 25 s, at the moment a 200 % shot of the CBR 80 clip is moved to software by the bitrate look-ahead (161 Mbit/s at 200 %) while the other sub-lane is decoding too; two of three runs count it as 2 skipped composites (never late). The same switch without transitions gives a 9–16 ms frame. Decode max 70–88 ms in the trans-many runs is that decoder reopen; the 32-frame queues absorb it (min 24–26).
- Scrub (`--bench-scrub 8`): CBR 80 alone on main 67 / 117 ms forward, 67 / 100 backward; this branch 67 / 117 both ways; trans-many and trans-all 67 / 117 both ways; 0 UI frames over 20 ms (max 13 ms). At rest the original shows 142–158 ms after stopping on the transition projects (300–308 ms on the single clip).
- Export (`export-project`, VAAPI H.264): trans-cuts on main (as a v8 file) and on this branch both 2.36× realtime, 3780/3780 frames, and **the two files are byte-identical** (`cmp`). trans-few 2.30× (2160/2160), trans-all 2.30×, trans-many 2.01× (3780/3780; two decodes for 18.5 of 63 s).
- Preview = export: `the_preview_shows_what_export_writes` seeks the real `Player` (two workers) to nine points through a wipe and a dissolve and compares its composited layers with the exported frames: mean error 0.9–2.3 levels (encoder noise on a hard test pattern), with the expected one or two layers at each point.
- Tests: `transition::tests` (add with linked crossfade and frame quantising, limits, resolved lanes and progress, handles with speed and outside the file, every edit op keeping / dropping / shortening, text refused), `version_8_file_migrates`, `transitions_round_trip_and_repair`; render `tests/transitions.rs` (dissolve = weighted mean with no leak from below, differently placed sides, dip through black, all four wipes with the soft band, canvas-space under a zoom window, neutral mix bit-identical and the scratch path within 1 level); `crates/engine/tests/transitions.rs` (export vs the compositor for a wipe and a dissolve, **held first frame** vs the playing frame, preview vs export, crossfade constant power ±5 % with both handles audible, chunk-size and seek independence, no-handle crossfade fades each side to silence); timeline `transitions_select_resize_and_leave_the_cut_trimmable`; `transition_ui::tests`.

## Edge fades (phase-7-edge-fades)
A transition at a clip edge with no neighbour: **fade in from black** (start) and **fade out to black** (end) on video clips.
- **No model change, no version bump.** An edge fade *is* the clip's existing `fade_in` / `fade_out` (text already used them as linear opacity ramps; footage ignored them before, and no older build could set them on video, so old files load unchanged). `Project::set_edge_fade(id, edge, len, links)` (whole frames, clamped by `edge_fade_limit` = the clip's length less its other fade; 0 removes) sets the picture's fade and, with `links`, the linked audio clips' fade of the same length: the existing equal-power audio fade, so the sound follows the picture like a transition's crossfade. `edge_is_free(id, edge)`: footage clip with no clip on its track touching that edge (text keeps its own fades; audio its own handles). A fade on an edge that later gets a neighbour stays; remove it from the menu.
- **Rendering, one path for preview and export:** the layer's opacity is `transform.opacity × clip.fade_opacity(t)` at the timeline-frame time (`player::layer_of`, export's footage layers). Over V1 that is a fade through black; on an overlay it fades the overlay out, not to a black shape (transitions' dip is the only black-shape effect). Applies on top of transitions, crop, key, zoom and blur. `Player::has_fades` makes a paused or playing still redraw as the opacity moves.
- **UI:** `Ctrl+D` falls back to edge fades when there is no cut to use (`transition_ui::edge_targets`: each selected footage clip, else the video clip under the playhead on the topmost track, at its free edge nearer the playhead; default length = `transition_seconds`). Right-click near a free edge, or on a fade box, gives "Fade in from black" / "Fade out to black" and Remove. The fade is drawn as a box in the same band as transition boxes (`edge_fade_rect`, `draw_edge_fade`); **drag its inner end** (`Drag::EdgeFade`, one undo step "Fade length", at least a frame) to resize.
- **Snapping** (the same `N` setting): `snap_targets` now includes other transitions' start/end and the inner ends of other clips' video fades. A transition drag snaps its *half length* to the distance of any target from the cut, so whichever end is nearest lines up (`Drag::Transition`); fade drags use `snap`.
- **Tests:** core `edge_fades_need_a_free_video_edge_and_link_to_the_audio`; `transition_ui::tests::edge_fades_fall_back_to_the_free_edge_nearest_the_playhead`; timeline `fades_from_black_resize_with_snapping_and_the_cut_stays_trimmable`, `transition_ends_snap_to_edit_points`; `crates/engine/tests/edge_fades.rs` (export vs the preview's composited layers 0.0 / 1.4 / 2.0 / 1.3 levels at the start, half way, middle and end of the fades; export equals the unfaded export × the ramp within 0.5 levels).
- **Results** (120 Hz display, 60 fps timeline, CBR 80 clip at 50 %, 1 s fades on the picture and audio, `--bench-play 15 --bench-start 0` and `12 --bench-start 8`): **LATE 0, skipped 0, underruns 0, 0 UI frames over 20 ms** with and without fades; decode max 12 vs 18 ms, UI work p95 0.88 ms both, queue min 33 (4 at the timeline's end in both).
- **Not done:** fading an overlay to a black shape rather than transparent, other curves, fades on text through the box (text uses the properties fields), a properties-panel field for video fades.

## Reverse (phase-7-reverse)
- **Model** (`void-core`): `Clip.reverse: bool` (`#[serde(default, skip_serializing_if = false)]`). The clip's source range stays `source_in..source_end()` (`source_end() = source_in + speed.source_span(duration)`, now independent of direction); a reversed clip walks it from the top: `source_time(t) = source_end − span(t − start) − 1 flick` (one flick under, so the frame *containing* that instant is chosen). **`source_in` is always the lowest source time.** Hence the edits mirror: the *tail* of a reversed clip is the bottom of its range (`trim` End moves `source_in`; its room is `timeline_span(source_end)`), the *head* is the top (`head_room` = up to the file's end, `source_in` unchanged); `split` gives the left half the top of the range (`source_in = source_end − span(d1)`) and the right half keeps `source_in`; `set_speed` is unchanged (it only uses the range). Transition handles (`Track::resolved_lanes`) extend a reversed clip's head *upwards* (duration only) and its tail *downwards* (`source_in −= span(half)`). `set_reverse(ids, rev)` expands links (video plus its audio streams, one undo step) and skips text and stills; `set_reverse_only` does exactly `ids` (Alt / `toggle_reverse_alone`). `timeline_time` for a reversed clip is approximate (within a frame; only used to label scrub previews).
- **File format v10:** only adds `Clip::reverse`; v2–v9 parse with the current structs (all play forwards). A v9 build would play reversed clips forwards, so it refuses v10. Fixture `crates/core/tests/fixtures/v9.void` was written by the real v9 build (main at 5444f5f, `void-bench transitions` trans-all, paths rewritten to `/clips/`).
- **Why a render:** decoding backwards from a long-GOP file means a keyframe seek and up to a GOP of decoding *per frame*, 60–150 ms on the originals. So a reversed clip is rendered once (`engine/src/reverse.rs`, `ReverseManager`, a background thread; `ffmpeg` CLI children at `nice 15` / idle I/O, `PR_SET_PDEATHSIG`, like proxies) and then plays forwards as an ordinary file.
  - **Video render**: only the range the clip uses (plus transition handles: the clip as `resolved_lanes` extends it, +1 s padding when it has a transition so small length changes reuse the file), whole frames inside the file (`aligned`; the last, partial frame is left out). All-intra H.264 (`h264_vaapi` CQP, **QP 26**, libx264 `-crf 16` fallback), at most 1920 px on the long side, source fps and colour tags, no audio. Built from segments of ≤ 240 frames or ~360 MB of decoded frames (the `reverse` filter holds a segment in memory), two at a time, **from the top of the range down**; each is `-ss` (a few frames early) + `trim` (limits a quarter frame before the first wanted frame and the first unwanted one) + `reverse` + `setpts=N·den/(num·TB)` (every piece starts at 0 and steps exactly one frame); the pieces are joined with `concat -c copy` (exact, all-intra). Accepted only if the probed frame count equals the expected one.
  - **Audio render**: one FLAC (24 bit) per stream: `-ss lo -t len`, `apad=whole_dur=len,atrim=end=len,areverse` (padded at the end first, so the file is exactly as long as the video range and time *r* in it is source time *hi − r* even when the stream ends early).
  - **Cache**: `~/.cache/void-editor/reverse/<stem>-<hash>-<lo>-<hi>.{mp4,flac}`; `lo`/`hi` in flicks, the hash covers the source's content (fingerprint), stream, `REVERSE_VERSION` and the QP. **Any render that covers a clip's range serves it** (`Need::covers`), so trimming and splitting a reversed clip needs no new render, and renders on disk are found again after a restart (`find_cached`). Partials are deleted at start-up, the cache is pruned to 40 GB by least recently used (use touches mtime).
  - **Seam bug found and fixed on real footage:** with `-ss` alone and a limit half a frame from the frame (`-ss` = frame − d/2), every third 121-frame segment of the 120 fps OBS clip came out one frame early (frame total still right!). The stream's time base is exactly one frame (1/120), so a half-frame limit is a tie that ffmpeg rounds either way. Limits at a *quarter* frame are far from a tie for any time base. Regression test `long_ranges_are_exact_across_segments_and_at_time_base_ties` (an MP4 with time base 1/30, frames identified by Y/Cb/Cr digits, ranges crossing a segment boundary; mutation-checked: it fails with the half-frame limit).
- **Engine: one rewrite.** `reverse::rewrite(project, ready)` turns each reversed clip whose render is ready into an *ordinary forward clip of a synthetic source* (id `0x8000_0000 | hash`, path = the render, `duration = hi − lo`, `source_in = hi − source_end()`, same speed, keep-pitch, fades, crop, transform, transitions), and the audio clips likewise (`Audio(0)` of the FLAC). `Player::set_project` applies it (`Player::set_reversed(ready)` re-applies when renders finish; `Player::project()` still returns the edited project, so the UI, export prefs and edits never see synthetic sources). Everything else — workers, scrub, cache, pre-roll, decoder policy, transitions (the handles are real footage inside the render), speed (Rubber Band / resampling), crop, export — is unchanged: a reversed clip *is* a forward clip.
  - **Not ready yet** (clip still `reverse` in the snapshot): video plays from the **proxy** when there is one (`Worker::playback_target`: an exact seek per frame, descending), else **holds the first picture**; the audio is silent (`playing_clips` skips reversed clips); no bitrate look-ahead, decoder measurement, catch-up landing or pre-roll for them. F3 says `reverse preparing (proxy | holding the first picture)`; the timeline label says "reversed · preparing", the properties panel shows queued / % / failed (Retry).
  - **Ready**: the worker opens the render with **software decode** (`initial_accel`: all-intra decodes ~900 fps in software against ~120 on the GPU), and decodes **forward over ≤ 6 frames instead of seeking** (`VideoDecoder::is_just_ahead`, `INTRA_STEP_FRAMES`): every frame is a keyframe so `can_decode_forward_to` never says yes, and a seek per frame flushes the frame-thread pipeline (36 ms/frame on a 1080p120 render instead of 0.3 ms). Export's `SourceFrames::frame` does the same (0.59× → 2.72× realtime).
  - **Scrubbing** reversed clips goes through the **proxy** when one is ready (`Worker::scrub_project_at`; each lane also gets the edited project, `VideoCmd::Project { play, edited }`): a random access into the render costs a whole intra frame decode (10–35 ms), the proxy's exact seek ~2 ms. The original replaces the proxy at rest, as for any clip.
- **Bug: audio kept playing forwards after reversing** (found in testing): `TimelineAudio` keeps one open reader per clip *id*, and only re-seeks it on a position mismatch. Reversing a clip that had already played swapped its source to the FLAC render, but the mixer went on reading the old decoder on the original file (and a prefetched reader could land the same way). Readers now remember their `(path, stream)` and are replaced when the clip's differs. Regression test `reversing_a_clip_that_already_played_reverses_its_audio` renders the forward clip through a `TimelineAudio`, swaps in the reversed project on the same mixer and checks the output is the time-reverse of the forward render (and that a fresh mixer, as export builds, agrees); it fails (worst error 0.90) without the fix. Linking itself was already right (`reverse_follows_links_unless_asked_for_one_clip`).
- **Export** renders whatever is missing first (`reverse::render_all`, `ExportProgress::reversing`, "Rendering reversed clips… N%" in the dialog), rewrites the project and runs the usual pipeline. So export plays the *same render* as the preview (one extra intra generation at QP 26: mean abs luma difference to the original 0.5–1.3 on the test clips) and a reversed clip needs no code of its own in `encode_video`/`render_audio`.
- **UI**: `Ctrl+R` (`toggle_reverse`, "Editing", remappable, in the cheat sheet), the **Reverse** checkbox under Keep pitch in the properties panel (with the render status line), "reversed" on the clip label, waveforms drawn in the playing direction.
- **Bench**: `void-bench reverse <clips…> --out DIR` writes `reverse.void` (one 20 s reversed clip), `reverse-cuts.void` (6 s shots from each file in turn, every other one reversed) and `reverse-mixed.void` (reversed shots at 50 %, 200 %, 150 % with the pitch following, a crop, a dissolve between two reversed shots, a trimmed and a split one); `void-bench reverse-prepare project.void` renders what a saved project needs into the app's cache (so a following `--bench-play` starts ready); `void-bench reverse-build <clips…> --seconds N` renders N s of each clip and reports time, size, frame count, decode speed and first/last frame error against the original.

**Results** (120 Hz display, 60 fps timeline, RX 9070 XT; renders prepared first; clips: CBR 80 = 1080p120 H.264 80 Mbit/s with 2 audio streams, HEVC 60, 1080p120 H.264 6 Mbit/s, dual-audio 199 Mbit/s):
| Render of 20 s (QP 26) | Time | Size | Decode HW / SW | First / last frame vs original (mean abs luma) |
|---|---|---|---|---|
| HEVC 1080p60 | 6.9 s (2.9×) | 53 Mbit/s, 24 GB/h | 141 / 1054 fps | 1.2 / 1.3 |
| H.264 1080p120 6 Mbit/s | 12.3 s (1.6×) | 84 Mbit/s, 38 GB/h | 202 / 1169 fps | 0.9 / 0.7 |
| H.264 1080p120 199 Mbit/s | 12.2 s (1.6×) | 106 Mbit/s, 48 GB/h | 168 / 1073 fps | 0.5 / 1.0 |
| CBR 80 1080p120 | ~15 s (4.0× for video + 2 audio) | ~180 Mbit/s, 81 GB/h | ~130 / ~870 fps | 1.3 / 1.2 |
(QP 22 was 262 Mbit/s for the CBR 80 clip, which made every random access too slow; QP 24 / 27 / 30 gave 213 / 161 / 115 Mbit/s.) Audio renders take 0.2 s per stream.
- Frame order and count are exact: 2400/2400 frames for the CBR 80 render, every unambiguous frame matches the expected source frame (shift 0 along the whole range, checked against ffmpeg's own decode), the exported file's frames 0, 1, 100, 101, 600, 601, 1198, 1199 match source frames 3599, 3597, 3399, 3397, 2399, 2397, 1203, 1201 (the expected `3600 − 2n − 1`).
- Playback (`--bench-play`, renders ready): `reverse.void` 15 s, `reverse-cuts.void` 55 s (10 shots, 5 reversed, three sources, cuts into the 331 Mbit/s dual-audio render), `reverse-mixed.void` 34 s (50 / 200 / 150 % reversed, crop, dissolve, split): **LATE 0, skipped 0, catch-ups 0, underruns 0, A/V offset −1…−5 ms**, queue min 31–33 in every second of the per-second logs of `reverse-cuts` and `reverse-mixed` (the 0 in the summary is the first and last partial second), decode max 2.4 / 50 / 29 ms, UI frames over 20 ms: 0. Forward-only control clips unchanged: CBR 80 and HEVC 60 LATE 0, decode max 13.3 / 10.0 ms, queue min 33; scrub 67 / 117 ms both ways.
- Before the intra-step fix the same `reverse.void` run had **LATE 71, 391 of 840 frames presented** (a seek per frame, 36 ms each).
- Scrub (`--bench-scrub 8`, `reverse.void`): **33 / 100 ms behind the playhead forward and backward** (through the proxy), 0 UI frames over 20 ms; scrubbing the render directly was 183 / 850 ms. The original appears 417 ms after the drag stops.
- Not ready yet (empty cache, `--bench-play 25 --bench-log`): the clip plays from its proxy at 60 shown/s, LATE 0, until the render lands after 17 s (the 20 s clip plus two audio streams, built at `nice 15` while playing), then switches to it (one 70 ms decoder open); the sound starts then. UI frames over 20 ms: 3 (max 20.7 ms) during that run, while the encoder runs.
- Export (`export-project`): `reverse.void` 20 s, **2.72× realtime**, 1200/1200 frames (VAAPI H.264, forward clips 2.4–2.7×); `reverse-mixed.void` (37 s, 16 reversed clips) with an empty cache, renders made first: 2220/2220 frames, 33 s for the video phase (1.11× realtime).
- Tests: core `reversed_clips_walk_their_range_downwards`, `reversed_split_keeps_the_halves_in_playing_order`, `reversed_trims_move_the_window_the_right_way_round`, `reversed_head_has_the_files_end_as_its_room`, `reversed_clips_extend_up_at_the_head_and_down_at_the_tail`, `version_9_file_migrates`, `reversed_clips_round_trip_with_every_other_edit`; `reverse::tests` (needs follow the used range, whole frames inside the file, transitions ask for handles, rewrite maps a covering render and leaves unready audio reversed, splits and trims reuse a render, sizes); `crates/engine/tests/reverse.rs` (the render holds exactly the used frames in reverse and the native and rewritten clips show the same frames at every timeline frame; ranges across segments at a time-base tie; transition handles inside the render for every sub-lane; reversed audio at 1× and at 2× resampled equals the source ramp played backwards, chunk-size independent, silent until ready). Skipped without `ffmpeg`.
- **Not done:** reverse for text clips (nothing to reverse) and stills (skipped); a reversed render for a range being edited while it builds is thrown away and rebuilt (a 20 s range takes ~15 s); renders are per clip range, not merged when ranges overlap; keeping the render's decoder on hardware for scrubbing without a proxy (scrubbing a reversed clip whose source has no proxy yet decodes the render at 10–35 ms per frame).

## Text to speech (phase-7-tts)
- **Contained in `app::tts`** (engine, compositor and file format untouched; old projects load as before). Runs the `espeak-ng` CLI only: offline, no models, no SSML. Optional dependency: if `espeak-ng --version` fails the dialog says so with the install hint (`pacman -S espeak-ng` / `apt install espeak-ng`).
- **UI:** `Action::TextToSpeech` (`text_to_speech`, "Editing", default **Shift+T**, remappable, in the F1 cheat sheet) and a **Speech** button in the media panel open a modal: text, voice dropdown (parsed from `espeak-ng --voices`, `-v` takes the language code), speed (`-s`, 80–450 wpm), pitch (`-p`, 0–99), **Preview** (espeak-ng plays it itself; Stop / closing kills it) and **Add**.
- **Add:** text goes through stdin (`--stdin`, so it can't be read as an option), `-w` writes `<project folder>/media/speech-<first words>[-N].wav` (`media_dir`, `unique_name`; an unsaved project uses `~/.local/share/void-editor/tts/`). Rendering is on a thread; the result goes through `EditorApp::add_speech`: `probe_source` → one `edit("Text to speech")` that adds the source and calls `place_source_at(.., playhead, 0)` (first free audio track), then `register_media` (waveform). After that it is an ordinary file, so volume, fades, trims, speed, relink and export need nothing special. Undo removes clip and media entry (the WAV stays on disk).
- **Tests** (`tts::tests`): voice table parsing, argument clamping and stdin use, media folder, unique safe names, text validation, a real render probed back as one mono audio stream with slower speech longer (skipped without espeak-ng), placement on an audio track only and the next free track for overlap.
- **Not done:** SSML, Piper or other engines, saving the dialog's voice/speed/pitch, editing an existing speech clip's text.

## Phases
0. Scaffold + FFmpeg/VAAPI spike + bench ✅
1. Decode → GPU → window, smooth playback with audio sync, deeper benchmarks (proxy candidates) ✅
2. Timeline widget + scrubbing (cache, latest-wins requests), theme ✅
3. Split/trim/ripple, move, snapping, undo/redo, keymap + cheat sheet ✅
4. Background proxies, transparent switching ✅
5. Audio: multi-stream import, mixer, waveforms, meter, audio scrubbing ✅
6. Export (VAAPI H.264/HEVC, background job) ✅; redesign (Simple/Advanced dialog, audio-only, size estimate, File menu; PR D, in review)
7. Overlays and transforms ✅ (A2); speed ✅ (B1); text ✅ (B2); zoom lane ✅ (B3); blur and chroma key ✅ (C part 1); crop ✅; transitions ✅; edge fades (phase-7-edge-fades, in review); reverse (phase-7-reverse, in review); text to speech (phase-7-tts, in review); black box blur (phase-7-blackbox, in review); bleep (phase-7-bleep, in review)
8. Project save/load, autosave, crash recovery, relink ✅
9. Polish, theme, Windows port (D3D11VA, AMF)

## Open items
- Need an OBS test clip with 2+ audio tracks (current clips have one stream each).

## Code style
- Keep the code clean and documented (it may be open-sourced). Use small modules and doc comments on public items.
- Prefer MIT/Apache/BSD/zlib Rust deps (all GPL-compatible).
