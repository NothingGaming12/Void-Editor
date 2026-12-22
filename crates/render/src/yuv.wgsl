// YUV (NV12 or planar 4:2:0) or RGBA to gamma-encoded R'G'B'.
//
// The output is display-referred and written as-is to a *non*-sRGB target:
// no linearisation anywhere between here and the screen.

struct Params {
    r: vec4<f32>,
    g: vec4<f32>,
    b: vec4<f32>,
    // xy: chroma texture coordinate offset (normalised), for chroma siting.
    // z: layer opacity, w: the picture's aspect (width / height).
    chroma_offset: vec4<f32>,
    // Source rectangle to show (normalised x, y, w, h): crop for exports.
    crop: vec4<f32>,
    // Chroma key: rgb = key colour, w = 1 when the layer is keyed.
    key: vec4<f32>,
    // x: tolerance, y: softness, z: spill (all 0..1).
    key2: vec4<f32>,
    // The clip's crop: the visible source area (min x, min y, max x, max y),
    // far outside 0..1 on sides that aren't cut.
    bounds: vec4<f32>,
    // A layer's share of a transition (neutral: 1, 1, 0, 0).
    // x: weight, y: colour multiplier (dip to black; alpha is kept),
    // z: 1 when a wipe mask applies.
    mix: vec4<f32>,
    // Wipe mask: weight = smoothstep(0, 1, dot(uv, xy) + z), `uv` across the
    // output (the canvas-space edge and its feather are folded in on the CPU).
    wipe: vec4<f32>,
    // Vignette: x amount (0..1), y softness (0..1), z 1 when on (2 when it
    // uses `vignette2` or the roundness in w).
    vignette: vec4<f32>,
    // Colour grade: x exposure (stops), y contrast, z saturation, w vibrance.
    grade0: vec4<f32>,
    // x temperature, y tint, z highlights, w shadows.
    grade1: vec4<f32>,
    // x LUT intensity, y 1 when a LUT applies, z 1 when the sliders apply, w LUT size.
    grade2: vec4<f32>,
    // The LUT's input domain: xyz minimum, and xyz 1 / (max - min).
    // lut_min.w: 1 when `grade3` applies; lut_scale.w: 1 for black and white.
    lut_min: vec4<f32>,
    lut_scale: vec4<f32>,
    // Vignette colour (rgb) and size (w).
    vignette2: vec4<f32>,
    // Tone: x brightness offset, y gamma exponent, zw cosine and sine of the hue turn.
    grade3: vec4<f32>,
};

// Whether this pipeline has `vignette2` and `grade3`. They are a second set of
// pipelines, not a branch on a uniform, so that a clip without them runs the
// very code it always ran: extra code around it changes how a shader compiler
// rounds (seen: one level on a pixel in a million).
override EXTRAS: bool = false;

@group(0) @binding(0) var y_tex: texture_2d<f32>; // RGBA: the whole image
@group(0) @binding(1) var u_tex: texture_2d<f32>; // NV12: interleaved UV (rg)
@group(0) @binding(2) var v_tex: texture_2d<f32>; // planar only
@group(0) @binding(3) var samp: sampler;
@group(0) @binding(4) var<uniform> params: Params;
@group(0) @binding(5) var lut_tex: texture_3d<f32>; // the clip's LUT (1x1x1 stand-in when none)

// Where the pixel being shaded is (for the grade's dither).
var<private> frag_pos: vec2<f32>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// Single fullscreen triangle.
@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: VsOut;
    out.pos = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    out.uv = uv;
    return out;
}

// Output is premultiplied alpha (blended over the layers below).
fn to_rgb(y: f32, u: f32, v: f32) -> vec4<f32> {
    let yuv = vec4<f32>(y, u, v, 1.0);
    let rgb = clamp(vec3<f32>(dot(params.r, yuv), dot(params.g, yuv), dot(params.b, yuv)), vec3<f32>(0.0), vec3<f32>(1.0));
    return premultiply(rgb, 1.0);
}

// Chroma (Cb, Cr) of an R'G'B' colour, BT.709 weights.
fn cbcr(c: vec3<f32>) -> vec2<f32> {
    return vec2<f32>(-0.1146 * c.r - 0.3854 * c.g + 0.5 * c.b, 0.5 * c.r - 0.4542 * c.g - 0.0458 * c.b);
}

// Keys `rgb` against the layer's key colour: pixels whose chroma is within
// the tolerance of the key become transparent, with a soft edge `softness`
// wide, and the key colour's cast is pulled out of what stays (spill: the
// dominant key channel is limited towards the mean of the other two).
// Returns the cleaned colour and the opacity it keeps.
fn key_pixel(rgb: vec3<f32>) -> vec4<f32> {
    if params.key.w < 0.5 {
        return vec4<f32>(rgb, 1.0);
    }
    let k = params.key.rgb;
    let d = distance(cbcr(rgb), cbcr(k));
    let tol = params.key2.x * 0.5;
    let soft = max(params.key2.y * 0.5, 1e-4);
    let keep = smoothstep(tol, tol + soft, d);
    var c = rgb;
    let spill = params.key2.z;
    if k.g >= k.r && k.g >= k.b {
        c.g = c.g - spill * max(c.g - (c.r + c.b) * 0.5, 0.0);
    } else if k.b >= k.r {
        c.b = c.b - spill * max(c.b - (c.r + c.g) * 0.5, 0.0);
    } else {
        c.r = c.r - spill * max(c.r - (c.g + c.b) * 0.5, 0.0);
    }
    return vec4<f32>(c, keep);
}

const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);
const GAMMA: f32 = 2.4;

// Whether the clip has a colour grade (sliders or LUT).
fn grading() -> bool {
    return params.grade2.y > 0.5 || params.grade2.z > 0.5;
}

// Integer hash of the pixel position, 0..1 (deterministic: same in preview and export).
fn hash2(p: vec2<u32>) -> f32 {
    var h = p.x * 1597334677u ^ p.y * 3812015801u;
    h = (h ^ (h >> 16u)) * 2246822519u;
    h = (h ^ (h >> 13u)) * 3266489917u;
    h = h ^ (h >> 16u);
    return f32(h) * (1.0 / 4294967296.0);
}

// Turns the colour-difference plane (hue, luma kept), or leaves the luma only.
fn hued(c: vec3<f32>) -> vec3<f32> {
    let l = dot(c, LUMA);
    if params.lut_scale.w > 0.5 {
        return vec3<f32>(clamp(l, 0.0, 1.0));
    }
    let b0 = (c.b - l) / 1.8556;
    let r0 = (c.r - l) / 1.5748;
    let r = l + 1.5748 * (b0 * params.grade3.w + r0 * params.grade3.z);
    let b = l + 1.8556 * (b0 * params.grade3.z - r0 * params.grade3.w);
    let g = (l - LUMA.r * r - LUMA.b * b) / LUMA.g;
    return clamp(vec3<f32>(r, g, b), vec3<f32>(0.0), vec3<f32>(1.0));
}

// The clip's colour grade (`void_core::grade`, whose `ColorGrade::apply` is the CPU twin):
// linear-light white balance, exposure, shadows and highlights; gamma-space
// contrast, saturation and vibrance; clamp; the LUT; then a triangular
// dither of one 8-bit step, so stretched gradients don't band.
fn graded(rgb: vec3<f32>) -> vec3<f32> {
    var c = rgb;
    if params.grade2.z > 0.5 {
        var lin = pow(max(c, vec3<f32>(0.0)), vec3<f32>(GAMMA));
        let t = params.grade1.x;
        let n = params.grade1.y;
        let gains = vec3<f32>(1.0 + 0.3 * t + 0.1 * n, 1.0 - 0.2 * n, 1.0 - 0.3 * t + 0.1 * n);
        lin = lin * gains / dot(gains, LUMA) * exp2(params.grade0.x);
        let p = pow(max(dot(lin, LUMA), 0.0), 1.0 / GAMMA);
        let stops = 1.5 * (params.grade1.w * (1.0 - smoothstep(0.0, 0.5, p)) + params.grade1.z * smoothstep(0.5, 1.0, p));
        c = pow(max(lin * exp2(stops), vec3<f32>(0.0)), vec3<f32>(1.0 / GAMMA));
        c = vec3<f32>(0.5) + (c - vec3<f32>(0.5)) * (1.0 + params.grade0.y);
        if EXTRAS && params.lut_min.w > 0.5 {
            c = pow(max(c + vec3<f32>(params.grade3.x), vec3<f32>(0.0)), vec3<f32>(params.grade3.y));
        }
        let l = dot(c, LUMA);
        let spread = clamp(max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b)), 0.0, 1.0);
        let s = (1.0 + params.grade0.z) * (1.0 + params.grade0.w * (1.0 - spread));
        if EXTRAS && params.lut_min.w > 0.5 {
            c = hued(vec3<f32>(l) + (c - vec3<f32>(l)) * s);
        } else {
            c = clamp(vec3<f32>(l) + (c - vec3<f32>(l)) * s, vec3<f32>(0.0), vec3<f32>(1.0));
        }
    }
    if params.grade2.y > 0.5 {
        let size = params.grade2.w;
        let u = clamp((c - params.lut_min.xyz) * params.lut_scale.xyz, vec3<f32>(0.0), vec3<f32>(1.0));
        let coord = u * ((size - 1.0) / size) + vec3<f32>(0.5 / size);
        let looked = textureSampleLevel(lut_tex, samp, coord, 0.0).rgb;
        c = mix(c, looked, params.grade2.x);
    }
    let q = vec2<u32>(frag_pos);
    let noise = hash2(q) + hash2(q + vec2<u32>(7919u, 104729u)) - 1.0;
    return clamp(c + vec3<f32>(noise / 255.0), vec3<f32>(0.0), vec3<f32>(1.0));
}

// Premultiplied output: keyed, then times the layer opacity (`alpha` is the
// pixel's own opacity, 1 for video).
fn premultiply(rgb: vec3<f32>, alpha: f32) -> vec4<f32> {
    let k = key_pixel(rgb);
    let a = params.chroma_offset.z * alpha * k.a;
    if grading() {
        return vec4<f32>(graded(k.rgb) * a, a);
    }
    return vec4<f32>(k.rgb * a, a);
}

// Outside the source (letterbox, or a moved/scaled layer): transparent, so
// the layers below (or the black clear) show through.
fn outside(suv: vec2<f32>) -> bool {
    return any(suv < vec2<f32>(0.0)) || any(suv > vec2<f32>(1.0));
}

// How much of the output pixel at `suv` lies inside the clip's crop: 1
// inside, 0 outside, a linear ramp one output pixel wide across a cut edge
// (`px` = source texture coordinates per output pixel, from `fwidth`).
fn crop_coverage(suv: vec2<f32>, px: vec2<f32>) -> f32 {
    let p = max(px, vec2<f32>(1e-6));
    let lo = clamp((suv - params.bounds.xy) / p + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
    let hi = clamp((params.bounds.zw - suv) / p + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
    return lo.x * lo.y * hi.x * hi.y;
}

// The layer's share of a transition (see `Params::mix`): its premultiplied
// colour times the weight at this output pixel. Neutral values change nothing.
fn mixed(c: vec4<f32>, uv: vec2<f32>) -> vec4<f32> {
    var w = params.mix.x;
    if params.mix.z > 0.5 {
        w = w * smoothstep(0.0, 1.0, dot(uv, params.wipe.xy) + params.wipe.z);
    }
    return vec4<f32>(c.rgb * params.mix.y, c.a) * w;
}

// The clip's vignette: the premultiplied colour darkened towards the edges
// of the visible (cropped) picture, alpha kept. `d` is 0 at the centre, 1 at
// the middle of an edge and sqrt(2) in a corner; the falloff ends at the
// corners and starts `softness` of the way in. Off: unchanged.
fn vignetted(c: vec4<f32>, suv: vec2<f32>) -> vec4<f32> {
    if params.vignette.z < 0.5 {
        return c;
    }
    let lo = max(params.bounds.xy, vec2<f32>(0.0));
    let hi = min(params.bounds.zw, vec2<f32>(1.0));
    let half = max((hi - lo) * 0.5, vec2<f32>(1e-4));
    if EXTRAS && params.vignette.z > 1.5 {
        // Rounder, smaller or coloured: the distance goes from the oval's to a
        // circle's (both sqrt(2) in the corners), and ends at `size` of the way.
        let v = (suv - (lo + hi) * 0.5) / half;
        let side = half * vec2<f32>(params.chroma_offset.w, 1.0);
        let round = length(v * side) / length(side) * 1.41421356;
        let e = mix(length(v), round, params.vignette.w);
        let end = 1.41421356 * params.vignette2.w;
        let k = params.vignette.x * smoothstep(end * (1.0 - max(params.vignette.y, 0.02)), end, e);
        return vec4<f32>(mix(c.rgb, params.vignette2.rgb * c.a, k), c.a);
    }
    let d = length((suv - (lo + hi) * 0.5) / half);
    let outer = 1.41421356;
    let inner = outer * (1.0 - max(params.vignette.y, 0.02));
    let t = smoothstep(inner, outer, d);
    return vec4<f32>(c.rgb * (1.0 - params.vignette.x * t), c.a);
}

@fragment
fn fs_nv12(in: VsOut) -> @location(0) vec4<f32> {
    frag_pos = in.pos.xy;
    let suv = params.crop.xy + in.uv * params.crop.zw;
    let cover = crop_coverage(suv, fwidth(suv));
    if outside(suv) || cover <= 0.0 {
        return vec4<f32>(0.0);
    }
    let y = textureSample(y_tex, samp, suv).r;
    let uv = textureSample(u_tex, samp, suv + params.chroma_offset.xy).rg;
    return mixed(vignetted(to_rgb(y, uv.x, uv.y) * cover, suv), in.uv);
}

@fragment
fn fs_planar(in: VsOut) -> @location(0) vec4<f32> {
    frag_pos = in.pos.xy;
    let suv = params.crop.xy + in.uv * params.crop.zw;
    let cover = crop_coverage(suv, fwidth(suv));
    if outside(suv) || cover <= 0.0 {
        return vec4<f32>(0.0);
    }
    let y = textureSample(y_tex, samp, suv).r;
    let c = suv + params.chroma_offset.xy;
    let u = textureSample(u_tex, samp, c).r;
    let v = textureSample(v_tex, samp, c).r;
    return mixed(vignetted(to_rgb(y, u, v) * cover, suv), in.uv);
}

// RGBA images: premultiplied alpha (converted at decode), times the layer opacity.
@fragment
fn fs_rgba(in: VsOut) -> @location(0) vec4<f32> {
    frag_pos = in.pos.xy;
    let suv = params.crop.xy + in.uv * params.crop.zw;
    let cover = crop_coverage(suv, fwidth(suv));
    if outside(suv) || cover <= 0.0 {
        return vec4<f32>(0.0);
    }
    let c = textureSample(y_tex, samp, suv);
    if params.key.w < 0.5 && !grading() {
        return mixed(vignetted(c * params.chroma_offset.z * cover, suv), in.uv);
    }
    // Premultiplied in the texture: un-premultiply to key, then premultiply again.
    return mixed(vignetted(premultiply(c.rgb / max(c.a, 1e-4), c.a) * cover, suv), in.uv);
}
