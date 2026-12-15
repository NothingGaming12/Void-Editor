# Void Editor

A native video editor for Linux and Windows, written in Rust. Its main goal is smooth scrubbing and playback; a small, uncluttered UI comes second.

Void Editor is a personal tool for editing YouTube videos: long OBS recordings (1–2 h) with overlays and sound effects, plus vertical Shorts. It uses the GPU for decoding (VAAPI on Linux, D3D11VA on Windows), encoding and rendering (wgpu), and draws its own timeline. There is no Electron and no web view.

![Void Editor with a short project: captions on V2 over the footage on V1, a zoom block and chapter markers above the tracks, and the narration's waveform on A2](../screenshot.png)

New to it? Start with [Getting started](getting-started.md).
