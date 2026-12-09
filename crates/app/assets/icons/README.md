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
2. Add a line to `icon_set!` in `crates/app/src/icons/mod.rs` and a row below. The tests check that every icon parses, uses 16-unit strokes, rasterizes crisply at 14, 16 and 18 px and appears on the icon sheet (`void-editor --icon-sheet out.png`).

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
