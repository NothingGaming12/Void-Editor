# Timeline engine, editing model and cut-heavy playback

Phase 2 and 3 design plus the cut-heavy stutter fix. Moved verbatim out of CLAUDE.md; see [README](README.md). The text is unchanged.

## Timeline engine (Phase 2)
- `Player::set_project(Arc<Project>)` sends a snapshot to both workers after every change (`EditorApp::commit`, where undo snapshots will hook in).
- **Video worker** (`engine/src/video_thread.rs`): resolves `top_video_at(t)` → source frame. Playback decodes forward (a 120 fps source on a 60 fps timeline decodes and drops every other frame). Gaps send `None`, which shows as black.
- **Scrubbing**, latest-wins, in order:
  1. Exact cache hit.
  2. Nearest cached frame within 0.5 s, shown immediately.
  3. Decode forward only if **no keyframe lies between** the decoder position and the target (`VideoDecoder::can_decode_forward_to`, using the container index). Otherwise seek to the target's keyframe and show it at once.
  4. Preview frames every 30 ms while decoding toward the target. Newer targets *retarget* the running decode when reachable by the same rule.
- **Frame cache**: CPU LRU of `Arc<VideoFrame>` keyed by (source, source frame), 1.5 GB budget, plus an ordered key set for nearest lookups. Only scrub frames are cached; playback frames are not.
- **Frame buffer pool** in `void_media::frame`: 1080p planes exceed the malloc mmap threshold, so per-frame allocation meant mmap/munmap and page faults at 120 fps.
- Decode → UI queue holds 32 frames (533 ms at 60 fps, 266 ms at 120 fps). Player paused-mode shows any frame from the current *or newer* generation.
- **Audio worker**: one `AudioDecoder` reader per clip, re-seeked when its position drifts more than 2 ms. All audio tracks are summed at unity gain, then clamped. It always renders, silence included, so the device clock drives playback.
- **Thumbnails**: a separate worker takes keyframe thumbnails at 128×72, coarse to fine (8, 32, 128 … slots, at most 1000 per source, at least 1 s apart). The UI uploads at most 8 per frame.

## Editing model (Phase 3)
- **Edit ops** live in `void_core::edit` as pure functions on `Project`, unit-tested: `split`, `split_all_at`, `trim(edge, to, ripple)`, `delete`, `ripple_delete`, `move_clips(ids, Δt, video_tracks, audio_tracks)`, `shift_after`, `with_links`, `edit_points`.
- **Links:** operations expand to link groups (video plus its audio streams), so trims and splits keep them in sync. Split halves get a *new* shared link id.
- **Ripple = sync-lock:** ripple edits shift clips after the edit point on **all** tracks, so overlays and SFX stay aligned. A ripple that would collide on any track is reduced to the largest amount that fits; it never overwrites.
- **Ripple start** (Q, or Ctrl+drag on a start edge) keeps the clip's position and trims its head; later clips shift left.
- **Normal trims** stop at neighbours and at source media bounds, with a minimum of 1 frame.
- **Moves** never overwrite. Overlapping drops are rejected (red ghost outline), and dragging above the top track adds a new one. Overwrite/insert edit modes may come later.
- **Snapping** (N to toggle) targets clip edges, the playhead and 0, within 8 px. Trims and moves are always frame-quantised.
- **Undo** (`app::history`): whole-project snapshots before each edit, with a 500-step limit and labels shown in the status line. All edits go through `EditorApp::edit(label, f)` or `apply_edited` (timeline gestures), then `commit()` pushes the snapshot to the engine.
- **Keymap** (`app::keymap`): the `actions!` table holds id, group, label and default bindings. `~/.config/void-editor/keymap.toml` uses `[bindings] split = ["S", "Ctrl+K"]` and replaces an action's bindings. Matching uses exact modifiers. Conflicts and parse errors are logged. The cheat sheet is generated from the same table.
- **Gesture tests** (`timeline::gesture_tests`) drive the real widget headlessly with synthetic pointer events: trim, ripple trim, move with snapping, overlap rejection, drag onto a new track, click select/seek.

## Cut-heavy playback (fix-cut-playback-stutter)
**Symptom:** `short.void` / `long.void` from `void-bench project` (the dual-audio 199 Mbit/s clip and the CBR 80 clip alternating, a cut every 6–12 s) played with late frames, catch-ups (video skipping ahead, 115–200 frames never shown per 30 s), the frame queue running empty and audio underruns. Single clips played clean from 0 s. Three causes, all measured:
1. **Video, main cause: cuts land in sections hardware can't decode in real time.** The dual-audio clip's 120 s section is ~430 KB/frame, ~440 Mbit/s, against a VAAPI bitstream ceiling of ~170–210 Mbit/s. A single clip ramps into heavy sections gradually, and the measured `DecoderPolicy` switched to software in time. A cut jumps straight in, and the policy needs 120 warm-up + 120 measured frames: 4–5 s of catch-ups first. The perf window also still held cheap frames from the clip's earlier stretch.
2. **Video: clip entry costs a keyframe seek plus up to a GOP of decoding** (119 frames at 120 fps with a 1 s GOP): measured 400–520 ms entering the heavy section mid-GOP on software, against a 533 ms frame queue.
3. **Audio: every cut opened two `AudioDecoder`s on the realtime audio thread**, 15–45 ms each on the 9 GB file (92 ms worst chunk), with only 150 ms queued. Separately, the first callback after Play found an empty queue: the device started on the first video frame, before the audio thread had rendered (it acknowledged the seek before rendering).

**Fixes:**
- **Bitrate look-ahead** (`check_bitrate`, `video_thread.rs`): on clip entry, on the next clip's pre-roll, and once per second while playing on an undecided hardware choice, `VideoDecoder::bitrate_between` sums packet sizes for the next 2 s from the container index (no I/O). Above `HW_BITSTREAM_LIMIT` (150 Mbit/s, under the measured ceiling) the source moves to software *before* the heavy stretch. A measured `DecoderPolicy` decision is never overridden, and the measured policy still catches slower hardware. The perf window restarts on clip entry, but not on catch-up seeks: resetting there kept the measurement from ever completing (single clip from 100 s: LATE 52 during development).
- **Pre-roll** (`Preroll`, `preroll_step`): whenever the frame queue is full, the worker spends the spare time positioning the next cut's decoder (`next_cut`, within 3 s): open, keyframe seek, then one frame per step up to the entry frame. A different media's decoder is positioned in place. The same media (a cut within one recording) gets its own second decoder instance, swapped in at the cut. Errors are logged and fall back to the normal seek.
- **Audio prefetch** (`TimelineAudio::enable_prefetch`/`prefetch`, realtime worker only): a helper thread opens readers for audio clips starting within 2 s, seeks them to the clip start and pre-decodes 0.25 s. The test `prefetched_cut_matches_direct_render` checks they produce bit-identical samples (a 10 ms mis-seek fails it). Export renders offline and doesn't use it.
- **Play start waits for audio:** the audio thread acknowledges a seek only once its queue is primed, and the player starts the device once the first frame is decoded *and* the ack is in.
- New stat: `worst chunk` (worst audio chunk render time) next to mixer CPU in the bench report.

**Results** (60 fps timeline, `--bench-play`, before → after; "mid-GOP" variants move every in-point +0.9 s so each entry decodes ~108 frames; "same-media" is short-midgop with all clips from the dual-audio clip):
| Timeline | Late | Frames shown / due | Catch-ups | Queue min | Decode max | Underruns |
|---|---|---|---|---|---|---|
| short.void, 30 s (×2) | 7–9 → **0** | 1572–1625 → **1740** / 1740 | 4–5 → **0** | 0 → **29** | 616–849 → **64–70 ms** | 2 → **0** |
| short mid-GOP, 40 s | 2 → **0** | 2215 → **2340** / 2340 | 2 → **0** | 0 → **30** | 1284 → **71 ms** | 0 → 0 |
| short same-media mid-GOP, 40 s | 4 → **0** | 2142 → **2340** / 2340 | 4 → **0** | 0 → **23** | 1219 → **123 ms** | 0 → 0 |
| long.void 0–180 s | 9 → **0** | 10590 → **10740** / 10740 | 5 → **0** | 0 → **29** | 792 → **70 ms** | 0 → 0 |
| long.void 600–720 s | 9 → **0** | 6952 → **7140** / 7140 | 6 → **0** | 0 → **30** | 837 → **74 ms** | 1 → **0** |
| long mid-GOP 0–180 s | 4 → **0** | 10540 → **10739** / 10740 | 4 → **0** | 0 → **29** | 1192 → **74 ms** | 0 → 0 |
| dual-audio clip alone from 100 s, 20 s | 0 → 0 | 1140 / 1140 | 0 | 3 → **29** | 65 → 67 ms | 4 → **0** |
| dual-audio clip alone 0–120 s (ramp) | 0 → 0 | 7140 / 7140 | 0 | 0 → **24** | 61 → 58 ms | 1 → **0** |

- Worst audio chunk: 92 ms → **12–24 ms** (the queue holds 150 ms). Mixer CPU 1.2–1.6% → 0.6–0.8% of a core (decoder opens moved to the helper thread). A/V offset within ±7 ms throughout.
- Remaining decode max (~60–70 ms) is single heavy software frames on the 440 Mbit/s section. The queue absorbs them.
- Every test clip alone (`--bench-play 15`): LATE 0, queue min 32–33, 0 underruns, decode max 8–29 ms, 0 decoder switches (they stay on hardware).
- The bench's `decode max` in `--bench-log` runs covers only the last second (the per-second log resets it). Read the per-second column there.

## Release frame flash (design-restyle-1 bug batch, PR #63)
- On the frame a drag ends, `gesture::release` used to *take* `live.preview` before returning the `TimelineAction::Edit`. That frame then drew `base` (the project before the edit), and the app applied the edit only after `show` returned, so the item flashed at its old place for one frame. It was pre-existing on main. The release now clones the preview, which is cheap because the big lists are shared copy-on-write, and the preview keeps being drawn until the edit is applied. Test: `gesture_tests/release.rs` drives clip move, trim, zoom/blur move and shake resize through release frame by frame, app-style (draw, then apply), and asserts that no frame draws the old position. It uses a test-only `drawn` trace in `TimelineView`.

## Files with one tick per frame (looks-aero-pixel)
- OBS writes some MP4s with a time base of 1/120, one tick per frame. `only_keyframes_at` (since #118) checks for all-intra files by looking half a frame past a keyframe; in that time base half a frame rounds to the keyframe itself, so every such file looked all-intra. Playback on a 60 fps timeline, and export, then went back to the start of the GOP for every picture.
- Hardware decoding measured 36 ms a picture that way, over the budget, so the adaptive policy moved to software, which was as slow. The overlay's "software h264" was the result, not the cause. It was the same on `main` and in every look.
- Fix: look at least one whole tick on. Tests in `crates/media/tests/frame_count.rs`. The owner's clip, 20 s, 1140 pictures due: 398 presented and LATE 33 before, 1140 and LATE 0 after, on D3D11VA.

## Track height (looks-aero-pixel)
- `Settings::track_height` (0.4 to 2, 1 = the old heights) scales the video and audio rows; the zoom, blur and shake lanes keep theirs. An audio row is never under 24 points.
- Changed by the slider left of the ruler, Alt + wheel, Alt+= / Alt+- / Alt+0, the View menu and Preferences. Dragging saves once, when the pointer is released.
- An audio header too low for two lines puts the name, mute, solo and volume on one.
- In Cozy Pixel `same_height` turns the default look's points into whole art pixels of the same height on screen, rounded down, so its rows are never taller (tested at four scales).

## Gaps in variable frame rate files
A screen or phone capture stores no frame while nothing changes. Inside such a gap no frame covers the timeline position (`VideoDecoder::current_covers` allowed one average frame), so the worker decoded the frame after the gap and showed that. For the next timeline frame, still in the gap, the decoder now stood *past* the target: `can_decode_forward_to` said no and it went back to the last keyframe and decoded everything since, for every single picture, to arrive at the same frame. Export did the same work, only slower instead of dropping frames.

The decoder now remembers where the frame before ended (`shown_from`, or the target of the last seek), and the frame after a gap counts as current for all of it. Nothing about *which* frame is shown changes, so exports stay byte-identical.

Synthetic 1080p file, 614 frames in 20 s with gaps of 0.7 s and stretches at a third of the rate, GOP 250, `--bench-play 12` (660 frames due):

| | main | with the fix |
|---|---|---|
| H.264 | 140 shown, LATE 4, 2 catch-ups, 1 underrun, decode max 252 ms | 660 shown, LATE 0, 0 catch-ups, 0 underruns, decode max 4 ms |
| HEVC | 98 shown, LATE 7, 2 catch-ups | 660 shown, LATE 0, 0 catch-ups, decode max 5 ms |
| export of 9 s (H.264) | 21.6 s | 5.2 s, same bytes |

**Left as it is:** in a gap the *next* picture is shown early, where most players hold the one before (up to 0.7 s early in this file). Scrubbing, playback and export agree on it; changing it would change existing exports.
