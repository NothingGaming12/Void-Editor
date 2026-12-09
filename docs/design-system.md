# Void Editor design system

The look of the whole editor as one product: glossy sci-fi, sleek minimal and soft rounded at once. Purple-tinted dark surfaces, the mauve `#c186f9` accent of the "nothing" palette, liquid glass on panels, menus and dialogs, big round corners, roomy spacing, duotone icons and a lot of springy motion, all of it scaled by an **Effects quality** setting so that playback and scrubbing never pay for it.

Status: the foundation (tokens, motion engine, glass backdrop, three showcase surfaces) landed in `design-foundation`; everything else is the PR plan in [section 14](#14-implementation-plan). Owner choices this document encodes are listed in the PR description of `design-foundation`. Code: `crates/app/src/design/` (tokens, motion, glass), `crates/app/src/theme.rs` (colours), `crates/render/src/backdrop.rs` (the blurred backdrop on the GPU).

Contents: [1 Principles](#1-principles) · [2 Colour](#2-colour) · [3 Typography](#3-typography) · [4 Spacing and radii](#4-spacing-and-corner-radii) · [5 Elevation](#5-elevation-and-shadows) · [6 Glass](#6-glass) · [7 Icons](#7-icons) · [8 Components](#8-components) · [9 Motion](#9-motion) · [10 Quality levels](#10-quality-levels) · [11 Accessibility](#11-accessibility) · [12 Performance budget](#12-performance-budget) · [13 Feasibility results](#13-feasibility-results-design-foundation) · [14 Implementation plan](#14-implementation-plan)

---

## 1. Principles

1. **The picture is the hero.** Chrome recedes: dark, low-chroma purple surfaces, one accent, no decoration over the video. Glass is the one "wow" material and it frames the picture rather than competing with it.
2. **Performance before polish.** Smooth playback and scrubbing are the top priority of the project (CLAUDE.md). Every effect has a cost budget ([section 12](#12-performance-budget)), scales with the Effects quality level and switches off cleanly. Nothing animates while idle: a settled UI requests no repaints.
3. **One material, one light.** Every raised surface is the same glass: a tint over what is behind, a faint grain, a top sheen and an edge highlight from one light source above. Depth is shown by elevation (shadow + tint strength), never by new colours.
4. **Soft and roomy.** Big radii (cards 16, dialogs 22, pills fully round), a 4 px grid with generous padding, 8 px gaps between docked cards. Dense areas (timeline, properties rows) stay dense; the roominess is in the frames around them.
5. **Motion explains.** Things spring in from where they come from, highlights slide to what is chosen, glows show what is hot. Motion never delays input: every animated control acts on press/release immediately and animates afterwards.
6. **Data-driven and themeable.** Every colour is a role in `theme.toml` resolved from the palette; every size, radius, shadow and duration is a token in `design::tokens`. UI code never spells a literal colour (the one exception stays `theme::NO_TINT`).
7. **Readable first.** Text keeps at least 4.5:1 contrast on every surface, including glass over a white frame (the dim + tint rule in [section 6](#6-glass) guarantees it). The timeline is never translucent.
8. **WYSIWYG is sacred.** The design system lives in the app crate's UI layer and in a UI-only GPU pass that *reads* the compositor output. Nothing in it touches `Compositor::compose_all`, export, or project data. No keyframes: animation is UI state only, and new project animation features stay blocks/lanes/presets.

## 2. Colour

### 2.1 Palette

The "nothing" palette (`crates/app/assets/theme.toml`) in the Catppuccin Mocha layout is the only source of colour. Purple-tinted darks:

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

### 2.2 Tokens (roles)

Roles live in `[roles]` of the theme file (palette name or `#rrggbb`); alphas and mixes in `[style]`. Existing roles keep their names; the design system adds the ones marked **new** (all defaulted in the built-in theme, so user theme files keep working).

**Backgrounds by depth** (0 = furthest back):

| Depth | Token | Role | Dark | Used by |
|---|---|---|---|---|
| 0 | `bg.window` | `letterbox` | crust | window background, gaps between cards, behind the video |
| 1 | `bg.card` | `panel` | mantle | docked cards (media, properties), bars |
| 1 | `bg.lanes` | `lanes` | base | timeline lanes (opaque, always) |
| 2 | `bg.raised` | `raised` | base | dialogs, menus, popovers (as glass tint) |
| 3 | `bg.overlay` | `widget` | surface0 | tooltips, idle controls, ruler |
| – | `bg.field` | `field` | crust | text inputs, number fields (inset) |

**Glass** (see [section 6](#6-glass) for per-quality values):

| Token | Role / style key | Default |
|---|---|---|
| `glass.tint` | `glass` **new** | mantle, alpha `glass_alpha` per quality |
| `glass.tint.raised` | `raised` | base (dialogs and menus tint one step lighter) |
| `glass.edge` | `glass_edge` **new** | text at `glass_edge_alpha` 0.10 (1 px inside stroke) |
| `glass.highlight` | `highlight` **new** | text at `highlight_alpha` 0.22 (top edge, 1 px) |
| `glass.sheen` | `highlight` | text, 0.06 at the top fading to 0 at 45 % height |
| `glass.grain` | (texture) | luminance noise at `glass_noise_alpha` 0.035 |
| `glass.dim` | style `glass_dim` **new** | 0.55: the blurred backdrop is multiplied by this before the tint |
| `shadow` | `shadow` **new** | crust |

**Borders and lines:** `border` (surface1, control and dialog outlines), `border_subtle` (surface0, separators), `clip_border` (surface2), `gridline` / `tick_minor` (overlay0), `tick_major` (overlay1).

**Text:** `text` (primary), `text_secondary` (subtext1, labels), `text_hint` (subtext0, hints and ruler), `text_disabled` (overlay1), `on_accent` (crust, text on accent fills).

**Accent and its states** (accent = mauve; the picker can change it, [2.4](#24-accent-picker)):

| State | Token | Derivation |
|---|---|---|
| rest | `accent` | role `accent` |
| hover | `accent.hover` | role `accent_hover` (lavender for mauve) |
| pressed | `accent.pressed` | `mix(accent, crust, 0.18)` |
| subtle | `accent.subtle` | `mix(panel, accent, accent_fill_mix 0.25)` (selected rows, active toggles) |
| selection | `accent.selection` | accent at `selection_alpha` 0.20 |
| glow | `accent.glow` | accent at `glow_alpha` **new** 0.45, blurred by the elevation's glow radius |
| focus | `accent.focus` | accent, 2 px ring, 2 px outside the control |
| ink | `on_accent` | crust |

**Semantic:** `danger` (red), `warning` (yellow), `success` (green), `info` (sapphire, **new** role `info`), `proxy_ready` (green), `proxy_building` (peach). Semantic colours are used as ink and as 18 % tints (`mix(card, colour, 0.18)`) for banners and chips; never as large fills.

**Clips per kind** (body = `mix(lanes, kind, clip_fill_mix 0.30)`, top stripe and glow in the full kind colour): video blue, audio teal, text peach, zoom pink, blur sapphire, shake maroon, shape sky, transition flamingo. A selected clip keeps its kind colour and gains the accent edge and glow, so selection never hides the kind.

### 2.3 Light theme mapping

An optional light theme (Preferences > Appearance > Theme: Dark / Light) is a second palette file with the same names, so every role resolves without code changes. Lavender-tinted whites, a darker accent for contrast:

| Name | Light hex | Name | Light hex |
|---|---|---|---|
| crust | `#e4ddef` | overlay0 | `#9d90b5` |
| mantle | `#ede8f5` | overlay1 | `#8a7da3` |
| base | `#f7f4fb` | overlay2 | `#776a91` |
| surface0 | `#ded6ea` | subtext0 | `#5f5379` |
| surface1 | `#cfc5df` | subtext1 | `#4d4266` |
| surface2 | `#bfb3d2` | text | `#251c3b` |
| mauve (accent) | `#8b4fd6` | lavender | `#7a5bd0` |

Rules: depth order flips in lightness but not in role (window is still the deepest, now the darkest of the lights); kind colours use the same hues at about 45 % lightness (`blue #2f6fd6`, `teal #1f8f80`, `peach #c4642a`, `pink #c0479a`, `sapphire #1f7fae`, `maroon #b5475c`, `sky #1f8aa6`, `flamingo #b85571`); glass tints are white at 0.70-0.85 with `glass_dim` 1.0 (no dimming) and a `shadow` of overlay2 at 0.25; `on_accent` becomes base. `#8b4fd6` on base is 4.6:1. The accent picker offers the same presets; each preset maps to its darker light-palette twin.

### 2.4 Accent picker

Settings key `accent` (already in `settings.toml`): a palette name from `theme::ACCENTS` (`mauve`, `lavender`, `blue`, … ; empty = the theme file's own), **or** a custom `#rrggbb` (new in `design-foundation`). A custom accent derives its hover as `mix(accent, text, 0.25)`; pressed, subtle, selection and glow derive as above. The Preferences control (swatches plus a "Custom…" colour field) is the `design-prefs` PR; the plumbing and tests are in place.

## 3. Typography

Faces in the repo: **Inter** Regular and SemiBold (SIL OFL 1.1, `crates/app/assets/fonts/Inter-*.ttf`) for the UI and **JetBrains Mono** Regular (SIL OFL 1.1) for timecodes, frame numbers and numeric fields. Not in the repo and wanted later (nothing was downloaded): **Inter Medium (500)** for buttons and tabs and **Inter Display SemiBold** for dialog titles, both from the Inter 4.x release by Rasmus Andersson under the SIL Open Font License 1.1; until they are added, Medium falls back to Regular and Display to SemiBold.

| Token | Size (px at 100 %) | Face | Line height | Use |
|---|---|---|---|---|
| `type.micro` | 10.5 | Inter Regular | 14 | ruler labels, badges, meter |
| `type.small` | 11.5 | Inter Regular | 16 | hints, secondary rows, status bar |
| `type.body` | 12.5 | Inter Regular | 18 | everything by default |
| `type.label` | 12.5 | Inter SemiBold (Medium later) | 18 | buttons, tabs, section titles |
| `type.title` | 14 | Inter SemiBold | 20 | panel and card titles |
| `type.heading` | 17 | Inter SemiBold (Display later) | 24 | dialog titles |
| `type.display` | 22 | Inter SemiBold (Display later) | 28 | start screen, onboarding |
| `type.mono` | 12 | JetBrains Mono | 18 | numbers in fields |
| `type.timecode` | 14 / 17 | JetBrains Mono | 20 / 24 | transport clock (14), big clock in the pill when wide (17) |

All sizes scale with the Text size preference (`font_scale`); hinting and gamma stay as `style::text_options` set them. Section titles are sentence case, never all caps. Numbers that change while playing (clock, frame) are always mono so digits do not shift.

## 4. Spacing and corner radii

**Grid:** 4 px. Tokens `sp.1` 4, `sp.2` 8, `sp.3` 12, `sp.4` 16, `sp.5` 20, `sp.6` 24, `sp.8` 32; `sp.half` 2 for hairline nudges only. Existing `style::S*` constants map onto this grid (S4, S8, S12, S16; S6 stays for compact rows).

| Where | Value |
|---|---|
| gap between docked cards, and between cards and the window edge | `sp.2` 8 |
| card padding | `sp.3` 12 (compact mode: 8) |
| dialog padding | `sp.5` 20 |
| dialog row gap / label to control | `sp.2` 8 / `sp.3` 12 |
| button padding | 12 × 6 (dialogs 16 × 7) |
| pill toolbar padding | 8 × 6, items 2 apart, groups 12 apart |
| menu item | 28 high, 10 px side padding, 4 px menu padding |

**Radii** (`design::tokens::radius`):

| Token | px | Use |
|---|---|---|
| `r.xs` | 4 | badges, meter bars, clip inner stripe |
| `r.sm` | 8 | text fields, number fields, checkboxes, timeline clips |
| `r.md` | 10 | buttons, segmented controls, tooltips, menu items |
| `r.lg` | 14 | menus, popovers, the preview frame |
| `r.card` | 16 | docked cards |
| `r.xl` | 22 | dialogs and windows |
| `r.pill` | full (height / 2) | pill toolbar, switches, chips, sliders' rails |

Nested radii follow `inner = outer - padding` (clamped to `r.xs`), so a control inside a card never looks fatter than the card.

## 5. Elevation and shadows

One light from above: shadows fall down (positive y), stronger with elevation. Colour `shadow` (crust). Values are at **High**; Medium multiplies blur and alpha by 0.75; Low keeps only e3 and e4 at half blur.

| Level | Token | Use | Blur | Offset y | Alpha | Glass tint |
|---|---|---|---|---|---|---|
| e0 | `elev.flat` | lanes, fields, bars | – | – | – | none |
| e1 | `elev.card` | docked cards | 14 | 3 | 0.35 | `glass` |
| e2 | `elev.float` | pill toolbar, chips, the floating clock | 22 | 6 | 0.45 | `glass` |
| e3 | `elev.popover` | menus, tooltips, combo popups | 26 | 8 | 0.50 | `raised` |
| e4 | `elev.dialog` | dialogs, Preferences | 44 | 16 | 0.55 | `raised` |

**Glow** (accent or kind colour, blurred, behind the element; High only for hover, Medium for selection only, Low never): selected clip 10 px at 0.45, primary button hover 12 px at 0.35, focused field 6 px at 0.30.

## 6. Glass

Glass = what is behind, blurred and dimmed, under a tint, a grain, a sheen and an edge highlight. Layers, back to front:

1. **Shadow** of the elevation level.
2. **Backdrop.** Where the surface lies over the preview picture: the *blurred backdrop texture* (the compositor's output, blurred on the GPU at quarter size, [6.2](#62-how-the-backdrop-is-made)), mapped by screen position, multiplied by `glass.dim`. Elsewhere: the colour that is really behind (window background or card), so a surface over chrome looks the same as one over a black frame.
3. **Tint**: `glass` (or `raised` for e3/e4) at the quality's tint alpha (flat; the sheen below supplies the vertical gradient).
4. **Grain**: a 64 × 64 tiling luminance-noise texture at `glass_noise_alpha` (breaks banding in the blur and gives the "frosted" feel).
5. **Sheen**: `highlight`, 0.06 at the top edge fading to 0 at 45 % of the height.
6. **Edge**: 1 px inside stroke in `glass_edge` (0.10), plus a 1 px top highlight in `highlight` (0.22) from corner to corner.

### 6.1 Per quality level

| | Low | Medium (default) | High |
|---|---|---|---|
| backdrop over the picture | none (the fake: tint over the real background colour) | dual-Kawase blur: 4 down + 2 up, output ¼ size (`BackdropSpec::MEDIUM`) | 5 down + 3 up, output ¼ size (`BackdropSpec::HIGH`) |
| blur radius (at the picture's size) | – | ≈ 32 px | ≈ 64 px |
| backdrop saturation | – | 1.15 | 1.20 |
| `glass.dim` | – | 0.55 | 0.55 |
| tint alpha (e1-e2 / e3-e4) | 0.97 / 0.98 | 0.82 / 0.86 | 0.74 / 0.80 |
| grain | off | 0.030 | 0.035 |
| sheen, edge highlight | edge only | both | both, plus the hover shine sweep |
| shadows | e3, e4 at half blur | × 0.75 | full |

**Readability rule:** with `dim` 0.55 and tint alpha ≥ 0.74 (`tokens::MIN_GLASS_TINT`) over `mantle`, the worst case (a pure white frame behind) composes to about `#36323f` (luminance 0.034), giving `text` 9.5:1, `text_secondary` 7:1 and `text_hint` 5.0:1 (`theme::tests::text_contrast_meets_the_design_minimums`). Lower tint alphas are not allowed. The timeline is never glass (it stays opaque `lanes`).

Why these strengths: the spike's first try (Medium 3 down + 1 up, about 16 px) left the edges of high-contrast footage readable through the glass, which looks like a dirty window rather than frosted glass; one more halving pass at each level made it read as glass at a cost of under 0.01 ms (section 13).

### 6.2 How the backdrop is made

egui-wgpu draws the whole UI in one render pass into the swap-chain image; a panel cannot read the pixels drawn under it in the same pass. Options considered in the `design-foundation` spike:

| Option | Verdict |
|---|---|
| A. Blur **the preview picture** (the compositor's output texture, which is already on the GPU) into a small texture and draw it under glass that overlaps the picture | **Chosen.** Reuses the existing wgpu device and the output texture; runs only when a new picture was composited *and* a glass surface overlaps the picture; cost is a handful of tiny passes at ½-1/16 size (measured in [section 13](#13-feasibility-results-design-foundation)). Read-only: the compositor and export are untouched. |
| B. Capture the previous UI frame (egui's screenshot path) and blur it | Rejected: a full-window GPU→CPU→GPU round trip per frame, one frame late, and it captures the glass itself (feedback). |
| C. Paint callback that copies the target mid-pass | Not possible in egui-wgpu: callbacks run inside the same render pass; the target cannot be sampled while it is being rendered. Would need a forked renderer with a pass split per glass layer. |
| D. Render the UI in two passes (under-layer to a texture, blur, then the rest) | Possible later with a custom eframe integration; large change for little gain since everything behind chrome is flat colour except the picture. |

So: **real blur where video is behind, the cheap fake elsewhere** (the fake is exact, because behind chrome there is only a flat colour, and a blurred flat colour is that colour). The blur is a dual-Kawase filter (`crates/render/src/backdrop.wgsl`): each down pass halves the size with a 5-tap filter, each up pass doubles it with an 8-tap tent; the last up pass applies saturation. Output is `Rgba8Unorm` (display-referred like the preview, no sRGB conversion), registered once with egui as a native texture and re-registered only when its size changes.

### 6.3 The primitive

`design::glass` paints glass with egui shapes only, all anti-aliased rounded `RectShape`s: the shadow, an opaque base, one textured with the blurred backdrop (cut to the part over the picture, with square corners where the picture's edge cuts it), the tint, one textured with a 64 × 64 tiling grain (`TextureOptions::LINEAR_REPEAT`), one textured with a 1 × 64 sheen ramp, the edge stroke and the top hairline. No custom meshes, so egui's feathering keeps every edge smooth.

- `glass::paint(painter, theme, rect, Glass)` paints a surface at a known rect (cards, the pill). `Glass::CARD`, `Glass::DIALOG`, `Glass::POPOVER`, `Glass::pill(height)`.
- `glass::frame(ui, theme, Glass, margin, |ui| ..)` reserves a shape slot, runs the contents, then fills the slot with the glass at the size the contents took (dialogs that size to their contents); it paints with the layer's painter so the shadow is not clipped to the window.
- `design::dialog(ctx, theme, title, id, width, &mut open, |ui| ..)`: a whole dialog on glass (title row, round close button, pop-in), with `design::dialog_closed` for frames it is not shown.
- `glass::sheen(painter, rect, corners, colour)`: the sheen alone (accent buttons).
- Each frame the preview publishes its picture rect and the backdrop texture (`glass::publish`, egui temp memory); each glass surface that intersects the picture marks it (`glass::take_wanted` reads and clears the mark), and the next frame's `EditorApp::redraw_backdrop` blurs only then, once per new picture (`Preview::composites` counts them). When no glass overlaps the picture (no dialog open), the blur never runs. A blur made for an older picture is never shown (the published texture is withheld until it matches the picture).

## 7. Icons

Phosphor-style duotone. The repo's icons are drawn in code (`crates/app/src/icons.rs`, a gallery test checks them); there is no icon font or SVG set. Wanted and **not in the repo** (nothing downloaded): **Phosphor Icons duotone** (`@phosphor-icons/core` 2.x SVGs) under the **MIT licence**. Until it is added, the `design-icons` PR draws the duotone layer in code for the existing glyphs following the same rules.

| Rule | Value |
|---|---|
| design grid | 24 × 24 with a 2 px live-area margin; drawn at 14, 16 or 20 px (`style::ICON` 14 in bars, 16 in the pill and cards, 20 in dialogs and the start screen) |
| stroke | 1.5 px at 16 px (scales linearly; never below 1.25 device px: `icons::stroke_width_px`), round caps and joins |
| duotone | the main shape as stroke in the ink colour; one secondary **fill** layer (the "body" of the glyph: the scissors' handles, the speaker cone, the shape's interior) in the same colour at **20 %** opacity |
| states | rest: ink `text_secondary`, fill 20 %; hover: ink `text`, fill 28 %; active/on: ink `accent`, fill `accent` at 35 %; disabled: ink `text_disabled`, fill 12 % |
| alignment | pixel-snapped centres at integer zoom; optical centring for play/arrows (shift 1 px right) |
| no arrow glyphs in text | still the rule (the font lacks them); arrows are icons |

## 8. Components

All states for every component. "Glow" and "shine" depend on quality ([section 10](#10-quality-levels)); every hover/press change animates with the motion tokens of [section 9](#9-motion) and snaps when Reduce animations is on. Focus = keyboard focus (egui focus), shown as the `accent.focus` ring; pointer clicks do not show it.

| Component | Rest | Hover | Pressed | Focus | Disabled | Selected / on |
|---|---|---|---|---|---|---|
| **Primary button** (one per dialog) | accent fill, `on_accent` label (label type), `r.md`, top sheen 0.12 | `accent.hover` fill, glow 12 px 0.35 (High), shine sweep once (High) | `accent.pressed`, scale 0.97 (spring `snappy`) | ring | 40 % opacity, no glow | – |
| **Secondary button** | `widget` fill, `border` 1 px, `text` | `widget_hover`, border `clip_border` | `widget_active`, scale 0.97 | ring | 40 % | – |
| **Ghost / icon button** | no fill, ink `text_secondary` | `widget_hover` at 70 %, ink `text`, icon fill 28 % | `widget_active`, scale 0.94 | ring (round) | ink `text_disabled` | – |
| **Icon toggle** | as ghost | as ghost | as ghost | ring | as ghost | `accent.subtle` fill, ink `accent`, icon fill 35 % |
| **Danger button** | ghost, ink `danger` | fill `danger`, ink `on_accent` | darker by 0.18 | ring | 40 % | – |
| **Switch** (replaces checkboxes in Preferences) | rail `widget` `r.pill` 32 × 18, knob `text_secondary` | rail `widget_hover` | knob stretches 1.2× (spring) | ring | 40 % | rail accent, knob `on_accent`, knob slides (`snappy`) |
| **Checkbox** | 16 px `r.xs` box, `border` | border `clip_border` | box 0.94 | ring | 40 % | accent fill, check in `on_accent` drawn in with a 140 ms stroke ease |
| **Slider** | rail 4 px `widget` `r.pill`, trailing fill accent, knob 14 px `text` | knob grows to 16 px, glow 6 px (High) | knob `accent.hover` | ring around knob | 40 % | – |
| **Number field / drag value** | `field` fill, `r.sm`, mono, `border_subtle` | border `border`, cursor ↔ | dragging: border accent | border accent + ring | 40 % | – |
| **Text field** | `field`, `r.sm`, 1 px `border_subtle` | border `border` | – | border accent, glow 6 px 0.30 | 40 % | selection `accent.selection` |
| **Segmented control / tabs** | track `widget` `r.md`; labels `text_secondary` | label `text` | – | ring on the segment | 40 % | a **sliding highlight** (`accent.subtle` pill, `r.md` - 2) springs to the chosen segment (`snappy`); label `accent` |
| **Menu** (menu bar, context menus) | glass e3, `r.lg`, items 28 high | item highlight `widget_hover` slides between items (`snappy`) | item `widget_active` | highlight + ring | item ink `text_disabled` | check / dot in accent |
| **Combo popup** | as menu, opens below with `pop` from 0.96 | – | – | – | – | current item `accent.subtle` |
| **Dialog** | glass e4, `r.xl`, 20 px padding, title row (`type.heading`) with a close button, footer rule | – | – | first field focused | – | – |
| **Tooltip** | glass e3 at tint 0.92, `r.md`, `type.small`, max 380 px | – | – | – | – | – |
| **Card / docked panel** | glass e1 (`r.card`), 8 px gaps, title `type.title` + optional actions at the right | edge highlight 0.14 while the pointer is inside | – | – | – | – |
| **Pill toolbar** | glass e2, `r.pill`, 40 high, sized to its buttons and centred in the 52 px transport band between the panels and the timeline (it never covers the picture), 6 px from both | – | – | – | – | idle fade: while playing and the pointer has been still for 2 s and is not over the band (setting `toolbar_fade`), fades out in 420 ms; any pointer movement, a press or pausing brings it back in 140 ms |
| **Title bar** | 40 high, glass e1 over `bg.window`, app mark + project name + menus left, window controls right (28 px round) | controls: `widget_hover`; close: `danger` fill | scale 0.94 | ring | – | maximised: restore icon |
| **Timeline clip** | body `mix(lanes, kind, 0.30)` as a gradient (+0.06 lighter at the top), 3 px kind stripe on top, `r.sm`, 1 px `clip_border` inside, top hairline highlight 0.12 | body +0.06, edge highlight 0.20, shine sweep (High) | – | – | offline: hatched `danger` 18 % | accent 1.5 px edge, glow 10 px in the kind colour (Medium+), handles shown |
| **Block** (zoom, blur, shake, ramps) | as clip in the block's kind colour, `r.xs`… `r.sm` by height | as clip | – | – | – | as clip |
| **Ruler** | `widget` band, ticks `tick_minor` / `tick_major`, labels `type.micro` mono `text_hint` | hover time tooltip | – | – | – | in/out range `accent.selection` |
| **Playhead** | 1.5 px accent line, 10 px rounded head with glow 8 px (Medium+) | head grows 1.2× | drag: line 2 px | – | – | – |
| **Scrollbars** | solid gutter (never covers content: `style::scroll_style`), 6 px handle `r.pill`, 35 % idle | 70 % | 100 % | – | – | – |

Selection rows in lists: `accent.subtle` with a 2 px accent bar at the left that slides between rows (`snappy`).

## 9. Motion

`design::motion` drives every animation: keyed values stored in egui temp memory (`motion::spring`, `motion::ease`, `motion::interact` for hover/press/focus), stepped with the frame's real time, repaint requested only while a value is moving. The engine is UI-only and never touches project data (no keyframes anywhere).

### 9.1 Tokens

| Token | Duration | Curve | Use |
|---|---|---|---|
| `dur.micro` | 90 ms | `ease.standard` | colour changes, hover tints |
| `dur.short` | 140 ms | `ease.standard` | toggles, checks, press feedback release |
| `dur.medium` | 220 ms | `ease.emphasized` | menus open, tab highlight (when not spring) |
| `dur.long` | 320 ms | `ease.emphasized` | dialogs, panels in |
| `dur.page` | 420 ms | `ease.emphasized` | page transitions, toolbar idle fade |

Easing (cubic Béziers): `ease.standard` (0.2, 0, 0, 1); `ease.emphasized` (0.3, 0, 0, 1); `ease.decelerate` (0, 0, 0.2, 1); `ease.accelerate` (0.3, 0, 1, 1); `linear`.

Springs (mass 1, defined by response time and damping ratio; stiffness = (2π / response)², damping = 2 · ratio · 2π / response):

| Spring | Response | Damping ratio | Feel | Use |
|---|---|---|---|---|
| `spring.snappy` | 0.18 s | 0.90 | quick, no visible overshoot | sliding highlights, switches, press scale |
| `spring.pop` | 0.32 s | 0.68 | ~5 % overshoot | dialog, menu and popover pop-in (scale 0.94 to 1, opacity 0 to 1) |
| `spring.gentle` | 0.45 s | 1.00 | soft, critically damped | panels resizing, cards appearing, glow |

A spring is settled when `|value - target| < 0.001` and `|velocity| < 0.01`; it then snaps exactly to the target and stops requesting repaints. Steps are clamped to 1/30 s (sub-stepped), so a stalled frame never explodes a spring.

### 9.2 What animates

- Pop-ins: dialogs, menus, combo popups, tooltips (opacity only for tooltips), the context menu (from the pointer).
- Hover: tint (`dur.micro`), glow (`spring.gentle`), shine sweep once per hover entry (High only, 600 ms, a 30° highlight band crossing the button).
- Press: scale 0.97 (buttons) / 0.94 (icon buttons) with `spring.snappy`, released with the same spring (the action fires on click, never after the animation).
- Sliding highlights: segmented controls, tabs, menu item hover, selected list row, Preferences section list.
- Page transitions ("cinematic"): start screen to editor, Preferences sections, Export Simple/Advanced: outgoing fades and slides 12 px and scales to 0.98 over `dur.page`, incoming the opposite, cross-faded; the window is never blocked.
- Toolbar idle fade ([section 8](#8-components)).
- **Never animated:** the playhead, the preview picture, timeline scrolling/zooming driven by input, clip positions during drags, meters (they already smooth), anything during a bench run.

### 9.3 Reduced motion

Setting `reduce_animations` (default off; also forced on by the env var `VOID_REDUCE_MOTION=1` for tests): springs and eases jump to their target at once; pop-ins become 90 ms opacity fades; shine sweeps, glow pulses and page slides are off (cross-fade only, 90 ms); the toolbar idle fade becomes a 90 ms fade. Hover colour changes still happen (instantly).

### 9.4 Repaint rules

- A moving value calls `ctx.request_repaint()` (next vsync) for that frame only; a settled UI requests nothing, so an idle editor uses no CPU (checked by the `idle_ui_requests_no_repaint` test).
- Delayed starts (toolbar idle fade after 2 s) use `ctx.request_repaint_after(remaining)`, not polling.
- While playing the UI repaints every frame anyway; animations add work only inside that frame (a few floats each).

## 10. Quality levels

Settings `effects_quality` = `low` | `medium` (default) | `high`, `glass` (default on), `reduce_animations` (default off) and `toolbar_fade` (default on), all in `settings.toml` (an unknown quality falls back to medium). The Preferences rows arrive in `design-prefs`; until then the keys can be edited by hand, and `--effects low|medium|high`, `--glass` / `--no-glass` and `--reduce-motion` override them for one run without saving (benches and screenshots). `--bench-ui export` keeps the Export dialog open over the playing picture during a bench (the worst case for glass: a blur for every new picture).

| | Low | Medium | High |
|---|---|---|---|
| glass backdrop blur | off (fake glass) | ¼ size, r≈16 | ¼ size, r≈32 |
| grain, sheen | off | on | on |
| shadows | e3/e4 only, half blur | × 0.75 | full |
| glow | off | selection, focus | + hover glow |
| shine sweeps | off | off | on |
| springs and pop-ins | on (cheap) | on | on |
| page transitions | cross-fade | slide + fade | slide + fade + scale |

`glass = false` is Low's glass with the other effects of the chosen level. Bench runs always measure at the level given on the command line and report it.

## 11. Accessibility

- **Contrast minimums:** body text 4.5:1 on its surface (including glass over white, [6.1](#61-per-quality-level)), large text (≥ 17 px or ≥ 14 px SemiBold) and icons 3:1, control boundaries and focus rings 3:1 against the surrounding surface. Checked by a unit test over the theme roles (`design-polish` extends it to the light theme and every glass level).
- **Focus rings:** every focusable control shows the 2 px accent ring 2 px outside when focused by keyboard; never removed by styling, never animated away.
- **Keyboard navigation preserved:** the restyle changes paint, not behaviour: Tab order, Enter/Escape in dialogs, arrow keys in menus and lists, the whole keymap (F1 window is the authority). Custom-painted widgets keep `widget_info` (role, label, selected) so egui's accessibility tree and keyboard focus keep working.
- **Reduce animations** setting ([9.3](#93-reduced-motion)); no flashing faster than 3 Hz anywhere.
- **Not colour alone:** clip kinds keep their labels/icons; toggles change fill *and* ink; errors have text.
- **Scale:** every token scales with Interface scale and Text size; hit targets stay ≥ 22 px at 100 %.

## 12. Performance budget

Measured per frame on the reference machine (Ryzen 7 5800X, RX 9070 XT) at 1080p and 1440p; a PR that exceeds a budget must say why in its description.

| Item | Budget |
|---|---|
| UI work p95 while playing (whole `ui()`) | within the run-to-run spread of `main`; never a frame > 20 ms |
| backdrop blur (GPU, per new picture, High, 1440p source) | ≤ 0.15 ms |
| glass surface paint (CPU, tessellation included) | ≤ 0.05 ms each |
| animations | ≤ 0.02 ms per 100 active values |
| idle | 0 repaints when nothing moves |
| playback | LATE 0, underruns 0; scrub lag unchanged |

## 13. Feasibility results (`design-foundation`)

Numbers from the spike; full tables and commands in the PR description and [history/ui.md](history/ui.md#design-system-foundation-design-foundation).

**Backdrop blur, GPU time** (`void-bench glass --count 300`, headless, timestamp queries around the whole chain, RX 9070 XT). Low does not blur.

| Source | Medium (4 down, 2 up) p50 / p95 | High (5 down, 3 up) p50 / p95 | CPU encode + submit p50, Medium / High |
|---|---|---|---|
| 1920x1080 | 0.038 / 0.039 ms | 0.045 / 0.045 ms | 0.022 / 0.025 ms |
| 2560x1440 | 0.068 ms | 0.078 ms | 0.021 / 0.026 ms |

That is about a third to a half of the 0.15 ms budget at High at 1440p. In the app the blur runs once per new picture only while glass overlaps it (0 blurs with the dialog closed), and its CPU side measures about 0.15 ms p50 (texture registration included).

**`--bench-play 20 --bench-start 0`** on a 120 Hz Hyprland output, `main` vs this branch built the same session, back to back. The external sampler averages `gpu_busy_percent` over seconds 5 to 20. A 60 fps HEVC clip uses `--fps 60`; a 1080p120 CBR clip uses `--fps 120`.

| Run | 60 fps: work p95 / GPU busy | 120 fps: work p95 / GPU busy |
|---|---|---|
| `main` (first and last run) | 0.79, 0.76 ms / 8.5, 8.3 % | 0.79, 0.86 ms / 10.8, 12.1 % |
| branch, no dialog (Medium) | 0.76 ms / 9.4 % | 0.93 ms / 13.1 % |
| branch, no dialog, glass off | 0.77 ms / 9.0 % | 0.88 ms / 12.6 % |
| Export dialog open, Low | 0.84 ms / 9.1 % | 0.95-1.00 ms / 12.7-13.9 % |
| Export dialog open, Medium | 1.01 ms / 9.6 % | 1.12-1.16 ms / 13.7-14.7 % |
| Export dialog open, High | 1.11 ms / 10.2 % | 1.17-1.19 ms / 14.3-14.4 % |
| Export dialog open, glass off | 0.93 ms / 9.3 % | 0.96 ms / 12.8 % |

- Every run: LATE 0, no UI frame over 20 ms, UI frame p95 8.40-8.57 ms (the 120 Hz vsync).
- With the dialog closed the branch is within `main`'s spread. With the glass dialog open over a playing picture, work p95 rises by about 0.25 ms at Medium. About 0.1 ms of that is the dialog itself (compare "glass off"); the rest is the blur's CPU side.
- GPU busy rises by 1-2 points at 120 fps, about 0.1-0.15 ms of GPU time per frame.
- Skipped frames at 120 fps, where two video frames fall due within one vsync: `main` skipped 0-2 per run in 7 runs. The branch skipped 0 in 9 of 13 dialog runs, 3 in one and 38 in another (the latter with one audio underrun, at Low, which does no blur work). In one more (Medium) it skipped 120 frames, one 1-second phase burst, while the worst UI frame was 8.75 ms. None of these reproduced on rerun. They are phase jitter between a 120 fps timeline and a 120 Hz display rather than missed frames, but treat the 120 fps dialog-open case as the one to watch.
- Scrub (`--bench-scrub 8`): identical to `main`, p50 67 / p95 117 ms behind the playhead.

**Screenshots** ([design/](design/)): `export-low.png`, `export-medium.png`, `export-high.png` (the Export dialog over the picture at each level), `export-medium-crop.png`, `main-medium.png` (the pill transport and the properties card with a clip selected), `toolbar-medium.png`, `properties-medium.png`.

## 14. Implementation plan

Small PRs, in order, each branched from the latest `main`. "Bench" = `--bench-play 20 --bench-start 0` at 1080p60 and 1080p120 (CBR 80 clip) plus `--bench-scrub 8`, before and after, back to back, glass on/off and Low/Medium/High where the PR touches glass or animation. "Screens" = `--screenshot-ui` of every target listed, compared with the previous PR (pixel diff to confirm that only the intended surfaces changed).

| # | Branch | Scope | Risks | Verified by |
|---|---|---|---|---|
| 1 | `design-foundation` (**this**) | design doc; colour/size/shadow/motion tokens; `effects_quality`, `glass`, `reduce_animations`, `toolbar_fade` settings; custom-hex accent plumbing; motion engine; GPU backdrop + glass primitive; showcase: Export dialog, pill toolbar, properties card | the glass pass on the playback path; the pill moving the transport controls; egui layer transforms for pop-ins | unit tests (springs settle, reduced motion snaps, idle requests no repaint, tokens resolve, contrast); `void-bench glass` at 1080p/1440p; bench glass on/off × 3 levels; screens `main`, `export`, `export-advanced`, `properties` |
| 2 | `design-prefs` | Preferences > Appearance: Theme (Dark / Light), accent swatches + custom colour, Effects quality, Glass, Reduce animations, Toolbar fades when idle, Window frame (Custom / System); `theme-light.toml` | the prefs reset test enumerates every row (update it with the rows); light theme contrast | prefs tests; screens `prefs-appearance` dark/light; contrast test over the light palette |
| 3 | `design-icons` | duotone layer for every glyph in `icons.rs` (or Phosphor duotone SVGs if the owner adds them, MIT), icon sizes 14/16/20, states | blurry icons at fractional scale | icon gallery test; screens at `--zoom 1` and `1.25` |
| 4 | `design-widgets` | buttons, switches, checkboxes, sliders, fields, segmented/tabs with sliding highlight, tooltips, scrollbars on `motion` + tokens in `app::widgets` | per-frame cost in bars; changed hit areas | widget tests (click areas unchanged); UI p95 bench; screens of every dialog |
| 5 | `design-panels` | all docked panels as cards with gaps (media list, preview frame `r.lg`, timeline card), menu bar, status bar; pill toolbar options | layout shifts, panel resize handles inside gaps | onboarding rect tests; screens `main` at 1280, 1600, 1920 wide; bench |
| 6 | `design-timeline` | glassy clips, selection glow, blocks, ruler, playhead head, markers, lane backgrounds | **the hottest per-frame path** (hundreds of clips): glow and gradients must batch | `long.void` and `shapes-many-60.void` bench (UI p95 within spread); gesture tests unchanged; screens `main`, `history` |
| 7 | `design-dialogs` | every window and modal on `glass::frame` with pop-in; menus and context menus on glass with sliding item highlight; page transitions (start screen, Preferences sections, Export modes) | egui `Window`/`Modal` frames and layer transforms (input mapping during the pop) | screens of every `--screenshot-ui` target; keyboard walk of every dialog (Tab, Enter, Escape) |
| 8 | `design-titlebar` | client-side title bar (`with_decorations(false)`, `ViewportCommand::StartDrag` / `BeginResize` on 6 px edges, double-click maximise, min/max/close), merges the menu bar; Settings "Use system window frame" (needs restart); Wayland (Hyprland: tiling ignores the frame, CSD still draws), X11 and Windows (winit, same commands; snap layouts need the system frame) | resize edges on Wayland, tiling compositors, double title bars on GNOME | manual matrix: Hyprland, KDE Wayland, X11, Windows 11; screens with both frames |
| 9 | `design-polish` | shine and glow tuning, Reduce animations audit, contrast test over all roles and glass levels, README screenshot, `docs/screenshot.png` | none functional | full bench set; screens; contrast test |

Rules for every design PR: colours only from roles; sizes, radii, shadows, durations only from `design::tokens`; build controls with `app::widgets`; nothing in `void-render` but read-only UI passes; no `.void` change; no keyframes; bench before and after anything on the per-frame path.
