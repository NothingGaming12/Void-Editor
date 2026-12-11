# Void Editor

A native video editor for Linux, written in Rust. Its main goal is smooth scrubbing and playback; a small, uncluttered UI comes second.

Void Editor is a personal tool for editing YouTube videos: long OBS recordings (1–2 h) with overlays and sound effects, plus vertical Shorts. It uses the GPU for decoding (VAAPI) and rendering (wgpu), and draws its own timeline. There is no Electron and no web view.

![Void Editor](../screenshot.png)

![Captions dialog](../screenshot-captions.png)

![Keyboard shortcuts](../screenshot-shortcuts.png)
