// YUV (NV12 or planar 4:2:0) or RGBA to gamma-encoded R'G'B'.
//
// The output is display-referred and written as-is to a *non*-sRGB target:
// no linearisation anywhere between here and the screen.

struct Params {
    r: vec4<f32>,
    g: vec4<f32>,
    b: vec4<f32>,
    // xy: chroma texture coordinate offset (normalised), for chroma siting.
    // z: layer opacity.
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
    // Vignette: x amount (0..1), y softness (0..1), z 1 when on.
    vignette: vec4<f32>,
};

@group(0) @binding(0) var y_tex: texture_2d<f32>; // RGBA: the whole image
@group(0) @binding(1) var u_tex: texture_2d<f32>; // NV12: interleaved UV (rg)
@group(0) @binding(2) var v_tex: texture_2d<f32>; // planar only
@group(0) @binding(3) var samp: sampler;
@group(0) @binding(4) var<uniform> params: Params;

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

// Premultiplied output: keyed, then times the layer opacity (`alpha` is the
// pixel's own opacity, 1 for video).
fn premultiply(rgb: vec3<f32>, alpha: f32) -> vec4<f32> {
    let k = key_pixel(rgb);
    let a = params.chroma_offset.z * alpha * k.a;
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
    let d = length((suv - (lo + hi) * 0.5) / half);
    let outer = 1.41421356;
    let inner = outer * (1.0 - max(params.vignette.y, 0.02));
    let t = smoothstep(inner, outer, d);
    return vec4<f32>(c.rgb * (1.0 - params.vignette.x * t), c.a);
}

@fragment
fn fs_nv12(in: VsOut) -> @location(0) vec4<f32> {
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
    let suv = params.crop.xy + in.uv * params.crop.zw;
    let cover = crop_coverage(suv, fwidth(suv));
    if outside(suv) || cover <= 0.0 {
        return vec4<f32>(0.0);
    }
    let c = textureSample(y_tex, samp, suv);
    if params.key.w < 0.5 {
        return mixed(vignetted(c * params.chroma_offset.z * cover, suv), in.uv);
    }
    // Premultiplied in the texture: un-premultiply to key, then premultiply again.
    return mixed(vignetted(premultiply(c.rgb / max(c.a, 1e-4), c.a) * cover, suv), in.uv);
}
