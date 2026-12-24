# Void Editor design system

The look of the whole editor as one product: **flat, solid, dark and calm**, in the spirit of Linear, Figma and Blender rather than a busy colour-grading suite. Purple-tinted darks, the mauve `#c186f9` accent of the "nothing" palette, compact density (more editor visible), thin borders and subtle depth, crisp pixel-exact icons, and short, snappy motion that never gets in the way.

Status: the foundation landed in `design-foundation` (PR #62): this document, the tokens and the motion engine (`crates/app/src/design/`), the colour roles (`crates/app/src/theme.rs`, `crates/app/assets/theme.toml`) and the icon system (`crates/app/src/icons/`, `crates/app/assets/icons/`). The first restyle slice, `design-restyle-1`, applied the tokens and roles to the global egui style, every standard and custom widget, the panels, the dialogs and the docked tool bar ([section 14](#14-restyle-slice-1-design-restyle-1)); `design-restyle-2` the timeline's own drawing ([section 15](#15-restyle-slice-2-design-restyle-2)); `design-restyle-3` the custom title bar and the motion pass ([section 16](#16-restyle-slice-3-design-restyle-3-title-bar-and-motion)). An earlier "liquid glass" direction (glass panels, a floating pill toolbar, rounded card panels, a GPU backdrop blur) was tried in the first version of PR #62 and dropped by the owner; its code is gone (git history keeps it) and nothing here depends on it. The later **Liquid Glass look** (an opt-in look beside this one, `crates/app/src/looks/`, [history](history/ui.md#looks-liquid-glass-prototype-look-glass-prototype)) is separate: this document describes the Default look only.

Contents: [1 Principles](#1-principles) · [2 Colour](#2-colour) · [3 Typography](#3-typography) · [4 Density scale](#4-density-scale) · [5 Layout](#5-layout) · [6 Icons](#6-icons) · [7 Borders and elevation](#7-borders-and-elevation) · [8 Components](#8-components) · [9 Motion](#9-motion) · [10 Effects quality](#10-effects-quality) · [11 Accessibility](#11-accessibility) · [12 Performance budget](#12-performance-budget) · [13 Implementation plan](#13-implementation-plan) · [14 Restyle slice 1](#14-restyle-slice-1-design-restyle-1) · [15 Restyle slice 2](#15-restyle-slice-2-design-restyle-2) · [16 Restyle slice 3](#16-restyle-slice-3-design-restyle-3-title-bar-and-motion)

---

## 1. Principles

1. **The picture is the hero.** Chrome recedes: flat, low-chroma purple-dark surfaces, one accent, nothing drawn over the video. No translucency, gradients, glows or sheen (one exception: the Export dialog's soft accent glow, [section 7](#7-borders-and-elevation)).
2. **Calm and compact.** Small radii (2-6 px), tight but regular spacing on a 2/4 px scale, 22 px controls. Density comes from consistent rhythm, not from cramming: every row in a panel has the same height, every gap is a token.
3. **Crisp or nothing.** Icons and hairlines land on whole physical pixels at every scale factor ([section 6](#6-icons)). A blurry or ragged edge is a bug.
4. **Depth by tone and thin lines.** Surfaces are separated by a 1 px border and one step of tone; only things that float (menus, tooltips, dialogs) get a soft, small shadow.
5. **Motion confirms, never delays.** Hover fades, sliding highlights and quick eased moves (80-220 ms). Every control acts on press/release immediately; the animation follows. A settled UI requests no repaints.
6. **Performance before polish.** Smooth playback and scrubbing are the project's top priority (CLAUDE.md). Nothing here runs on the decode/compose path, and per-frame UI work stays within `main`'s run-to-run spread.
7. **Data-driven.** Every colour is a theme role; every size, radius, duration and shadow is a token in `design::tokens` (or its mirror in `app::style`). UI code never spells a literal colour (the one exception stays `theme::NO_TINT`).
8. **WYSIWYG is sacred, no keyframes.** The design system lives in the app crate's UI layer only. It never touches `Compositor::compose_all`, export or project data; animation is UI state only.

## 2. Colour

### 2.1 Palette

The "nothing" palette (`crates/app/assets/theme.toml`) in the Catppuccin Mocha layout is the source of the default theme's colours (other themes: [2.4](#24-themes-and-tokens)):

| Name | Hex | Name | Hex |
|---|---|---|---|
| crust | `#120e1c` | overlay0 | `#675a85` |
| mantle | `#181224` | overlay1 | `#7b6d9b` |
| base | `#1e172d` | overlay2 | `#9082b0` |
| surface0 | `#2e2542` | subtext0 | `#aa9fc8` |
| surface1 | `#403558` | subtext1 | `#bfb5d9` |
| surface2 | `#51456d` | text | `#e4ddf7` |
| **mauve (accent)** | **`#c186f9`** | lavender | `#c4a8fb` |

Accents and kinds: rosewater `#f5e0e8`, flamingo `#f2cdd9`, pink `#f5c2e7`, red `#f59eb7`, maroon `#edabb6`, peach `#fbbe98`, yellow `#f9e2af`, green `#cef1cb`, teal `#afe9df`, sky `#a8e5f0`, sapphire `#93d3f0`, blue `#98befb`.

### 2.2 Roles

Roles live in `[roles]` of the theme file (a palette name or `#rrggbb`); mixes and alphas in `[style]`. User theme files are merged key by key, so a missing role keeps its default.

**Surfaces by depth** (0 = furthest back). Adjacent surfaces differ by one palette step and are separated by a 1 px border:

| Depth | Role | Dark | Used by |
|---|---|---|---|
| 0 | `letterbox` | crust | behind the video, gaps between tracks |
| 1 | `panel` | mantle | media list, properties, track headers, title/menu bar, tool bar, status bar |
| 1 | `lanes` | base | timeline lanes (always opaque) |
| 2 | `raised` | base | dialogs, menus, tooltips (outlined with `border`) |
| 3 | `widget` | surface0 | idle controls, ruler; `widget_hover` surface1, `widget_active` surface2 |
| inset | `field` | crust | text inputs, number fields |

**Lines:** `border` (surface1: control and dialog outlines), `border_subtle` (surface0: panel separators, section rules), `clip_border` (surface2), `clip_hover` (overlay2: a hovered clip's or block's outline), `gridline` / `tick_minor` (overlay0), `tick_major` (overlay1).

**Text:** `text` (primary), `text_secondary` (subtext1: labels, idle icons), `text_hint` (subtext0: hints, ruler), `text_disabled` (overlay1), `on_accent` (crust: ink on accent fills without text). Text on an accent-filled control (primary buttons, progress bars, guide labels) is light `text` on `Theme::primary`, a deep fill derived from the accent (section 14).

**Accent and its states** (accent = mauve; the accent picker can change it, [2.3](#23-accent-picker)):

| State | Derivation | Use |
|---|---|---|
| rest | role `accent` | playhead, active toggles' ink, focus, slider fill |
| hover | role `accent_hover` (lavender) | active toggles' ink on hover |
| pressed | `mix(accent, crust, 0.18)` | – |
| primary fill | `Theme::primary()`: the accent's hue, saturation ≤ 0.55, the highest lightness where `text` reads at 5:1 (mauve: `#7c37be`); hover the same up to 0.04 lighter at 4.5:1; pressed `mix(primary, crust, 0.18)` | primary buttons, progress bars, guide labels (light `text` on it) |
| subtle | `mix(panel, accent, accent_fill_mix 0.25)` | active toggle fill, selected row |
| selection | accent at `selection_alpha` 0.20 | text selection, in/out range |
| focus | accent, 1.5 px ring, 1 px outside the control | keyboard focus |

**Semantic:** `danger` (red: mute on, errors), `warning` (yellow: solo on, snap line), `success` (green: done, meter), `info` (sapphire: neutral notices), `proxy_ready` (green), `proxy_building` (peach). Used as ink and as small fills (toggles, badges, 18 % tints for banners); never as large surfaces.

**Depth:** `shadow` (crust) for the soft shadows of floating surfaces ([section 7](#7-borders-and-elevation)); `highlight` (text) for rare hairline highlights.

**Clips per kind** (slice 2, [section 15](#15-restyle-slice-2-design-restyle-2)): body = `mix(lanes, kind, clip_fill_mix 0.60)`, a 2 px full-colour kind stripe on top, then a label band `Theme::clip_band(kind)` (the kind's hue, saturation ≤ 0.42, the highest lightness ≤ 0.36 where `text` reads at 4.6:1) carrying light `text`: video blue, audio teal, text peach, zoom pink, blur sapphire, shake maroon, shape green (was sky: too close to audio's teal), transition flamingo. Selection turns the stripe to the accent and the band to `Theme::primary`, adds a 2 px accent outline and never hides the kind (the body keeps its colour). **Markers** have their own role `marker` (rosewater), so the accent means only "selected" in the lanes.

**Light theme:** `crates/app/assets/themes/light.toml`, one of the built-in themes ([2.4](#24-themes-and-tokens)).

### 2.3 Accent picker

Settings key `accent`: a palette name from `theme::ACCENTS` (`mauve`, `lavender`, `blue`, …; empty = the theme file's own) or a custom `#rrggbb`. A custom accent derives its hover as `mix(accent, text, 0.25)`; the other states derive as above. In a theme other than Nothing the override replaces the whole accent group and everything in it is derived again; on a light theme a palette accent is deepened until it reads there, and a custom colour is used exactly. The control (swatches, a colour picker, Reset accent) is `themes::ui::accent_block`.

### 2.4 Themes and tokens

`crates/app/src/themes/` is the theme manager. **`themes::TOKENS` is the one list of interface colours**, grouped by purpose (background, text, accent, border, timeline, clip, status, widget). The theme file format ([docs/themes.md](themes.md)), the theme editor and the tests all follow it, and each token sets one field of `Theme` or `Roles`.

To add an interface colour:

1. Add the role in `theme.rs` (`roles!`). If older themes should keep their look, make it an alias of the role it used to share.
2. Add a `token!` line in `themes/mod.rs` with a label, a hint and what it is when a theme leaves it out: `Base` (the base's colour), `Same(group, key)` (follows another token) or `Derived` (computed in `Theme::derive`). New tokens in a released format must be `Same` or `Derived`, or have a value that suits every existing theme, because existing files don't have them.
3. Add its row to `docs/themes.md` (a test checks), and its text and background pair to `themes::contrast_pairs` if text sits on it.
4. Paint with `theme.roles.<role>`. Never spell a colour in UI code.

Rules the presets keep, checked by `every_preset_is_readable`: every text pair at least 4.5:1 (High contrast 7:1), focus ring 3:1 (High contrast 7:1), playhead 3:1.

**Painted over the video** (selection frames, zoom, blur and crop handles, guides, the proxy tag, the F3 overlay, the crop dim): use `theme.overlay`, not `theme.roles`. In a dark theme the two are equal. In a light theme the overlay keeps a dark backing with light text and a brightened accent, because the footage under it doesn't change with the theme. The preview picture itself, thumbnails, colour-picker swatches and caption style samples are content and have no theme colours.

**Per frame** nothing is resolved or cloned: `Theme` sits in one `Arc`, replaced when the theme changes.

## 3. Typography

Faces in the repo: **Inter** Regular and SemiBold and **JetBrains Mono** Regular (all SIL OFL 1.1, `crates/app/assets/fonts/`). Text is drawn with `style::TEXT_GAMMA` (0.75) so stems look solid on dark surfaces; icons use the same gamma so their strokes match text weight.

| Token (`tokens::text`, `style::TEXT_*`) | Size (px at 100 %) | Face | Use |
|---|---|---|---|
| `MICRO` | 10.5 | Inter Regular | ruler labels, badges |
| `SMALL` | 11.5 | Inter Regular | hints, secondary rows, status bar, chips |
| `BODY` | 12.5 | Inter Regular | everything by default, buttons |
| `TITLE` | 14 | Inter SemiBold | panel section titles, window titles |
| `HEADING` | 16 | Inter SemiBold | dialog headings |
| `DISPLAY` | 20 | Inter SemiBold | start screen, onboarding |
| `FIGURE` | 30 | Inter SemiBold | one big number: the export percentage |
| mono | 12 | JetBrains Mono | numbers in fields |
| timecode | 14 | JetBrains Mono | transport clock |

Sizes scale with the Text size preference (`font_scale`). Sentence case everywhere, never all caps. Numbers that change while playing are mono so digits do not shift. No arrow glyphs in strings (the font lacks them; `labels_use_renderable_text` checks): arrows are icons.

## 4. Density scale

All values are logical px at 100 % (they scale with Interface scale). `design::tokens` is the source; `app::style` mirrors the values older code uses.

**Spacing** (`tokens::space`; `style::S2`…`S16`):

| Token | px | Use |
|---|---|---|
| `HAIR` | 1 | joined segments (segmented controls) |
| `XXS` | 2 | icon to label inside a chip, between tool bar buttons |
| `XS` | 4 | inside controls, between related controls, between rows of a panel |
| `SM` | 6 | between rows of a dialog, icon to label in buttons, header row to its rule |
| `MD` | 8 | panel padding, between control groups |
| `LG` | 12 | dialog padding, between sections |
| `XL` | 16 | between dialog blocks |
| `XXL` | 24 | empty states, onboarding |

**Corner radii** (`tokens::radius`): `XS` 2 (checkboxes, tags, meter, clip corners), `SM` 3 (buttons, fields, toggles, list rows), `MD` 4 (menus, popovers, tooltips, combo popups), `LG` 6 (dialogs and windows). Nested corners use `radius::nested(outer, padding)` so they stay concentric. No pills: segmented controls and chips use `SM`.

**Heights** (`tokens::height`):

| Token | px | Use |
|---|---|---|
| `SMALL` | 20 | inline toggles, chips |
| `CONTROL` | 22 | panel controls, list rows, icon buttons (hit target minimum) |
| `DIALOG` | 26 | dialog controls |
| `WINDOW_BAR` | 32 | the custom title bar (menus, name, window buttons) |
| `TITLE_BAR` | 28 | the menu bar under a system title bar (Title bar: System) |
| `TOOL_BAR` | 32 | the docked tool / transport bar |
| `STATUS_BAR` | 20 | status line |

Label column in property rows: 84 px (`style::LABEL_W`). Track header: 132 px.

**Icon sizes** (`tokens::icon`): `SM` 14 (inline in text rows, menus, checkboxes), `MD` 16 (tool bar, track headers, buttons; the default), `LG` 18 (play / pause, empty states).

## 5. Layout

One window, everything docked, nothing floating over the picture:

```
┌ title bar (32) ∅ File Edit View Help ── project name • ── Export │ – □ × ┐
├ media (240) ┬──────────── preview ───────────────┬ properties (250) ────┤
│             │                                    │                      │
├─────────────┴────────────────────────────────────┴──────────────────────┤
│ tool / transport bar (32): tools | blocks | create ·· transport + clock ·· toggles | meter │
├ ruler ──────────────────────────────────────────────────────────────────┤
│ track headers (132) │ lanes                                             │
├ status bar (20) ────────────────────────────────────────────────────────┤
```

- **The tool / transport bar** is full width and sits directly above the timeline, on `panel` with a 1 px `border_subtle` above and below. Left: edit tools (split, delete, ripple delete), then blocks (transition, zoom, blur, shake), then create (text, shape, speech, captions, silence, bleep), each group split by a 1 px divider. Centre: previous edit, previous frame, play/pause (18 px, the one filled icon), next frame, next edit, then the mono clock. Right: keyboard, fit, toggles (guides, snap, proxies, audio scrub; on = `accent.subtle` fill with accent ink), the captions toggle and the master meter. Icon buttons are 22 × 22 with 16 px icons and 2 px gaps.
- **Panels** are flat `panel` areas split by 1 px `border_subtle` lines (no gaps, no rounded cards), padding 8. Every side panel starts with the same header row (`widgets::panel_header`: one 22 px row, 6 px, a 1 px rule, 6 px) so the media list and the properties line up; the header stays put while the panel scrolls. The panel's name is semibold `BODY` in `text_secondary`; the selection's own heading below it is the strong line. Sections open with 12 px, a rule, 8 px, then a semibold `BODY` title in `text` (`TITLE` made every section shout in a 250 px panel); rows are 22 px with 4 px between them (26 px pitch).
- **Dialogs** are egui windows with our own title row (`widgets::window_title`: `TITLE` text, a 16 px close icon, a 1 px rule; 30 px), radius `LG`, padding 12, a `Dialog` shadow. They move only by a drag on the title row (top edge to the rule), like a desktop window; a drag on the body does nothing to the window. Modals and the welcome tour card are placed by the app and do not move.
- **Title bar** ([section 16](#16-restyle-slice-3-design-restyle-3-title-bar-and-motion)): by default the app draws one 32 px bar that holds the menus, so the window has a single strip of chrome: the app's pixel-art logo, File / Edit / View / Help, the project's name centred with the unsaved-changes dot, Export, then minimise, maximise / restore and close flush in the top-right corner. Preferences > Appearance > Title bar > System gives the window manager's frame back, with the 28 px menu bar under it (as before this slice).

## 6. Icons

### 6.1 The set

**Phosphor Icons, regular weight** (MIT), from the stroke sources of `phosphor-icons/core` (`raw/regular/`), plus Phosphor's fill weight for play and pause (the one solid control, the primary action) and four custom icons drawn on the same grid (CC0): shake, transition, remove silence and fit. Sources, versions, hashes and licences: [crates/app/assets/icons/README.md](../crates/app/assets/icons/README.md). Every icon is an `Icon` variant (`app::icons`); the sheet of all of them at 14/16/18 px is `void-editor --icon-sheet out.png [--sheet-zoom 4]` ([design/icon-sheet.png](design/icon-sheet.png)).

Why Phosphor regular: measured on the real pipeline at 14, 16 and 18 px and scale factors 1, 1.25, 1.5 and 2, Phosphor regular and Lucide were close (both single-stroke line sets on a regular grid), and Phosphor regular came out crisper at 1× and 2× after grid fitting; Phosphor duotone was the blurriest at every size (its 20 % tone layer is a field of partly covered pixels by design) and reads as decoration in a compact tool. Phosphor also has the editor's concepts (scissors, magnet, subtitles, user-sound, wave-sine, picture-in-picture) and its 256-unit grid with 16-unit strokes maps to whole pixels cleanly. The numbers are in the PR #62 description.

### 6.2 Pipeline

1. **Exact size.** An icon shown at `size` points on a screen with `ppp` pixels per point is rasterized at `round(size × ppp)` physical pixels (`icons::place`) and drawn 1:1, its corner on a pixel corner. The GPU never scales it.
2. **Whole-pixel strokes.** Strokes are drawn `max(1, round(size_px / 16))` physical pixels wide (`raster::stroke_px`), close to Phosphor's 1/16 of the icon, so a straight stroke covers whole pixel rows.
3. **Hinting.** Straight vertical and horizontal stems move by at most half a pixel (3/4 px for mirrored pairs, item 5) so they land exactly on pixel columns or rows; points between stems are interpolated (like TrueType's autohinter), so shapes keep their proportions.
4. **Grid fitting.** Where hinting cannot help (curves, diagonals), the whole icon is shifted by up to half a pixel to the position with the fewest partly covered pixels. The sharper of hinted and shifted wins; curves keep analytic anti-aliasing (tiny-skia, via resvg/usvg).
5. **Mirror symmetry.** Symmetric icons stay symmetric to the pixel: mirrored stems are snapped as pairs around the centre stem, closed outlines start mid-edge (tiny-skia's stroke seam otherwise darkens one corner), and on symmetric axes without stems only shifts that keep the mirror line on the pixel grid are used, then the anti-aliasing noise between the halves is averaged out. Details: the icons README.
6. **Optical centring.** Before hinting, icons whose ink is lopsided (a top-heavy T, a play triangle, a tray with an arrow) are moved by a per-icon offset in design units so the midpoint of their ink box and ink centroid sits on the cell centre; a test keeps every icon within 1 px at every size and scale. Offsets and reasons: the icons README.
7. **Coverage to alpha** with the text gamma (0.75), stored as premultiplied white in an atlas (256² pages, shelf packed, 1 texel gap, nearest sampling) and **tinted by vertex colour**, so hover, pressed, disabled and selected states cost nothing and need no new raster.
8. **Cache** per (icon, physical size): each is rasterized once (about 0.1-0.3 ms) on first use; a change of `pixels_per_point` (another monitor, Interface scale, `--zoom`) empties it and the next frame rasterizes at the new sizes. Drawing is one textured quad. The playback bench reports how many icons were rasterized during the run (0 expected).

Mean blur over the set (fraction of ink in partly covered pixels, lower is crisper), exact-size raster without and with steps 3-4:

| Scale | 14 px | 16 px | 18 px |
|---|---|---|---|
| 1.0 | 1.28 → 0.59 | 1.03 → 0.48 | 1.27 → 0.58 |
| 1.25 | 1.27 → 0.58 | 1.16 → 0.56 | 1.15 → 0.55 |
| 1.5 | 1.07 → 0.59 | 0.57 → 0.32 | 0.54 → 0.32 |
| 2.0 | 0.58 → 0.33 | 0.31 → 0.30 | 0.58 → 0.32 |

### 6.3 Rules

| Rule | Value |
|---|---|
| sizes | 14 / 16 / 18 ([section 4](#4-density-scale)); never an odd size between |
| states | rest `text_secondary`; hover `text` (120 ms fade); pressed `text` on `widget_active`; on `accent` on `accent.subtle`; disabled `text_disabled`; on an accent fill `on_accent` |
| one style | regular (stroke) weight only; fill weight only for play / pause |
| new icons | from the same Phosphor commit's `raw/regular/`, or `custom-*.svg` on the same grid (256 viewBox, `stroke-width="16"`, round caps and joins); add a line to `icon_set!`; the tests check that it rasterizes crisply |
| no text as icons | no `×`, `x`, `+`, `M`, `S`, `⏵`, arrow glyphs: use `Icon::Close`, `Plus`, `Mute`, `Solo`, `ChevronRight`, … |
| egui's own glyphs | replaced too: `widgets::combo` (caret), `widgets::collapsing_icon`, `widgets::submenu` (chevron), `widgets::checkbox` (tick), `widgets::window_title` (close). Use these instead of `egui::ComboBox`, `ui.checkbox`, `ui.menu_button` for submenus and egui window title bars |

## 7. Borders and elevation

| Elevation (`tokens::Elevation`) | Border | Shadow (blur / offset / alpha of `shadow`) | Used by |
|---|---|---|---|
| `Flat` | 1 px `border_subtle` between surfaces; 1 px `border` around controls that need an edge (fields) | none | panels, bars, lanes, fields |
| `Popover` | 1 px `border` | 8 / 2 / 0.30 | menus, tooltips, combo popups |
| `Dialog` | 1 px `border` | 16 / 4 / 0.35 | dialogs, windows |

At Medium quality shadows use 0.75 of the alpha; at Low none (the border carries the edge). Borders are always 1 physical-pixel-aligned lines.

**The one glow:** the Export dialog sits on a soft accent glow (`tokens::glow`: three blurred rounded rectangles, blur 72 / 36 / 14 px, spread 10 / 4 / 0, accent at 0.10 / 0.14 / 0.18 alpha; 0.75 of that at Medium, none at Low). It is painted into the dialog's own layer under its frame (`widgets::Glow`: placeholders reserved before the window is laid out, filled with this frame's rectangle after), so it never covers other windows, takes no input and costs no allocation. No other surface glows.

## 8. Components

States change fill and ink with `motion::interact` (120 ms hover fade); press shows `widget_active` at once. Focus is the keyboard focus ring; pointer clicks do not show it.

| Component | Rest | Hover | Pressed | Disabled | On / selected |
|---|---|---|---|---|---|
| **Primary button** (one per dialog) | `Theme::primary` fill, `text` label (semibold), `SM` radius, 22/26 high | `primary_hover` | `primary_pressed` | 40 % opacity | – |
| **Button** | `widget`, `text` | `widget_hover` | `widget_active` | 40 % | – |
| **Icon button** (22 × 22, 16 px icon) | no fill, `text_secondary` ink | `widget_hover` fill fades in, ink `text` | `widget_active` | `text_disabled` ink | – |
| **Icon toggle** | as icon button | as icon button | as icon button | as icon button | `accent.subtle` fill, `accent` ink |
| **Icon + text button / chip** | `widget`, icon `text_secondary`, label `text` | `widget_hover` | `widget_active` | 40 % | – |
| **Checkbox** | egui frame (`widget`, `XS` radius), 12-13 px | `widget_hover` | `widget_active` | 40 % | Phosphor check in the box's ink |
| **Combo box** | `widget`, label, 14 px caret icon | `widget_hover` | `widget_active` | 40 % | popup: `Popover`, current item `accent.subtle` |
| **Segmented control / tabs** | sunken `field` track with a 1 px `border_subtle` edge; labels `text_secondary` | faint `widget` fill, label `text` | – | `text_disabled` | chosen segment: a raised `widget_hover` chip 2 px inside the track, label `text`; the chip slides (`Spring::SNAPPY`, relative to the track so scrolling never drags it). Neutral, not accent: a panel has several of these and the accent stays for states that mean "on" |
| **Number / text field** | `field`, `SM`, mono, 1 px `border_subtle` | border `border` | dragging / editing: border `accent` | 40 % | selection `accent.subtle` (opaque) |
| **Slider** (`widgets::slider`) | 14 px rail in `border`, 11 px knob ring (`text_secondary`), filled part `mix(panel, accent, 0.55)`, then the value in a number field (80 px) | knob `widget_active` | knob ring `accent` | 40 % | – |
| **Track header toggles** (mute, solo) | 22 × 18 well, `widget`, 16 px icon | `widget_hover` | – | – | `mix(panel, danger / warning, 0.22)` fill with `danger` / `warning` ink (a light, coloured icon reads like the rest; dark ink on a bright fill did not), springs between states |
| **Menu** | `raised`, `MD` radius, `Popover`; items 22 high | item `widget_hover` | `widget_active` | `text_disabled` | check / dot in `accent` |
| **Dialog** | `raised`, `LG` radius, `Dialog`; `window_title` row; padding 12 | – | – | – | – |
| **Tooltip** | `raised`, `MD`, `BODY` text (egui's tooltip style; `SMALL` would need a wrapper on every `on_hover_text`), max 380 px | – | – | – | – |
| **Timeline clip** | deep kind body, 2 px kind stripe, label band, `XS` radius, 1 px `clip_border` | `clip_hover` outline, body 8 % lighter (fade 180 ms), trim edge bar under the pointer, fade handles | – | muted: colours mixed 55 % into `lanes`; offline: `danger` tint and " (offline)" | accent stripe and 2 px outline, `primary` band, body 16 % toward the accent |
| **Playhead** | 1 px accent line on a whole pixel column, 11 px head | a soft 3 px halo and a lit head (fade) when hovered near the ruler or scrubbing | – | – | – |
| **Markers** | 7 px `marker` flag in the ruler's bottom band, name on the ruler | a 1 px `marker` line through the lanes (fade) | – | – | – |
| **Scrollbars** | (the timeline has none; it scrolls with the wheel and fits with `\`) | – | – | – | – |
| **Focus ring** (`widgets::focus_ring`) | – | – | – | – | 1.5 px `accent`, 1 px outside the focused control, drawn once per frame on its layer while the keyboard drives focus (Tab or arrows; any pointer press hides it) |

## 9. Motion

`design::motion` drives every animation: keyed values in egui temp memory (`spring`, `ease`, `interact` for hover / press / focus), stepped with the frame's real time, repainting only while a value moves. UI state only; never project data.

**Durations** (`tokens::dur`): `PRESS` 80 ms (press feedback), `HOVER` 120 ms (hover fades, colour changes), `MOVE` 180 ms (toggles, checks, sliding highlights, small moves), `OPEN` 200 ms (menus, popovers and dialogs opening; closing is instant), `MAX` 220 ms (the longest anything takes: panel moves). Nothing takes longer than 220 ms.

**Easing** (`tokens::Easing`, cubic Béziers): `STANDARD` (0.2, 0, 0, 1) for most; `EMPHASIZED` (0.3, 0, 0, 1) for opening; `DECELERATE` (0, 0, 0.2, 1) arriving; `ACCELERATE` (0.3, 0, 1, 1) leaving; `LINEAR`.

**Springs** (`tokens::Spring`, mass 1; stiffness (2π / response)², damping 2 · ratio · 2π / response): `SNAPPY` (response 0.18 s, ratio 0.9: no visible overshoot, settles in about 200 ms) for hover/press blends and sliding highlights; `GENTLE` (0.3 s, 1.0: critically damped) for panel and splitter moves. No bouncy springs. A spring is settled when within 0.001 and slower than 0.01/s; it then snaps to the target and stops requesting repaints. Steps are clamped to 1/30 s.

**What animates:** hover fades on every control; sliding highlights on segmented controls, tabs, menu items and selected rows; menus, popovers, tooltips and dialogs opening (opacity 0 to 1 and scale 0.98 to 1 over `OPEN`, eased, no overshoot; closing is instant); panel resizes driven by a command (not by dragging). Since slice 3 also: page and tab switches cross-fade (`motion::fade_on_change`), list rows fade in and slide into a removed row's gap (`motion::list_item`), progress bars glide over visible jumps (`widgets::progress_bar`), spinners appear after 150 ms (`widgets::spinner`), the start screen and the editor cross-fade, the welcome tour's card and highlight glide between steps, and the file-drop highlight fades. The full list is in [section 16](#16-restyle-slice-3-design-restyle-3-title-bar-and-motion).

**Timeline** (slice 2): clip, block and transition hover and selection fade; shake and blur lanes and new tracks grow in over `MAX`; keyboard zoom and zoom-to-fit ease (log of px per second, the playhead kept in place); the playhead halo, a marker's line and the drop line fade. Rows jump while a drag is live, on the frame after it and when the edit it made lands, so nothing under the pointer moves on its own.

**Never animated:** the playhead's position, the preview picture, anything driven directly by input (scrolling, zooming, dragging clips, splitters, dialogs or the window), meters (they smooth themselves), anything during a bench run. Only the painting of a list row moves; its hit area is at its new place at once.

**Decorative motion** (`Effects::decorative_motion`, `motion::decorative`): cross-fades, list rows, the start screen veil and the drop highlight. Off with Reduce animations *and* at Low effects quality; state feedback (hover, press, focus) follows Reduce animations only.

**Reduce animations** (setting `reduce_animations`; `--reduce-motion` for one run; env `VOID_REDUCE_MOTION=1` in tests): springs and eases jump to their targets; hover still changes colour, instantly.

**Repaints:** a moving value calls `ctx.request_repaint()` for that frame only; a settled UI requests nothing (test `idle_ui_requests_no_repaint`). While playing the UI repaints every frame anyway; animations add a few floats each.

## 10. Effects quality

Setting `effects_quality` = `low` | `medium` (default) | `high` (`--effects` overrides it for one run). It scales shadows ([section 7](#7-borders-and-elevation)): High full, Medium 0.75 alpha, Low none; and Low also turns off decorative motion ([section 9](#9-motion)). Hover and press feedback follow Reduce animations only. Both are rows in Preferences > Appearance (since slice 3).

## 11. Accessibility

- **Contrast:** body text 4.5:1 on its surface; large text, icons, control boundaries and focus rings 3:1. A unit test checks the theme roles.
- **Focus rings** on every focusable control when focused by keyboard; never removed by styling.
- **Keyboard navigation preserved:** the restyle changes paint, not behaviour (Tab order, Enter/Escape in dialogs, arrow keys in menus and lists, the whole keymap). Custom-painted widgets keep `widget_info` (role, label, selected) so egui's accessibility tree keeps working; icon buttons always have a tooltip naming the action and its shortcut.
- **Not colour alone:** toggles change fill and ink; clip kinds keep labels; errors have text.
- **Scale:** every token scales with Interface scale and Text size; hit targets stay at least 22 px at 100 %; icons are re-rasterized for the new pixel size, never stretched.

## 12. Performance budget

Measured on the reference machine (Ryzen 7 5800X, RX 9070 XT); a PR that exceeds a budget must say why.

| Item | Budget |
|---|---|
| UI work p95 while playing | within `main`'s run-to-run spread; no frame over 20 ms |
| icons | 0 rasterized while playing; drawing = one quad each |
| animations | ≤ 0.02 ms per 100 active values |
| idle | 0 repaints when nothing moves |
| playback | LATE 0, underruns 0; scrub lag unchanged |

## 13. Implementation plan

Small PRs, in order, each from the latest `main`. "Bench" = `--bench-play 20 --bench-start 0` at 1080p60 and 1080p120 (CBR 80 clip) plus `--bench-scrub 8`, before and after, back to back. "Screens" = `--screenshot` / `--screenshot-ui` of every surface touched at `--zoom 1` and `1.25`, on a multi-track project and the empty start screen, looked at and compared with the previous PR.

| # | Branch | Scope | Verified by |
|---|---|---|---|
| 1 | `design-foundation` (**this**) | this document; tokens; motion engine; quality / Reduce animations / accent plumbing; the icon system (Phosphor SVGs, exact-pixel raster with hinting, atlas cache) and every icon replaced; the glass showcase removed | icon tests (pixel grid, cache, crispness); icon sheet; screens; bench |
| 2 | `design-widgets` | tokens applied to `app::widgets`: buttons, icon buttons, toggles, checkboxes, fields, combos, segmented controls (sliding highlight), sliders, tooltips, scrollbars; `style` constants folded into `tokens` | widget tests (hit areas unchanged); screens of every dialog; UI p95 bench |
| 3 | `design-layout` | layout and density: panel padding and row rhythm, section titles, separators, splitter handles, the 32 px tool bar's groups and dividers, the status bar | onboarding rect tests; screens at 1280, 1600, 1920 wide; bench |
| 4 | `design-titlebar` (done as `design-restyle-3`, section 16) | client-side title bar merging the menu bar (`with_decorations(false)`, drag, edge resize, double-click maximise, window controls), Preferences "Title bar: Custom / System" | egui-level tests of every window command; manual matrix: Hyprland, KDE Wayland, X11, Windows 11; screens |
| 5 | `design-timeline` (done as `design-restyle-2`, section 15) | clips, blocks, ruler, playhead, markers, track headers, lanes: flat fills, thin borders, crisp hairlines | `long.void` / `shapes-many-60.void` bench (UI p95 within spread); gesture tests unchanged; screens |
| 6 | `design-panels` | media list, Sounds, properties and its sub-panels (zoom, blur, text, shape, colour, ramps, transitions, captions) | screens of each selection kind; bench |
| 7 | `design-prefs` | dialogs and Preferences: every window on the dialog frame; Preferences > Appearance (theme dark/light, accent swatches + custom colour, effects quality, Reduce animations); light theme file | prefs tests; contrast test over the light palette; keyboard walk of every dialog |
| 8 | `design-motion` (done as `design-restyle-3`, section 16) | motion pass: sliding highlights everywhere they belong, menu / dialog open, panel moves, Reduce animations audit | idle-repaint test; screens; bench |
| 9 | `design-polish` | spacing and alignment fixes found along the way, README screenshot and `docs/screenshot.png` | full bench set; screens |

Rules for every design PR: colours only from roles; sizes, radii, shadows and durations only from `design::tokens`; controls from `app::widgets`; icons from `app::icons`; no `.void` change; no keyframes; bench before and after anything on the per-frame path.

## 14. Restyle slice 1 (`design-restyle-1`)

What landed (everything except the timeline's own drawing and the custom title bar), and the decisions made while doing it. Before / after images: [design/restyle-1/](design/restyle-1/).

- **Global style** (`style::apply_look`, `Theme::visuals`): radii from `tokens::radius` (controls `SM` 3, menus `MD` 4, windows `LG` 6; were 4 / 6 / 8), shadows from `Elevation` at the effects quality (dialogs 16 / 4 / 0.35, popovers 8 / 2 / 0.30, none at Low; were a 24 px, 60 % shadow), `style` constants now mirror `tokens`. Widget strokes are chosen so a stroke only shows where a control sits on a darker surface: `inactive` / `hovered` edges are `border_subtle` / `border`, which equal a button's own fill (flat buttons) but outline fields on `field`. A pressed control is `widget_active` with no accent edge; egui shows keyboard focus with the `active` visuals, so focus is drawn separately by the focus ring. `style::ensure_look` re-applies the style when the effects quality changes (a compare per frame).
- **Widgets** (`app::widgets`): primary and danger buttons fade with `motion::interact` and share one painter; icon toggles' idle ink matches icon buttons (`text_secondary`); `segmented` / `segmented_tips` are the one-of-few control everywhere (tabs, Simple / Advanced, proxy quality, export codec and rate mode, blur kind and shape, text alignment, camera follow); `field` / `field_min` give number fields their hover and drag edges; `slider` replaces `egui::Slider` (egui sizes the knob from the row height: a 21 px ring in a dialog row); `panel_header`, `rule`, `section` and `section_with` give every panel and section the same rhythm; `focus_ring` draws keyboard focus for egui's widgets and ours alike.
- **Tool / transport bar**: already docked full width above the timeline; dividers are 16 px `border` lines on whole pixel columns, the clock sits in a sunken `field` well sized for `00:00:00.000` (mono `TITLE`), duration and frame number in mono `SMALL` `text_hint` (the frame number was `text_disabled`, under 4.5:1).
- **Panels**: media list and properties share the header row; a media row's remove button shows while the row is hovered or selected (an invisible button takes no clicks; Remove is also in the row's menu). The master meter starts silent (it started at 0 dB and fell for three seconds after launch, repainting meanwhile).
- **Start screen**: one centred column (at most 520 wide): title and subtitle centred, then New project (primary), Open and Import as one centred row of equal-width buttons, then the recent projects as rows the width of the column (name on the left, the folder on the right shortened in the middle, a remove button that fades in on hover).
- **Dialogs**: unchanged structure; the keyboard shortcuts list lines its labels up with the key caps and its group titles are `text` with 12 px above (they were accent).
- **Light theme**: not part of that slice (it came with the theme manager, [2.4](#24-themes-and-tokens)); every new colour here is a role, and the contrast test covers the new state pairs (text on a chosen segment, on buttons, in fields, on selected rows; the accent ring on panel and raised), so the light palette will be checked by the same test.
- **Screenshot targets** added for reviewing states: `menu-file`, `media-menu`, `track-menu`, `export-focus` (three Tabs), `hover-toolbar` (synthetic input in `raw_input_hook`, screenshot runs only).

### Follow-up (same branch)

- **Text on accent fills.** Dark text on the bright mauve looked thinner and grainier than the light text everywhere else. Cause: egui rasterizes all text into one glyph atlas with one coverage-to-alpha curve (`TEXT_GAMMA` 0.75, tuned for light on dark) and blends in display space, and light-on-dark reads heavier to the eye (irradiation); positions were already whole pixels (`round_text_to_pixels`, no sub-pixel binning), so snapping was not it. Compared at 4x (scale 1.0 and 1.25): gamma 1.0 made both thinner, 0.6 thickened the light text everywhere, light hinting changed little, and a medium weight is not bundled (Regular and SemiBold only). Light `text` on a deep fill of the accent's own hue matched the rest exactly, so accent-filled controls that carry text use `Theme::primary` (derived from whichever accent is chosen; a test checks every accent in Preferences passes 5:1, hover 4.5:1). Crops: [design/restyle-1/text-on-accent-4x.png](design/restyle-1/text-on-accent-4x.png).
- **Fixed-size dialogs.** Preferences lays its body out in an exact rectangle (900 × 560) that no page can grow, positioned once when it opens (the Keyboard page used to make it taller and move it). Export keeps one form height for Simple, Advanced and Audio only (the tallest, Advanced, 528); a second version's rows scroll inside it and are scrolled into view when ticked. Project settings keeps the Custom size fields on the resolution row (disabled, showing the preset's size, until Custom is picked), so picking Custom no longer adds a row. The welcome tour's card moves to point at each area by design (unchanged).
- **Motion.** `widgets::button` / `add_button` replace `ui.button` and plain `egui::Button`s: egui's own button with its fill and edge faded between idle, hover and pressed (`interact` springs), inside menus too. Checkbox fill and edge fade on hover and the tick fades in and out (fades rather than grows: icons are rasterized per pixel size). Icon toggles cross-fade on and off. Media, history and recent-project rows fade their hover fill; the Preferences section highlight slides between rows. `widgets::pop_in_layers` (once per frame) scales every window, dialog, menu, popup and tooltip that appears from 0.98 to 1 over `OPEN` (windows from their centre, popups from their top edge) while egui fades it in; modals paint their dim on a layer of their own, so the dim fades without scaling. egui's `animation_time` is `OPEN` (collapsing sections, area fades, scroll bar gutters) and 0 with Reduce animations. `motion::spring` / `ease` now update their state in place (they boxed a new value on every read).

## 15. Restyle slice 2 (`design-restyle-2`)

The timeline's own drawing: lanes, track headers, ruler, playhead, markers, clips of every kind, blocks, transitions, fades, snap and drop lines, drag ghosts, the selection box and the empty state. Layout constants (row heights, lane heights, header width) are unchanged, so hit-testing, snapping and every gesture test are the same. Before / after (top = before): [design/restyle-2/](design/restyle-2/).

- **Clip recipe.** Deep body (the kind mixed 60 % into `lanes`) so thumbnails and waveforms stay the brightest thing in a clip; 2 px kind stripe; a label band whose colour is derived per kind until light `text` reads at 4.6:1 (the old pale stripe put light text on a light colour); labels elide with "..." inside the band (egui `truncate_at_width`), and a clip narrower than 34 px shows no label rather than "w...". Under 4 px wide a clip draws no outline, so a zoomed-out long project reads as blocks of colour, not a grid of lines.
- **Accent only for selection.** Selected clips and blocks get the accent stripe, `primary` band and a 2 px accent outline; markers moved to their own `marker` role; in / out edges are faint in the lanes (strong only in the ruler).
- **States.** Hover: `clip_hover` outline, 8 % lighter body, the trim edge under the pointer, fade handles (hidden at rest unless a fade is set). Muted tracks pre-mix the clip colours into the lanes (no extra overlay shape). Offline: `danger` tint and a label suffix instead of the hatch overlay.
- **Crispness.** Every hairline (ticks, playhead, snap, drop, in / out, ghosts, separators) is placed on a whole physical pixel through `crate::pixels`; waveforms draw one column per physical pixel with whole-pixel heights; thumbnail tiles are pixel-snapped; fade shading is one mesh per clip.
- **Ruler.** Major ticks span a 12 px marker band at the bottom, minor ticks 4 px; time labels mono at the top-left of their tick; marker flags sit in the band with names on the ruler backing so they never collide with time labels.
- **Headers.** 2 px kind strip at the left edge, names at 10 px, the effect lanes' label centred on its first sub-lane, mute / solo as tinted wells with coloured ink; the header column below the last track is filled with `panel`.
- **Empty state.** One line on V1 in `text_hint`: drag clips from the media list or double-click one.
- **Motion** ([section 9](#9-motion)): all through `look::Motion` / `RowMotion` / `ZoomMotion` with the token durations, honouring Reduce animations; a frame with nothing moving requests no repaint.
- **Cost.** Per clip the same number of shapes or fewer (the fade polygons became one mesh; no hatch or mute overlay); constant extras: one header filler rect, and while hovered one edge bar, the playhead halo or a marker line; the drop label only during a drag from the media list. Benches equal to `main` (see the PR and [history/ui.md](history/ui.md)).
- **Screenshot targets** for review: `tl-main`, `tl-select`, `tl-hover`, `tl-marker`, `tl-drag`, `tl-box`, `tl-drop`, `tl-zoomin` (with `--screenshot-size WxH`); projects from `void-bench timeline <clips...> <image> --out DIR` (showcase, empty, 90-minute long).

## 16. Restyle slice 3 (`design-restyle-3`): title bar and motion

Before / after images: [design/restyle-3/](design/restyle-3/).

### 16.1 The title bar

`crates/app/src/titlebar/`: `mod.rs` (the bar's widgets, `Chrome` state, window memory), `platform.rs` (every window operation and the edge hit-testing), `tests.rs`.

- **One bar, 32 px** (`tokens::height::WINDOW_BAR`, scales with Interface scale) on `panel`: the app's pixel-art logo (`crate::logo`, `assets/logo/`: the 30 × 19 px artwork at the largest whole multiple that fits a 32 × 24 pt slot in physical pixels, nearest filtering, on whole physical pixels; 1× at scale 1.0, 2× at 2.0; it fades as a whole when the window is unfocused), the menus (the menu bar moved *into* the title bar, as section 5 always planned: one strip of chrome instead of two, 28 px of picture back), the project's name centred in `text_secondary` with the unsaved-changes dot (it fades), Export, 8 px, then minimise / maximise-restore / close.
- **Window buttons** are 40 × 32, flush with the top and right edges (Fitts: a maximised window's close is the corner pixel), square, no radius. Glyphs are custom icons on Phosphor's grid (`WindowMinimize`, `WindowMaximize`, `WindowRestore`, 16 px, 8 px wide) and Phosphor's X at 14 px so the three glyphs span the same width. Hover fades in `widget_hover` (close: `Theme::danger_fill`, the danger hue at the depth where light `text` reads at 5:1, a restrained red instead of the bright `danger` ink); pressed `widget_active` / `danger_pressed`; ink `text_secondary`, `text` on hover; keyboard focus draws the focus ring inside the window (the ring is clamped to the window, `widgets::focus_ring`).
- **Unfocused window:** the logo fades as a whole to 55 % (its colours are never tinted); the name, the dot, the menu titles and the button ink step back to `text_hint` (a 180 ms fade); Export keeps its fill.
- **Moving:** a drag on any empty part of the bar (`titlebar::drag_area`, under the bar's controls) asks the windowing system to move the window (`StartDrag`): the compositor moves it, so it never lags the pointer. A double-click maximises / restores (leaves full screen when full screen).
- **Resizing:** a 5 px band along every edge and 14 px corner zones (`platform::resize_direction`) show the resize pointer and start a system resize (`BeginResize`). The press is taken out of egui's input in `raw_input_hook`, so nothing under the band reacts; the band beats the controls under it (the window buttons start 5 px down). After a move or resize the windowing system keeps the button's release, so the bar releases it for egui on the next frame (otherwise egui would think the button stayed down).
- **Maximised or full screen:** no resize band, no edge, the restore glyph. Hyprland reports a tiled window as maximised, so a tiled window gets exactly that: no band and no stray outline.
- **Normal window:** a 1 px `border_subtle` hairline inside the window's edge (on the background layer, under menus and dialogs) so it has an edge on any desktop. Corners are square always: rounded corners would need a transparent window (and a compositor that blends it), for one pixel of decoration.
- **Title bar: System** (Preferences > Appearance, `settings.toml` `title_bar = "system"`) switches live: the window's decorations are turned on (`ViewportCommand::Decorations`) and the menu bar returns to 28 px under them; no edge band, no hairline. Default Custom everywhere (nothing is detected); the hint names tiling window managers.
- **Window memory:** the last normal size (and position where the platform reports one: X11 and Windows; Wayland never does), and whether it was maximised, are saved in `settings.toml` `[window]` at exit and restored at the next start. Bench and screenshot runs neither use nor save it. Minimum window size 720 × 420.
- **Windows port:** the widgets ask `platform::send(ctx, Op, state)`; egui-winit maps the commands to Win32 (caption drag, `WM_NCLBUTTONDOWN` resize). Snap layouts on Windows 11 would need the maximise button to answer `WM_NCHITTEST` with `HTMAXBUTTON`, which belongs in `platform.rs`.

### 16.2 The motion pass

Every animation added, with its timing. All honour Reduce animations (they jump); the decorative ones are also off at Low quality. Nothing requests a repaint once settled (tests below).

| What | How | Timing |
|---|---|---|
| Title bar buttons | fill and ink fade on hover / press (`motion::interact`) | `SNAPPY` spring |
| Title bar focus | logo, name, dot, menu titles and button ink fade when the window gains or loses focus | `SNAPPY` |
| Unsaved-changes dot | fades in and out (it used to blink on) | `HOVER` 120 ms |
| Preferences pages | the page cross-fades in on a section switch (not while typing a search); the window size is fixed (unchanged) | `MOVE` 180 ms, decelerate |
| Export Simple / Advanced / Audio only | the rows below the switch cross-fade in; the dialog keeps its size | `MOVE` |
| Media / Sounds tabs | the panel body cross-fades in | `MOVE` |
| Media list, Undo history, Render queue, recent projects | a new row fades in; when a row leaves, the rows below slide up into its place (painting only) | fade `MOVE`, slide `SNAPPY` |
| Undo history current step | the highlight slides to the step jumped to (like the Preferences section highlight) | `SNAPPY` |
| Status messages | a new message fades in | `MOVE` |
| Progress bars (export, render queue, captions, model download, silence analysis) | jumps of 2 px or more glide; a running job's sub-pixel creep and restarts land at once, so progress never keeps the UI repainting | `MOVE`, standard |
| Spinners | appear after 150 ms of waiting (quick work never flashes one), fade in, turn once a second; standing still with Reduce animations | `MOVE` fade |
| Start screen and editor | closing a project fades the start screen in; opening one lifts a letterbox veil off the picture | `MAX` 220 ms |
| Welcome tour | the card and the highlighted hole glide from step to step; the dim fades in when the tour first points somewhere; each step's text cross-fades | `GENTLE` spring; `OPEN` 200 ms; `MOVE` |
| Files dragged over the window | an accent edge, a faint tint and a "Drop to import media, or to open a project" label fade in and out | `HOVER` |
| Tooltips, menus, popovers, dialogs | (already) pop in: fade and 0.98 to 1 scale | `OPEN` |
| Collapsing sections (captions Models) | (already) egui's open animation at `OPEN` | `OPEN` |

Deliberately not animated: the properties panel when the selection changes (it changes on every click; a fade there would read as lag), panel splitters, anything dragged.

**Engine additions** (`design::motion`): `fade_on_change(id, key)` (first read shows at once; a new key fades in), `list_begin` / `list_row` / `list_item` (rows animate only in a list that was on screen last frame, so a dialog that opens doesn't fade its rows in; rows keep their own id so their widgets keep hover state as rows above come and go; the scope keeps the list's exact layout), `shown_for(id)` (unbroken display time, for the spinner's delay), `decorative()`. Tests: `changes_fade_in_once_and_first_reads_do_not`, `list_rows_fade_in_and_slide_into_gaps_only_in_a_list_on_screen`, `list_items_keep_the_list_layout`, `shown_for_counts_from_the_start_of_an_unbroken_run`, plus the existing `idle_ui_requests_no_repaint`.

### 16.3 Screens and checks

Screenshot targets added: `titlebar`, `titlebar-max` (drawn as maximised), `titlebar-unfocused`, `titlebar-system`, `titlebar-hover-close`, `titlebar-hover-max`; `menu-file` clicks File after the logo. Reviewed at 1920 × 1080 and 2560 × 1440, scale 1.0 and 1.25 (window sized by a temporary Hyprland window rule, `--screenshot-size`), with the start screen, Preferences > Appearance, Export, the render queue, the undo history and the welcome tour. Contrast (WCAG): name and idle button ink `text_secondary` on `panel` 9.4:1, unfocused `text_hint` on `panel` 7.4:1, the logo's mauve rim `#c186f9` on `panel` 7.0:1, hovered button ink `text` on `widget_hover` 8.6:1, close glyph `text` on `danger_fill` at least 5:1 (test `close_button_fill_is_a_deep_red_light_text_reads_on`). All light text on deeper fills.

### 16.4 The pixel-art logo

The app's logo is pixel art (`assets/logo/logo.png`, 32 × 32 px, 6 colours plus transparency) and replaces the earlier SVG empty-set mark everywhere: the title bar (32 × 24 pt slot), the start screen above the name (128 × 96 pt, 4× at scale 1.0), Preferences > About (64 × 48 pt, 2×), the window icon, the Linux desktop entry and the README. `crate::logo` crops the transparent padding (30 × 19 px), uploads one texture with nearest filtering (cached in the context; a frame paints one rectangle), and draws it at the largest whole multiple that fits the slot in physical pixels, at least 1×, its top-left rounded to a whole physical pixel, never stretched. Checked in screenshots at UI scale 1.0, 1.25, 1.5 and 2.0: every placement matched the artwork pixel for pixel (largest difference 1/255) at 1×, 1×, 1×, 2× in the title bar, 4×, 5×, 6×, 8× on the start screen and 2×, 2×, 3×, 4× in About; 4× crops in [design/restyle-3/](design/restyle-3/) (`logo-*.png`). Rules, sizes and how to replace it: [assets/logo/README.md](../assets/logo/README.md).
