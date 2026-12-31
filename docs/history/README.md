# History and design notes

Per-phase and per-feature design notes, decisions, gotchas and benchmark results, moved out of `CLAUDE.md` so that file stays small. The text is verbatim from `CLAUDE.md` at 6182313 (nothing was deleted); search these files with `grep -rn` when you touch an area. Where a note and the code disagree, the code wins; fix the note.

| File | Read it when you touch |
|---|---|
| [requirements.md](requirements.md) | the owner's original requirements list |
| [phases.md](phases.md) | the phase list (stale "in review" labels) and the old open items |
| [architecture-and-keys.md](architecture-and-keys.md) | the original architecture table, full crate/module map, build commands, supported FFmpeg versions (the 9.1 move), every default key and timeline mouse gesture, the `EditorApp` field groups and action handlers (R9), the timeline module split (R7), moves that clamp instead of snapping back (fix-move-clamp) |
| [benchmarks-early.md](benchmarks-early.md) | Phase 0-2 numbers, the VAAPI bitrate ceiling, the adaptive decoder policy, catch-up |
| [color-pipeline.md](color-pipeline.md) | anything about YUV to RGB, tags, output formats ("too dark" bug) |
| [timeline-and-playback.md](timeline-and-playback.md) | the video worker, scrub logic, frame cache, edit ops, links, ripple, undo, cut-heavy playback, pre-roll, the drag release-frame flash; files with one tick per frame, track height |
| [proxies.md](proxies.md) | proxy format, generation, cache keys, playback source policy |
| [audio.md](audio.md) | mixer, waveforms, meter, bleep, text to speech, sound browser, silence removal |
| [export.md](export.md) | export pipeline, dialog, encoders, render queue, dual export, size limit fitting, the `export/` module split (R8), the 1.1 Basic / Advanced dialog with glow and percentage progress |
| [projects-and-media.md](projects-and-media.md) | the `.void` format and migrations, autosave, relink, media types, stills, onboarding, update check and pop-up, Discord presence, local statistics, reports, load robustness, runtime safety (worker panics, cache limits and in-use files, locks between windows, the lock-test fork guard), undo snapshots sharing structure (R10), opening a project no longer marking it unsaved (W7) |
| [layers-and-crop.md](layers-and-crop.md) | multi-track compositing, transforms, tracks, crop |
| [speed-and-reverse.md](speed-and-reverse.md) | clip speed, speed ramps, reversed clips |
| [text-and-captions.md](text-and-captions.md) | text clips, rasterizer, whisper captions, text animations, caption styles, the text raster-size rule and effect on/off rules, caption timing (speech fitting, fragments, gaps) and stacked text, live caption progress (words and seconds), words after a pause and DTW alignment timing (captions-fix-2), words made up over silence: voice gating and the loop filter (captions-silence), the "10 ms overlap" that was display rounding, audio ending before the video and audio track names (fix-captions-short-audio) |
| [effects.md](effects.md) | zoom lane, camera follow, blur and black box, chroma key, vignette/glow/shake, colour grading and LUTs, blurred background fill, shapes, the shared block code (`Block` trait, R6) |
| [creative-batch.md](creative-batch.md) | 1.1: the clip effect stack (`void_core::fx`, `FxRenderer`), the later vignette / glow / colour options, the `EXTRAS` pipelines, transitions that combine whole pictures (`PairRenderer`), open enums, text emphasis, glitch and word reveal, format v21 |
| [batch-1.2.md](batch-1.2.md) | 1.2: the updater (`app::update::{install, source, restart, journal}`, the installer's `/UPDATE=1`), My sounds, playhead at the exact end, captions outside zoom, keyframe seeks, version history, caption words, templates, music ducking |
| [fixes-1.3.md](fixes-1.3.md) | the selection box of stacked captions, system font fallback (CJK, emoji), `void-bench` on short clips, the AMD driver thread that keeps a core busy at idle |
| [bug-hunt-1.3.md](bug-hunt-1.3.md) | after 1.2.2: turned phone videos and photos, streams that start apart, linked clips in edits, undo ids, autosave failures, unreadable settings, the MKV export check, random edit tests |
| [community.md](community.md) | the community site (`community/`) and the editor's Online tab: design, limits, security decisions, what is untested |
| [transitions.md](transitions.md) | cut transitions, the A/B resolver, edge fades |
| [small-tools.md](small-tools.md) | markers, freeze frame, frame to PNG, undo history window |
| [hardware-backends.md](hardware-backends.md) | VAAPI / NVIDIA / D3D11VA / AMF / software layer, detection, fallbacks, AV1 on VAAPI |
| [ui.md](ui.md) | theme, style, widgets, icons, shortcuts window, keyboard presets, guides, Preferences, UI fix rounds, design system foundation (tokens, motion, icon system; the dropped glass direction), the properties Effects grid and panel minimum, the timeline restyle (clip recipe, timeline motion, `tl-*` screenshot targets), the custom title bar (window operations, edge resize, Hyprland's tiled-is-maximised, window memory), the motion pass, the close button centring, captions GPU choice and save file types, and the Export dialog width and even text spacing (sub-pixel binning), the theme manager, and the looks (Liquid Glass prototype: renderer, material conversion, costs; Frutiger Aero and Cozy Pixel: the pixel grid); choosing a look over `--look`, menus that fit and scroll |
| [linux-packaging.md](linux-packaging.md) | AppImage and AUR packages: what is bundled and why, the portable release build (glibc 2.28), CPU flags, limits, test results, release build times, the whisper.cpp shader include-guard fix for SPIRV-Tools 2026.5, the source archives of the bundled libraries and their single bundle, winget and Scoop manifests |

Related design docs: [../camera-follow-design.md](../camera-follow-design.md), [../keymap-presets.md](../keymap-presets.md). Audits: [../audit-bugs.md](../audit-bugs.md), [../audit-code.md](../audit-code.md).
