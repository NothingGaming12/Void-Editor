# Bug audit (audit-bugs, 2026-11-13)

Read-only audit of `main` at 6182313. Nothing was fixed. Each finding has a severity, a likelihood, where it is, how to reproduce, a suggested fix with effort (S < half a day, M ≈ a day, L = several days), and how it was found:

- **Verified (ran)**: reproduced by running the real app or a throwaway test (not committed).
- **Verified (tool)**: confirmed with `ffprobe` or by tracing the exact code path to the failure.
- **Reading**: found by reading only. Plausible, not reproduced.

Baseline on this machine: `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings` and `cargo test --locked` all pass (695 passed, 0 failed, 1 ignored). No benchmarks were run, as asked.

Severity scale: **S1** crash or data loss · **S2** wrong output · **S3** UI glitch · **S4** minor.

## Assumptions

- Projects normally come from the app, so a hand-edited or corrupt `.void` is uncommon. It still matters, because a file that crashes the app on open also crashes it from the recent list, from a double-click, or after an autosave restore. Once a crash happens the user can't fix the file from inside the app.
- "Worker thread panics" are rated on the assumption that some future bug will panic in a worker. The audit found no specific panic path in the workers beyond the ones listed here.
- The NVIDIA path was audited by reading only. There is no NVIDIA hardware here, and CLAUDE.md already says it is untested.
- Areas not covered in depth, for lack of time: the captions planner's word mapping, the camera recorder's sample timing, the Rubber Band chain reader, the cut-menu and shortcuts-window UI code, and the text rasterizer. These are well tested (see CLAUDE.md) and were only skimmed.

## Summary table (ranked)

| # | Finding | Sev | Likelihood | Effort | How found |
|---|---|---|---|---|---|
| 1 | Frame rate 0 in a project or source panics on open **(fixed, #51)** | S1 | Low (needs a bad file or odd media) | S | Verified (ran) |
| 2 | Width/height 0 (or out of range) panics in wgpu on open **(fixed, #51)** | S1 | Low | S | Verified (ran) |
| 3 | A panicking worker thread is never reported: export/queue stuck "Running", picture frozen **(fixed, #52)** | S1 | Low–medium | S–M | Reading |
| 4 | Proxy cache has no size cap (13–37 GB per hour of footage) **(fixed, #52)** | S1 (disk full) | Medium–high for long-form | S | Reading |
| 5 | Clearing proxy/reverse caches in Preferences while an export uses them **(fixed, #52)** | S1/S2 | Low | S | Reading |
| 6 | Duplicate ids in a `.void` load silently; edits hit the wrong clip **(fixed, #51)** | S2 | Low | M | Verified (ran) |
| 7 | An open live gesture (`live_before`) isn't closed by undo/redo/other edits, so undo can merge steps or restore a stale snapshot **(fixed, #52)** | S2 | Low–medium | S | Reading |
| 8 | Time overflow on huge times: debug panic, release wraparound **(fixed, #51)** | S1 (debug) / S2 | Very low | S | Verified (ran) |
| 9 | Two instances share the render queue, export registry and atomic-write temp names without locking **(fixed, #52)** | S2 | Low | M | Reading |
| 10 | VFR / mis-reported `avg_frame_rate` drives frame maths (held frames, reverse ranges, proxies) **(fixed, [#61](https://github.com/NothingGaming12/Void-Editor/pull/61))** | S2 | Medium for phone/screen captures | M–L | Verified (tool) for the bad rate; effect from reading |
| 11 | Odd output sizes give a wrong NV12 layout (`w/2` vs FFmpeg's `ceil`) **(fixed, #51)** | S2 | Very low (hand-edited sizes only) | S | Reading |
| 12 | Export frame rate is an integer everywhere; a 29.97/23.976 project exports at 30/24 **(fixed, [#61](https://github.com/NothingGaming12/Void-Editor/pull/61))** | S2 | Low (New Project only offers integers) | M | Reading |
| 13 | NaN/inf in floats (hand-edited files, zero-size preview) pass every `clamped()` **(fixed, #51)** | S3 | Very low | S | Reading |
| 14 | Background results land in the next project after Open/Close (speech, file-dialog answers) **(fixed, #52)** | S3 | Low | S | Reading |
| 15 | Chapters `.txt` is written when the export *starts* and silently overwrites `<name>.txt` **(fixed, #52)** | S4 | Medium (whenever chapters are on) | S | Reading |
| 16 | A hung decode probe leaves FFmpeg logging muted for the whole session **(fixed, [#61](https://github.com/NothingGaming12/Void-Editor/pull/61))** | S4 | Very low | S | Reading |
| 17 | `pid_alive` via `/proc`: pid reuse keeps stale partials/autosaves; always false on Windows **(deferred to the Windows phase)** | S2 on Windows, S4 on Linux | Certain on Windows | S | Reading |
| 18 | History stores full `Project` clones (docs say `Arc`); every edit clones the project twice | S4 (memory/perf) | Grows with project size | M | Reading |
| 19 | A main-thread panic exits at once: no export cancel, up to 2 s of edits lost (by design) | S4 (by design) | Only after another bug | S | Reading |
| 20 | Proxies and reverse renders need the `nice` and `ionice` binaries **(deferred to the Windows phase)** | S2 where missing | Low on Linux, certain on Windows | S | Reading |
| 21 | Remove silence: cut edges moved by a frame between FFmpeg releases (envelope anchored at the first decoded timestamp) **(fixed, fix-ffmpeg-9-1)** | S4 | Certain across FFmpeg 9.0/9.1 | S | Verified (ran), found 2026-12-05 |
| 22 | Audio up to 21.3 ms early after every seek and cut with FFmpeg 9.0 (first AAC frame after a seek dropped; the renderer assumes the chunk starts at the target) **(fixed, fix-ffmpeg-9-1)** | S2 | Certain with FFmpeg 9.0 libraries; not with 9.1 | S | Verified (ran), found 2026-12-05 |
| 23 | An MKV video export with an AAC soundtrack fails the frame-count check ("2161 frames, expected 2160") and writes nothing **(fixed, [#61](https://github.com/NothingGaming12/Void-Editor/pull/61))** | S2 | Likely for MKV + AAC | S | Verified (ran) |
| 24 | The export registry keeps an entry when the temp folder can't be created **(fixed, [#61](https://github.com/NothingGaming12/Void-Editor/pull/61))** | S4 | Very low | S | Reading |
| 25 | Dropping a media-list item on the timeline does nothing: the sound-drop check runs first and egui's `dnd_release_payload` takes the payload whatever its type **(fixed, refactor-timeline)** | S3 | Certain (every media drop since the Sounds tab, #31) | S | Verified (ran), found 2026-12-09 |
| 26 | Tracks a clip drag created (past the last track) stay forever once empty **(fixed, [#61](https://github.com/NothingGaming12/Void-Editor/pull/61))** | S3 | Certain (every drag back up) | S | Verified (ran), found 2026-12-09 |
| 27 | Dragging a clip between video tracks lands one track off (V2 onto V1 stays on V2): `track_deltas` counted one lane row, not the zoom, blur and shake rows **(fixed, [#61](https://github.com/NothingGaming12/Void-Editor/pull/61))** | S3 | Certain with 2+ video tracks | S | Verified (ran), found 2026-12-09 |

## Findings

### 1. Frame rate 0 in a project or source panics on open (S1, verified)
**Fixed in [#51](https://github.com/NothingGaming12/Void-Editor/pull/51)** (`fix-load-robustness`): see `crates/core/src/repair.rs` and `crates/core/tests/robustness.rs`. The text below is the original finding.

- **Where:** `crates/core/src/time.rs:79` (`mul_div` divides by `fps.num`). `Project::repair` (`crates/core/src/project.rs:531`) never checks `frame_rate`, `Source.video.frame_rate`, `width` or `height`. `probe` (`crates/media/src/probe.rs:89`) stores `avg_frame_rate` as is, and `probe_source` (`crates/engine/src/lib.rs:101`) copies it into the `Source`. Only `VideoDecoder::open_with_threads` (`crates/media/src/decode.rs:76`) falls back to 60 for an invalid rate.
- **Repro:** in `crates/core/tests/fixtures/v19.void`, change the project `frame_rate.num` to 0 and run `void-editor bad.void --screenshot x.ppm`: `panicked at crates/core/src/time.rs:79:29: attempt to divide by zero`, exit 101, crash file written. The same happens with a *source* `frame_rate: (num: 0, den: 0)` as soon as `Source::held` / `top_video_at` runs.
- **Fix (S):** in `repair()`, replace an invalid project rate with 60/1 and an invalid source rate with the project rate. In `probe_source`, use `r_frame_rate` and then a 60/1 fallback when `avg_frame_rate` isn't valid (the same rule as the decoder). Add a fixture test.

### 2. Width/height 0 panics in wgpu on open (S1, verified)
**Fixed in [#51](https://github.com/NothingGaming12/Void-Editor/pull/51)** (`fix-load-robustness`): see `crates/core/src/repair.rs` and `crates/core/tests/robustness.rs`. The text below is the original finding.

- **Where:** `repair()` doesn't clamp `Project::width/height`. The compositor creates a 0×N texture, and wgpu's default error handler panics.
- **Repro:** set `width: 0` in a v19 fixture and open it: `wgpu error: Validation Error ... Handling wgpu errors as fatal by default`, exit 101.
- **Fix (S):** clamp to the New Project dialog's rules in `repair()` (16–8192, even). It also closes #11 for hand-edited sizes.

### 3. Worker-thread panics are never reported (S1, reading)
**Fixed in [#52](https://github.com/NothingGaming12/Void-Editor/pull/52)** (`fix-runtime-safety`): `void_media::guard` (`catch`, `spawn`, `spawn_with`) around every worker; export/queue jobs end Failed with files cleaned, player lanes and the mixer restart, request-loop workers fail one item; see `crates/media/src/guard.rs`. The text below is the original finding.

- **Where:** no `catch_unwind` around any long-lived worker: export (`crates/engine/src/export.rs:495`), video lanes (`video_thread.rs`), audio, proxies, reverse, waveform, text raster, captions job, freeze/frame-PNG threads. The panic hook (`crates/app/src/crash.rs:147`) records non-main panics and lets the program go on.
- **Effect:** if the export thread panics, `ExportProgress::phase` stays `Encoding` forever. The dialog shows a frozen bar. A queued job stays `Running`, so `RenderQueue::update` never starts the next job until restart. The partial file and the temp dir stay until the next start. If a video lane panics, the player keeps waiting for that lane's first frame (play never starts) or shows a frozen layer, with no message.
- **Repro idea:** inject a panic in `encode_video_file` (test-only hook) and watch the queue.
- **Fix (S–M):** a small `spawn_guarded(name, body, on_panic)` helper in `void-engine` that wraps the body in `catch_unwind` and maps a panic to `Phase::Failed("internal error: …")` (export, queue) or a status notice (`backend::push_notice`) plus a restart of the lane (player). Use it for every worker spawn.

### 4. Proxy cache grows without limit (S1 disk full, reading)
**Fixed in [#52](https://github.com/NothingGaming12/Void-Editor/pull/52)** (`fix-runtime-safety`): LRU limits for proxies (default 20 GB) and reverse renders (40 GB) in Preferences > Storage, never evicting the open project's or in-use files, plus a low-disk check before each proxy; see `crates/engine/src/disk_cache.rs`. The text below is the original finding.

- **Where:** `crates/engine/src/proxy.rs`: no prune. Only `reverse.rs:616` prunes (40 GB LRU).
- **Effect:** 720p proxies are 10.7–17.3 GB per hour of footage. For a long-form creator recording 1–2 h a week that's roughly 1 TB a year in `~/.cache`. A full disk then makes saves, autosaves and exports fail. Saves are atomic, so the old file survives, but the user gets errors everywhere.
- **Fix (S):** reuse reverse's `prune(dir, cap)` with a cap setting (default e.g. 100 GB, shown in Preferences > Storage) and touch the mtime on use like reverse does. Never prune proxies of the open project.

### 5. Clearing caches while they are in use (S1/S2, reading)
**Fixed in [#52](https://github.com/NothingGaming12/Void-Editor/pull/52)** (`fix-runtime-safety`): `disk_cache::hold` marks files in use (exports hold their reverse renders); Clear and eviction skip held and partial files, and Clear releases playback first; see `crates/engine/src/disk_cache.rs`. The text below is the original finding.

- **Where:** `crates/app/src/prefs_ui.rs:1791` `clear_cache`. Only `cache_queue` is disabled while the queue runs (line 1765).
- **Effect:** "Clear reverse renders" during a plain or queued export that is in its *reversing* phase deletes renders and partials under it, so the export fails ("a reversed clip has no render" or a decode error). Clearing proxies during a proxy build deletes the `.partial` the ffmpeg child is writing. `ProxyManager::reset` should abort the build; check that it waits. On Linux an already-open decoder keeps playing the deleted inode. On Windows the deletes will fail.
- **Fix (S):** disable Clear for proxies/reverse while any export or queue job runs, or have `clear_dir` skip files in use. Use a cancel-and-wait for the proxy and reverse managers before deleting.

### 6. Duplicate ids load silently (S2, verified)
**Fixed in [#51](https://github.com/NothingGaming12/Void-Editor/pull/51)** (`fix-load-robustness`): see `crates/core/src/repair.rs` and `crates/core/tests/robustness.rs`. The text below is the original finding.

- **Where:** `repair()` bumps `next_id` past every id but never checks that ids are unique across clips, tracks, blocks, markers, ramps and transitions.
- **Repro:** in the v19 fixture, change a clip `id: 5` to `id: 3` (the source's id): `file::from_str` returns Ok. `clip_mut(id)` then finds the first match. Edits, selection, links and undo target the wrong clip, and `prune_selection` can't tell the two apart.
- **Fix (M):** in `repair()`, collect ids in one set and give every duplicate a new id from `next_id`, fixing the references (`link`, `Clip::ramp`, selection-free). Log a warning.

### 7. Live gestures not closed by other history operations (S2, reading)
**Fixed in [#52](https://github.com/NothingGaming12/Void-Editor/pull/52)** (`fix-runtime-safety`): The open gesture lives in `History` and is closed as its own step by every push/undo/redo/jump, by a different gesture, and at the next frame when its widget lost focus; see `crates/app/src/history.rs`. The text below is the original finding.

- **Where:** `crates/app/src/app.rs:702-728` (`apply_live` / `finish_live` / `apply_edited`) and `undo`/`redo`/`jump_history` (`:768-792`). Fields compute `done = !dragged && !has_focus` (for example `panels.rs:317`, `crop_props.rs:42`). If the field stops being drawn while it has focus (a selection change, the panel switching sections, a timeline click on another clip), `lost_focus` is never reported, so `live_before` stays `Some`.
- **Effect:** the next live gesture, whatever its label, closes with the *stale* `before` and label. Two edits merge into one undo step under the wrong name. If an undo, redo or timeline edit happened in between, the step restores a snapshot from before that undo, so undoing re-applies or drops unrelated changes. Undo can't run *while* a field is focused (`handle_keys` checks `egui_wants_keyboard_input`), which keeps this rare.
- **Fix (S):** close any open live gesture (push it as its own step) at the start of `edit`, `apply_edited`, `undo`, `redo`, `jump_history` and on any selection change. Assert in debug that `live_before` is `None` there.

### 8. Time arithmetic overflow (S1 debug / S2 release, verified in a debug test)
**Fixed in [#51](https://github.com/NothingGaming12/Void-Editor/pull/51)** (`fix-load-robustness`): see `crates/core/src/repair.rs` and `crates/core/tests/robustness.rs`. The text below is the original finding.

- **Where:** `crates/core/src/time.rs:82-112` uses plain `+`/`-` on `i64`. `repair()` accepts any `start`/`duration`/`source_in`.
- **Repro:** `start: 9223372036854775000` in a fixture, then `split_all_at`: `attempt to add with overflow` (debug). Release builds wrap silently. Negative durations also load (`duration: -42336000000` loads and plays as nothing).
- **Fix (S):** clamp times in `repair()` to ±(some hours × 1000), drop clips with `duration <= 0` (or set them to one frame), and consider `saturating_add` in `Time`'s operators.

### 9. Several instances share files without locking (S2, reading)
**Fixed in [#52](https://github.com/NothingGaming12/Void-Editor/pull/52)** (`fix-runtime-safety`): `void_engine::lock` (flock): the first window owns the render queue, the export registry is locked around its read-modify-write, and `write_atomic` only sweeps temps of dead processes; see `crates/engine/src/lock.rs`. The text below is the original finding.

- **Where:** `crates/engine/src/queue.rs` (`index.ron`: "last writer wins"), `export.rs` `register`/`unregister`/`cleanup_stale` (read-modify-write of `in-progress.txt`), and `crates/core/src/file.rs:455` (`write_atomic` deletes *any* `.name.tmp-*` first, including another process's temp file in the middle of a write).
- **Effect:** two windows that both resume a restored queue run the same job and write the same `.partial` file, which ends up corrupt. A registry entry can be lost, which leaves a partial behind. Two instances saving the same project can make one rename fail.
- **Fix (M):** an advisory lock file (`flock`, or `LockFile` on Windows) for the queue folder and the registry. In `write_atomic`, only remove temps whose pid suffix is dead.

### 10. Variable or mis-reported frame rates (S2, ffprobe + reading)
- **Where:** `Source.video.frame_rate` is `avg_frame_rate`, used for `Source::held` (`project.rs:78`), reverse ranges (`reverse.rs:173`, `:723`) and the bitrate risk. `decode.rs:376/466` steps frames by it.
- **Evidence:** `ffprobe` on a raw `.h264` elementary stream encoded at 30 fps reports `avg_frame_rate=60/1`. Phone and screen recordings are often VFR.
- **Effect (reading):** held edge frames, reverse render frame counts ("accepted only if the probed frame count equals the expected one", so a VFR source's reverse may always fail) and frame stepping assume a constant rate. Seeking uses pts, so ordinary playback is mostly fine.
- **Fix (M–L):** detect VFR at import (compare `r_frame_rate` and `avg_frame_rate`, or sample packet durations) and either convert on import (an intra CFR "optimized media", like the reverse render) or warn. Count frames from pts in reverse instead of assuming `hi−lo` × fps.
- **Re-checked with FFmpeg 9.1 (2026-12-09):** the raw 30 fps `.h264` now reports `avg_frame_rate=25/1` (the raw demuxer's default) and `r_frame_rate=60/1`, has no timestamps and no duration, so it imported with a length of **zero** and every decoded frame had time 0.
- **Fixed in [#61](https://github.com/NothingGaming12/Void-Editor/pull/61):**
  - `void_media::measure_timing` reads the first 600 video packets (demux only; a stream without timestamps is read to the end) and measures the real timing: the mean of the regular intervals between sorted timestamps (a few dropped frames don't change it), whether more than 2 % of intervals are off by over a fifth of a frame (variable), whether the container's average disagrees by more than 1 % (misreported), and for a stream without timestamps the parser's packet durations and their count (its length).
  - `void_engine::probe_source_noted` (import) uses it. **A constant-rate file whose timestamps agree with its reported rate keeps exactly the reported rate** (tested with 60 fps MP4 and 29.97 fps MKV). A misreported constant rate is replaced by the measured one (snapped to a standard rate within 0.5 %). A variable source gets its average rate (the container's whole-file average where it is plausible, snapped to a standard rate within 2 %) for frame maths; playback and seeking already follow its timestamps. Import shows a note in the status line for each case.
  - Reverse renders of a variable-rate source resample each piece onto the frame grid (`fps=...:start_time=0` before `trim`), so the frame count check passes (it failed before: "84 frames, expected 91"). Constant-rate command lines are unchanged (pinned test).
  - The decoder gives frames without timestamps consecutive times (before: all 0).
  - Tests: `crates/engine/tests/frame_timing.rs`, `void_media::probe::tests`, `reverse::tests::a_variable_rate_source_is_resampled_onto_the_grid_first`.
  - **Not done (decided):** no CFR "optimized media" conversion on import (a heavy background job for a rare case); seeking inside a raw elementary stream stays approximate (the raw demuxer has no index), so the import note recommends remuxing it into MP4/MKV; proxies of a variable source are made as before. The project file gains no field (the measured rate goes into `SourceVideo::frame_rate`), so the format is unchanged.

### 11. Odd output sizes give a wrong NV12 layout (S2, reading)
**Fixed in [#51](https://github.com/NothingGaming12/Void-Editor/pull/51)** (`fix-load-robustness`): see `crates/core/src/repair.rs` and `crates/core/tests/robustness.rs`. The text below is the original finding.

- **Where:** `crates/render/src/nv12.rs:111,133,173,175` size the UV plane `w/2 × h/2`. FFmpeg's rawvideo NV12 expects `ceil(w/2) × ceil(h/2)`. Decode already uses `div_ceil` (`frame.rs:92`, `video.rs:412`).
- **Effect:** an odd export width/height would pipe frames of the wrong size, which means a garbled picture and frame-count failures. It can only happen through an odd project size from a hand-edited or old file (the dialogs enforce even sizes), "Match project" on such a project, or a future custom size.
- **Fix (S):** enforce even sizes in `Preset::matching` and `repair()`, and assert even dimensions in `Nv12Converter`.

### 12. Export frame rate is an integer (S2, reading)
- **Where:** `Preset.fps: i64` (`export.rs:252`), `export_ui.rs:350/1147` rounds the project rate, and `export_range` uses `Rational::new(fps, 1)`.
- **Effect:** a 30000/1001 project (v1 files, hand edits, a future NTSC option) exports at 30 fps. Audio and length stay right, but the file isn't 29.97, and frame sampling drifts against the preview's frame grid by one frame every ~33 s.
- **Fix (M):** make `Preset.fps` a `Rational` (serde-compatible: accept an integer). Until then, refuse fractional project rates in `repair()` with a clear message.
- **Fixed in [#61](https://github.com/NothingGaming12/Void-Editor/pull/61):** NTSC rates (x000/1001) end to end: `Preset::ntsc` and `Preset::rate()`, `-r 30000/1001` to the encoder, range snapping and frame totals on the exact grid, the size-limit planner keeps NTSC (59.94 halves to 29.97), the queue stores the flag, and the export dialog, Preferences and New Project / Project Settings offer 23.976, 29.97, 59.94 and 119.88. Other fractional project rates still round (no real video rate needs them). No `.void` change. See `docs/history/export.md`. Tests: `crates/engine/tests/containers.rs::an_ntsc_project_exports_at_its_exact_rate` (r_frame_rate 30000/1001, exact frame count and audio length, MP4 and MKV, x264 and VAAPI), plus unit tests in `export::settings`, `export::plan`, `export::process`, `queue`, `export_ui` and `new_project`.

### 13. NaN and infinity pass the clamps (S3, reading)
**Fixed in [#51](https://github.com/NothingGaming12/Void-Editor/pull/51)** (`fix-load-robustness`): see `crates/core/src/repair.rs` and `crates/core/tests/robustness.rs`. The text below is the original finding.

- **Where:** `Transform::clamped` (`project.rs:295`) and every other `f32::clamp`-based `clamped()`: `NaN.clamp(a, b)` is NaN. RON accepts `NaN`/`inf`. `preview_handles.rs:174` divides by `canvas.width()` without a floor.
- **Effect:** a NaN reaches shader uniforms, so a layer vanishes or the frame turns black, with no message.
- **Fix (S):** one helper `finite_or(x, default)` used by every `clamped()`, and `.max(1.0)` on the canvas sizes in drag maths.

### 14. Background results land in the next project (S3, reading)
**Fixed in [#52](https://github.com/NothingGaming12/Void-Editor/pull/52)** (`fix-runtime-safety`): `EditorApp::generation` tags file-dialog answers and speech renders; stale project-bound ones are dropped; see `crates/app/src/file_dialog.rs`. The text below is the original finding.

- **Where:** `session.rs:599` `reset_media` cancels captions, camera, silence, proxies, reverse, thumbnails and waveforms. It does **not** cover the TTS render (`app.rs:497` `add_speech` adds to whatever project is open when the WAV is ready, with the file in the *old* project's `media/` folder), pending file-dialog answers (for example `Purpose::FramePng(at)` or a LUT locate answered after Open), or the sound preview. Freeze frame is safe (it compares the whole clip).
- **Fix (S):** a per-project generation counter. Background results carry it and are dropped on mismatch.

### 15. Chapters file written at start, overwriting silently (S4, reading)
**Fixed in [#52](https://github.com/NothingGaming12/Void-Editor/pull/52)** (`fix-runtime-safety`): The export writes chapters after success via `export::write_chapters_beside` (a unique name, never a replace); see `crates/engine/src/export.rs`. The text below is the original finding.

- **Where:** `queue.rs:476-484` and `export_ui::write_chapters`. `with_extension("txt")` also replaces `video.final.mp4` with `video.final.txt`.
- **Effect:** a cancelled or failed export leaves a `.txt` behind, and an existing `<name>.txt` (perhaps the user's own notes) is overwritten without the replace prompt.
- **Fix (S):** write it after the rename on success, and include it in the dialog's replace check.

### 16. Muted FFmpeg log after a hung probe (S4, reading)
- **Where:** `crates/media/src/backend/detect.rs:210` (`QuietLog`, process-global `av_log_set_level`). `detect_decode` abandons a probe thread after its timeout, but the thread keeps its `QuietLog`.
- **Effect:** FFmpeg errors from playback and export are muted for the rest of the session, so bug reports lose their decode errors.
- **Fix (S):** set the level only around the device-create call, or restore it from the detection thread on timeout.
- **Fixed in [#61](https://github.com/NothingGaming12/Void-Editor/pull/61):** `detect_decode` calls `QuietLog::abandon` when a probe times out: the saved level is restored at once and the abandoned holders (tagged with a generation) no longer count when their threads finish. Test: `backend::tests::an_abandoned_probe_does_not_keep_the_log_muted` (fails without the call).

### 17. Process liveness via `/proc` (S2 on Windows, reading)
- **Where:** `export.rs:638` and `session.rs:49`.
- **Effect:** on Linux, pid reuse after a reboot can make a stale partial or autosave look "alive", so it is kept forever (or an autosave is never offered). On Windows `/proc` doesn't exist, so every pid is "dead": `cleanup_stale` deletes another running instance's partial and its temp dirs, and recovery offers (then deletes) a live window's autosave.
- **Fix (S):** one `void_core`/`void_engine` `process_alive(pid, start_time)` that records the process start time with the pid (Linux: `/proc/<pid>/stat` field 22; Windows: `OpenProcess` + `GetProcessTimes`).
- **Deferred (2026-12-09):** left for the Windows phase, with the rest of `void_media::process`. On Linux the effect is only a kept stale partial or autosave after pid reuse.

### 18. Undo memory and per-edit cost (S4, reading, fixed in R10)
- **Where:** `history.rs:9` stores `(String, Project)`. `EditorApp::edit` clones once and `commit` clones again for `Arc::new(self.project.clone())` (`app.rs:691`, `:759`). CLAUDE.md says "`Arc<Project>` per edit".
- **Effect:** a 450-clip project with recorded camera paths and word-timed captions is several MB, and 500 steps of it is a few GB in the worst case. Each edit costs two deep copies on the UI thread.
- **Fix (M):** keep `Arc<Project>` as the working copy with `Arc::make_mut` in `edit`, so history and the player share the snapshots. This is a refactor in its own right (see the code audit).
- **Fixed (R10, branch `refactor-undo-arc`):** `Project`'s large lists (each track's clips, sources, block lanes) are `void_core::Shared` (copy on write), so a clone is a few reference counts and every snapshot shares what its edit did not change. On a 2,405-clip project 394 undo steps hold 142 MB instead of 575 MB, an edit takes 0.11 ms instead of 0.58 ms and undo/redo copy nothing (`cargo run --release -p void-core --example history_cost`). An `Arc<Project>` working copy alone would still copy the whole project once per edit and keep one full project per step, so it was not used.

### 19. A main-thread panic exits at once (S4, by design)
- **Where:** `crash.rs:185`.
- **Effect:** `on_exit` doesn't run. A running export's ffmpeg dies with the process (PDEATHSIG), its partial is removed at the next start, and edits from the last ≤2 s (`AUTOSAVE_IDLE`) are lost. This is acceptable, but the crash dialog could say that the autosave was restored.

### 20. `nice`/`ionice` required (S2 where missing, reading)
- **Where:** `proxy.rs:666`, `reverse.rs:671`.
- **Effect:** where `ionice` isn't installed (minimal containers, any non-Linux system), every proxy and reverse render fails.
- **Fix (S):** set the priority on the child with `setpriority`/`ioprio_set` in `pre_exec` (Linux) or a priority class (Windows), and run `ffmpeg` directly.
- **Deferred (2026-12-09):** left for the Windows phase (`void_media::process::background_command` is the one place to change).

### 21. Remove silence: cut edges depend on the decoder's first timestamp (S4, verified, fixed)
Found 2026-12-05 while moving to FFmpeg 9.1 (not part of the 2026-11-13 audit).
- **Where:** `engine/src/silence.rs`, `decode_envelope`.
- **Effect:** the 10 ms loudness windows started at the first decoded chunk's timestamp. FFmpeg 9.0 stamps the first AAC frame after an MP4 edit list at 21.3 ms (one 1024-sample frame), 9.1 at 0. The shifted grid changed which side of a gap edge the straddling window fell on, and the inward whole-frame snapping of the cuts turned that into one frame per edge: on the test clip 2.47 s was removed with 9.0 and 2.6 s with 9.1. Cuts were always inside the silence (never into speech), so only up to a frame of silence per edge was left in.
- **Repro:** `crates/engine/tests/silence.rs` run against the 9.0.2 libraries (`LD_LIBRARY_PATH` + `PATH` to an extracted `ffmpeg-2:9.0.2-3` package) and against 9.1.
- **Fix (done):** windows sit on a fixed 10 ms grid from 0 s (`grid_start`); the cuts are now identical with both libraries. The test's expectation `1.6 + 0.8` was also wrong (the 2 s and 1 s gaps less 0.1 s padding per side are 1.8 + 0.8) and only passed within the per-edge tolerance; it now checks each cut.
- **Related test gap:** media tests that need the `ffmpeg` CLI return early (pass) when it fails to run, so a broken CLI (for example a library mismatch) hides them. Consider printing a skip line, or failing when `VOID_REQUIRE_FFMPEG` is set in CI.

### 22. Audio up to one AAC frame early after a seek (S2, verified, fixed)
Found 2026-12-05 while comparing exports made with the FFmpeg 9.0.2 and 9.1 libraries.
- **Where:** `media/src/audio.rs` (`AudioDecoder::convert`) and its readers; `engine/src/audio_render.rs` `next_input` drops `AudioChunk::time` and takes the samples after a seek as starting at the target, as `seek`'s doc promises.
- **Effect:** FFmpeg 9.0 drops the first AAC frame decoded after a seek, so the first chunk started 0 to 1024 samples after the target (labelled correctly, but the renderer ignores the label). Every seek and cut in playback and export then played its audio up to 21.3 ms early. Exports of the same edit with the 9.0.2 and 9.1 libraries were bit-exact apart from a 5.3 to 21.3 ms shift per segment; FFmpeg 9.1 returns the frame, so 9.1 output is the correct one. Silence analysis (#21) saw the same 21.3 ms at the start of a file.
- **Repro:** `crates/media/tests/audio_seek.rs` with the old decoder and the 9.0.2 libraries (`LD_LIBRARY_PATH` and `PATH` to an extracted `ffmpeg-2:9.0.2-3` package): the first chunk after a seek is not at the target.
- **Fix (done):** the decoder fills a gap of up to 0.1 s between the target and a late first frame with silence, so the next chunk always starts at the target (a no-op with 9.1); longer gaps keep their own time.

### 23. MKV + AAC video exports fail the frame-count check (S2, verified)
Found while verifying refactor R8 (`refactor-split-export`); present on `main` at fa9e402, not changed by the refactor.

- **Where:** `export/verify.rs` (`encode_with`) accepts a file only if `void_media::probe` reports exactly the expected frame count. Matroska stores no frame count, so `probe` (`crates/media/src/probe.rs:91`) estimates it as the *container* duration × fps, rounded. The container duration includes the AAC track, which ends a little after the video (encoder padding), so the estimate is one frame too many.
- **Repro:** export `trans-all.void` (`void-bench transitions`, 36 s at 60 fps) through the render queue to an `.mkv` with the default soundtrack (AAC), Shorts 1080×1920, `Framing::Fit` with a blurred fill: the job ends `Failed("exported file has 2161 frames, expected 2160")` and no file is kept. The same project to `.mp4` passes. Reproduced on `main` and on the R8 branch with a throwaway harness.
- **Fix (S):** for the check, count the video stream's own duration (the stream's `duration` or the last packet's pts) instead of the container's, or count packets of the video stream (`ffprobe -count_packets` equivalent) when the container has no frame count.
- **Fixed in [#61](https://github.com/NothingGaming12/Void-Editor/pull/61):** the check uses `void_media::count_video_frames`: the container's own count where it stores one (MP4, MOV), else the video stream's packets counted (a demux pass, no decoding). It is exact, so a single dropped or extra frame still fails. Tests: `crates/engine/tests/containers.rs` (MP4, MKV and MOV exports with AAC, x264 and VAAPI H.264; the MKV case failed with "241 frames, expected 240" before) and `crates/media/tests/frame_count.rs` (MP4, MKV, MOV and WebM files, with and without audio, and one frame short). The app has no WebM export container; WebM is covered at the counting level only.

### 24. Registry entry left when the temp folder can't be created (S4, reading)
Found while moving the code in R8; not fixed there (structural refactor only).

- **Where:** `export/mod.rs` (`run`): `register(&partial)` runs before `std::fs::create_dir_all(&tmp)?`, and that `?` returns before `with_cleanup` and `unregister`.
- **Effect:** the `<pid>\t<partial>` line stays in `in-progress.txt` until the next start (`cleanup_stale` then tries to remove a partial that was never written). Harmless, but the registry is wrong for the rest of the session.
- **Fix (S):** create the temp folder before `register`, or unregister on that error.
- **Fixed in [#61](https://github.com/NothingGaming12/Void-Editor/pull/61):** `export::process::begin_job` creates the temp folder first and registers the partial only once it exists. Test: `export::process::tests::a_temp_folder_that_cannot_be_made_registers_nothing` (fails with the old order).

### 25. Media-list drops on the timeline are lost (S3, verified, fixed)
Found while adding drop tests in the timeline refactor (R7); fixed there with a one-line guard because it is one line and obvious.

- **Where:** `app/timeline/drop.rs` (before R7, the end of `Timeline::show`): the release of a `SoundDrag` is checked before the release of a `SourceId`. egui 0.37's `Response::dnd_release_payload::<T>` calls `DragAndDrop::take_payload`, which takes the payload out *before* the type check, so a `SourceId` payload is dropped by the sound check and the media check finds nothing.
- **Effect:** dragging a clip from the media list onto the timeline draws the drop line but places nothing (since #31 added the Sounds tab). Sounds drop fine because they are checked first.
- **Fix (S, done):** ask for a sound only when `DragAndDrop::has_payload_of_type::<SoundDrag>` holds. Test: `timeline::gesture_tests::input::dropping_media_places_it_snapped_on_the_video_row_under_the_pointer` (fails without the guard).

### 26. Empty tracks left behind by a clip drag (S3, verified, fixed)
Reported 2026-12-09.

- **Where:** `core/src/edit.rs` `move_clips` creates tracks when a clip is dragged past the last one and nothing ever removed them.
- **Effect:** dragging OBS clips (several linked audio clips) down past A4 makes A5, A6, ...; dragging them back up left the empty tracks for good.
- **Fix (done, #61):** a track made by a move is flagged `Track::implicit` (a defaulted field, written only when set, so old files re-save unchanged and an old build ignores it harmlessly; no format bump). `move_clips` ends with `prune_implicit_tracks`, which removes flagged tracks that are empty and renumbers the rest. The live preview is recomputed from the committed project every frame, so a track the clip passes through or leaves disappears during the same drag; the release commits the same project as one undo step, and undo/redo restore the exact track set (snapshots). Tracks from + Video / + Audio, from placing media, and flagged tracks that still hold a clip stay. Tests: `timeline::gesture_tests::tracks`, `edit::tests::tracks_a_move_created_are_removed_once_empty`.
- **Decision:** pruning runs only on moves (the gesture that creates such tracks). Deleting the last clip on a drag-made track keeps the track until the next move, so a delete never shifts rows under the pointer.

### 27. Track row mapping off by one with the blur and shake lanes (S3, verified, fixed)
Reported 2026-12-09.

- **Where:** `app/timeline/layout.rs` `track_deltas` assumed one effect-lane row (zoom) above the tracks; the blur lane (and the shake lane when shown) were added later.
- **Effect:** dragging a clip from V2 down onto V1 left it on V2; audio moves were off by one at the bottom (the last row counted as "past the last").
- **Fix (done, #61):** count every row without a track above the first track. Tests: `timeline::gesture_tests::tracks::{video,audio}_clip_moves_between_*_tracks_with_any_lanes_shown` (with and without the shake lane and two blur sub-lanes).

## Areas checked with no finding
- **Size-limit planner** (`size_fit.rs`): guards an empty or zero range, fps ≥ 1 and audio ≥ 1, the retry count is bounded, the partial is reused per attempt and removed on failure.
- **Ramps**: `PIECE_SECONDS × fps` is floored at one frame. `merge_ramp`'s `unwrap`s only run on non-empty piece lists (`ramp_pieces` and `fit_ramps` drop empty ramps).
- **Shapes**: the uniform pool grows to the peak shape count and is reused. An empty shape list returns before any GPU work.
- **Zoom/blur/shake ops**: every `unwrap` follows a successful lookup of the same id.
- **Update checker**: `curl -q` is the first argument (no `.curlrc`), HTTPS only, release links are checked against the repository URL, failures are silent and retried.
- **Crash hook**: re-entrancy guard, `try_lock` on the log and backends, and a `catch_unwind` around the report.
- **Child processes**: ffmpeg (export, proxy, reverse), curl (models) and the probes all read stderr on a thread (no pipe deadlock) and set `PR_SET_PDEATHSIG`. The probe encoders are killed on timeout.
- **Export cancel/disk full**: errors remove the partial, unregister it and delete the temp dir.
