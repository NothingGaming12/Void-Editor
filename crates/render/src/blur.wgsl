// Blur, mosaic and black box of a region (rectangle or ellipse) of the composited picture.
//
// Gaussian: two passes. `fs_h` blurs the region (padded vertically) from the
// output into a scratch texture; `fs_v` blurs that vertically and blends the
// result over the output through the shape's mask. Mosaic: one pass from a
// copy of the output. Everything is display-referred R'G'B', like the rest of
// the pipeline: no sRGB conversion.

struct Params {
    // Region in output UV: x, y, w, h.
    rect: vec4<f32>,
    // dir.xy: UV step of one pixel along the blur axis, sigma (px), tap spacing (px).
    blur: vec4<f32>,
    // taps each side, 1 = ellipse, output width, output height (px).
    shape: vec4<f32>,
    // The canvas window the output shows: x, y, w, h (canvas fractions).
    window: vec4<f32>,
    // Mosaic: canvas width, canvas height, cell size (canvas px).
    cell: vec4<f32>,
    // Glow: threshold (luma), amount.
    glow: vec4<f32>,
    // Fill: a layer's transition share (weight, dim, wipe flag) and its wipe mask.
    mix: vec4<f32>,
    wipe: vec4<f32>,
};

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> params: Params;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: VsOut;
    out.pos = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    out.uv = uv;
    return out;
}

// 1 inside the shape, 0 outside, one pixel of anti-aliasing at the edge.
fn mask(uv: vec2<f32>) -> f32 {
    let size = params.shape.zw;
    let half = params.rect.zw * size * 0.5;
    let d = uv * size - (params.rect.xy * size + half);
    var sdf: f32;
    if params.shape.y > 0.5 {
        let p = d / max(half, vec2<f32>(0.5));
        sdf = (length(p) - 1.0) * min(half.x, half.y);
    } else {
        sdf = max(abs(d.x) - half.x, abs(d.y) - half.y);
    }
    return clamp(0.5 - sdf, 0.0, 1.0);
}

fn gaussian(uv: vec2<f32>) -> vec3<f32> {
    let sigma = params.blur.z;
    let spacing = params.blur.w;
    let taps = i32(params.shape.x);
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    for (var i = -taps; i <= taps; i = i + 1) {
        let off = f32(i) * spacing;
        let w = exp(-(off * off) / (2.0 * sigma * sigma));
        sum += textureSample(src, samp, uv + params.blur.xy * off).rgb * w;
        weight += w;
    }
    return sum / weight;
}

@fragment
fn fs_h(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(gaussian(in.uv), 1.0);
}

@fragment
fn fs_v(in: VsOut) -> @location(0) vec4<f32> {
    let m = mask(in.uv);
    return vec4<f32>(gaussian(in.uv) * m, m);
}

@fragment
fn fs_mosaic(in: VsOut) -> @location(0) vec4<f32> {
    let m = mask(in.uv);
    // Cells are a grid on the canvas, so they stay put under a zoom.
    let canvas = params.cell.xy;
    let p = (params.window.xy + in.uv * params.window.zw) * canvas;
    let q = (floor(p / params.cell.z) + 0.5) * params.cell.z;
    let suv = (q / canvas - params.window.xy) / params.window.zw;
    return vec4<f32>(textureSampleLevel(src, samp, suv, 0.0).rgb * m, m);
}

// Black box: a solid opaque fill through the shape's anti-aliased mask.
@fragment
fn fs_fill(in: VsOut) -> @location(0) vec4<f32> {
    let m = mask(in.uv);
    return vec4<f32>(0.0, 0.0, 0.0, m);
}

// Glow (a clip's bloom), at half the output size: `fs_glow_h` keeps the
// parts of the layer's own picture brighter than the threshold (soft ramp
// above it) and blurs them horizontally, `fs_glow_v` blurs vertically, and
// `fs_glow_add` adds the result times the amount over the output.
fn bright(c: vec3<f32>) -> vec3<f32> {
    let l = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    let th = params.glow.x;
    return c * clamp((l - th) / max(1.0 - th, 0.05), 0.0, 1.0);
}

@fragment
fn fs_glow_h(in: VsOut) -> @location(0) vec4<f32> {
    let sigma = params.blur.z;
    let spacing = params.blur.w;
    let taps = i32(params.shape.x);
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    for (var i = -taps; i <= taps; i = i + 1) {
        let off = f32(i) * spacing;
        let w = exp(-(off * off) / (2.0 * sigma * sigma));
        sum += bright(textureSampleLevel(src, samp, in.uv + params.blur.xy * off, 0.0).rgb) * w;
        weight += w;
    }
    return vec4<f32>(sum / weight, 1.0);
}

@fragment
fn fs_glow_v(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(gaussian(in.uv), 1.0);
}

@fragment
fn fs_glow_add(in: VsOut) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(src, samp, in.uv, 0.0).rgb;
    if params.cell.w > 0.5 {
        // Tinted: the light's brightness in the tint's colour (`cell.rgb`).
        return vec4<f32>(dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)) * params.cell.rgb * params.glow.y, 0.0);
    }
    return vec4<f32>(c * params.glow.y, 0.0);
}

// Blurred background of a fitted clip. `fs_bg` lays the blurred copy (in
// `src`, at a quarter of the size) over the target: colour times the
// darkening `glow.x`, the layer's opacity `glow.y` and its share of a
// transition (`mix`/`wipe`, as in yuv.wgsl `mixed`).
@fragment
fn fs_bg(in: VsOut) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(src, samp, in.uv, 0.0).rgb * params.glow.x * params.mix.y;
    var w = params.glow.y * params.mix.x;
    if params.mix.z > 0.5 {
        w = w * smoothstep(0.0, 1.0, dot(in.uv, params.wipe.xy) + params.wipe.z);
    }
    var out = vec4<f32>(c, 1.0) * w;
    if params.mix.w > 0.5 {
        // One side of a transition pair: the layer is added over this, so
        // leave out the part of the frame it covers (`cell` = its rectangle's
        // corners in output UV, with a pixel of anti-aliasing).
        let fw = max(fwidth(in.uv), vec2<f32>(1e-6));
        let lo = clamp((in.uv - params.cell.xy) / fw + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
        let hi = clamp((params.cell.zw - in.uv) / fw + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
        out = out * (1.0 - lo.x * lo.y * hi.x * hi.y * params.glow.y);
    }
    return out;
}

// Shorts "fit" bars: the finished picture (`src`, full size) scaled about the
// output's centre by `cell.z` so that its canvas rectangle (`rect`, in
// output UV) covers the output.
@fragment
fn fs_bg_cover(in: VsOut) -> @location(0) vec4<f32> {
    let u = (in.uv - vec2<f32>(0.5)) / (params.rect.zw * params.cell.z) + vec2<f32>(0.5);
    let s = params.rect.xy + u * params.rect.zw;
    return vec4<f32>(textureSampleLevel(src, samp, s, 0.0).rgb, 1.0);
}

// The bars themselves: the blurred copy darkened by `glow.x`, wherever the
// canvas rectangle (`rect`, anti-aliased like a region) isn't.
@fragment
fn fs_bg_bars(in: VsOut) -> @location(0) vec4<f32> {
    let outside = 1.0 - mask(in.uv);
    let c = textureSampleLevel(src, samp, in.uv, 0.0).rgb * params.glow.x;
    return vec4<f32>(c, 1.0) * outside;
}
