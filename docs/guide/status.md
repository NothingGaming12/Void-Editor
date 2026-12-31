# Status

Void Editor is at **1.3.0** (2026-12-31), after 1.2.2 (2026-12-28), 1.2.1 (2026-12-24), 1.2.0 (2026-12-23), 1.1.0 (2026-12-22), 1.0.2 and 1.0.1 (both 2026-12-18) and the first stable release, 1.0.0 (2026-12-16). Everything below is in `main` and works on Linux and Windows unless a line says otherwise. Downloads (Windows installer, Windows portable zip, Linux AppImage) are on the [latest release](https://github.com/NothingGaming12/Void-Editor/releases/latest) page ([Linux](install-linux.md), [Windows](install-windows.md)); you can also [build from source](building.md).

## Done

| Area | What works |
|---|---|
| Playback | GPU rendering, audio as the master clock, frame-accurate seeking, 60 and 120 fps sources with no late frames, also with two 1080p60 layers, uneven frame rates (screen and phone recordings) and rotated 4K60; automatic background proxies for scrubbing, the original at rest and in playback whenever it keeps up ([Playback](playback.md)) |
| Hardware decoding | Linux: VAAPI for H.264, HEVC (8- and 10-bit) and AV1. Windows: D3D11VA (AMD, NVIDIA, Intel) for H.264, HEVC, AV1 and VP9. Detected at start-up per codec, with a clean switch to software per file; GPU frames are identical to software decoding. The performance overlay (F3) names the decoder that really runs, such as `VAAPI av1` ([Hardware](hardware.md)) |
| Hardware encoding | Linux: VAAPI H.264, HEVC and AV1. Windows: AMD AMF H.264, HEVC and AV1. Software (x264, x265, SVT-AV1) as the fallback everywhere. NVIDIA hardware decoding and encoding (NVDEC/NVENC) is still marked experimental. It has been reported working by testers on Windows 11 with an RTX 2050 and an RTX 5060 Ti. Linux with NVIDIA and other cards are still untested; bug reports are welcome. |
| Timeline and editing | Multi-track timeline, split, trim, ripple, moves that never overwrite, linked audio that stays in sync through reverse, split, speed and trims, adjustable track height, markers and YouTube chapters, freeze frame, undo history window, remappable shortcuts with presets for other editors ([Editing](editing.md)) |
| Speed and reverse | Per-clip speed with keep-pitch audio, speed ramps from presets, and reversed clips (rendered once in the background, then they play and scrub like any clip) |
| Overlays and text | Layers, text with In, Out and Emphasis animations, shapes and callouts, crop, chroma key ([Overlays](overlays-and-text.md)) |
| Auto captions | Offline whisper.cpp on the GPU (Vulkan) or the processor, with live progress (seconds transcribed and words found), Cancel, caption styles with word-by-word highlight, words shown as they are spoken, and animations; silence is skipped before transcription, so pauses get no invented words and a new sentence after a pause starts its own caption; your own list of words and corrections; captions stay put under zooms ([Captions](overlays-and-text.md)) |
| Effects | Zoom blocks and camera follow, blur, shake, transitions (dissolves, wipes, pushes, slides, zooms, spin, flash, glitch) and fades, colour correction and `.cube` LUTs, a stack of clip effects (blur, sharpen, film grain, chromatic aberration, vignette, glow), fit with a blurred background; no keyframes anywhere ([Effects](effects.md)) |
| Audio | Mixer with mute and solo, waveforms, sound-effects browser with your own sounds, shared sounds and themes in the Online tab (the community site is not running yet), music ducking, remove silence, bleep, text to speech ([Audio](audio.md)) |
| Export | centred dialog with Basic rows and an Advanced section, percentage and time-left progress, background render queue, a second 9:16 / 16:9 version in one click, fit under a size limit, frame to PNG; always from the originals, decode-checked before it is accepted ([Export](export.md)) |
| Projects | `.void` project files, autosave, crash recovery, version history, project templates, relinking of moved media ([Projects](projects.md)) |
| Interface | Preferences window, built-in and custom themes with import and export ([Themes](themes.md)), any accent colour, three experimental looks (Liquid Glass, Frutiger Aero, Cozy Pixel; Liquid Glass: Not affiliated with or endorsed by Apple.), text in any script your system has fonts for, welcome tour, custom title bar with the menus in it (or the system's, for tiling window managers: Preferences > Appearance > Title bar), light on animation with a Reduce animations switch |
| Privacy | The daily update check is the only automatic network request, and you can turn it off; Discord presence (a local connection, on by default) shows only that Void Editor is open and for how long; local statistics never leave your computer; bug and crash reports are built on your computer and never sent by the program ([Privacy](privacy.md)) |
| Updates | One-click update (from 1.2.0 on) for the AppImage and the Windows installer, checked against the release's checksums; other installs show how to update ([Updating](updating.md)) |
| Packages | AppImage (portable, glibc 2.28 and newer), AUR packaging for `void-editor` and `void-editor-git` (in the repository, not on the AUR yet), Windows installer (per user, no administrator rights, `.void` files open with a double click) and portable zip |

## Not yet

- AUR: the packages are in the repository and will be published when possible; AUR registration is currently closed.
- winget and Scoop: not available yet; they come later.
- The Windows files are not code-signed, so SmartScreen warns about an unknown publisher.
- Windows 10 has not been tested on a real machine.
- Windows: proxies and reversed clips decode and encode on the processor; exports use the GPU.
- Pictures with non-square pixels (old camcorder and DVD footage) look squeezed, and rotation by anything but quarter turns is ignored.
- NVIDIA hardware decoding and encoding (NVDEC/NVENC) is still marked experimental. It has been reported working by testers on Windows 11 with an RTX 2050 and an RTX 5060 Ti. Linux with NVIDIA and other cards are still untested; bug reports are welcome.
- macOS is not supported.

The development history, phase by phase, is in [docs/history/](../history/README.md).
