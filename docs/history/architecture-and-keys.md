# Original architecture, crate map, build commands and key list

The Architecture, Build / run (with the full key and timeline-mouse lists) and Top priority sections of CLAUDE.md as of 6182313, verbatim. The in-app shortcuts window (F1) is the authority for keys. The Architecture table's Undo row is wrong: see the correction in CLAUDE.md (history stores full `Project` clones, not `Arc<Project>`; docs/audit-bugs.md #18).

## Top priority
**Smooth scrubbing and playback come first.** Lag while editing is unacceptable. Any change to the decode/render/playback path should be benchmarked (`void-bench`) before and after.

## Architecture
| Area | Decision |
|---|---|
| GUI | egui via eframe (wgpu backend). Custom timeline painted directly; preview is a wgpu texture registered with egui. |
| Preview | Own pipeline (decoder workers → GPU frame cache → wgpu compositor), not libmpv. Preview and export share **one compositor** (WYSIWYG). |
| FFmpeg | `ffmpeg-next` / `ffmpeg-sys-next` 9.x against the system FFmpeg 9.0. Raw `sys` calls for hwaccel. |
| HW decode | VAAPI `hw_device_ctx` + `get_format`. Frames reach the GPU via download + upload today; zero-copy is a later option. NVDEC (CUDA hwaccel) is an experimental second backend, same download path. |
| HW backends | `void_media::backend`: VAAPI / NVIDIA / software behind one interface (detection, user choice, fallback order, `ffmpeg` arguments). The engine never names a backend. See "Hardware backends". |
| Time | Integer flicks (`void_core::Time`, 1/705 600 000 s). Never use floats for timeline positions. |
| Audio | `cpal` behind an `AudioOutput` trait. Audio is the master clock during playback. Our own f32 mixer serves both preview and export. |
| Undo | Snapshot-based (`Arc<Project>` per edit). |
| Text | `glyphon`. File dialogs: `rfd`. |

### Crates (`crates/`)
- `core` (`void-core`): `Project` (sources, tracks, clips, linked multi-stream placement, the zoom lane), **edit ops** (`edit.rs`), zoom blocks (`zoom.rs`), camera follow (`camera.rs`: moving zoom focus, recorder, path smoothing), shake blocks (`shake.rs`), speed ramps (`ramp.rs`), transitions (`transition.rs`: the model, its ops and the A/B resolver), time, color descriptors, and the `.void` file format (`file.rs`: versioned RON, migrations, fingerprints, atomic writes). **No media/GPU/GUI deps** (serde + ron only).
- `media` (`void-media`): FFmpeg probe/decode/encode. `backend` (which backend decodes and encodes: detection with a cache, choices, resolution, `ffmpeg` arguments per backend, fallback notices) and `HwAccel` (the in-process decode device: `Vaapi` on Linux, `Nvdec`; `D3d11va` later).
- `render` (`void-render`): wgpu YUV (NV12/planar) → RGB into an offscreen sRGB texture, and the compositor (`Compositor::compose` / `compose_all`: layers, vignette and glow, blur, shake, shapes, text).
- `audio` (`void-audio`): cpal output, sample queue, the master clock (`heard_seconds`, interpolated between device callbacks), the scrub-snippet path, `mix`: pure mixing math (dB↔gain, equal-power fades, mute/solo rules, peaks, clipping), and `stretch`: pitch-preserving time-stretch (Rubber Band FFI).
- `engine` (`void-engine`): the timeline `Player`. `reverse`: background renders of reversed clips (see "Reverse"). Its video worker resolves timeline → source frame and owns the frame cache, scrub logic, adaptive HW/SW decoder choice (measured, plus a bitrate look-ahead), next-cut pre-roll and drift catch-up. Its audio worker renders all audio tracks summed at unity gain (the Phase 5 mixer extends it). Also the thumbnail worker and `probe_source`.
- `app` (`void-editor`): the eframe window. Modules: `onboarding` (first-run flow and tour), `update` (daily update check), `report` / `report_ui` (local bug reports), `crash` (panic hook and crash files), `app` (shell, import, action dispatch, edits), `timeline` (widget and gestures, with headless gesture tests), `guides` (smart guides on the preview), `keymap` (action registry, `keymap.toml`, cheat sheet), `keymap_presets` (built-in keyboard presets and the first-run chooser), `prefs_ui` (the Preferences window), `settings` (`settings.toml`), `opener` (links, folders and the clipboard, with fallbacks), `history` (undo/redo), `panels` (media list, properties, transport), `crop_props` (crop fields), `effects_props` (vignette and glow fields), `shake_ui` (shake block properties), `camera_ui` (live camera recording), `ramp_ui` (speed ramp dialog and properties), `transition_ui` (Ctrl+D targets, properties), `theme` (colours), `style` (fonts, spacing and type scale, the egui `Style`), `widgets` (shared buttons, rows, sections, dialog chrome), `icons` (painter-drawn icon set), `thumbs` (filmstrip textures), `bench` (in-window benchmarks).
- `text` (`void-text`): cosmic-text layout (system fonts, shaping, wrapping) and a CPU rasterizer that draws a `TextClip` into a premultiplied RGBA bitmap: box, shadow, outline, fill. See "Text".
- `captions` (`void-captions`): auto captions: whisper.cpp (`whisper-rs`; Vulkan via the `vulkan` feature, on by default in `void-editor` and `void-bench`), phrase layout, timeline mapping, model download. See "Auto captions". Depends on `void-core` and `void-media` only.
- `bench` (`void-bench`): decode/seek benchmarks on real footage.
- The preview and export composite every video track (`void_render::Compositor`, one video worker per track; see "Overlays and layers").

## Build / run
Arch/Artix deps: `rust ffmpeg rubberband libva mesa clang cmake vulkan-headers shaderc spirv-headers glslang` (bindgen needs clang; rubberband is linked directly for keep-pitch speed; the last five build whisper.cpp with Vulkan for auto captions, `curl` fetches models). Optional: `espeak-ng` for text to speech.
```
cargo build --release
cargo test
cargo run --release -p void-bench -- probe testclips/*
cargo run --release -p void-bench -- all testclips/* --seconds 30 --count 60
cargo run --release -p void-bench -- color testclips/* --frame 300        # color accuracy vs FFmpeg
cargo run --release -- "testclips/testclip 60fps hevc.mp4"            # player (or drag a file in)
cargo run --release -- <file> --bench-play 15                         # real-window playback bench
cargo run --release -- <file> --bench-scrub 8                         # real-window scrub bench
cargo run --release -p void-bench -- export <files> [--codec hevc] [--preset shorts] [--size-mb 10]   # export + verify
cargo run --release -p void-bench -- project <files> [--long]         # save/load timing, round trip, export identity
cargo run --release -p void-bench -- speed <file> --out DIR           # speed-<pct>.void + speed-mixed.void (speed benches)
cargo run --release -p void-bench -- fill <file> --out DIR            # fill-{plain,on,many}-<fps>.void (blurred background benches)
cargo run --release -- project.void [--bench-play 20 --bench-autosave] # open a project (autosave hitch bench)
cargo run --release -- <file> --screenshot out.ppm [--screenshot-ui main|new-project|export|export-advanced|export-back|shortcuts|keymap-welcome|bleep|silence|caption-style] [--zoom 1.25]  # save one frame and quit
```
App: `void-editor [files...] [--fps N] [--sw] [--bench-play SECS | --bench-scrub SECS]`. Files on the command line are imported and appended to the timeline. The project defaults to 1920×1080 @ 60 fps; `--fps` overrides the rate until project settings exist.

Keys (defaults; remappable, and the full list is in the in-app cheat sheet, F1 or `?`):
- Playback: Space play/pause · ←/→ one frame · Shift+←/→ 1 s · ↑/↓ previous/next edit point · Home/End.
- Color: **Ctrl+Alt+C / Ctrl+Alt+V** copy / paste the color correction of a clip · **Shift+G** before / after in the preview (the grade itself is in the properties panel, "Color").
- Shake: **J** add a shake block at the playhead · Delete removes the selected block.
- Zoom: **Z** add a zoom block (marked range, else selected clips, else 3 s at the playhead) · **Shift+Z** edit the focus on the unzoomed frame / review the zoomed result · **Ctrl+Shift+R** record camera with a countdown (Esc cancels) · **R** record camera (the selected block's focus follows the mouse while it plays; hold and release, or press again) · Delete removes the selected block.
- Transitions: **Ctrl+D** add a cross dissolve (cuts between the selected clips, else the cut nearest the playhead; right-click a cut for the other types; with no cut, a fade from/to black on the free edge nearer the playhead) · Delete removes the selected transition.
- Shapes: **H** add a shape or callout at the playhead (drag, resize and snap on the preview; the type, colours, shadow and animations are in the properties panel) · **Ctrl+C / Ctrl+V / Ctrl+Shift+D** copy / paste at the playhead / duplicate the selected shapes and text clips.
- Editing: **Ctrl+Shift+X** remove silence (dialog) · **M** add a marker (**Ctrl+Left / Ctrl+Right** previous / next marker) · **Shift+F** freeze frame · **Ctrl+H** undo history window · **Ctrl+Shift+P** save the frame as PNG (File) · **Shift+T** text to speech · **Ctrl+Shift+C** generate captions · **Ctrl+Shift+B** bleep dialog · **Shift+B** bleep selection · **S** (or Ctrl+K) split at playhead (selected clips, else all tracks) · **Q / W** ripple-trim the clip start/end to the playhead · Delete/Backspace delete (leaves a gap) · **Shift+Delete** ripple delete · Ctrl+Z undo · Ctrl+Shift+Z / Ctrl+Y redo · Ctrl+A select all · Esc deselect · N toggle snapping · **Shift+N** smart guides on/off (hold **Alt** while dragging to skip them) · Help → Keyboard presets… switches to Premiere / Resolve / Kdenlive / Shotcut / CapCut / Final Cut style keys (`docs/keymap-presets.md`) · **Ctrl+] / Ctrl+[** clip speed faster/slower (selection, else the clip under the playhead; on a ramp, its base speed; `speed_reset` and `toggle_keep_pitch` have no default key) · **Shift+R** speed ramp dialog (`remove_ramp` has no default key) · **Ctrl+R** reverse the selection / the clip under the playhead on or off, with its linked audio (**Ctrl+Alt+R**, or Alt on the properties checkbox: that clip only).
- View: `=`/`-` zoom · `\` fit · F3 stats · Shift+F3 reset stats · F5 reload theme + keymap · Ctrl+I import.
- File: Ctrl+S save · Ctrl+Shift+S save as · Ctrl+O open · Ctrl+N new (dialog) · Ctrl+M export · **Ctrl+,** Preferences. Close project: File menu (no default key: Ctrl+W was too close to W). The top bar has **File**, **Edit**, **View** and **Help** menus (every entry is an action from the registry, shown with its first key) and an **Export** button at the right.
- Held keys repeat only playhead stepping, edit-point jumps and zoom (`Action::repeats`); edits fire once per press.

Timeline mouse:
- Drag on the ruler or empty lane space to scrub.
- Click a clip to select it with its links (Shift/Ctrl adds or removes; Alt ignores links).
- **Drag a clip to move it**, including onto other tracks; dragging above the top track creates a new one. Alt moves it without its links. Moves that would overlap show a red outline and are rejected.
- **Drag a clip edge to trim; Ctrl+drag for a ripple trim.**
- **Transitions:** a box across the cut along the bottom of the row. Click selects it (with the linked audio's crossfade; Alt: it alone), **drag either end to change its length**, right-click it or a cut for the menu. The cut above the box still trims.
- **Zoom lane** (top row): drag a block to move it, drag its edges to resize; both snap and never overlap a neighbour (red outline when refused).
- **Shake lane** (under the blur lane; only shown while the project has a shake block): drag a block to move it, drag its edges to resize; like the zoom lane, blocks never overlap.
- **Several zoom/blur/shake blocks:** Shift/Ctrl-click, or drag a box from empty space in the zoom or blur lane, to select several. Dragging a selected block moves all of them (each in its own row); dragging an edge resizes them all by the same amount, clamped by the first one to meet a neighbour. One undo step each.
- Wheel pans · Ctrl+wheel zooms at the cursor · Shift+wheel scrolls tracks · middle-drag pans.

Gestures preview live and become one undo step on release. Drag a media-list item onto the timeline (snaps to frames and clip edges) or double-click it to append. Overlapping drops go to the next free video track. Dropping files on the window imports them, and appends them if the timeline is empty.
`testclips/` holds the owner's real footage. It is gitignored, so never commit it.

## FFmpeg 9.1 (fix-ffmpeg-9-1, 2026-12-05)
Arch moved `ffmpeg` from 9.0.2 to 9.1 (installed here 2026-12-02). `ffmpeg-sys-next` 9.0.1 then failed in bindgen (`unknown type name 'CUarray'` / `'CUDA_ARRAY3D_DESCRIPTOR'` in `libavutil/hwcontext_cuda.h`: its wrapper stubs `cuda.h` but not the types 9.1 added), so every build from scratch and CI failed; local builds only worked from a cached `target/`.
- **Fix:** `ffmpeg-next` 9.1.0 and `ffmpeg-sys-next` 9.1.1 from crates.io (both released, no git pins or patches). 9.1.1's `hwcontext_wrapper.h` stubs the new CUDA types; ffmpeg-next 9.1.0 knows 9.1's new enum variants. No source changes were needed. The crates also build against FFmpeg 9.0 headers (checked with the 9.0.2 package's headers via `PKG_CONFIG_PATH`).
- **Rejected:** a bindgen shim (`BINDGEN_EXTRA_CLANG_ARGS="-include cuda_shim.h"` with the missing typedefs) gets `ffmpeg-sys-next` 9.0.1 through bindgen, but `ffmpeg-next` 9.0.0 then fails on non-exhaustive matches over 9.1's new variants (`AV_SAMPLE_FMT_DSD`, `AV_PIX_FMT_CUARRAY`, `AV_CODEC_ID_ASTC`, ...). A git pin or `[patch.crates-io]` was not needed because released crates exist.
- **Behaviour changes found** (audit bugs 21 and 22, [audio.md](audio.md)): FFmpeg 9.0 dropped the first AAC frame decoded after a seek, 9.1 returns it. Our audio renderer assumed the first chunk after a seek starts at the target, so on 9.0 audio was up to 21.3 ms early after every cut; the silence analysis anchored its windows on that frame. Both fixed so results are the same on 9.0 and 9.1.
- **Comparing against the old libraries without installing them:** the previous package stays in `/var/cache/pacman/pkg/`. Extract `usr/bin` and `usr/lib` (plus `sndio` 1.10, `libjxl` 0.12 and `libplacebo` 7.360 from the same cache for its sonames) into a scratch folder and run a binary with `LD_LIBRARY_PATH` and `PATH` pointing there. Sonames are unchanged between 9.0 and 9.1 (libavcodec 63, libavutil 61), so one binary runs on both.
- **Results:** a clean clone with an empty `target/` and `CARGO_HOME` builds in 257 s (`cargo build --release`, crate downloads included); 761 tests pass in both feature forms. VAAPI H.264/HEVC exports of the export bench edit and of transition/text/layer projects are byte-identical between the old and new binaries on the same libraries; against 9.0.2 libraries the video is identical (PSNR inf) and the audio differs only as described above. See the PR for benchmark numbers.

## EditorApp layout (R9, 2026-12)
The `app` module list above predates refactor R9. `EditorApp` (84 fields before) now keeps 14 shared fields and eight groups defined in `app/state.rs`: `view` (`ViewState`: timeline view, snapping, pending fit), `preview` (`Preview`: compositor, texture, last-drawn inputs, grade bypass, stats overlay, UI frame timer), `tools` (`Tools`: preview drags, guides, eyedropper, camera take and countdown, text animation preview, clip and colour clipboards), `jobs` (`Background`: thumbnails, waveforms, proxies, reverse renders, the last change counters pushed to the player, update check), `export` (`Exports`: the export dialog, render queue, queue window), `windows` (`Windows`: every other dialog and the remove/delete confirmations), `panels` (`Panels`: meter, media list selection, Sounds tab), `launch` (`Launch`: bench and screenshot runs, `--fps`, `--max-audio-streams`, GPU name).

The old 277-line `EditorApp::run` is `actions::run`: it applies the Delete-ripples preference, lets an open camera take or countdown swallow actions, then routes each action by area to `actions/{playback, edit, effects, speed, file, tools, view}.rs`. The router's match is exhaustive, so a new `Action` fails to compile until it is routed; each handler ignores actions of other areas. The helpers the handlers call (`add_zoom`, `set_speed`, `undo`, `import`, `toggle_proxies`, ...) moved next to them as `impl EditorApp` blocks. The preview picture (what it shows, the redraw check, `upload`, the stats overlay) is `app/preview.rs`.

Verification for the PR: in-app `--bench-export` of `trans-all.void` and `zoom-text.void` (VAAPI H.264) byte-identical to `main`; `--bench-play 20` on the 1080p60 HEVC clip and the 1080p120 CBR 80 clip (60 and 120 fps timelines) LATE 0 and UI p95 equal to `main` within noise; `--bench-scrub 8` unchanged. `--screenshot-ui` PPMs are not byte-stable between two runs of the same build (meter levels, thumbnail and waveform arrival, preview frame, the report's commit hash and log times), so they were compared by diff region and by eye. What still takes `&mut EditorApp` and why: [../audit-code.md](../audit-code.md) §2.


## Timeline module split (R7, 2026-12)
`app/timeline.rs` (3,047 lines; `Timeline::show` 927) is the folder `app/timeline/`. `TimelineView::show` (62 lines) runs one frame in a fixed order that egui behaviour depends on: `layout::areas` (lane width, pending fit, rects), `Input::read` and `navigate` (wheel, Ctrl+wheel / pinch, Shift+wheel, middle-drag), the committed layout and a `FrameCtx` (theme, committed project, its layout, areas, playhead, snapping), `hover_cursor`, `cut_menu`, `press` or `click`, `drag_update` (one handler per `Drag` variant, in the old match order with the old guards, returning a `LiveGesture`: preview project, refused positions, snap line, selection box), `release` (the preview becomes one undo step), `follow_playhead`, then `paint_rows` (ruler, markers, rows; track header interactions stay inside the row loop), `paint_overlays`, `drop_targets`, `paint_playhead`.

Modules: `mod` (API, constants, `FrameCtx`, `show`), `layout`, `hit`, `snap`, `input`, `menu`, `gesture` (`Drag`, `LiveGesture`, press/click/release), `drag`, `paint`, `header`, `clip`, `waveform`, `draw_blocks`, `ruler`, `drop`, and `gesture_tests/` (`mod` harness, `clips`, `blocks`, `history`, `input`). Every file is under 365 lines. The public API did not change.

Found and fixed on the way (its own commit): media-list items dropped on the timeline were lost because the sound-drop check took the payload first ([../audit-bugs.md](../audit-bugs.md) #25).

Verification: the 21 existing gesture tests unchanged and passing, 9 new ones (clip gestures, header controls and their undo/redo, Alt-move, wheel/zoom/Shift-wheel, middle-drag, ruler and lane scrub, sound and media drops, right-click menu targets). A temporary test dumped egui's shape list (plus cursor) for 61 frames of the widget (blocks, transitions, fades, ramps, text and shape clips, markers, in/out, silence ghosts, offline and muted clips, mid-gesture frames of trim, refused move, block move, box select, scrub, blur sub-lane move, a zoomed-in ruler) on `origin/main` (a worktree) and on the branch: byte-identical. All 26 `--screenshot-ui` targets differ from `main` only in the audio meter and the filmstrip thumbnails still arriving, both of which also differ between two runs of `main`. In-app `--bench-export` (VAAPI H.264) of `trans-all.void` and `text-few.void`: md5 identical to `main`. Benches (release builds, back to back): `--bench-play 20` on the 1080p60 HEVC clip LATE 0 on both, UI work p95 2.46-2.56 ms on both; `trans-all.void` LATE 0, p95 3.56-3.78 ms on both; the 1080p120 CBR 80 clip UI work p95 3.5-4.9 ms on both, LATE 0 in most rounds and occasional late bursts on both builds (main 16 in one of six clean rounds, branch 4, 1 and 11 in three of seven), with decode max 25-74 ms either way: decoder noise at 120 fps, not the UI; `--bench-scrub 8` identical (with an empty proxy cache p50 517 ms behind forward, 433 ms backward, on both).
