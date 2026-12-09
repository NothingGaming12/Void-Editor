# Code health audit (audit-bugs, 2026-11-13)

Read-only review of `main` at 6182313 for long-term maintainability. Nothing was changed. Numbers come from `wc -l` and a rough "lines from one `fn` to the next" count, so function lengths are approximate.

## 1. Size and shape

70,127 lines of Rust in 9 crates (tests included):

| Crate | Lines | Notes |
|---|---|---|
| `app` (`void-editor`) | 29,488 | 54 modules, 42 % of the code |
| `engine` | 15,127 | |
| `core` | 11,192 | serde + ron only, as intended |
| `render` | 5,201 | plus 6 WGSL shaders |
| `media` | 3,012 | |
| `bench` | 2,784 | |
| `captions` | 1,775 | |
| `text` | 821 | |
| `audio` | 727 | |

### Oversized files (≥ 1,000 lines)
| File | Lines | What's in it |
|---|---|---|
| `app/src/timeline.rs` | 3,017 | widget state, hit-testing, every drag gesture, painting of clips/blocks/waveforms/ruler/markers, snapping, context menus, gesture tests **(split in R7 into `app/src/timeline/`: 14 modules of 85-362 lines plus `gesture_tests/` of 4 files; `mod.rs` 261 lines)** |
| `app/src/prefs_ui.rs` | 2,164 | item registry, search, every section's UI, apply/reset logic, cache sizing and clearing, About probing |
| `engine/src/export.rs` | 1,828 | settings types, presets, container/codec rules, range, audio render, encoder choice and retry, per-layer decode threads, compositing, NV12 readback, ffmpeg piping, verification, registry/cleanup, size-fit glue **(split in R8 into `engine/src/export/`: `mod` 409, `settings` 391, `plan` 203, `audio` 159, `video` 391, `process` 494, `verify` 166 lines, tests included)** |
| `app/src/export_ui.rs` | 1,784 | dialog state, prefs mapping, dual export, crop preview, size limit, enqueue |
| `app/src/app.rs` | 1,748 | `EditorApp` (84 fields), construction, action dispatch, edit/undo plumbing, frame loop, upload to the compositor **(R9: 674 lines; fields grouped in `app/state.rs`, actions in `app/actions/`, the preview picture in `app/preview.rs`)** |
| `bench/src/project.rs` | 1,521 | project generators for every bench |
| `app/src/panels.rs` | 1,319 | media list, properties body, menu bar, tool bar, status bar |
| `core/src/edit.rs` | 1,255 | every clip edit op |
| `engine/src/reverse.rs` | 1,153 | manager, cache, ffmpeg segment builds, rewrite |
| `engine/src/video_thread.rs` | 1,098 | the per-lane worker (no unit tests; covered by integration tests) |
| `core/src/project.rs` | 1,029 | model types, lookups, repair, placement |
| `app/src/session.rs` | 1,017 | save/load, autosave, recovery, relink, recent list (no unit tests) |

### Longest functions
| Function | ≈ Lines |
|---|---|
| `Timeline::show` (`timeline.rs:321`) | **927** **(R7: 62, a coordinator; the largest handler, `drag::drag_move_clips`, is 57)** |
| `captions_ui::show` (`captions_ui.rs:241`) | 317 |
| `prefs_ui::control` (`prefs_ui.rs:1156`) | 316 |
| `EditorApp::ui` (`app.rs:1184`) | 282 |
| `EditorApp::run` (action dispatch, `app.rs:874`) | 277 **(R9: a routing match in `actions/mod.rs`; the largest handler, `actions::edit::run`, is 92)** |
| `export_ui::show` (`export_ui.rs:544`) | 274 |
| `Timeline::draw_clip` (`timeline.rs:1945`) | 271 **(R7: 201 in `timeline/clip.rs`; the waveform is `waveform::draw_waveform`)** |
| `icons::paint` | 256 (a match over 35 icons; fine) |
| `panels::properties_body` | 253 |
| `shape_props::show` / `text_props::show` | 225 / 216 |
| `EditorApp::new` | 206 |
| `panels::menu_bar` | 198 |
| Engine/core: `export::run` 130, `ramp::generate` 129, `video_thread::play_step` 125, `proxy::build` 124, `composite_frame` 118 | |

`Timeline::show` is the worst: press hit-testing, every `Drag` variant's update and release, box selection, drops, scrolling and zooming live in one function. Every new lane or gesture has made it longer. **(Done in R7: see the R7 row in §10.)**

## 2. Mixed responsibilities
- **`EditorApp` is a god object.** It has 84 fields, and 34 modules take `&mut EditorApp` or add `impl EditorApp` blocks (10 files do the latter). UI modules reach into the player, the proxy manager, the queue, settings and history directly. This makes the UI hard to test without a whole app. Most `*_ui` tests build pure helpers for that reason.
  **R9 status (branch `refactor-editor-app`):** 14 top-level fields (project, player, selection, history, settings, keymap, status, session, generation, offline, theme, egui context, file dialogs, opener) plus eight groups in `app/state.rs`: `view` (timeline view, snapping), `preview` (compositor, texture, last-drawn inputs, grade bypass, stats), `tools` (preview drags, eyedropper, camera take, clipboards), `jobs` (thumbnails, waveforms, proxies, reverse renders, update check), `export` (dialog, queue), `windows` (dialogs and prompts), `panels` (meter, media selection, Sounds tab), `launch` (CLI, bench and screenshot runs). The dispatcher is `actions::run` routing to `actions/{playback, edit, effects, speed, file, tools, view}.rs`. 24 helpers now take the group they need instead of the app (`panels::{tip, bleep_tip, media_thumb, reverse_status, proxy_cache_bytes, proxy_summary}`, `export_ui::status_line`, `queue_ui::show`, `prefs_ui::{cache_path, backend_choice, models}`, `preview_handles::{guides_on, text_sizes, visible_frac, selected_layer, eyedropper}`, `color_props::{targets, warm, choose_lut_file}`, `markers_ui::{copy_chapters, write_chapters}`, `report_ui::{offer_last_crash, check_worker_panics}`, `preview::upload`).
  **Still taking `&mut EditorApp`** (111 functions, 17 files with `impl EditorApp` blocks), and why:
  - Anything that edits the project goes through `EditorApp::edit` / `apply_live` / `finish_live`, which touch the project, history, status, session (autosave revision), reverse jobs, timeline offline list and the player (`commit`). That is every property panel (`panels::properties_body`, `*_props::show`, `blur_ui`, `zoom_ui`, `shake_ui`, `transition_ui`, `ramp_ui`, `markers_ui::properties`), the dialogs that apply (`silence_ui`, `captions_ui`, `bleep`, `tts`, `frames`, `new_project`) and the action handlers. Narrowing these needs an `Editing` context (project + history + commit sink), best done with or after R10 (the `Arc<Project>` history).
  - Preview gestures (`preview_handles::show`, `camera_ui`, `zoom_ui::focus_marker`, `blur_ui::show`, `shape_ui::interact`) read project, player, selection and `tools` and end in `apply_live`; a `PreviewCtx { project, player, selection, tools }` plus the editing context would cover them.
  - Window shells that mix several areas: `panels::{menu_bar, tool_bar, status_bar, media_list}`, `export_ui::show` (dialog, offline list, session path, player snapshot, opener, file dialogs), `prefs_ui::{show, control, apply, clear_cache, privacy, about}` (settings plus side effects on most groups), `session` (open/save/relink resets every group), `screenshot::step` (drives everything on purpose), `history_ui::show` (calls `jump_history`).
  - Smaller ones that need three or more groups and were left to keep the change mechanical: `sounds_ui::{toggle_preview, poll_preview, folder_chosen}` (panels + player + status), `camera_ui::{overlay, countdown_overlay}`, `shape_ui::paint`, `onboarding::{show, finish}`, `keymap_presets::welcome`, `frames::{show, poll}`.
- **`export.rs`** mixes pure policy (presets, containers, size estimate, framing maths) with process control (ffmpeg, threads, files) and GPU work. **(Done in R8: `export/{settings, plan}` hold the policy, `export/{process, verify}` the processes and checks, `export/{audio, video}` the rendering.)**
- **`prefs_ui.rs`** holds the settings registry, UI, side-effect application (`apply`) and cache management.
- **`panels.rs`** holds four unrelated panels.
- **`session.rs`** holds file I/O, autosave threading, recovery and relink UI state.

## 3. Duplicated logic
| What | Where | Suggestion |
|---|---|---|
| Move/trim/delete for block lanes | `zoom.rs:209-245`, `shake.rs:265-300`, `effects.rs:335-380` (blur, with sub-lanes): near-identical bodies | a `BlockLane` trait or generic helpers next to `blocks.rs` (which already has the multi-block maths) **(done in R6: `void_core::blocks::Block` and the generic `*_block_of` / `*_blocks_of` methods; the per-kind functions are one-line wrappers)** |
| Unique file names | `bleep::unique_name`, `frames::unique_path`, `tts::unique_name`, `color_props::unique_in` | one `fs_util::unique_path(dir, stem, ext)` **(done in R5: `app::fs_util`; the four callers keep only their own name-building)** |
| Process liveness | `export.rs:638`, `session.rs:49` (both `/proc`) | one `process_alive` (see bug #17) **(done in R5: `void_media::process::process_alive`; the `/proc` start-time check of bug #17 and `core/file.rs`'s own `temp_owner_alive`, which core cannot share, are not changed)** |
| Low-priority children | `nice`/`ionice` wrappers in `proxy.rs:666` and `reverse.rs:671`; `die_with_parent` in `proxy.rs:619` reused by others, but `captions/model.rs:232` has its own `PR_SET_PDEATHSIG` | a `void_media::process` (or engine) module: `background_command(program)` that sets priority and parent-death per platform **(done in R5: `void_media::process::{background_command, die_with_parent, lower_thread_priority}`, same `nice`/`ionice` command lines as before)** |
| Thread self-deprioritisation | `waveform.rs:228`, `sounds.rs:112` | same module **(done in R5)** |
| Live-edit field pattern (`changed`/`drag_stopped`/`lost_focus` → `done`) | `panels.rs`, `crop_props.rs`, `transition_ui.rs`, `shake_ui.rs`, `color_props.rs`, `effects_props.rs`, … | one `widgets::live_field(...) -> Option<bool>` (this also fixes bug #7 in one place) |
| Integer project fps | `export_ui.rs:350` and `:1147` compute the same rounded fps | a `Project::fps_int()` or, better, `Rational` presets |

## 4. Dead code and unused dependencies
**R5 status: all four dependencies below are removed (plus `libc` from `captions`, unused after the helper move; `thiserror` and `egui-wgpu` also left the workspace table). `#[allow(dead_code)]` is gone from `theme.rs` (except the `Roles` struct, whose `gridline` key nothing paints yet), `Theme::load_default` is `#[cfg(test)]`; `icons.rs` keeps its allow (a glyph set drawn by the gallery test) and `style.rs` is a deliberate scale.**
Checked by reading (a `cargo machete`-style grep for each dependency's identifier in its crate):
- `crates/app`: **`egui-wgpu`** is never named (eframe re-exports it). Keep it only if it's there to pin the version, and say so in a comment.
- `crates/media`: **`thiserror`** is unused (no `derive(Error)`).
- `crates/render`: **`log`** is unused.
- `crates/bench`: **`log`** is unused (it uses `env_logger` only).
- `#[allow(dead_code)]`: `app/src/style.rs` (whole module), `theme.rs` (5 places), `icons.rs`, `core/src/file.rs:531`. These are worth a pass to delete what is truly unused.
- `#[allow(clippy::too_many_arguments)]` in 4 places (`app.rs:176,1577`, `proxy.rs:730`, `blur.rs:383`): signs of missing parameter structs.

## 5. Module boundaries between crates
- **Good:** `void-core` has no media/GPU/GUI dependencies and holds all edit logic as pure functions with strong tests. `void-media::backend` is the only place that names VAAPI/NVIDIA.
- **`void-engine` is a grab bag:** player, workers, export, queue, proxies, reverse, sounds library, silence analysis, size fitting, waveforms, thumbnails. `queue` and `size_fit` are pure enough to sit in a separate `void-export` crate with `export.rs`. That would let the app depend on export policy without the player.
- **`void-engine` depends on `void-render` and `wgpu`**, and the app also creates its own compositor. That's fine, but the GPU device for export is created inside the engine, so there are two wgpu devices per process (UI and export). The design doc should say whether that is intended.
- **Child-process code** (ffmpeg, curl, espeak, xdg-open, wl-copy) is spread over app, engine, media and captions with no shared helper (see §3 and §8).

## 6. Naming and error handling
- **Errors are three styles:** `anyhow` in engine/media/captions, `Result<_, String>` in 38 functions (mostly app), and `thiserror` declared but unused. A typed `FileError` exists in core. App code formats errors into `status: Option<String>` by hand in many places.
- **Silently dropped results:** 56 `let _ =` in app, 49 in engine, 15 in media. Most are fine (best-effort deletes, channel sends to a closed worker). Some hide real failures: chapter writes, `std::fs::write(registry(), keep)` in `cleanup_stale`, queue `persist()`. Rule of thumb for a cleanup PR: `let _ =` only on sends and best-effort deletes, `log::warn!` on everything else.
- **Panics on user data:** `Time` arithmetic and `mul_div` can panic, and `repair()` validates far less than its name says (bugs #1, #2, #6, #8, #13).
- **Naming** is consistent and descriptive (`*_ui`, `*_props`, `set_*`, `fit_*`). One oddity: "zoom" drags are reused for shake (`Drag::ZoomMove` dispatching on `Project::shake`).

## 7. Tests
695 tests pass. Core edit logic, file migrations, render maths and export-vs-preview are well covered. Gaps:
- **No unit tests:** `app.rs` (action dispatch; the `edit`/`apply_live`/undo plumbing is now mirrored and checked against independent copies in `app/history_tests.rs`, R10), `session.rs` (autosave scheduling, recovery choices, load reset; covered only by manual kill tests in CLAUDE.md), `video_thread.rs`, `audio_render.rs`, `compositor.rs`, `blur.rs` (the last four have integration tests under `tests/`), `media/backend/detect.rs` (its tests are in `backend/tests.rs`).
- **`repair()` has no fuzz or robustness test.** A small property test that loads mutated fixtures (zero, negative, huge, NaN and duplicate values) and checks "loads or errors, never panics" would have caught bugs #1, #2, #6, #8 and #13.
- **No test for worker panics** (bug #3) or for an open live gesture across undo (bug #7).
- **CI:** GPU tests use lavapipe. Tests that need ffmpeg, espeak or a model skip when the tool is missing, so a CI image change can silently turn coverage off. Print a summary of skipped tests, or fail when an expected tool is missing in CI.
- **CI builds captions without Vulkan**, so the shipping GPU path is never built in CI (already documented).

## 8. Windows-port blockers
| Area | Linux-only today | Where |
|---|---|---|
| Process liveness | `/proc/<pid>` | `export.rs:638`, `session.rs:49` (bug #17) |
| Children die with the app | `PR_SET_PDEATHSIG` (no-op elsewhere) | `proxy.rs:619`, `captions/model.rs:232`; needs Job Objects |
| Background priority | `nice` + `ionice` binaries, `setpriority`/`gettid` | `proxy.rs:666`, `reverse.rs:671`, `waveform.rs:228`, `sounds.rs:112` |
| Hardware decode/encode | VAAPI, `/dev/dri/renderD*`, `scale_vaapi` | `media/hwaccel.rs`, `backend/args.rs:97`, `detect.rs:363`; D3D11VA/AMF backends to add (the layer is ready) |
| Detection fingerprint | `/proc/sys/kernel/osrelease`, `/proc/driver/nvidia`, `/dev/dri`, VA driver files | `detect.rs:354-370` |
| File dialogs | portal / zenity / kdialog fallbacks | `file_dialog.rs` (rfd works on Windows; the fallbacks don't) |
| Opening links/folders | `xdg-open`, `gio`; Windows uses `cmd /C start "" <arg>`, and `cmd` treats `&` and `^` in URLs and paths as syntax | `opener.rs:75-110`; use `ShellExecuteW` instead |
| Clipboard | `wl-copy` / `xclip` / `xsel` | `opener.rs:165` |
| Text to speech | `espeak-ng` CLI | `tts.rs` (SAPI on Windows) |
| Update check and model download | system `curl` (Windows 10+ ships `curl.exe`, fine) | `update.rs:202`, `captions/model.rs:231` |
| External tools on PATH | `ffmpeg` CLI for proxies, reverse, export and probes | everywhere; Windows needs a bundled or configured path |
| OS info | `/etc/os-release`, `/proc/sys/kernel/osrelease` | `report.rs:137-145` (falls back, so not a blocker) |
| Linking | `rubberband` linked by name; whisper.cpp + Vulkan via cmake | `audio/stretch.rs`, `captions` (vcpkg or bundled builds) |
| Paths in project files | `MediaRef::relative` is a `PathBuf` serialized with the OS separator, so a project saved on Windows stores `media\clip.mp4` and won't relink on Linux (and the other way round) | `core/src/file.rs:147`; store `/`-separated strings |
| Atomic save | rename over an open file fails on Windows; `fsync` of a folder isn't possible | `core/src/file.rs:451` |
| Deleting caches in use | open files can't be deleted on Windows | `prefs_ui::clear_cache`, proxy/reverse resets |

## 9. CLAUDE.md
- **It is 295 KB / 1,173 lines**, about 75k tokens loaded into *every* session before any work. Most of it is per-PR benchmark tables and change history. That costs money on every task and pushes useful context out. Suggestion: keep CLAUDE.md to requirements, architecture, rules and the current per-area invariants (≈ 300 lines), and move per-phase results to `docs/history/<phase>.md` (or the PR descriptions, where they already are).
- **Out of date:** it says undo is "`Arc<Project>` per edit" (it stores full `Project` clones, bug #18). **(Fixed: CLAUDE.md now describes the shared snapshots of R10.)** The Phases list shows merged PRs (#44–#48 and earlier) as "in review". "Open items: need an OBS clip with 2+ audio tracks" is stale (the dual-audio clip exists).
- **Missing:** no section on the worker-thread contract (who may panic, how failures reach the UI), the live-gesture contract (`apply_live`/`finish_live` rules), what `repair()` guarantees, or the rule that new background jobs must be cancelled in `reset_media`.

## 10. Refactor plan (small PRs, in order)
Each PR keeps behaviour identical unless stated otherwise. "Byte-identical export" means `void-bench export-project` of `zoom-text.void`, `trans-all.void` and `shapes-many-60.void` compared with `cmp` against `main` (VAAPI H.264, which is deterministic per CLAUDE.md). "Bench" means `--bench-play 20 --bench-start 0` on the CBR 80 clip and `long.void`, before and after (LATE 0, UI p95 within the run-to-run spread).

| # | PR | Scope | Risk | Verified unchanged by |
|---|---|---|---|---|
| R1 | `fix-repair-validation` | Bugs #1, #2, #6, #8, #11, #13: `repair()` validates rates, sizes, times, ids and floats; `probe_source` falls back on bad rates. Plus a fixture-mutation robustness test | Low (load path only) | new tests; all fixtures round-trip as before; project round-trip bench |
| R2 | `fix-worker-panics` | A `spawn_guarded` helper; every worker reports panics (bug #3) | Low | a panic-injection test per worker kind; bench |
| R3 | `fix-live-gestures` | `widgets::live_field` and closing open gestures in `edit`/`undo`/`redo`/selection change (bug #7) | Low–medium (touches every property panel) | new history tests; existing UI tests; manual field-edit pass |
| R4 | `fix-cache-limits` | Proxy LRU cap and in-use guards for Clear (bugs #4, #5) | Low | proxy tests; Preferences tests |
| R5 (**done**, `refactor-cleanup`: helpers, deps, dead code; `setpriority` replacing `nice`/`ionice` and the pid start-time check were left out on purpose because they change behaviour) | `refactor-deps-cleanup` | Remove unused deps (§4), dead code, duplicate helpers into a `fs_util` / `process` module (§3), `process_alive` with start time (#17), direct `setpriority` instead of `nice`/`ionice` (#20) | Low | full test suite; proxy and reverse command tests updated on purpose; byte-identical proxies (frame md5) |
| R6 (**done**, branch `refactor-blocks`: `Block` trait in `core/blocks.rs`, zoom and shake are one-sub-lane lanes, timeline lane hit/box select/snap/trim/move use the kind-generic helpers) | `refactor-blocks-lane` | One generic implementation of block move/trim/delete for zoom, shake and blur | Medium (core edit maths) | existing `zoom/shake/effects/blocks` tests unchanged and passing; gesture tests |
| R7 (**done**, branch `refactor-timeline`: `timeline/` folder; `show` calls `areas`, `Input::read`, `navigate`, `hover_cursor`, `cut_menu`, `press`/`click`, `drag_update` (one handler per `Drag` variant), `release`, `follow_playhead`, then `paint_rows`, `paint_overlays`, `drop_targets`, `paint_playhead`; per-frame gesture output in `LiveGesture`, read-only frame inputs in `FrameCtx`; see [architecture-and-keys.md](history/architecture-and-keys.md#timeline-module-split-r7-2026-12)) | `refactor-timeline-gestures` | Split `Timeline::show` into `press`, `drag_update`, `release` per `Drag` variant, and painting into a `timeline/paint.rs` submodule (timeline becomes a folder) | Medium | all gesture tests unchanged; `--screenshot` pixel diff of the main window; bench (UI p95) |
| R8 | `refactor-export-split` | Split `export.rs` into `export/{settings, plan, audio, video, process, verify}.rs` (move only, no logic change) **(done: branch `refactor-split-export`)** | Low | byte-identical export; export tests |
| R9 (**done**, branch `refactor-editor-app`: `app/state.rs` field groups, `app/actions/` per-area handlers, `app/preview.rs`, 24 helpers narrowed; what still takes `&mut EditorApp` is listed in §2) | `refactor-app-dispatch` | Move `EditorApp::run`'s action arms to per-area handlers (`actions/{edit, view, file, effects}.rs`) and group fields into sub-structs (`Background { proxies, reverse, waveforms, thumbs }`, `Dialogs { … }`) | Medium (wide but mechanical) | full suite; screenshots of every `--screenshot-ui` target diffed; bench |
| R10 (**done**, branch `refactor-undo-arc`: structural sharing instead of an `Arc<Project>` working copy: `void_core::Shared` copy-on-write lists for each track's clips, the sources and the block lanes, so snapshots, the working copy and the engine's copy share whatever an edit left alone; see [projects-and-media.md](history/projects-and-media.md#undo-snapshots-share-structure-r10)) | `refactor-history-arc` | `Arc<Project>` working copy with `make_mut`; history and player share snapshots (#18) | Medium | history tests; a memory check on `long.void` with 100 edits; bench |
| R11 | `refactor-errors` | One error style: `anyhow` in engine/app with context, `thiserror` only for typed errors crossing crates (`FileError`); log every non-trivial `let _ =` | Low | suite; grep audit |
| R12 | `docs-claude-md-diet` | Slim CLAUDE.md as in §9; move history to `docs/history/` | None (docs) | review |
| R13 | `refactor-portable-paths` | Store relative media paths as `/` strings (a load-compatible serde shim), atomic save that works on Windows | Low–medium (file format) | old fixtures load; round-trip tests; a Windows-style path test |
| R14 | `prep-windows-process` | Job Objects, ShellExecute opener, Windows clipboard, SAPI TTS behind the existing call sites | Medium (new platform code, cfg-gated) | Linux unchanged (cfg); Windows CI job later |

R1–R4 are bug fixes and should go first. R5 and R12 are cheap and make every later session cheaper. R7–R10 are the large structural ones, best done one at a time with benches between them. R13–R14 start the Windows port.
