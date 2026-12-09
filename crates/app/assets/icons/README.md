# Icons

The editor's icon set: SVG sources, embedded in the binary and rasterized at the exact physical pixel size they are shown at (`crates/app/src/icons/`). Rules, sizes and the pipeline are in [docs/design-system.md](../../../../docs/design-system.md#6-icons).

## Sources

| What | Source | Licence |
|---|---|---|
| Phosphor Icons, regular weight (stroke SVGs) and `play-fill`, `pause-fill` | [phosphor-icons/core](https://github.com/phosphor-icons/core) at commit `2b75f3ad12b420c9504ef05df8d2564a28f8500e`, folders `raw/regular/` and `raw/fill/`; downloaded 2026-12-09 as `https://codeload.github.com/phosphor-icons/core/tar.gz/2b75f3ad12b420c9504ef05df8d2564a28f8500e` (sha256 `0af5d95aa1a57d8f47ef4dbe93623bf18743e233a5fe428519fc0ab3d097696b`) | MIT, Copyright (c) 2023 Phosphor Icons ([LICENSE](LICENSE)) |
| `custom-*.svg` | drawn for Void Editor on Phosphor's grid (256 units, 16-unit round strokes) | CC0 1.0 |

The `raw/` SVGs are used rather than the npm package (`@phosphor-icons/core` 2.1.1, whose `assets/` are outlined fills) because the raw files keep the strokes, which the rasterizer snaps to whole pixels. The Phosphor files here are byte-identical to the upstream files (hashes below). Lucide (`lucide-static` 1.89.0, ISC) and Phosphor duotone were downloaded for the evaluation only and are not in the repo.

## Adding an icon

1. Copy the SVG from `raw/regular/` of the same Phosphor commit (or draw a `custom-` one on the same grid: 256 viewBox, `stroke-width="16"`, round caps and joins, a short comment saying what it shows and `CC0`).
2. Add a line to `icon_set!` in `crates/app/src/icons/mod.rs` and a row to Files below. The tests check that every icon parses, uses 16-unit strokes, rasterizes crisply at 14, 16 and 18 px and is optically centred; if `every_icon_is_optically_centred` fails, add an `@ (dx, dy)` offset and a row to Optical centring. Check it on the icon sheet (`void-editor --icon-sheet out.png`).

## Optical centring

Icons are drawn centred in their cell, so in a row (tool bar, transport, track headers, menus) they line up only if each one's *optical* centre is the cell centre. The optical centre used here is the midpoint of the ink's bounding box (pixels at least a quarter covered) and its centroid: the box alone calls a top-heavy T or a play triangle centred, the centroid alone pushes a tray's arrow off. Icons whose optical centre is more than about 3 design units (0.2 px at 16 px) off are moved by an offset in design units (x right, y down) given in `icon_set!` as `Name => "file" @ (dx, dy)`. The offset is applied before hinting, so stems still land on the pixel grid; the SVG files stay byte-identical to upstream. The test `every_icon_is_optically_centred` fails if any icon's optical centre drifts more than 1 px from its cell centre at 14, 16 or 18 px at scale 1, 1.25, 1.5 or 2.

| Icon | File | Offset (units) | Why | Worst drift before | After |
|---|---|---|---|---|---|
| `Play` | `play-fill` | (-12, 0) | triangle: the box is 24 units right of centre (Phosphor centres the centroid); moved halfway back | 1.7 px | 0.5 px |
| `PrevEdit` | `caret-double-left` | (7, 0) | both carets point left, ink piles up on the left | 0.99 px | 0.79 px |
| `NextEdit` | `caret-double-right` | (-7, 0) | mirror of PrevEdit | 1.0 px | 0.8 px |
| `Split` | `scissors` | (7, 0) | the handles' rings weigh the left side | 1.2 px | 0.52 px |
| `RippleDelete` | `arrow-line-left` | (13, 0) | the bar and arrowhead sit on the left | 1.8 px | 0.63 px |
| `Trash` | `trash` | (0, 8) | the lid sticks out 16 units above the can | 1.5 px | 0.51 px |
| `Text` | `text-t` | (0, 10) | the heavy top bar and thin foot make it top-heavy: it sat high in the tool bar | 1.4 px | 0.42 px |
| `Speech` | `user-sound` | (-8, 0) | the sound waves extend it to the right | 1.4 px | 0.64 px |
| `Captions` | `subtitles` | (0, -3) | the text lines sit in the lower half | 0.5 px | 0.43 px |
| `Audio` | `speaker-simple-high` | (-5, 0) | the waves extend it to the right | 1.2 px | 0.37 px |
| `Mute` | `speaker-simple-slash` | (-5, 0) | as Audio | 1.2 px | 0.37 px |
| `Solo` | `headphones` | (0, 8) | open at the bottom, the band weighs the top | 1.1 px | 0.5 px |
| `Proxy` | `picture-in-picture` | (-3, 0) | the inset frame weighs the right | 0.86 px | 0.33 px |
| `Import` | `download-simple` | (0, -9) | the tray and arrowhead weigh the bottom | 1.3 px | 0.61 px |
| `Export` | `upload-simple` | (0, -3) | the tray weighs the bottom | 0.77 px | 0.64 px |
| `Folder` | `folder-simple` | (0, -7) | the tab is light, the body heavy and low | 0.85 px | 0.45 px |
| `ChevronDown` | `caret-down` | (0, -7) | the point hangs below the arms' ends | 1.1 px | 0.58 px |
| `ChevronRight` | `caret-right` | (-7, 0) | as ChevronDown, turned | 1.4 px | 0.81 px |
| `Undo` | `arrow-u-up-left` | (0, 5) | the arrowhead weighs the top | 1.1 px | 0.52 px |
| `Redo` | `arrow-u-up-right` | (0, 5) | as Undo | 1.1 px | 0.56 px |
| `Reset` | `arrow-counter-clockwise` | (6, 5) | the arrowhead weighs the top left | 1.2 px | 0.7 px |
| `Warning` | `warning` | (0, -8) | a triangle: its wide base weighs the bottom | 1.3 px | 0.51 px |
| `Check` | `check` | (-4, -13) | the tick fills only the lower right of its square | 1.6 px | 0.53 px |

Every other icon is within 0.8 px without an offset (worst over all icons, sizes and scales after the offsets: 0.81 px, `ChevronRight` at 16 px).

## Files

| File | From | sha256 (first 16) |
|---|---|---|
| `arrow-counter-clockwise.svg` | Phosphor `raw/regular/` | `d69f5d3101a502ce` |
| `arrow-line-left.svg` | Phosphor `raw/regular/` | `2a458065360bf5bb` |
| `arrow-u-up-left.svg` | Phosphor `raw/regular/` | `0c85fb977079c283` |
| `arrow-u-up-right.svg` | Phosphor `raw/regular/` | `3f792f9caf24b48b` |
| `caret-double-left.svg` | Phosphor `raw/regular/` | `4fdbf0e3dfa5488e` |
| `caret-double-right.svg` | Phosphor `raw/regular/` | `6c346c2b2e4fcebc` |
| `caret-down.svg` | Phosphor `raw/regular/` | `242f60e90452ba14` |
| `caret-right.svg` | Phosphor `raw/regular/` | `f4112153569ec97e` |
| `check.svg` | Phosphor `raw/regular/` | `2afa6a97dfaa9354` |
| `crosshair-simple.svg` | Phosphor `raw/regular/` | `320b2e9b27161a71` |
| `custom-fit.svg` | custom, CC0 | `8de8de209e9eb489` |
| `custom-shake.svg` | custom, CC0 | `39e3eeb7116fa736` |
| `custom-silence.svg` | custom, CC0 | `f20feec119b93d9f` |
| `custom-transition.svg` | custom, CC0 | `a44d275efe62263b` |
| `download-simple.svg` | Phosphor `raw/regular/` | `b50cc125805422c3` |
| `drop.svg` | Phosphor `raw/regular/` | `216b876f1878e374` |
| `eyedropper.svg` | Phosphor `raw/regular/` | `d695b7e69d45ff81` |
| `film-strip.svg` | Phosphor `raw/regular/` | `cd3c2ec6b168b389` |
| `folder-simple.svg` | Phosphor `raw/regular/` | `175d1d05dde71ca3` |
| `grid-four.svg` | Phosphor `raw/regular/` | `3cf08b11b8a0e67c` |
| `headphones.svg` | Phosphor `raw/regular/` | `7d3ce4c2d6ba1810` |
| `image.svg` | Phosphor `raw/regular/` | `9cf7e8938eaf2c3b` |
| `keyboard.svg` | Phosphor `raw/regular/` | `c45e31a3bf548200` |
| `magnet-straight.svg` | Phosphor `raw/regular/` | `2c2f0d6fad64ae03` |
| `magnifying-glass-plus.svg` | Phosphor `raw/regular/` | `4ad2e01897260781` |
| `pause-fill.svg` | Phosphor `raw/fill/` | `02f17b0a1efbf1f8` |
| `picture-in-picture.svg` | Phosphor `raw/regular/` | `784061c2689334fc` |
| `play-fill.svg` | Phosphor `raw/fill/` | `ec6b364582ff0b4e` |
| `plus.svg` | Phosphor `raw/regular/` | `4365f1b0ff62b8c9` |
| `scissors.svg` | Phosphor `raw/regular/` | `f3b5a9cc7a673d93` |
| `shapes.svg` | Phosphor `raw/regular/` | `6e09ddf2a2d2bd5a` |
| `skip-back.svg` | Phosphor `raw/regular/` | `08d85da35ecb4ac4` |
| `skip-forward.svg` | Phosphor `raw/regular/` | `7a1fe54bc7754d71` |
| `speaker-simple-high.svg` | Phosphor `raw/regular/` | `262157398370a342` |
| `speaker-simple-slash.svg` | Phosphor `raw/regular/` | `ba7373baa8dbb121` |
| `subtitles.svg` | Phosphor `raw/regular/` | `6e3b289cfc9fd9fe` |
| `text-t.svg` | Phosphor `raw/regular/` | `c26ddf5cc08ee2d5` |
| `trash.svg` | Phosphor `raw/regular/` | `e336173cc5ce2df3` |
| `upload-simple.svg` | Phosphor `raw/regular/` | `0aebb4179ee0fb59` |
| `user-sound.svg` | Phosphor `raw/regular/` | `3deebbf2d99991f8` |
| `warning.svg` | Phosphor `raw/regular/` | `991951eaf0b5219a` |
| `wave-sine.svg` | Phosphor `raw/regular/` | `06de8150dc351d7a` |
| `x.svg` | Phosphor `raw/regular/` | `00d249b76bab310d` |
