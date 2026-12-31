# Usage

- **Title bar (top):** the File, Edit, View and Help menus, the project name (with `•` while there are unsaved changes), **Export** and the window buttons. Preferences > Appearance > Title bar switches to your system's title bar instead (best on tiling window managers).
- **Tool bar (between the preview and the timeline):** split, delete and ripple delete; transition, zoom, blur and shake; text, shape, text to speech, captions, remove silence and bleep (hover a button for its shortcut); transport and the time; on the right, snapping, smart guides, proxies, scrub audio and fitting the timeline.
- **Media list (left):** imported files, with **Import** and a **Media | Sounds** tab strip. Drag one onto the timeline, or double-click it to append. Files dropped on the window are imported (a `.void` file opens).
- **Timeline (bottom):**
  - Drag on the ruler or empty space to scrub. Drag clips to move them, and drag clip edges to trim. Hold Ctrl while trimming for a ripple trim; hold Alt to move a clip without its linked audio.
  - **Zoom and blur lanes:** Shift-click blocks, or drag a box from empty lane space, to select several (for example a blur in each sub-lane). Dragging one moves them all; dragging an edge resizes them all by the same amount, stopping where the first would hit a neighbour.
  - Wheel pans, Ctrl+wheel zooms, Shift+wheel scrolls tracks.
- **Properties (right):** details of the selected clip.

Common shortcuts. **Press F1 (or `?`) in the app for the full list**, searchable by action or key. To rebind, open **Preferences → Keyboard** (Ctrl+, or **Change shortcuts…** in the F1 window): click a key cap and press a new combination (Esc cancels, Backspace clears; a key already in use offers Swap / Replace / Cancel; Reset per action or Reset all). Changes are saved to `keymap.toml` at once.

| Key | Action |
|---|---|
| Space | Play / pause |
| ← / → | Previous / next frame (Shift: 1 second) |
| ↑ / ↓ | Previous / next edit point |
| S | Split at playhead |
| Q / W | Ripple-trim clip start / end to playhead |
| Delete / Shift+Delete | Delete (leave gap) / ripple delete |
| Ctrl+Z / Ctrl+Shift+Z | Undo / redo |
| Ctrl+H | Undo history window |
| M / Ctrl+Left / Ctrl+Right | Add marker at the playhead / previous / next marker |
| Shift+F | Freeze frame (hold the frame under the playhead) |
| Ctrl+Shift+P | Save the frame under the playhead as a PNG |
| Ctrl+] / Ctrl+[ | Clip speed faster / slower |
| Ctrl+Alt+C / Ctrl+Alt+V | Copy / paste the color correction of a clip |
| Shift+G | Color before / after (preview only) |
| Shift+R | Speed ramp dialog (slow-mo dip, speed-up, ease in / out, hit-slow) |
| Ctrl+R / Ctrl+Alt+R | Reverse the clip on / off, with its linked audio / that clip only |
| Shift+T | Text to speech (espeak-ng) at the playhead |
| Ctrl+Shift+B | Bleep dialog: a generated tone at the playhead |
| Ctrl+Shift+C | Generate captions from an audio track (whisper, offline) |
| Ctrl+Shift+X | Remove silence: analyse audio and cut the quiet parts |
| Shift+B | Bleep selection: mute the in/out range (or the selected audio) and put a bleep over it |
| Ctrl+D | Add a transition (cuts between the selected clips, else the cut nearest the playhead); with no cut, a fade from or to black at a free clip edge |
| Z / Shift+Z | Add zoom block / edit its focus on the unzoomed frame or review the zoom |
| R | Record camera: the selected zoom block's focus follows the mouse while it plays (hold and release, or press again, to stop) |
| Ctrl+Shift+R | Record camera with a countdown first (Esc cancels) |
| B / Shift+K | Add blur block / chroma key on or off for the selected clips |
| J | Add a shake block at the playhead |
| N | Toggle snapping |
| Shift+S | Audio while scrubbing on/off |
| = / - / \ | Zoom in / out / fit timeline |
| Alt+= / Alt+- / Alt+0 | Taller / shorter / normal tracks (also Alt + wheel, and the slider left of the ruler) |
| Ctrl+S / Ctrl+Shift+S | Save / save as |
| Ctrl+O / Ctrl+N | Open / new project |
| Ctrl+I | Import |
| I / O / Alt+X | Mark in / mark out / clear marks |
| Ctrl+M | Export |
| Ctrl+, | Preferences |
| F3 | Performance overlay |
