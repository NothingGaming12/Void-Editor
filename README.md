# Void Editor

A native video editor for Linux, written in Rust. Its main goal is smooth scrubbing and playback; a small, uncluttered UI comes second.

Void Editor is a personal tool for editing YouTube videos: long OBS recordings (1–2 h) with overlays and sound effects, plus vertical Shorts. It uses the GPU for decoding (VAAPI) and rendering (wgpu), and draws its own timeline. There is no Electron and no web view.

![Void Editor](docs/screenshot.png)

<!-- More screenshots: add them to docs/ and link them here. -->

## Status

Early development. It already plays, scrubs and cuts footage, but can't export yet.

| Phase | | |
|---|---|---|
| 0 | Workspace, FFmpeg/VAAPI decode, benchmarks | done |
| 1 | GPU playback window, audio-clocked A/V sync, correct colour | done |
| 2 | Timeline, scrubbing with frame cache, theme, thumbnails | done |
| 3 | Split, trim, ripple, move, undo/redo, remappable keymap | done |
| 4 | Background proxies with transparent switching | done (in review) |
| 5 | Audio: multi-track mixing, per-track/clip volume, waveforms, meter | planned |
| 6 | Export (GPU H.264/HEVC), presets for YouTube and Shorts | planned |
| 7 | Overlays, text, zooms, transitions, blur, chroma key, crop, speed | planned |
| 8 | Project save/load, autosave | planned |
| 9 | Polish, Windows port | planned |

## Features (today)

- **Playback.** Hardware-decoded (VAAPI), with audio as the master clock and frame-accurate seeking. 60 and 120 fps sources play without late frames, even under full CPU load.
- **Adaptive decoding.** If the hardware decoder can't keep up with a very high bitrate source, playback switches that source to software decoding automatically.
- **Proxies.** Generated automatically in the background as 960 px all-intra H.264 (VAAPI), with the heaviest sources first. Playback and scrubbing switch to a proxy as soon as it's ready. When you stop on a frame, the full-quality original replaces the proxy frame. Export always uses originals. Press **P** to toggle proxies.
- **Scrubbing.** Latest-wins seeking with a frame cache, keyframe-aware decode-or-seek decisions, and preview frames during fast drags. With proxies the picture stays about one UI frame behind the mouse, whatever the source codec or bitrate.
- **Timeline.**
  - Multiple video and audio tracks, with filmstrip thumbnails, zoom and pan, and snapping to clip edges and the playhead.
  - Each audio stream of a source file (e.g. OBS game and mic tracks) gets its own audio track, linked to the video.
- **Editing.**
  - Split at the playhead, trim, and ripple trim (including Q/W to the playhead).
  - Delete and ripple delete, which keeps overlays in sync across tracks.
  - Drag clips between tracks, multi-select, and undo/redo.
- **Colour.** Correct BT.601/709/2020 matrices, limited/full range and chroma siting. A regression test checks pixel values against FFmpeg.
- **Configuration.** Data-driven theme and fully remappable keyboard shortcuts.

## Building (Arch / Artix)

System packages:

```sh
sudo pacman -S --needed rust clang pkgconf ffmpeg libva mesa vulkan-radeon alsa-lib
```

- `ffmpeg` provides the libraries Void Editor links against. FFmpeg 9 is tested, and the build uses the system FFmpeg.
- `clang` is needed by bindgen to generate the FFmpeg bindings.
- `libva` and `mesa` provide VAAPI decoding (AMD/Intel). Use `libva-mesa-driver` or your distro's equivalent if VAAPI isn't available.
- `vulkan-radeon` is the Vulkan driver for AMD. Use `vulkan-intel` or the NVIDIA driver on other GPUs.
- `alsa-lib` is for audio output. PipeWire users should also have `pipewire-alsa`.

Proxy generation also uses the `ffmpeg` command-line tool, from the same `ffmpeg` package.

Build and run:

```sh
cargo build --release
cargo run --release -- path/to/video.mp4 [more files...]
```

Files given on the command line are imported and appended to the timeline. You can also start without arguments and drop files onto the window, or press Ctrl+I.

Options: `--fps N` sets the timeline frame rate (default 60). `--sw` forces software decoding.

## Usage

- **Media list (left):** imported files. Drag one onto the timeline, or double-click it to append.
- **Timeline (bottom):**
  - Drag on the ruler or empty space to scrub. Drag clips to move them, and drag clip edges to trim. Hold Ctrl while trimming for a ripple trim; hold Alt to move a clip without its linked audio.
  - Wheel pans, Ctrl+wheel zooms, Shift+wheel scrolls tracks.
- **Properties (right):** details of the selected clip.

Common shortcuts. **Press F1 (or `?`) in the app for the full list.**

| Key | Action |
|---|---|
| Space | Play / pause |
| ← / → | Previous / next frame (Shift: 1 second) |
| ↑ / ↓ | Previous / next edit point |
| S | Split at playhead |
| Q / W | Ripple-trim clip start / end to playhead |
| Delete / Shift+Delete | Delete (leave gap) / ripple delete |
| Ctrl+Z / Ctrl+Shift+Z | Undo / redo |
| N | Toggle snapping |
| = / - / \ | Zoom in / out / fit timeline |
| Ctrl+I | Import |
| F3 | Performance overlay |

## Configuration

| File | Purpose |
|---|---|
| `~/.config/void-editor/theme.toml` | Colours. The built-in default is [`crates/app/assets/theme.toml`](crates/app/assets/theme.toml); copy it and change any palette entry or role. Missing keys fall back to the default. |
| `~/.cache/void-editor/proxies/` | Proxy cache (~4–13 GB per hour of footage, depending on frame rate and content). Safe to delete. Right-click a media item to rebuild or delete its proxy. |
| `~/.config/void-editor/keymap.toml` | Shortcuts, as `[bindings]` entries such as `split = ["S", "Ctrl+K"]`. Action ids are listed in [`crates/app/src/keymap.rs`](crates/app/src/keymap.rs). |

Press **F5** to reload both without restarting.

## Hardware notes

Developed and benchmarked on an AMD Ryzen 7 5800X with a Radeon RX 9070 XT (Mesa radeonsi/RADV, VAAPI H.264/HEVC/AV1) under Hyprland/Wayland, with 1080p60 and 1080p120 OBS recordings.

- **Decoding.** Hardware decoders have a fixed bitstream throughput, about 170–210 Mbit/s for H.264 on this GPU. Above that, Void Editor falls back to software decoding.
- **High-bitrate HEVC.** At 1080p120 above ~150 Mbit/s it can't be decoded in real time by either decoder. Such sources are flagged "heavy" in the media list and get their proxy first; with the proxy they play and scrub smoothly.
- **Recording settings.** For editing originals directly, record at 50–100 Mbit/s (H.264) or 40–80 Mbit/s (HEVC).

Other GPUs should work through wgpu (Vulkan) and VAAPI, but haven't been tested. Windows support is planned.

## Development

See [CONTRIBUTING.md](CONTRIBUTING.md) for building, tests, lints and the branch/PR workflow. [CLAUDE.md](CLAUDE.md) records architecture decisions and benchmark results.

## License

[GPL-3.0-or-later](LICENSE).
