// Live glass for the interface: the colour field behind the window, its blur
// pyramid, and the glass surfaces that bend it. Used by `glass.rs`; it never
// touches the video picture or an export.
//
// `sd_squircle`, `edge_aa`, `bevel`, `lens`, `bicubic` and the structure of
// `sample_bg` and of the lens / rim part of `shade` are adapted from rust-glass
// (https://github.com/MasterKPG/rust-glass), Copyright (c) 2026 Mohammad
// Amara, MIT License; the full text is in `glass-LICENSE-rust-glass.txt`.
// The colour field, the mood easing, the tone ceiling, wells, overlays and
// everything else are Void Editor's own.
//
// Colours are display-referred (no sRGB conversion), like the rest of the app.

struct Globals {
    size: vec2f,      // window, physical pixels
    ppp: f32,         // physical pixels per point
    phase: f32,       // slow drift of the field's folds
    k: f32,           // share of the new picture this step (mood easing)
    has_picture: f32,
    aspect: f32,
    _pad: f32,
};

struct Glass {
    rect: vec4f,      // min, max (physical pixels)
    shape: vec4f,     // radius, exponent, kind (0 glass, 1 overlay, 2 well), opacity
    lens: vec4f,      // inner amount, inner depth, outer amount, outer depth
    optics: vec4f,    // dispersion, blur radius, saturation, light spill
    tone: vec4f,      // darkest, lightest luma of the body, bevel shade, brightening
    tint: vec4f,      // colour, amount
    light: vec4f,     // rim, rim width, inner shadow, inner glow
    shadow: vec4f,    // alpha, softness, y offset, spread
    shadow_rgb: vec4f,
    pointer: vec4f,   // x, y, strength, radius
    base: vec4f,      // solid colour under the glass light, amount
};

@group(0) @binding(0) var<uniform> G: Globals;
@group(0) @binding(1) var samp: sampler;
@group(1) @binding(0) var tex_a: texture_2d<f32>;
@group(1) @binding(1) var tex_b: texture_2d<f32>;
@group(1) @binding(2) var tex_c: texture_2d<f32>;
@group(2) @binding(0) var<uniform> S: Glass;

fn luma(c: vec3f) -> f32 {
    return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

fn vibrance(c: vec3f, s: f32) -> vec3f {
    return max(mix(vec3f(luma(c)), c, s), vec3f(0.0));
}

// Interleaved gradient noise, half a step of an 8-bit target either way.
fn dither(p: vec2f) -> f32 {
    return (fract(52.9829189 * fract(dot(floor(p), vec2f(0.06711056, 0.00583715)))) - 0.5) / 255.0;
}

struct Full {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
};

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> Full {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    var o: Full;
    o.uv = uv;
    o.pos = vec4f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    return o;
}

// ---- Mood: the preview picture as 32 x 18 colours, eased over time ----------

struct Mood {
    @location(0) first: vec4f,
    @location(1) second: vec4f,
};

// tex_a: the picture, tex_b / tex_c: the two easing stages so far. Two stages
// make a cut start gently as well as end gently.
@fragment
fn fs_mood(in: Full) -> Mood {
    var picture = vec4f(0.0);
    if (G.has_picture > 0.5) {
        let cell = vec2f(1.0) / vec2f(textureDimensions(tex_b));
        for (var y = 0; y < 8; y++) {
            for (var x = 0; x < 8; x++) {
                let o = (vec2f(f32(x), f32(y)) - 3.5) / 8.0 * cell * 1.6;
                picture += vec4f(textureSampleLevel(tex_a, samp, in.uv + o, 0.0).rgb, 1.0);
            }
        }
        picture /= 64.0;
    }
    let at = vec2i(in.pos.xy);
    var o: Mood;
    o.first = mix(textureLoad(tex_b, at, 0), picture, G.k);
    o.second = mix(textureLoad(tex_c, at, 0), o.first, G.k);
    return o;
}

// ---- The field ----------------------------------------------------------------

// The mood at `uv`, spread wide (a 5 x 5 tent over the small texture).
fn mood(uv: vec2f) -> vec4f {
    let cell = vec2f(1.0) / vec2f(textureDimensions(tex_a));
    var sum = vec4f(0.0);
    var total = 0.0;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let o = vec2f(f32(x), f32(y));
            let w = exp(-dot(o, o) * 0.22);
            let q = clamp(uv + o * cell * 1.7, vec2f(0.02), vec2f(0.98));
            sum += textureSampleLevel(tex_a, samp, q, 0.0) * w;
            total += w;
        }
    }
    return sum / total;
}

fn blob(p: vec2f, at: vec2f, r: f32) -> f32 {
    let d = (p - at) / r;
    return exp(-dot(d, d));
}

// The field without a picture: smoke, with a breath of several colours in it
// and none of them leading.
fn smoke(uv: vec2f) -> vec3f {
    var c = mix(vec3f(0.255, 0.240, 0.262), vec3f(0.215, 0.218, 0.232), smoothstep(0.0, 1.0, uv.y * 0.7 + uv.x * 0.3));
    c = mix(c, vec3f(0.430, 0.285, 0.450), 0.85 * blob(uv, vec2f(0.06, 0.04), 0.40));
    c = mix(c, vec3f(0.220, 0.390, 0.350), 0.80 * blob(uv, vec2f(0.56, 0.00), 0.34));
    c = mix(c, vec3f(0.530, 0.380, 0.270), 0.80 * blob(uv, vec2f(1.02, 0.58), 0.38));
    c = mix(c, vec3f(0.265, 0.315, 0.440), 0.80 * blob(uv, vec2f(0.70, 1.02), 0.36));
    c = mix(c, vec3f(0.470, 0.285, 0.310), 0.80 * blob(uv, vec2f(0.14, 1.00), 0.40));
    return c;
}

// The hues colourless footage borrows: deep water at dusk, a warm light low on one side.
fn dusk(uv: vec2f) -> vec3f {
    var c = mix(vec3f(0.10, 0.15, 0.36), vec3f(0.05, 0.26, 0.36), smoothstep(0.0, 1.0, uv.y * 0.7 + uv.x * 0.3));
    c = mix(c, vec3f(0.40, 0.27, 0.66), 0.80 * blob(uv, vec2f(0.12, 0.02), 0.42));
    c = mix(c, vec3f(0.08, 0.56, 0.62), 0.75 * blob(uv, vec2f(0.60, 0.20), 0.38));
    c = mix(c, vec3f(0.93, 0.48, 0.36), 0.80 * blob(uv, vec2f(1.02, 0.80), 0.42));
    c = mix(c, vec3f(0.20, 0.36, 0.78), 0.65 * blob(uv, vec2f(0.22, 0.98), 0.46));
    return c;
}

// One set of broad folds: each brightens slowly and ends in a clean edge, which
// is what the glass visibly bends (nothing soft would show it).
// x = light, y = which fold, z = the fine bright crease along the edge.
fn folds(p: vec2f, dir: vec2f, freq: f32, seed: f32) -> vec3f {
    let across = vec2f(-dir.y, dir.x);
    let bend = 0.34 * sin(dot(p, across) * 1.7 + seed + G.phase * 0.21)
        + 0.13 * sin(dot(p, across) * 3.9 - seed * 1.7 + G.phase * 0.13);
    let t = dot(p, dir) * freq + bend * freq * 0.55 + seed;
    let f = fract(t);
    // About two pixels of the (half size) field wide.
    let edge = smoothstep(1.0 - 2.2 * freq * G.ppp / G.size.y * 2.0, 1.0, f);
    let crease = exp(-pow((1.0 - f) / (3.2 * freq * G.ppp / G.size.y) - 1.6, 2.0));
    return vec3f(pow(f, 1.6) * (1.0 - edge), floor(t) + edge, crease);
}

// A big round pane at `at`: x = how much of it covers `p`, y = light, growing
// towards its lower right edge.
fn pane(p: vec2f, at: vec2f, r: f32) -> vec2f {
    let o = p - at;
    let w = 2.0 * G.ppp / G.size.y;
    return vec2f(smoothstep(w, -w, length(o) - r), clamp(0.5 + dot(o, vec2f(0.5, 0.6)) / r, 0.0, 1.0));
}

@fragment
fn fs_field(in: Full) -> @location(0) vec4f {
    let uv = in.uv;
    let p = vec2f(uv.x * G.aspect, uv.y);
    let a = folds(p, normalize(vec2f(0.80, 0.60)), 2.60, 0.35);
    let b = folds(p, normalize(vec2f(0.55, -0.84)), 1.90, 2.10);
    // Each fold takes its colour from a slightly different place, so
    // neighbouring folds differ in hue and not only in brightness.
    let shift = vec2f(sin(a.y * 2.4 + 0.5), cos(b.y * 1.9 + a.y * 0.6)) * 0.075;
    let at = uv + shift + vec2f(a.x - 0.4, b.x - 0.4) * 0.10;

    let m = mood(at);
    let seen = clamp(m.a, 0.0, 1.0);
    let raw = m.rgb / max(m.a, 0.001);
    let level = luma(raw);
    let chroma = max(raw.r, max(raw.g, raw.b)) - min(raw.r, min(raw.g, raw.b));
    let own = dusk(at);
    // Colourless footage borrows the hues of dusk: silver over
    // white, deep blue over black.
    let quiet = vibrance(own, mix(0.85, 0.30, smoothstep(0.25, 0.95, level))) * mix(0.45, 1.65, smoothstep(0.0, 0.9, level));
    let footage = mix(quiet, vibrance(raw, 1.35), smoothstep(0.03, 0.20, chroma));
    var c = mix(smoke(at), footage, seen);

    // An even level: rich enough to colour glass, never a glare next to the picture.
    let l = max(luma(c), 0.001);
    let want = mix(0.16, 0.54, smoothstep(0.0, 0.75, l));
    c *= clamp(want / l, 0.35, 2.4);
    let over = max(max(c.r, max(c.g, c.b)) - 0.92, 0.0);
    c = mix(c, vec3f(luma(c)), clamp(over * 0.8, 0.0, 0.6));

    var light = 0.52 + 0.62 * a.x + 0.38 * b.x;
    let drift = 0.03 * sin(G.phase * 0.17);
    for (var i = 0; i < 4; i++) {
        let spots = array(vec3f(0.10, 0.62, 0.30), vec3f(0.42, 0.06, 0.20), vec3f(0.80, 0.94, 0.34), vec3f(0.97, 0.30, 0.24));
        let s = pane(p, vec2f(spots[i].x * G.aspect + drift, spots[i].y), spots[i].z);
        light = mix(light, light * 0.72 + 0.58 * s.y, 0.62 * s.x);
    }
    c = c * light + vec3f(1.0) * 0.05 * pow(a.x, 3.0) * (0.4 + b.x);
    c += (vibrance(c, 0.6) * 0.45 + 0.07) * (0.75 * a.z + 0.50 * b.z);
    let v = length((uv - 0.5) * vec2f(1.0, 0.9));
    c *= 1.0 - 0.35 * smoothstep(0.35, 0.85, v);
    return vec4f(clamp(c, vec3f(0.0), vec3f(1.0)), 1.0);
}

// Half-size copy of the level above: 13 taps, no pulsing while things move.
@fragment
fn fs_down(in: Full) -> @location(0) vec4f {
    let t = vec2f(1.0) / vec2f(textureDimensions(tex_a));
    var c = textureSampleLevel(tex_a, samp, in.uv, 0.0).rgb * 0.125;
    let inner = array(vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(-1.0, 1.0), vec2f(1.0, 1.0));
    for (var i = 0; i < 4; i++) {
        c += textureSampleLevel(tex_a, samp, in.uv + inner[i] * t, 0.0).rgb * 0.125;
        c += textureSampleLevel(tex_a, samp, in.uv + inner[i] * t * 2.0, 0.0).rgb * 0.03125;
    }
    c += textureSampleLevel(tex_a, samp, in.uv + vec2f(2.0, 0.0) * t, 0.0).rgb * 0.0625;
    c += textureSampleLevel(tex_a, samp, in.uv - vec2f(2.0, 0.0) * t, 0.0).rgb * 0.0625;
    c += textureSampleLevel(tex_a, samp, in.uv + vec2f(0.0, 2.0) * t, 0.0).rgb * 0.0625;
    c += textureSampleLevel(tex_a, samp, in.uv - vec2f(0.0, 2.0) * t, 0.0).rgb * 0.0625;
    return vec4f(c, 1.0);
}

// The field on screen, behind everything.
@fragment
fn fs_backdrop(in: Full) -> @location(0) vec4f {
    let p = in.pos.xy;
    return vec4f(bicubic(p / G.size, 0.0) + dither(p), 1.0);
}

// ---- Glass ----------------------------------------------------------------------

struct VOut {
    @builtin(position) pos: vec4f,
    @location(0) p: vec2f,
};

@vertex
fn vs_glass(@builtin(vertex_index) i: u32) -> VOut {
    let grow = 2.0 + select(0.0, S.shadow.y * 2.2 + abs(S.shadow.z) + S.shadow.w, S.shadow.x > 0.0);
    let c = vec2f(f32(i & 1u), f32(i >> 1u));
    var o: VOut;
    o.p = mix(S.rect.xy - grow, S.rect.zw + grow, c);
    o.pos = vec4f(o.p.x / G.size.x * 2.0 - 1.0, 1.0 - o.p.y / G.size.y * 2.0, 0.0, 1.0);
    return o;
}

// Signed distance (x) and outward normal (yz) of a rectangle whose corners
// are superellipses of exponent `n`.
fn sd_squircle(p: vec2f, half: vec2f, r_in: f32, n: f32) -> vec3f {
    let r = max(min(r_in, min(half.x, half.y)), 0.001);
    let s = select(vec2f(-1.0), vec2f(1.0), p >= vec2f(0.0));
    let q = abs(p) - (half - r);
    if (q.x > 0.0 && q.y > 0.0) {
        let u = max(q / r, vec2f(1e-4));
        let l = pow(pow(u.x, n) + pow(u.y, n), 1.0 / n);
        let k = pow(l, 1.0 - n);
        let g = vec2f(pow(u.x, n - 1.0), pow(u.y, n - 1.0)) * k / r;
        let gl = max(length(g), 1e-5);
        return vec3f((l - 1.0) / gl, s * g / gl);
    }
    let e = q - r;
    if (e.x > e.y) {
        return vec3f(e.x, s.x, 0.0);
    }
    return vec3f(e.y, 0.0, s.y);
}

fn edge_aa(d: f32) -> f32 {
    return smoothstep(0.72, -0.72, d);
}

// Profile of a quarter-circle bevel: 1 at the rim, steeply down to 0.
fn bevel(t: f32) -> f32 {
    let u = 1.0 - clamp(t, 0.0, 1.0);
    return 1.0 - sqrt(max(1.0 - u * u, 0.0));
}

// How far a ray `depth` pixels inside the outline is bent along the normal.
fn lens(depth: f32) -> f32 {
    return S.lens.z * bevel(depth / max(S.lens.w, 0.5)) - S.lens.x * bevel(depth / max(S.lens.y, 0.5));
}

fn bicubic(uv: vec2f, lod: f32) -> vec3f {
    let dim = vec2f(textureDimensions(tex_a, i32(lod)));
    let x = uv * dim - 0.5;
    let f = fract(x);
    let i = floor(x);
    let w0 = (1.0 - f) * (1.0 - f) * (1.0 - f) / 6.0;
    let w1 = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
    let w3 = f * f * f / 6.0;
    let w2 = 1.0 - w0 - w1 - w3;
    let g0 = w0 + w1;
    let g1 = w2 + w3;
    let h0 = (i - 0.5 + w1 / g0) / dim;
    let h1 = (i + 1.5 + w3 / g1) / dim;
    let a = textureSampleLevel(tex_a, samp, vec2f(h0.x, h0.y), lod).rgb;
    let b = textureSampleLevel(tex_a, samp, vec2f(h1.x, h0.y), lod).rgb;
    let c = textureSampleLevel(tex_a, samp, vec2f(h0.x, h1.y), lod).rgb;
    let d = textureSampleLevel(tex_a, samp, vec2f(h1.x, h1.y), lod).rgb;
    return mix(mix(d, c, g0.x), mix(b, a, g0.x), g0.y);
}

// What is behind pixel `p`, blurred with a radius of about `r` pixels.
fn sample_bg(p: vec2f, r: f32) -> vec3f {
    let uv = clamp(p, vec2f(0.5), G.size - 0.5) / G.size;
    // Level 0 may be smaller than the window (the field is half size).
    let scale = f32(textureDimensions(tex_a, 0).x) / G.size.x;
    let top = f32(textureNumLevels(tex_a) - 1u);
    let lod = clamp(log2(1.0 + r * 0.75) + log2(scale), 0.0, top);
    let l0 = floor(lod);
    let a = bicubic(uv, l0);
    if (lod - l0 < 0.02) {
        return a;
    }
    return mix(a, bicubic(uv, min(l0 + 1.0, top)), lod - l0);
}

// Pull the body's luma into `lo`..`hi`, keeping the hue. This is what keeps
// text readable: whatever is behind, the body is never lighter than `hi`.
fn tone(c: vec3f, lo: f32, hi: f32) -> vec3f {
    let l = max(luma(c), 0.001);
    let want = lo + (hi - lo) * (1.0 - exp(-l * 2.6)) / (1.0 - exp(-2.6));
    let o = min(c * min(want / l, 3.0) + vec3f(max(lo - l * 3.0, 0.0)), vec3f(1.0));
    // Clipped channels lose luma; that only makes it darker.
    return o;
}

@fragment
fn fs_glass(in: VOut) -> @location(0) vec4f {
    let p = in.p;
    let center = (S.rect.xy + S.rect.zw) * 0.5;
    let half = (S.rect.zw - S.rect.xy) * 0.5;
    let f = sd_squircle(p - center, half, S.shape.x, S.shape.y);
    let d = f.x;
    let n = f.yz;
    let cov = edge_aa(d);
    let depth = max(-d, 0.0);
    let op = S.shape.w;
    let light = normalize(vec2f(-0.42, -0.91));
    let facing = dot(n, light);
    let near = max(facing, 0.0);
    let far = max(-facing, 0.0);
    let rim_w = S.light.y;

    // The shadow under the glass, only outside it.
    var under = vec4f(0.0);
    if (S.shadow.x > 0.001 && cov < 1.0) {
        let ds = sd_squircle(p - center - vec2f(0.0, S.shadow.z), half + S.shadow.w, S.shape.x + S.shadow.w, S.shape.y).x;
        let a = S.shadow.x * op / (1.0 + exp(ds / max(S.shadow.y * 0.38, 0.1)));
        under = vec4f(S.shadow_rgb.rgb * a, a);
    }
    if (cov <= 0.0) {
        return under;
    }

    // A fine specular line on the outline, brightest towards the light and
    // again on the far side, where light leaves the glass.
    let line = exp(-pow((depth - rim_w * 0.55) / (rim_w * 0.68), 2.0));
    let soft = exp(-depth / (rim_w * 3.2));
    let around = 0.13 + 0.87 * min(pow(near, 1.4) + 0.70 * pow(far, 1.6), 1.0);
    let rim = clamp(S.light.x * around * (0.62 * line + 0.38 * soft), 0.0, 1.0);

    if (S.shape.z > 1.5) {
        // A well pressed into the panel: dark, shaded from the upper edge,
        // with a hint of light caught by the lower lip.
        let top = exp(-depth / max(S.light.z, 0.5)) * (0.35 + 0.65 * near);
        let dark = clamp(S.tint.a + 0.42 * top, 0.0, 0.92);
        let lip = S.light.x * line * (0.25 + 0.75 * far);
        var o = vec4f(S.tint.rgb * dark, dark);
        o = o * (1.0 - lip) + vec4f(vec3f(lip), lip);
        let glow = S.base.a * line;
        o = o * (1.0 - glow) + vec4f(S.base.rgb * glow, glow);
        return o * cov * op + under * (1.0 - cov * op);
    }

    if (S.shape.z > 0.5) {
        // Light on something already painted (a clip): sheen, rim, a shaded foot.
        let h = (p.y - S.rect.y) / max(S.rect.w - S.rect.y, 1.0);
        let sheen = S.light.w * (1.0 - smoothstep(0.0, 0.55, h));
        let foot = S.light.z * smoothstep(0.55, 1.0, h);
        let edge = clamp(S.tint.a * exp(-pow(max(depth - rim_w, 0.0) / (rim_w * 0.9), 2.0)), 0.0, 1.0);
        var o = vec4f(vec3f(0.0), foot);
        o = o * (1.0 - sheen) + vec4f(vec3f(sheen), sheen);
        o = o * (1.0 - edge) + vec4f(S.tint.rgb * edge, edge);
        o = o * (1.0 - rim) + vec4f(vec3f(rim), rim);
        return o * cov * op + under * (1.0 - cov * op);
    }

    // Bend the ray, then look at what it hits; the rim stays clearer than the body.
    let shift = lens(depth);
    let foot = abs(1.0 + lens(max(depth - 0.5, 0.0)) - lens(depth + 0.5));
    let blur = max(S.optics.y * mix(0.06, 1.0, smoothstep(0.35 * S.lens.y, max(1.25 * S.lens.y, 1.0), depth)), min((foot - 1.0) * 0.4, 6.0));
    var c: vec3f;
    let split = shift * S.optics.x;
    if (abs(split) > 0.35) {
        // Red bends more than blue: five steps across the spectrum.
        let c0 = sample_bg(p + n * (shift + split), blur);
        let c1 = sample_bg(p + n * (shift + split * 0.5), blur);
        let c2 = sample_bg(p + n * shift, blur);
        let c3 = sample_bg(p + n * (shift - split * 0.5), blur);
        let c4 = sample_bg(p + n * (shift - split), blur);
        c = vec3f((c0.r * 2.0 + c1.r) / 3.0, (c1.g + c2.g * 2.0 + c3.g) / 4.0, (c4.b * 2.0 + c3.b) / 3.0);
    } else {
        c = sample_bg(p + n * shift, blur);
    }
    // Light from around the glass spills onto its edge.
    let spill = S.optics.w * exp(-depth / max(S.lens.y * 0.6, 1.0));
    if (spill > 0.01) {
        c = mix(c, vibrance(sample_bg(p + n * (S.lens.y * 0.8 + 6.0 * G.ppp), 14.0 * G.ppp), 1.5) * 1.25, spill);
    }

    // Where the glass curves away nobody reads anything: it may be brighter
    // there and show more of what it bends.
    let curve = 1.0 - smoothstep(0.0, max(S.lens.y * 0.62, 0.5), depth);
    let lit = curve * (0.62 + 0.38 * pow(max(near, far), 1.8));
    // More contrast where the light is bent, so what is bent stands out.
    c *= mix(1.0, 0.55 + 3.2 * luma(c), 0.8 * lit);
    c = tone(vibrance(c, mix(S.optics.z, 1.05, lit)), S.tone.x, S.tone.y + (0.66 - S.tone.y) * lit);
    c = mix(c, S.base.rgb, S.base.a * (1.0 - 0.7 * lit));
    c = mix(c, S.tint.rgb * (0.86 + 0.40 * luma(c)), S.tint.a);

    // The body turns away at the edge: shade on the near side, focused light
    // on the far side.
    let body = max(min(min(half.x, half.y) * 0.95, 30.0 * G.ppp), 1.0);
    let e = 1.0 - smoothstep(0.0, body, depth);
    c *= 1.0 - S.light.z * e * e * near;
    c = mix(c, vec3f(1.0), S.light.w * e * e * (far + 0.35 * near));
    // The dark turn just inside the rim that makes the edge read as thick.
    let turn = exp(-pow((depth - rim_w * 3.4) / (rim_w * 2.0), 2.0));
    c *= 1.0 - S.tone.z * turn * (1.0 - 0.6 * far);
    c = mix(c, vec3f(1.0), S.tone.w);
    c = mix(c, min(c * 0.8 + 0.62, vec3f(1.0)), rim);

    // Light following the pointer through the glass.
    if (S.pointer.z > 0.001) {
        let q = (p - S.pointer.xy) / max(S.pointer.w, 1.0);
        let w = S.pointer.z * exp(-dot(q, q) * 1.6);
        c = mix(c, vec3f(1.0), clamp(w * (0.22 + 0.7 * line), 0.0, 1.0));
    }
    c = clamp(c + dither(p), vec3f(0.0), vec3f(1.0));
    let a = cov * op;
    return vec4f(c * a, a) + under * (1.0 - a);
}
