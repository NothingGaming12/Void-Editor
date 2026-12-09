# Void Editor

A simple, fast, native video editor in Rust. A personal tool for a YouTube creator, built to replace Shotcut/CapCut. License: GPL-3.0-or-later.

This file is loaded into every session, so it stays short. Per-phase design notes, decisions and benchmark tables live in [docs/history/](docs/history/README.md); read the matching file there before changing an area.

## Top priority
**Smooth scrubbing and playback come first.** Lag while editing is unacceptable. Any change to the decode/render/playback path must be benchmarked before and after (`--bench-play`, `--bench-scrub`, `void-bench`).

## What it is (requirements in brief)
- Native desktop only: Rust, egui/eframe on wgpu. No Electron, webview or browser tech.
- Linux first (Artix, Hyprland/Wayland, runit); Windows later, so platform code (hwaccel, encode, audio output, file dialogs, process control) stays behind abstractions.
- Hardware: Ryzen 7 5800X, RX 9070 XT (VAAPI decodes and encodes H.264, HEVC, AV1). Render on the GPU.
- Footage: OBS recordings (1080p60 H.264, 1080p120 HEVC), several audio streams per file, 1-2 h long-form with few sources and many overlays; vertical 1080x1920 shorts under 1 min.
- Premiere-style single workspace: preview, multi-track timeline, properties panel, media list. Dark, minimal, data-driven theme ("nothing" palette, Catppuccin Mocha layout, mauve accent). Keyboard-heavy, remappable.
- Proxies are automatic and invisible; export always uses the originals and runs in the background.
- **No keyframes anywhere.** Zoom, shake, blur, camera follow, ramps and grades are blocks/lanes/pieces, never keyframe curves.
- Projects: RON `.void` files, autosave, full undo/redo.
- Full original list: [docs/history/requirements.md](docs/history/requirements.md).

## Crate map (`crates/`)
| Crate | Owns | Deps rule |
|---|---|---|
| `core` (`void-core`) | `Project` model (sources, tracks, clips, links, lanes), pure edit ops (`edit.rs`), zoom/blur/shake blocks (shared lane rules in `blocks.rs`: the `Block` trait), camera follow, speed ramps, transitions, colour grade, shapes, markers, captions model, `Time`, copy-on-write `Shared` collections (`shared.rs`), the `.void` format (`file.rs`: versioned RON, migrations, fingerprints, atomic writes) | serde + ron only. No media/GPU/GUI deps |
| `media` (`void-media`) | FFmpeg probe/decode/encode; `backend` (VAAPI / NVIDIA / software: detection, choice, fallback, `ffmpeg` arguments) and `HwAccel` | |
| `render` (`void-render`) | wgpu YUV/RGBA to RGB, the **`Compositor`** (layers, transitions, blur, glow, shake, shapes, text, fills), shaders | |
| `audio` (`void-audio`) | cpal output, master clock, `mix` math (dB, fades, solo/mute), `stretch` (Rubber Band FFI) | |
| `engine` (`void-engine`) | `Player` (one video worker per video track/sub-lane, audio worker, frame cache, scrub logic), proxies, reverse renders, waveforms, thumbnails, export (`export/`: `mod` job and worker, `settings`, `plan` range/estimate/framing/size-fit hooks, `audio`, `video` layers/compositing/frame pipe, `process` thread/ffmpeg/registry/cleanup, `verify` encoder retry and file checks; public API re-exported from `export`), render queue, size fitting, silence analysis, sound index, text pictures | |
| `text` (`void-text`) | cosmic-text layout and CPU rasterizer for text clips | |
| `captions` (`void-captions`) | whisper.cpp auto captions (Vulkan feature), layout, planning, model download | core + media only |
| `app` (`void-editor`) | the eframe window: shell, frame loop and edit plumbing (`app.rs`), state groups (`state.rs`), action dispatch (`actions/`: `mod` router, `playback`, `edit`, `effects`, `speed`, `file`, `tools`, `view`), the preview picture (`preview.rs`), the timeline widget (`timeline/`: `mod` with `TimelineView::show` as a short per-frame coordinator, `layout`, `hit`, `snap`, `input`, `menu`, `gesture` drag state/press/click/release, `drag` one live handler per gesture, `paint`, `header`, `clip`, `waveform`, `draw_blocks`, `ruler`, `drop`, `gesture_tests/`), `panels.rs`, dialogs (`export_ui`, `prefs_ui`, ...), `keymap`, `settings`, `theme`/`style`/`widgets`, the icon system (`icons/`: Phosphor SVGs from `assets/icons/` rasterized at the exact physical size with stem hinting, atlas `cache`, `sheet`), the design system's code (`design/`: `tokens`, `motion` animation engine) | |
| `bench` (`void-bench`) | decode/seek/export/project benchmarks and project generators on real footage | |

The full per-module list is in [docs/history/architecture-and-keys.md](docs/history/architecture-and-keys.md). Large known files: `app/prefs_ui.rs`, `app/export_ui.rs` (`engine/export.rs` was split in R8, `app/app.rs` in R9, `app/timeline.rs` in R7); see [docs/audit-code.md](docs/audit-code.md).

## Build / test / bench
Arch/Artix deps: `rust ffmpeg rubberband libva mesa clang cmake vulkan-headers shaderc spirv-headers glslang` (bindgen needs clang; rubberband is linked directly; the last five build whisper.cpp with Vulkan; `curl` fetches models and does the update check). Optional: `espeak-ng` (text to speech).
**FFmpeg**: the system FFmpeg is linked; **9.1** is tested (Arch since 2026-12), 9.0 headers also build. Bindings: `ffmpeg-next` 9.1 / `ffmpeg-sys-next` 9.1.1 (the 9.0.x crates fail on 9.1 headers: `CUarray` in `hwcontext_cuda.h`, then non-exhaustive enum matches). No bindgen workaround or `.cargo/config.toml` is needed; when Arch moves FFmpeg again, bump these crates rather than shimming headers, and re-check `crates/engine/tests/silence.rs` and the export comparisons (decoder timestamp details change between releases). A clean `cargo build --release` takes about 4-5 min on the 5800X.
```
cargo build --release
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings          # CI adds --no-default-features (see below)
cargo test --locked
cargo run --release -p void-bench -- all testclips/* --seconds 30 --count 60   # decode/seek
cargo run --release -- <file or project.void> --bench-play 20 --bench-start 0    # real-window playback bench
cargo run --release -- <file> --bench-scrub 8                                    # real-window scrub bench
cargo run --release -p void-bench -- export <files> [--codec hevc] [--preset shorts] [--size-mb 10]
cargo run --release -p void-bench -- export-project file.void --out x.mp4
cargo run --release -p void-bench -- project <files> [--long]                    # save/load round trip
cargo run --release -- <file> --screenshot out.ppm [--screenshot-ui <name>] [--zoom 1.25]
```
Other generators: `void-bench speed|zoom|effects|text|crop|transitions|reverse|ramps|color|fill|shapes|layers|captions <clip> --out DIR` write `.void` projects for the matching benches. `void-editor [files...] [--fps N] [--sw] [--proxy-res R] [--no-proxies]`. `testclips/` holds the owner's real footage; it is gitignored, never commit it. Key bindings: the in-app shortcuts window (F1 / `?`) is the authority; the old full list is in the history file above.

CI (`.github/workflows/ci.yml`, Arch container) runs `cargo fmt --check`, `cargo clippy --all-targets --locked --no-default-features -- -D warnings` and `cargo test --locked --no-default-features`. `--no-default-features` builds whisper without Vulkan (the Vulkan test binaries fail to link in the CI image), so **run both the default and the `--no-default-features` forms locally** before pushing. Tests that need `ffmpeg`, `espeak-ng`, a model or a GPU skip when missing.

## Git workflow (mandatory)
- Repo: https://github.com/NothingGaming12/Void-Editor (`origin`). **Never push to `main`** and never merge PRs; the owner reviews and merges.
- **Always branch from the latest `main`** (`git fetch origin && git switch -c <branch> origin/main`). One branch per phase or fix: `phase-N-name`, `feat-<name>`, `fix-<short-description>`, `docs-<topic>`. Push it and open a PR with **base `main`** (`gh pr create --base main`).
- **Never stack PRs on another PR's branch** (they merge into that branch, not `main`). If work depends on an unmerged PR, wait, then rebase onto `main`.
- Before asking for a merge check every open PR's base: `gh pr list --json number,baseRefName,headRefName`; fix with `gh pr edit <n> --base main`.
- PR description: what changed, how it was tested (commands and results), benchmark numbers for anything touching decode/render/playback, and the decisions made if you ran unattended. End with the attribution line.
- `rustfmt.toml` sets 120 columns; run `cargo fmt` before every commit.
- README.md, CONTRIBUTING.md and `docs/screenshot.png` are user-facing. Update the README status table when a phase lands.

## Conventions every PR follows
1. **fmt, clippy `-D warnings` and the full test suite pass** (both feature forms above).
2. **Bench before and after** anything in decode, render, compositor, playback or the per-frame UI path: `--bench-play 20 --bench-start 0` on the CBR 80 clip (and a project that exercises your change), `--bench-scrub 8`; compare against `origin/main` built the same session, back to back (runs from different sessions are not comparable). Targets: LATE 0, underruns 0, 0 UI frames over 20 ms, scrub ~67/117 ms behind the playhead. Export changes: `void-bench export-project` speed and `cmp` of outputs where determinism allows (VAAPI H.264 is deterministic; libx264 is not).
3. **`.void` format changes bump `VERSION`** (now **20**, `crates/core/src/file.rs`) whenever an older build would silently drop or misread the new data (it must refuse the newer file). Adding a defaulted field an old build can ignore harmlessly is the only exception. Each bump needs a **migration fixture written by the real previous build** (`crates/core/tests/fixtures/vN.void`, paths rewritten to `/clips/`) and a `version_N_file_migrates` test. Use `#[serde(default, skip_serializing_if = ...)]` so neutral values write nothing.
4. **No keyframes.** Model new animation as blocks, lanes, presets or generated pieces.
5. **Unattended work**: when told to work autonomously, never stop to ask; decide, and record each decision in the PR description. Do not download anything unless told to. Stop after opening the PR; if budget runs low, commit and push what works and say what is left. Docs-only tasks change no code and need no cargo run beyond a link check.
6. **Docs**: put new design notes and results in the matching `docs/history/` file (add a section; update its row in the README index), not in this file. Update this file only for rules or architecture facts that affect nearly every change. Keep code documented (doc comments on public items); prefer MIT/Apache/BSD/zlib dependencies (GPL-compatible).
7. **UI rules**: colours only from `theme.roles.*` (the one literal is `theme::NO_TINT`); sizes from `app::style` constants; radii, spacing, shadows, durations and springs from `app::design` ([docs/design-system.md](docs/design-system.md); animations only through `design::motion`, which requests no repaint once settled, and respect `Effects` quality and Reduce animations); build controls with `app::widgets` (use `widgets::combo`, `checkbox`, `submenu`, `window_title` rather than egui's `ComboBox`, `ui.checkbox`, submenus and window title bars, whose glyphs are not crisp); icons only from `app::icons` (SVG, never painter-drawn shapes or text like `×`; new icons per `crates/app/assets/icons/README.md`). **Never put arrow glyphs (`→ ←`) in UI strings** (the bundled font lacks them; `labels_use_renderable_text` checks). Open links, folders and the clipboard only through `app::opener` (never `hyperlink_to`, `ctx.open_url`, `ctx.copy_text`).
8. **Privacy is a hard rule**: nothing is sent automatically except the daily update check (`app::update`, system `curl`, opt-out); model downloads are explicit and confirmed. No embedded webhooks, tokens or analytics.

## Architecture facts that affect nearly every change
- **One compositor for preview and export (WYSIWYG).** `void_render::Compositor::compose_all` is called by the preview (`app::upload`) and export (`engine::export::video::composite_frame`). Any visual feature is a layer/pass in the compositor evaluated at the timeline-frame time from one pure function of `Project` (e.g. `zoom_view_at`, `shake_view_at`, `shapes_at`, `Clip::text_at`, `transitions::parts`). Add a test that compares export with the preview compositor. Ordering is fixed: layers, blur passes, shake, shapes, text, blur-text passes; stacking order is never changed.
- **Time** is integer flicks (`void_core::Time`, 1/705 600 000 s). Never use floats for timeline positions. Edit ops are pure functions on `Project` in `core`, unit-tested; ripple edits shift all tracks, blocks and markers (sync-lock); moves never overwrite.
- **Colour**: video is display-referred. `void_render::OUTPUT_FORMAT` is `Rgba8Unorm`, never `*Srgb`; no sRGB decode/encode anywhere. Tag resolution is frame tags, then stream tags, then defaults (BT.709 if height >= 720). After `av_hwframe_transfer_data` always call `av_frame_copy_props`. Regression: `crates/render/tests/known_colors.rs`. Details: [docs/history/color-pipeline.md](docs/history/color-pipeline.md).
- **Threading**: one video worker per video track (and per transition sub-lane) inside `Player`, each running the same scrub/cache/refine/pre-roll/policy logic; one realtime audio worker. **Audio is the master clock**; interpolate the device clock with wall time, and never open decoders on the realtime audio thread (readers are prefetched on a helper). Playback uses the original unless the source is heavy or too slow; scrubbing uses 720p all-intra proxies; the original replaces the proxy at rest. Background jobs (proxies, reverse, waveforms, thumbnails, captions, silence, sound scan, speech, freeze frame) must be cancelled/reset in `reset_media` when a project opens or closes so stale results never land in the next project (results that can't be cancelled carry `EditorApp::generation`). **Spawn every background thread through `void_media::guard`** (`spawn`/`spawn_with`, or `catch` per item) so a panic becomes a reported failure, never a silent hang; mark cache files a job reads with `void_engine::disk_cache::hold`.
- **Hardware backends**: only `void_media::backend` knows VAAPI, NVIDIA or software exist; the engine asks it for the decode accel, encoder and `ffmpeg` arguments. VAAPI and software command lines are pinned by tests; Auto never picks NVIDIA over working VAAPI. NVIDIA is experimental and untested on real hardware. Keep Windows paths (D3D11VA, AMF, job objects) behind the same interface. Child-process and thread-priority platform code lives in `void_media::process` (`background_command`, `die_with_parent`, `process_alive`, `lower_thread_priority`): use it instead of spelling `nice`/`ionice`/`prctl``/proc`. `ffmpeg` CLI children (proxies, reverse, export encode) get `PR_SET_PDEATHSIG` and run at `nice`/`ionice`.
- **`EditorApp` layout** (R9): the shared fields (`project`, `player`, `selection`, `history`, `settings`, `keymap`, `status`, `session`, `generation`, ...) are top level; everything else lives in one of the groups in `app/state.rs` (`view`, `preview`, `tools`, `jobs`, `export`, `windows`, `panels`, `launch`). Put a new field in the group that owns it, and give a helper the group it needs rather than `&mut EditorApp` when that is all it touches. A new `Action` gets an arm in the router (`actions/mod.rs`, exhaustive, no wildcard) and in its area's handler.
- **Editing in the app**: every edit goes through `EditorApp::edit(label, f)`, continuous gestures through `apply_live`/`finish_live` (one undo step per gesture), and every change ends in `commit()`, which pushes a snapshot to the engine and bumps the autosave revision. The selection set holds clip, zoom, blur, shake and transition ids (one id counter); use `Project::is_block` so a new block kind is not pruned. A new block kind implements `void_core::Block` and is added to the kind dispatchers in `blocks.rs` (`block_spans`, `block_span`, `move_block`, `trim_block`, `delete_blocks`, `shift_blocks`, `fit_blocks`).
- **Undo** is snapshot-based: `app::history::History` stores `Project` snapshots (`Vec<(String, Project)>`, 500-step limit), and snapshots are cheap because `Project` shares its big collections copy-on-write: `Track::clips`, `sources` and the block lanes (`zooms`, `blurs`, `shakes`, `markers`, `ramps`, `luts`) are `void_core::Shared<Vec<_>>` (an `Arc` that copies on the first write through `DerefMut`). A clone bumps reference counts; an edit copies only the lists it writes; undo/redo/jump copy nothing; the engine's `Arc<Project>` shares the same lists (R10). Serialization is transparent (`.void` unchanged). Prefer reassigning a shared list (`t.clips = Default::default()`) over `clear()` when you discard a whole list (`clear()` copies a shared list first), and avoid `&mut` access that writes nothing in per-frame code (it copies the list). Undo history is not saved with the project.
- **Export** writes `<name>.partial.<ext>` then renames, accepts a file only after frame count and `decode_check`, registers partials in `~/.cache/void-editor/export/in-progress.txt`, and uses decoders on the **originals**. Render queue jobs are snapshots of the project.
- **Files and caches**: caches are content-keyed (fingerprint, not path) under `~/.cache/void-editor/`; settings in `~/.config/void-editor/settings.toml` (unknown keys are kept), keymap in `keymap.toml`, theme override `theme.toml` (F5 reloads), autosave and crash files under `~/.local/share/void-editor/`. Saves use `write_atomic`.
- **Generated pieces**: speed ramps and reversed clips are expressed as ordinary clips (consecutive constant-speed pieces; a rewrite to a synthetic source once a reverse render is ready), so decode, audio and export need no special case. `Project::continues`/`fit_ramps` decide whether pieces still form a ramp after an edit.
- **Theme**: `crates/app/assets/theme.toml` is embedded; the user override is merged key by key; roles map to palette names. Clip body = clip colour mixed into the lanes colour with a full-colour top stripe.

## Corrections to older claims
Claims in earlier versions of this file that do not match the code or the repo (audit of 2026-11-13, [docs/audit-code.md](docs/audit-code.md), [docs/audit-bugs.md](docs/audit-bugs.md)):
- Undo used `Arc<Project>` per edit: **false** until R10 (it stored full clones); snapshots now share structure through `void_core::Shared` (above).
- The Phases list marked merged PRs (#44 to #48 and earlier) as "in review", and "Open items" asked for an OBS clip with 2+ audio tracks: both stale (the dual-audio clip exists). The old list is kept as is in [docs/history/phases.md](docs/history/phases.md).
- The build section said CI runs clippy and tests with plain `--locked`; CI uses `--no-default-features` (above).
- The audits list further behaviours the old notes did not mention (unvalidated `repair()` input, unreported worker panics, an uncapped proxy cache, unlocked shared files between instances, `/proc`-based pid checks, `nice`/`ionice` dependence, integer export frame rates). They are bugs, not intended design; see [docs/audit-bugs.md](docs/audit-bugs.md) (worker panics, the proxy cache cap and the files shared between instances are fixed in #52).

## Index: when to read what
- [docs/design-system.md](docs/design-system.md): the restyle (flat compact style: colour roles, type, density scale, layout, icons and their pipeline, borders, components, motion, accessibility) and its PR plan; read before any visual change.
- [docs/history/README.md](docs/history/README.md): index of the 18 history files (one per phase or feature area); read the row for the area you touch.
- [docs/audit-bugs.md](docs/audit-bugs.md): ranked list of 24 known bugs with repro and suggested fixes; read before touching `repair()`, workers, caches, history gestures, queue, or time maths.
- [docs/audit-code.md](docs/audit-code.md): code health audit, oversized files, duplicated logic, test gaps, Windows blockers and the R1-R14 refactor plan; read before a refactor or when adding to `app.rs`, `timeline/`, `prefs_ui.rs` or `export/`.
- [docs/camera-follow-design.md](docs/camera-follow-design.md): camera follow design and the decisions made autonomously.
- [docs/keymap-presets.md](docs/keymap-presets.md): per-editor keyboard preset mappings.
- [README.md](README.md), [CONTRIBUTING.md](CONTRIBUTING.md): user-facing docs.
