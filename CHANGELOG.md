# Changelog

Notable changes to Void Editor.

## 1.0.0-rc.1 (unreleased)

First release candidate.

- **Playback and scrubbing:** VAAPI hardware decoding, audio-clocked sync, a frame cache and automatic background proxies; experimental NVIDIA support.
- **Editing:** multi-track timeline, split / trim / ripple, transitions, constant speed, speed ramps, reverse, freeze frame, markers with YouTube chapters, undo history, keyboard presets and a full remappable keymap.
- **Picture:** overlays with move, scale and crop, text with animations, shapes and callouts, chroma key, colour correction and `.cube` LUTs, vignette, glow, shake, blur and mosaic, zoom with camera follow, blurred-background fit. No keyframes anywhere.
- **Audio:** mixer with volume, mute, solo and fades, waveforms, sound-effects browser, silence removal, bleep, text to speech.
- **Captions:** offline auto captions with whisper.cpp and caption styles with word highlighting.
- **Export:** H.264, HEVC and AV1 (hardware or software), audio only, render queue, 16:9 and 9:16 together, fit under a size limit.
- **Projects:** readable `.void` files, autosave, crash recovery and media relinking.
- **App:** preferences window, welcome tour, local bug reports, an optional daily update check and no telemetry.
- **Platforms:** Linux (AppImage and AUR packaging). Windows builds and runs with D3D11VA decoding and AMD AMF export encoding, with a per-user installer and a portable zip (port in progress).
