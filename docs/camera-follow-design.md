# Camera follow (feat-camera-follow)

A zoom block whose focus moves over time, driven by hand: recorded live with
the mouse, or a glide from a start point to an end point. No keyframes, no
point list to edit.

Written before the implementation; "Decisions" records each choice made
while the owner was away, with the reason. The rule for every choice: the
safest option for playback, then the simplest.

## Data model

**Extend `ZoomBlock`, not a new block kind.** A camera that follows something
*is* a zoom (amount, ease in/out, the same window maths); a separate kind
would duplicate the lane, the ops, the drags and the renderer hook. The block
gains one optional field:

```rust
pub struct ZoomBlock {
    // … id, start, duration, amount, ease_in, ease_out, focus (unchanged)
    #[serde(default, skip_serializing_if = Option::is_none)]
    pub motion: Option<FocusMotion>,
}

pub enum FocusMotion {
    /// Start focus → end focus, smootherstep over the full-zoom hold.
    Glide { from: [f32; 2], to: [f32; 2] },
    /// A recorded path.
    Path(FocusPath),
}

pub struct FocusPath {
    /// Simplified samples, sorted by time. Times are relative to the block's
    /// start (may lie outside the block after a trim: kept, not cut).
    pub points: Vec<FocusPoint>,     // FocusPoint(Time, x, y), a RON tuple
    pub smoothing: f32,              // 0…1, applied when sampled
    pub offset: [f32; 2],            // hand nudge, frame fractions
    pub scale: f32,                  // 0…2, how far it moves about its centre
}
```

`motion: None` is today's fixed focus (`focus`), so every existing block is
unchanged and writes nothing new. A path is compact: the recorder keeps one
sample per displayed frame and the simplifier (Ramer–Douglas–Peucker on the
deviation in x/y at a point's time, tolerance 0.001 of the frame) drops what
a straight line already describes; a calm 10 s track is tens of points.

### Edits

The path is stored in **timeline time relative to the block's start**, so:
- **Move / ripple / sync-lock shifts** (`move_zoom`, `shift_zooms`, multi-block
  moves) move the block and its path together: nothing to do.
- **Trims** change `start` without moving what is on screen: the start trim
  and the head cut in `fit_zooms` re-base the points by the change
  (`ZoomBlock::rebase`). Points outside the block are kept, so trimming back
  out restores them; sampling holds the first/last point beyond the ends.
- **Split**: clip splits don't touch the zoom lane; zoom blocks have no split
  op (not added here).
- **Speed changes, speed ramps, reverse** change what the *footage* under the
  block shows, not the timeline: the block stays where it is (or moves whole
  when the edit ripples it), so the path keeps its timeline times. If the
  footage under a recorded block is re-timed, the subject moves at different
  times and the path should be re-recorded (whole block or the changed
  range). Stretching the path with the footage was rejected: a block can span
  several clips with different speeds, ramps and reverses, and mapping the
  path through all of them is a lot of code for a rare edit.
- A ripple cut *through* a block (remove silence, ripple delete inside it)
  keeps the block and its path in place, as it does today for the focus.

## Sampling (one function for preview and export)

`ZoomBlock::focus_at(t)` → `ZoomBlock::view(t)` → `Project::zoom_view_at(t)`,
which both the preview (`EditorApp::zoom_view`, at the playhead quantised to
a timeline frame) and the export (`composite_frame`, at each output frame
time) already call. Nothing else in the renderer changes: the zoom is still
the `window` every layer is sampled through.

- **Glide**: `from + (to − from) · smootherstep(u)`, `u` over the full-zoom
  hold (`start + ease_in … end − ease_out`), so the camera zooms in on the
  start point, pans, and zooms out from the end point. With no hold, over the
  whole block.
- **Path**: Gaussian smoothing of the piecewise-linear path, evaluated at `t`
  with 33 fixed taps over ±3σ, σ = `smoothing` × 0.5 s (0 = the raw path).
  Each tap is a binary search plus a lerp: O(33 log n), microseconds, once
  per UI frame. Symmetric smoothing adds no lag. Then the hand adjustment:
  `centre + scale · (p − centre) + offset`, `centre` = the time-weighted mean
  of the path; then clamped to the frame. Changing smoothing, offset or scale
  never touches the points, so the slider works without re-recording.
- **Deterministic**: pure f64 maths on integer flicks and the stored f32
  points; the same `t` gives the same window in the preview, the export and
  after a save/load (tested bit for bit).
- **Zoom amount and eases**: unchanged maths (`view_at(amount, focus, e)`); the
  focus is now `focus_at(t)` instead of a constant. The window still never
  leaves the frame at any focus and any ease progress.
- **Crop, Shorts framing, dual-export crop**: the zoom window is composed
  with the framing window exactly as before (`zoom_window(window, view)`), so
  all three follow the moving focus with no special case.
- **Blur regions** are canvas fractions mapped through the same window: they
  stay on the content under a moving camera, as under a fixed zoom.
- **Shake** runs on the finished composite after the zoom, so a shake block
  shakes the moving camera.

## Live record

With one zoom block selected: **Record camera** (`R`, remappable; the button
in the zoom properties) starts recording. The preview shows the **unzoomed**
frame with the focus rectangle under the pointer (showing the zoomed result
would move the picture under the mouse and feed back into the pointer).

- **Range**: the in/out marks where they overlap the block, else the whole
  block. Playback starts a short pre-roll before the range (1 s of wall time,
  so 1 s / 0.5 s / 0.25 s of timeline at 100 / 50 / 25 %) to give time to put
  the pointer on the subject, and stops by itself at the range's end.
- **Speed** (100 / 50 / 25 %, a segmented control next to the button,
  remembered in `settings.toml`):
  - 100 % is ordinary playback (`Player::play`, audio clock, originals).
  - 50 % and 25 % don't touch the engine: the app moves the playhead itself
    (`rate × wall time` per UI frame) through `Player::seek`, the scrub path,
    which shows proxy frames within about one UI frame and swaps to originals
    at rest. Audio is silent (scrub audio is switched off for the take and
    restored). Adding a variable playback rate to the audio-clocked player
    would touch the most sensitive code in the program for one feature; the
    scrub path is already benchmarked at 1 UI frame of lag.
- **Mapping samples to time**: each UI frame takes the pointer position (frame
  fractions, clamped to the frame; the last position if the pointer left the
  window) and stamps it with the timeline time of the **picture on screen**
  (`Player::shown_time`, quantised to a timeline frame), because that is what
  the user is reacting to, not the clock.
  - **Stalled frame** (the same picture on screen for several UI frames): one
    sample per displayed frame; the latest pointer position replaces the
    earlier ones for that frame (the user's most recent reaction to it).
  - **Skipped frames**: nothing is invented; the path is piecewise linear
    between the samples it has.
  - Times going backwards (a late frame from before a seek) are ignored.
  - Samples outside the range (the pre-roll) are dropped.
- **Stop**: releasing the key after holding it (> 0.35 s), pressing it again,
  Esc, Space, or reaching the range end. The take becomes one undo step
  "Record camera". A take with fewer than 2 samples changes nothing.
- **Re-recording a sub-range** (marks inside the block) replaces only that
  part: a block without a path first gets its current motion baked into a path
  (fixed focus → its point; glide → sampled per frame and simplified), the
  existing offset/scale are baked into the points (identity afterwards, so
  nothing moves), the points inside the range are replaced by the take, and
  the take is cross-faded into the old path over its first and last 0.2 s so
  the seams don't jump. Recording the whole block replaces the path and resets
  offset and scale.
- After a take the recorded path is simplified; smoothing (default 0.35) is
  applied at sampling time.

## Start and end focus

"Start → end" in the block's focus mode switch. The preview (paused, edit
view) draws both rectangles labelled A and B joined by a line. Drag a
rectangle to move that point, a corner to change the amount, click to put the
point nearer in time to the playhead (A in the first half of the block, B in
the second) where clicked. Switching to it starts from the current focus.

## Hand adjust

For a recorded path: **Offset X / Y** (%) and **Scale** (% of the recorded
movement about the path's centre, 0–200 %) and **Smoothing** (0–100 %) in the
properties; dragging inside the rectangle on the preview nudges the offset.
No individual points are edited.

## UI and shortcuts

- Properties of a zoom block: *Focus*: segmented **Fixed | Start → end | Path**
  (Path only once something is recorded), then the mode's fields; **Record
  camera** with the speed segmented control; the preview shows the path as a
  line with the current focus rectangle.
- `record_camera` (`R`, group "Zoom", remappable, in the F1 sheet and the Edit
  menu).
- Timeline: a block with motion shows "· path" or "· glide" after its amount.

## File format

**v18**: only adds `ZoomBlock::motion` (absent = fixed focus). v2–v17 parse
with the current structs. A v17 build would ignore the field (serde skips
unknown fields) and show a fixed zoom, so v18 is refused by older builds.
Fixture `crates/core/tests/fixtures/v17.void` from the real v17 build (main at
9675944, `void-bench zoom` zoom-few, paths rewritten to `/clips/`).

## Decisions (made autonomously)

1. **Extend `ZoomBlock`** rather than a new block kind: one lane, one set of
   ops and drags, one renderer hook; existing blocks unchanged.
2. **Path in block-relative timeline time**, kept (not cut) outside the block
   after trims: survives moves and ripples with no code, trims with one
   re-base, and trimming back restores the path.
3. **Smoothing at sampling time** (Gaussian, fixed taps) over a simplified
   raw path, so the slider needs no re-record and costs microseconds.
4. **Reduced-speed recording through the scrub path**, not a new playback
   rate in the player: no change to decode, audio clock or A/V sync.
5. **Samples stamped with the shown frame's time**, one per displayed frame,
   latest wins on a stall: what the user reacts to, and deterministic replay.
6. **No path re-timing on speed/ramp/reverse edits** under a block: re-record
   instead (documented above).
7. **Offset/scale only for recorded paths**; a glide's two points are edited
   directly.
8. **Glide eases over the full-zoom hold**, so zoom-in lands on the start
   point and zoom-out leaves from the end point.
