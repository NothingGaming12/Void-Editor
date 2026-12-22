# The 1.1 creative batch (effects-batch)

More video effects (stage A), transitions (stage B) and text effects (stage C). No keyframes anywhere: every value holds for a whole clip.

**File format v21** (a v20 build would drop the effects on save, so it refuses v21); v2-v20 parse with the current structs, every new field is absent or at a default that writes nothing. Fixture `crates/core/tests/fixtures/v20.void` was written by the real v20 build (main at c4aae97, `void-bench shapes` shapes-many-60, paths rewritten to `/clips/`); `version_20_file_migrates` checks that saving it again changes only the version line.

New kinds are stored by **stable text id**, so a later build can add more without breaking this one: an id this build doesn't know is kept in the file, shown as unavailable and skipped.

## Stage A: clip effects

- **Model** (`void_core::fx`): `Clip::effects: Vec<ClipEffect { effect: String, enabled, values: BTreeMap<String, f32> }>`, video and image clips only, at most `MAX_CLIP_EFFECTS` (12). The table `EFFECTS` (id, labels, group, parameters with range, default and kind) drives the panel, clamping, Reset and the tests. `Clip::effect_chain(t, fps)` resolves a stack to an `EffectChain` (a fixed array of `EffectOp`, no allocation) at the timeline frame; `None` means "draw this clip as if it had no stack". Edits are `StackEdit`s that name an effect by id and occurrence, so one edit works on several clips with different stacks.
- **Extended, not duplicated:** `Vignette` gained `size`, `roundness`, `color`, `off`; `Glow` gained `tint`, `off`; `ColorGrade` gained `brightness`, `gamma`, `hue`, `mono`, `off`. Engine code must use `drawn_vignette()` / `drawn_glow()` / `grade_of()`, which respect the switches.
- **Order:** colour grade, vignette (layer shader), the stack in list order, glow, then opacity and any transition. The blurred background fill is not affected by the stack.
- **Rendering** (`void_render::FxRenderer`, `fx.wgsl`): a layer with a chain is drawn alone into a transparent output-sized texture, the passes go back and forth between two `Rgba16Float` textures, and a last pass composites with opacity and the transition share. Lengths are fractions of the canvas height (divided by the zoom window's height), so proxies, zooms and output sizes agree. The Gaussian is separable; above a sigma of 4 texels the picture is halved first (up to 3 times), so the cost hardly depends on the radius.
  - *Blur*: strength maps to sigma by its square, up to a cap; "keep edges" divides the blurred colour by the blurred alpha and applies the original alpha.
  - *Sharpen*: unsharp mask on luma only, clamped to the layer's alpha.
  - *Grain*: value noise on a lattice in canvas space, seeded by `fx::seed_of(project frame)`, weighted by `1 - 0.75 (2 luma - 1)^2`. `Player::has_moving_effects` redraws at each new timeline frame so grain also moves over a still.
  - *Aberration*: red and blue sampled a step either way (radial grows with the square of the distance from the canvas centre), alpha is the largest of the three.
- **8 bits in, 8 bits out without banding:** the final pass dithers by +-0.35 of an 8-bit step. That is less than half a step on purpose: half floats lose up to a step of 1/8 per pass on some GPUs, and a flat colour must come out exactly as it went in (`a_blur_softens_a_step_and_leaves_flat_colour_exact`). `stored()` in the shader stops GPUs that truncate from drifting.
- **The later vignette and colour options are separate pipelines** (`override EXTRAS` in `yuv.wgsl`), not a branch on a uniform. With a plain branch, projects with an old colour grade changed by one level on about one pixel in a million: extra code changes how the shader compiler contracts and rounds. Never add a runtime branch to `yuv.wgsl` for a new option; put it behind `EXTRAS`.
- **Colour space:** display-referred R'G'B' like the rest. Brightness adds `0.5 x` value after contrast, gamma is `pow(c, 2^-gamma)`, then saturation and vibrance, then hue as a turn of the BT.709 Cb/Cr plane (luma kept), then black and white (BT.709 luma), then the clamp and the LUT. HDR is not tone mapped (unchanged).
- **UI:** `app::effects_props`; `Action::CopyEffects` / `PasteEffects` (unbound). `--screenshot-ui properties-<y>[-<cx>-<cy>]` scrolls the properties panel and clicks.
- **Bench:** `void-bench fx <clip> --out DIR` writes one project per effect plus `fx-all.void` and `fx-stack.void` (two layers). `void-bench frames <file.void...> [--count N] [--at S,S] [--size WxH] [--dump DIR]` hashes raw composited frames (no encoder), for comparing builds, and writes PNGs. `cargo test --release -p void-render --test fx -- --ignored --nocapture` prints the GPU cost per effect.
- **Not done / limits:** effects on text and shapes, a blur "fill" mode (Fit with blurred background covers it), masks for an effect, presets of whole stacks.

## Stage B: transitions

- **Model** (`void_core::transition`): 16 new `TransitionKind`s, grouped by `TransitionGroup` for the menus. The kinds are still stored by name (`WipeLeft`), now through `open_enum.rs`: a name this build doesn't know becomes `Unknown(name)`, keeps the clips and the transition, plays as a cut in the middle and is written back unchanged. Unknown names are interned (leaked once each, at most 64 bytes) so the enum stays `Copy`.
- **Options** are `Transition::look: TransitionLook { ease, color, softness }`, each `None` = the kind's default and then absent from the file. Changing the type keeps the options only between directions of one type.
- **Ease:** cubic. Pushes, slides, zooms and the spin default to ease in and out, blends to even; flash, glitch and RGB split have their own timing and no choice. The audio crossfade ignores the pace (equal power, as before).
- **Rendering:** `transition_mix_of` gives a side either a weight (`Mix`: dissolve, dip to black, wipes; the old path, untouched) or `Mix::pair` (`PairFx`). For those `Compositor::draw_pair` draws each side as the **whole canvas** into its own texture (at the output's density, rounded up to a power of two under a zoom, at most 4096 px), then `pair.wgsl` combines them in one pass in canvas positions, so a zoom block or a cropped export shows a part of the same transition. The blur dissolve then runs one Gaussian over the mix (`FxRenderer`), at most 3.5 % of the canvas height at the middle.
- **Past the edge** of the canvas (zoom, spin, glitch) a picture is mirrored where it reaches the edge opaquely and clear elsewhere, so a full clip never shows a gap and a small overlay never shows a repeat. The spin enlarges by `|cos a| + max(w/h, h/w) |sin a|`.
- **Glitch** is seeded by the number of 1/15 s steps since the transition began: the same on every run, in the preview and in export. Motion streaks take 16 samples with a per-pixel offset from an integer hash.
- **Pipelines** are built ahead of playback by `prepare_pairs`, as for the older transitions.
- **UI:** `transition_ui::{kind_list, kind_menu, look_rows}`. No animated thumbnails (each would need two live pictures); a list grouped by type instead. `--screenshot-ui transition[-<n>]` selects the n-th transition.
- **Bench:** `void-bench transitions` also writes `trans-new.void` (every new kind and a soft wipe, 1 s each). The older projects it writes use the first six kinds only, so they stay comparable.

## Stage C: text effects

- **Model** (`void_core::text`): `AnimKind` gained `Scale`, `Bounce`, `Glitch`, `Words` (and `Unknown(name)`, as for transitions); `TextAnim::distance` (slides, 0.15 of the frame by default); `TextClip::emphasis: TextLoop { kind: LoopKind, amount, hz }`; `TextStyle::word_reveal`. All are absent from the file at their defaults. Shapes offer Bounce and Scale, not Glitch or Words. Word timings were already stored (v14), so v21 adds nothing for captions.
- **Clock:** In and Out run from the clip's ends as before. Emphasis and the glitch pattern run on *clip time* (`source_in` plus the time into the clip, like the word timings), so splitting a clip doesn't restart them.
- **Curves:** Scale is a cubic ease-out; Bounce is `1 - e^(-5p) (1 - p) cos(3 pi p)` (peak 1.13); Pulse a raised cosine; the hop a parabola; Shake the shake lane's smooth noise; the glitch changes its pattern 15 times a second, seeded by the step.
- **Which picture:** `Clip::text_at` still returns the text to rasterize plus a transform. Reveals (letters, words, the voice) combine by taking whichever stops earliest; Scale, Bounce and every emphasis reuse one picture. `TextClip::variants` lists the ones to draw ahead. The layout and the box are always those of the whole text.
- **Word reveal** runs up to the start of the word after the last one started, so punctuation comes with its word. Without valid timings the whole line shows; the highlight is off too, as before.
- **Glitch** is a pass over the text's layer (`EffectOp::Glitch`, `fs_glitch`), from `Clip::text_effects`, which is `None` for any other text: those layers take the old path untouched. The flicker is opacity from `text_at`.
- **Limits:** lengths stay at 5 s at most, so a slow typewriter on a long text is capped; the shake's sideways reach is a share of the width, so it is smaller on a vertical canvas; the preview may show a glitching text a frame before its first picture is rasterized, as for any text.
- **Bench:** `void-bench text` also writes `text-fx.void`, `text-fx-tall.void` (1080x1920) and `caption-words.void`.

## Results (Windows 11, RX 9070 XT, D3D11VA, 2026-12-21)

| `--bench-play 20 --bench-start 0` | Presented | LATE | UI p95 / max | Frames > 20 ms |
|---|---|---|---|---|
| 1080p60 OBS clip, main | 1141 | 0 | 8.79-8.97 / 15.4 ms | 0 |
| same, stage A / B / C | 1140 / 1140 / 1140 | 0 / 0 / 0 | 8.97 / 8.76 / 8.90 ms (max 16.0 / 12.3 / 12.8) | 0 / 0 / 0 |
| `fx-all` (blur, sharpen, grain, aberration, vignette, glow on one clip; 14 s) | 840 of 840 | 0 | 8.80 ms | - |
| `fx-stack` (the same on two decoded layers) | 889 of 1140 | 2 | 8.87 ms | 14 |
| two decoded layers, no new effect (`color-two-60`), main / stage A | 669 / 683 of 840 | 3 / 4 | 9.06 / 8.91 ms | - |
| `trans-new`, 0-25 s | 1439 of 1440 | 0 | 8.68 / 18.7 ms | 0 |
| `text-fx` / `caption-words` | 1140 / 1140 | 0 / 0 | 8.62 / 8.64 ms (max 16.8 / 17.3) | 0 / 0 |

GPU time per 1080p frame: blur 0.64, sharpen 0.66, grain 0.52, aberration 0.53, all together 0.86 ms. Two 1080p60 layers decoded at once drop frames on main as well (D3D11VA read-back), effects or not.

Projects without the new features: 35 generated v20 projects give the same frame hashes as main at 1080p and at 1080x1920, and 8 of them exported with AMF H.264 are byte-identical files. libx264 can't be compared this way: main's own export differs from run to run.
