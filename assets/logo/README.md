# The Void Editor logo

`logo.png` is the source: a 32 × 32 px RGBA pixel-art ringed black hole, 6 colours plus transparency, the artwork itself 30 × 19 px in the middle with transparent padding. Everything else here is made from it, except the Windows icon.

| File | What it is | Where it is used |
|---|---|---|
| `logo.png` | the 32 px source | the app draws it (cropped to the 30 × 19 px artwork) in the custom title bar, on the start screen and in Preferences > About (`crates/app/src/logo.rs`) |
| `png/void-editor-<N>.png`, N = 16, 24, 32, 48, 64, 128, 256, 512 | square icons, generated, committed | Linux: the `hicolor` icon theme for the desktop entry (`packaging/linux/void-editor.desktop`, install commands in `docs/guide/building.md`); the README header (128). The 256 px file is the runtime window icon (`ViewportBuilder::with_icon`; X11 and Windows show it, Wayland takes the icon from the desktop entry by app id `void-editor`) |
| `void-editor-windows.ico` | hand-made, deliberately slightly smoothed; 16, 32, 48, 64, 128 and 256 px layers | the Windows executable / installer icon (see below) |

## Rules

- **Pixel art.** Every pixel is placed by hand; keep a small palette (today 6 colours plus transparency).
- **Nearest-neighbour only, whole-number scales only.** Never smooth, filter or scale by a fraction (no 1.5×, no "fit to 40 px"). In the app the logo is drawn at the largest whole multiple of the artwork that fits its slot in *physical* pixels, on whole physical pixels, with nearest filtering, and its transparent padding cropped: at UI scale 1.0 the title bar shows the 30 × 19 px artwork at 1×, at 2.0 at 2×. It never goes through the SVG icon pipeline (`crates/app/src/icons/`).
- **Readable on a dark title bar** (`panel` in the theme, near black): keep a light rim or highlight around the dark centre.
- **Brand colour:** mauve `#c186f9` (the theme's accent family). The logo's own colours are never tinted; an unfocused window fades the whole title-bar logo instead.

## Replacing the logo

1. Draw the new artwork as a 32 × 32 px RGBA PNG with transparent padding and save it over `logo.png`.
2. Run `python3 scripts/make-icons.py` (needs Python 3 and Pillow: `sudo pacman -S python-pillow` on Arch / Artix, or `pip install --user pillow`). It writes `png/void-editor-<N>.png` with nearest-neighbour only and refuses to write a file with a colour the source doesn't have. `python3 scripts/make-icons.py --check` verifies the committed files without writing.
3. Run `cargo test -p void-editor logo`: the tests decode every file, check sizes, that each generated PNG holds only the source's colours (no smoothing), that whole multiples match the source pixel for pixel, and that the title bar slot uses a whole scale on whole pixels. If the new artwork is not 30 × 19 px, update the crop size in `the_logo_is_32_px_seven_colours_and_crops_to_30_by_19` (and the colour count), and check `logo::TITLE_BAR_SLOT` still fits it at 1×.
4. Make a new `void-editor-windows.ico` by hand (the script never touches it).
5. Commit `logo.png`, the regenerated `png/` files and the `.ico`, so a normal build needs no tooling.

## How each size is made

- **32, 64, 128, 256, 512:** the source at 1×, 2×, 4×, 8×, 16× (each pixel becomes a k × k block).
- **48:** the 32 px source at 1×, centred on a transparent 48 px canvas.
- **16 and 24 (flagged):** the 30 × 19 px artwork does not fit at 1×, and any scale below 1 drops pixels. These take every second pixel of the artwork (15 × 10 px; the sampling phase x odd, y even keeps the ring and the dark centre most readable) centred on the canvas. Still only original colours and no blur, but detail is lost: **these two sizes should get hand-drawn versions.** To use one, draw it, save it as `png/void-editor-16.png` / `-24.png`, and remove that size from the script's `SIZES` (and from the test's list if its colours differ).

## Why the Windows icon is separate

Windows scales and shows icons in many places (taskbar, Explorer at several zooms, Alt+Tab), often at sizes between the stored layers, where blocky nearest-neighbour art looks broken. The hand-converted `.ico` is deliberately slightly smoothed for that and is committed as is: **do not regenerate, convert or overwrite it**; the script never reads or writes it.

**Windows port TODO:** embed it in the executable from `crates/app/build.rs` when the target is Windows, e.g. with the `embed-resource` or `winresource` crate (a new build dependency, so it was not added yet) and a one-line resource script `1 ICON "../../assets/logo/void-editor-windows.ico"`; an installer (MSI / Inno Setup) takes the same file. At run time the window icon still comes from `png/void-editor-256.png`; on Windows it could use the `.ico` instead once it is embedded.
