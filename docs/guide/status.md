# Status

Early development. It plays, scrubs, cuts and exports footage, and saves projects with autosave and crash recovery.

| Phase | | |
|---|---|---|
| 0 | Workspace, FFmpeg/VAAPI decode, benchmarks | done |
| 1 | GPU playback window, audio-clocked A/V sync, correct colour | done |
| 2 | Timeline, scrubbing with frame cache, theme, thumbnails | done |
| 3 | Split, trim, ripple, move, undo/redo, remappable keymap | done |
| 4 | Background proxies with transparent switching | done |
| 5 | Audio: multi-track mixing, per-track/clip volume, waveforms, meter | done |
| 6 | Export (GPU H.264/HEVC); redesigned dialog with Simple/Advanced, audio-only export and a File menu | done (redesign in review) |
| 7 | Overlays and transforms, clip speed, text, zoom lane, blur and chroma key, crop, transitions, fades from and to black; reverse, text to speech, black box blur, bleep, auto captions (in review) | done (text to speech, black box, bleep, captions in review) |
| 8 | Project save/load, autosave, crash recovery, relink | done (in review) |
| 7+ | Small tools: markers and YouTube chapters, freeze frame, frame to PNG, undo history window | in review |
| 7+ | Sound-effects browser (Sounds tab), audio controls first in the properties panel | in review |
| 7+ | Remove silence (analyse audio, preview the cuts on the timeline, ripple them out) | in review |
| 7+ | Text animation presets (In and Out), caption styles with word-by-word highlight (Shorts pop, Karaoke), saved styles | in review |
| 7+ | Vignette and glow per clip, impact shake blocks on a shake lane; scroll bars no longer cover the panels | in review |
| 7+ | Speed ramps from presets (slow-mo dip, speed-up, ease in / out, hit-slow) with a curve preview | in review |
| 7+ | Per-clip colour correction (exposure, contrast, saturation, vibrance, temperature, tint, highlights, shadows), `.cube` 3D LUTs, copy / paste color and a before / after toggle | in review |
| 7+ | Camera follow: zoom blocks whose focus moves, recorded live with the mouse (at 100, 50 or 25 % speed) or as a start-to-end glide, with smoothing, nudge and movement scale; no keyframes | in review |
| 7+ | Fit with blurred background: a clip fitted inside the frame over a blurred, enlarged copy of itself (a 16:9 clip in a 9:16 project), per clip, and as the bars of a Shorts "fit" export and of the dual-export vertical version | in review |
| 6+ | Render queue (background exports that survive edits and restarts) and a second 9:16 / 16:9 export in one click | in review |
| 9 | Preferences window (Ctrl+,): every setting in one searchable window with sections, Reset per setting and Reset all, cache sizes and Clear buttons, accent colour, interface scale, text size, compact mode, About | in review |
| 9 | Smart guides on the preview (snap to centre, edges, safe margin, thirds and other layers) and keyboard presets (Premiere, Resolve, Kdenlive, Shotcut, CapCut, Final Cut style) with a first-run chooser | in review |
| 7+ | Shapes and callouts: rectangle, rounded rectangle, ellipse, line, arrow and a spotlight highlight box drawn over the video, with fill, outline, shadow, In/Out animations (fade, pop, slide, wipe draw) and saved styles; edited directly on the preview | in review |
| 6+ | Fit under a size limit: Discord 10 MB, 25 MB, 50 MB, 500 MB or a custom size; the export picks its bitrate, audio bitrate, frame rate and resolution to fit, checks the real file and re-encodes smaller if needed | in review |
| 9 | Hardware backends: one layer for VAAPI, NVIDIA (experimental: NVDEC decode, NVENC encode) and software, detected at start-up and cached, with Auto / VAAPI / NVIDIA / Software choices for decoding and encoding, fallbacks, and AV1 export | in review |
| 9 | First-run welcome tour, daily update check (opt-out), Help > Report a bug and local crash reports; nothing is ever sent automatically except the update check (see [Privacy](privacy.md)) | in review |
| 9 | Polish: UI redesign (new fonts, icons, menus, tool bar, status bar, restyled panels, timeline and dialogs), then a second round (crisp text and pixel-aligned icons, multi-block editing in the zoom and blur lanes, longer bleeps, make tools in the tool bar, Export dialog sizing); Windows port | UI rounds in review; Windows port planned |
| 9 | Windows hardware decoding: D3D11VA (any GPU vendor) for H.264, HEVC (8- and 10-bit), AV1 and VP9, detected per codec, with software fallback per file; frames identical to software decoding ([hardware notes](hardware.md#windows-d3d11va-decoding)) | in review |
| 9 | Windows hardware encoding: exports through AMD AMF in H.264, HEVC and AV1, with software fallback ([hardware notes](hardware.md#windows-amd-amf-encoding)) | in review |
| 9 | Linux packaging: AppImage (`scripts/build-appimage.sh`) and AUR packages `void-editor` and `void-editor-git` ([install](install-linux.md)) | in review |
| 9 | Windows installer: per user, no administrator rights, `.void` files open with a double click, upgrades in place, and an uninstaller that keeps your data unless told otherwise ([install](install-windows.md)) | in review |
