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
- Effects for v1: blur and chroma key only.
- Zoom: no keyframes. Zooms live on a **zoom lane** above V1 as blocks with amount, ease in/out and a focus rect. Create one by selecting a range and pressing `Z`, or by holding `Z` and dragging a rectangle on the preview (3 s default). Drag the edges to resize.
- Export: 1080p60 YouTube and 1080×1920 Shorts, up to 120 fps. Encode on the GPU (VAAPI now, AMF on Windows later), H.264 and HEVC. Export runs in the background and never freezes the UI.
- UI: dark and minimal, with four panels: preview, timeline, a small context-sensitive properties panel and a media list. Theming is data-driven from the "nothing" palette (Catppuccin Mocha layout, mauve accent `#c186f9`). **Ask the owner for the palette hex values** when theming work starts.
- Keyboard-heavy but mouse-friendly. Keybinds are consistent, remappable via `~/.config/void-editor/keymap.toml`, and listed on an in-app cheat sheet generated from the action registry.
- Projects: RON `.void` files with autosave and full undo/redo.
- Nice-to-have after v1: local Whisper captions, silence removal.
- Process: build in phases, each ending in something runnable. Give short, direct updates. Ask before assuming anything important.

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
- `core` (`void-core`): model, time, edit ops, undo, RON I/O. **No media/GPU/GUI deps.**
- `media` (`void-media`): FFmpeg probe/decode/encode. `HwAccel` enum isolates platform backends (`Vaapi` on Linux; `D3d11va` later).
- `render` (`void-render`): wgpu YUV (NV12/planar) → RGB into an offscreen sRGB texture. Grows into the compositor.
- `audio` (`void-audio`): cpal output, sample queue, and the master clock (`heard_seconds`, interpolated between device callbacks).
- `engine` (`void-engine`): `Player` with video and audio decode threads, generation-tagged latest-wins seeks, and frame scheduling against the audio clock.
- `app` (`void-editor`): the eframe window, with preview, scrub bar, stats overlay (F3) and in-app benchmarks.
- `bench` (`void-bench`): decode/seek benchmarks on real footage.
- Planned: frame cache, proxy manager, timeline scheduler (engine); mixer and waveforms (audio); compositor layers (render).

## Build / run
Arch/Artix deps: `rust ffmpeg libva mesa clang` (bindgen needs clang).
```
cargo build --release
cargo test
cargo run --release -p void-bench -- probe testclips/*
cargo run --release -p void-bench -- all testclips/* --seconds 30 --count 60
cargo run --release -- "testclips/testclip 60fps hevc.mp4"            # player (or drag a file in)
cargo run --release -- <file> --bench-play 15                         # real-window playback bench
cargo run --release -- <file> --bench-scrub 8                         # real-window scrub bench
```
Player keys: Space play/pause, ←/→ step one frame, Shift+←/→ step 1 s, Home/End, F3 stats, R reset stats. `--sw` forces software decode.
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

**Proxy format decision:** H.264 all-intra 960×540 at qp ~30, VAAPI encode and decode, source fps, no audio:
`ffmpeg -vaapi_device /dev/dri/renderD128 -hwaccel vaapi -hwaccel_output_format vaapi -i IN -vf scale_vaapi=960:540 -c:v h264_vaapi -g 1 -qp 30 -an OUT.mp4`

### Lessons learned
- The audio device clock advances in callback-sized steps (10–20 ms). Interpolate it with wall time, or video frames come due in pairs and get skipped.
- Hold the clock on play/seek until the first frame of the new generation is decoded. Otherwise playback starts with late frames.
- While scrubbing, every UI frame issues a seek. Show any frame *newer than the one on screen*, not only the exact current target, or nothing ever displays mid-drag.
- edition 2024 reserves `gen`, so name it `generation`.
- One HEVC play run showed a stalled clock (356/900 frames presented, 0 late) and it did not reproduce in later runs. The audio callback now logs gaps over 100 ms; watch for `audio callback gap` warnings.

## Phases
0. Scaffold + FFmpeg/VAAPI spike + bench ✅
1. Decode → GPU → window, smooth playback with audio sync, deeper benchmarks (proxy candidates) ✅
2. Timeline widget + scrubbing (cache, latest-wins requests)
3. Split/trim/ripple, snapping, keymap + cheat sheet
4. Background proxies, transparent switching
5. Audio: multi-stream import, mixer, waveforms, meter
6. Export (VAAPI H.264/HEVC, presets, background job)
7. Overlays, text, zoom lane, transitions, blur, chroma key, crop, speed
8. Project save/load, autosave, undo/redo UX
9. Polish, theme, Windows port (D3D11VA, AMF)

## Open items
- Need an OBS test clip with 2+ audio tracks (current clips have one stream each).
- Need the "nothing" palette hex values.

## Code style
- Keep the code clean and documented (it may be open-sourced). Use small modules and doc comments on public items.
- Prefer MIT/Apache/BSD/zlib Rust deps (all GPL-compatible).
