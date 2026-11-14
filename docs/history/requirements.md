# Requirements (from the owner)

The original requirements section of CLAUDE.md, verbatim. The lean CLAUDE.md keeps a short version.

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
- Keyboard-heavy but mouse-friendly. Keybinds are consistent, remappable via `~/.config/void-editor/keymap.toml` or in place in the in-app shortcuts window (searchable, generated from the action registry).
- Projects: RON `.void` files with autosave and full undo/redo.
- Nice-to-have after v1: local Whisper captions, silence removal.
- Process: build in phases, each ending in something runnable. Give short, direct updates. Ask before assuming anything important.
