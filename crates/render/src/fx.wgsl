// The effect stack of one layer (see `fx.rs`). Every pass is a full-screen
// triangle reading premultiplied, display-referred R'G'B'A pictures (no sRGB
// conversion, like the rest of the pipeline). Intermediate textures are half
// floats, so stacked effects don't band; `fs_out` dithers down to 8 bits.

struct Params {
    // Meaning depends on the pass; see each one.
    a: vec4<f32>,
    b: vec4<f32>,
    // The canvas window the output shows: x, y, w, h (canvas fractions).
    window: vec4<f32>,
    // x canvas aspect (width / height), yz output size in pixels.
    geom: vec4<f32>,
    // A layer's share of a transition and its wipe mask (as in yuv.wgsl).
    mix: vec4<f32>,
    wipe: vec4<f32>,
};

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var orig: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler; // linear, clamped to the edge
@group(0) @binding(3) var<uniform> params: Params;

const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);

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

// Integer hash to 0..1, the same on every GPU.
fn hash3(p: vec3<u32>) -> f32 {
    var h = p.x * 1597334677u ^ p.y * 3812015801u ^ p.z * 2798796415u;
    h = (h ^ (h >> 16u)) * 2246822519u;
    h = (h ^ (h >> 13u)) * 3266489917u;
    h = h ^ (h >> 16u);
    return f32(h) * (1.0 / 4294967296.0);
}

// A picture for a half-float target. A GPU may cut the bits off rather than
// round, so a value a hair under what it should be would lose a step in every
// pass; this nudge (a quarter of a step at most) stops flat colours drifting.
fn stored(c: vec4<f32>) -> vec4<f32> {
    return c * (1.0 + 1.0 / 8192.0);
}

fn canvas_pos(uv: vec2<f32>) -> vec2<f32> {
    return params.window.xy + uv * params.window.zw;
}

// Halves the size: each output pixel is the mean of a 2x2 block.
@fragment
fn fs_down(in: VsOut) -> @location(0) vec4<f32> {
    return stored(textureSampleLevel(src, samp, in.uv, 0.0));
}

// One axis of a Gaussian. a: UV step of one texel (xy), sigma (texels), taps each side.
@fragment
fn fs_blur(in: VsOut) -> @location(0) vec4<f32> {
    let sigma = params.a.z;
    let taps = i32(params.a.w);
    var sum = textureSampleLevel(src, samp, in.uv, 0.0);
    var weight = 1.0;
    for (var i = 1; i <= taps; i = i + 1) {
        let x = f32(i);
        let w = exp(-(x * x) / (2.0 * sigma * sigma));
        let d = params.a.xy * x;
        sum += (textureSampleLevel(src, samp, in.uv + d, 0.0) + textureSampleLevel(src, samp, in.uv - d, 0.0)) * w;
        weight += 2.0 * w;
    }
    return stored(sum / weight);
}

// The blurred picture (`src`, maybe smaller) at full size. a.x: keep the
// outline of the unblurred picture (`orig`).
@fragment
fn fs_blur_end(in: VsOut) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(src, samp, in.uv, 0.0);
    if params.a.x < 0.5 {
        return stored(c);
    }
    let alpha = textureSampleLevel(orig, samp, in.uv, 0.0).a;
    return stored(vec4<f32>(c.rgb / max(c.a, 1e-4) * alpha, alpha));
}

// Unsharp mask on luma: `orig` plus a.x times what the blur (`src`) took away.
@fragment
fn fs_sharpen(in: VsOut) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(orig, samp, in.uv, 0.0);
    let b = textureSampleLevel(src, samp, in.uv, 0.0);
    // The blur's own alpha is divided out, so a layer's outline gets no halo.
    let soft = dot(b.rgb, LUMA) / max(b.a, 1e-4) * c.a;
    let detail = params.a.x * (dot(c.rgb, LUMA) - soft);
    return stored(vec4<f32>(clamp(c.rgb + vec3<f32>(detail), vec3<f32>(0.0), vec3<f32>(c.a)), c.a));
}

// Smooth noise about 0 on a lattice of whole numbers.
fn grain_at(p: vec2<f32>, seed: u32) -> f32 {
    // Moved well clear of 0, so the unsigned lattice never wraps near the picture.
    let q = p + vec2<f32>(4096.0);
    let i = floor(q);
    let f = q - i;
    let u = vec2<u32>(i);
    let a = hash3(vec3<u32>(u, seed));
    let b = hash3(vec3<u32>(u + vec2<u32>(1u, 0u), seed));
    let c = hash3(vec3<u32>(u + vec2<u32>(0u, 1u), seed));
    let d = hash3(vec3<u32>(u + vec2<u32>(1u, 1u), seed));
    let s = f * f * (3.0 - 2.0 * f);
    return mix(mix(a, b, s.x), mix(c, d, s.x), s.y) * 2.0 - 1.0;
}

// Film grain. a: amount, grain size (canvas heights), 1 = monochrome, seed.
// Strongest in the mid tones, weak near black and white, like film.
@fragment
fn fs_grain(in: VsOut) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(src, samp, in.uv, 0.0);
    let p = canvas_pos(in.uv) * vec2<f32>(params.geom.x, 1.0) / params.a.y;
    let seed = u32(params.a.w);
    var n = vec3<f32>(grain_at(p, seed));
    if params.a.z < 0.5 {
        n = vec3<f32>(n.x, grain_at(p, seed + 16777259u), grain_at(p, seed + 33554467u));
    }
    let l = clamp(dot(c.rgb, LUMA) / max(c.a, 1e-4), 0.0, 1.0);
    let k = 2.0 * l - 1.0;
    let w = params.a.x * 0.4 * (1.0 - 0.75 * k * k) * c.a;
    return vec4<f32>(clamp(c.rgb + n * w, vec3<f32>(0.0), vec3<f32>(c.a)), c.a);
}

// Red moved one way and blue the other. a: shift (canvas heights), 1 =
// radial, direction (cos, sin).
@fragment
fn fs_aberration(in: VsOut) -> @location(0) vec4<f32> {
    var d = params.a.zw;
    if params.a.y > 0.5 {
        // From the centre of the canvas, 1 in its corners.
        let v = (canvas_pos(in.uv) - vec2<f32>(0.5)) * vec2<f32>(params.geom.x, 1.0);
        let r = v / (0.5 * length(vec2<f32>(params.geom.x, 1.0)));
        d = r * length(r);
    }
    let step = d * params.a.x / vec2<f32>(params.geom.x, 1.0) / params.window.zw;
    let r = textureSampleLevel(src, samp, in.uv - step, 0.0);
    let g = textureSampleLevel(src, samp, in.uv, 0.0);
    let b = textureSampleLevel(src, samp, in.uv + step, 0.0);
    return vec4<f32>(r.r, g.g, b.b, max(r.a, max(g.a, b.a)));
}

// Torn rows and split colours over a text. a: amount 0..1, step of the pattern.
// Rows and shifts are canvas sizes, so any output shows the same tears.
@fragment
fn fs_glitch(in: VsOut) -> @location(0) vec4<f32> {
    let y = max(canvas_pos(in.uv).y, 0.0);
    let seed = u32(params.a.y);
    let row = u32(y * 42.0 + 2.0 * hash3(vec3<u32>(seed, 3u, 5u)));
    let thin = u32(y * 170.0);
    let torn = hash3(vec3<u32>(row, seed, 7u));
    var shift = 0.0;
    if torn > 0.55 {
        shift = (hash3(vec3<u32>(row, seed, 11u)) - 0.5) * 0.12;
    }
    if hash3(vec3<u32>(thin, seed, 13u)) > 0.9 {
        shift += (hash3(vec3<u32>(thin, seed, 17u)) - 0.5) * 0.06;
    }
    let scale = params.a.x / params.geom.x / params.window.z;
    let at = in.uv + vec2<f32>(shift * scale, 0.0);
    let split = vec2<f32>((0.004 + 0.008 * torn) * scale, 0.0);
    let r = textureSampleLevel(src, samp, at - split, 0.0);
    let g = textureSampleLevel(src, samp, at, 0.0);
    let b = textureSampleLevel(src, samp, at + split, 0.0);
    return stored(vec4<f32>(r.r, g.g, b.b, max(r.a, max(g.a, b.a))));
}

// The finished layer over the target. a.x: opacity. Dithered by a bit less than
// half an 8-bit step (the half floats' own rounding takes the rest), so smooth gradients don't band and flat 8-bit colours stay
// exactly as they are.
@fragment
fn fs_out(in: VsOut) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(src, samp, in.uv, 0.0);
    var w = params.a.x * params.mix.x;
    if params.mix.z > 0.5 {
        w = w * smoothstep(0.0, 1.0, dot(in.uv, params.wipe.xy) + params.wipe.z);
    }
    let alpha = c.a * w;
    let noise = (hash3(vec3<u32>(vec2<u32>(in.pos.xy), 77u)) - 0.5) * (0.7 / 255.0);
    let rgb = c.rgb * params.mix.y * w + vec3<f32>(noise);
    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(alpha)), alpha);
}
