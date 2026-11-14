# Phase list

The original Phases and Open items sections of CLAUDE.md, verbatim as they were at 6182313. The "in review" labels are stale: those PRs have merged (see git log and docs/audit-code.md section 9). The open item about an OBS clip with 2+ audio tracks is also stale: the dual-audio clip exists.

0. Scaffold + FFmpeg/VAAPI spike + bench ✅
1. Decode → GPU → window, smooth playback with audio sync, deeper benchmarks (proxy candidates) ✅
2. Timeline widget + scrubbing (cache, latest-wins requests), theme ✅
3. Split/trim/ripple, move, snapping, undo/redo, keymap + cheat sheet ✅
4. Background proxies, transparent switching ✅
5. Audio: multi-stream import, mixer, waveforms, meter, audio scrubbing ✅
6. Export (VAAPI H.264/HEVC, background job) ✅; redesign (Simple/Advanced dialog, audio-only, size estimate, File menu; PR D, in review); fit under a size limit (feat-size-presets, in review)
7. Overlays and transforms ✅ (A2); speed ✅ (B1); text ✅ (B2); zoom lane ✅ (B3); blur and chroma key ✅ (C part 1); crop ✅; transitions ✅; edge fades (phase-7-edge-fades, in review); reverse (phase-7-reverse, in review); text to speech (phase-7-tts, in review); black box blur (phase-7-blackbox, in review); bleep (phase-7-bleep, in review); auto captions (phase-7-captions, in review); markers, freeze frame, frame to PNG, undo history (feat-small-tools, in review); sound-effects browser and audio-first properties (feat-sfx-browser, in review); remove silence (feat-remove-silence, in review); text animations and caption styles (feat-text-styles, in review); vignette, glow and shake (feat-effects-d1, in review); speed ramps (feat-speed-ramps, in review); render queue and dual export (feat-render-queue, in review); per-clip color correction and LUTs (feat-color, in review); camera follow (feat-camera-follow, in review); blurred background fill (feat-blur-fill, in review); shapes and callouts (feat-shapes, in review)
8. Project save/load, autosave, crash recovery, relink ✅
9. Polish: hardware backend layer + experimental NVIDIA (feat-nvidia, in review); UI redesign ✅; Preferences window (feat-settings, in review); smart guides and keyboard presets (feat-guides-presets, in review); UI fixes round 2 (fix-ui-round2, in review); solid scroll bars (feat-effects-d1, in review); Windows port (D3D11VA, AMF)

## Open items
- Need an OBS test clip with 2+ audio tracks (current clips have one stream each).
