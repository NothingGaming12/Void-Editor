# Color pipeline

Why video is display-referred, tag resolution, and the verification method. Moved verbatim out of CLAUDE.md; see [README](README.md). The text is unchanged.

## Color pipeline (decided after the "too dark" bug)
Video is **display-referred**. The YUV→RGB matrix produces gamma-encoded R'G'B', which must reach the screen with **no sRGB decode or encode anywhere**.
- `void_render::OUTPUT_FORMAT` is `Rgba8Unorm` (never `*Srgb`). egui-wgpu 0.37 treats every texture sample as gamma-encoded and expects `Rgba8Unorm` for native textures, so an sRGB view would linearize on sample. That was the bug: the picture averaged 6.4/255 against a 38.6/255 reference.
- Tag resolution per frame: **frame tags → stream (codecpar) tags → defaults** (BT.709 if height ≥ 720, else BT.601; limited range; chroma `left` for MPEG codecs, `center` for JPEG formats). Implemented in `void_media::frame::VideoFrame::from_ffmpeg`.
- `av_hwframe_transfer_data` copies pixels only. Always call `av_frame_copy_props` afterwards, or every VAAPI frame arrives untagged. Before this fix, 540p proxies were silently decoded as BT.601.
- Chroma siting is honored: the shader offsets chroma texture coordinates (`left` = +0.5 luma px horizontally). OBS clips are tagged `left`.
- Plain color/layout types (`PixelLayout`, `ColorMatrix`, `ChromaLocation`, `ColorSpace`) live in `void-core` and are shared by media and render.
- The proxy encode must carry the tags explicitly (`-color_range`, `-colorspace`, `-color_primaries`, `-color_trc`, `-chroma_sample_location`, plus `out_range`/`out_color_matrix` on `scale_vaapi`).

Both OBS test clips report: matrix bt709, range tv, transfer bt709, primaries bt709, chroma left.

**Verification** (`void-bench color <file> [--sw] [--frame N] [--ref ORIGINAL]`): renders a frame through our GPU path, reads it back, models what egui shows (`void_render::displayed_rgb`), and diffs it against FFmpeg swscale (`bilinear+accurate_rnd+full_chroma_int`, explicit matrix/range).
| Case | mean abs diff (R/G/B) | avg level ours/ref |
|---|---|---|
| Before fix (vs zimg ref) | 33.4 / 32.5 / 30.8 | 6.4 / 38.6 |
| After, originals, HW+SW, both clips | 0.02–0.39 | equal within 0.1 |
| After, with chroma forced to `center` (swscale's assumption) | 0.03–0.04, max 1 | equal |
| After, 540p proxy vs scaled original | 1.8–4.9 (qp30 + scaler) | equal within 0.2 |

The remaining max diffs (~30–46) against swscale are only at sharp chroma edges: swscale ignores chroma location and we honor `left`. Don't use zimg/zscale as the reference: with `dither=none` it truncates instead of rounding (Y=100 → 97, exact 97.8).

**Regression test:** `crates/render/tests/known_colors.rs` renders solid frames of 10 known colors (BT.709/601 × limited/full × NV12/planar) on a headless GPU and asserts ≤2 levels error on screen. It skips without a GPU. A mutation check confirmed it fails on the old bug (mid grey 128 → 56).
