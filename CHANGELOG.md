# Changelog

Notable changes to Void Editor.

## 1.0.0 (unreleased)

First stable release. Changes since 1.0.0-rc.1:

- **Captions follow the speech.** A sentence that starts after a pause now starts a new caption, instead of its first word hanging at the end of the caption before (#83).
- **Captions no longer make up words over silence.** Long quiet stretches used to fill with repeated or invented words; auto captions now only listen to the parts of the track where someone speaks, and drop the loops whisper sometimes writes anyway (#84).
- **Much faster captions.** Because silence is skipped, a long recording with a lot of quiet transcribes about 2.5 times faster, on the GPU and on the processor (#84).
- **No unsaved dot after opening.** A project opened through a relative path, a symlink or another spelling of its folder no longer shows unsaved changes before you edit anything (#80).
- **Windows:** closing the editor and exporting are hardened against a rare crash at exit (#80).
- **Release page:** the source code of every bundled library is now on each release page, in one `third-party-sources` archive next to the downloads, with a manifest listing each library's version, licence, origin and checksum; the Windows source offer points to it (#81).

## 1.0.0-rc.1 (2026-12-16)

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
