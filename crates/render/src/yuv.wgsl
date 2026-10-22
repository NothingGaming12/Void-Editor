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
    let a = params.chroma_offset.z;
    return vec4<f32>(rgb * a, a);
}

// Outside the source (letterbox, or a moved/scaled layer): transparent, so
// the layers below (or the black clear) show through.
fn outside(suv: vec2<f32>) -> bool {
    return any(suv < vec2<f32>(0.0)) || any(suv > vec2<f32>(1.0));
}

@fragment
fn fs_nv12(in: VsOut) -> @location(0) vec4<f32> {
    let suv = params.crop.xy + in.uv * params.crop.zw;
    if outside(suv) {
        return vec4<f32>(0.0);
    }
    let y = textureSample(y_tex, samp, suv).r;
    let uv = textureSample(u_tex, samp, suv + params.chroma_offset.xy).rg;
    return to_rgb(y, uv.x, uv.y);
}

@fragment
fn fs_planar(in: VsOut) -> @location(0) vec4<f32> {
    let suv = params.crop.xy + in.uv * params.crop.zw;
    if outside(suv) {
        return vec4<f32>(0.0);
    }
    let y = textureSample(y_tex, samp, suv).r;
    let c = suv + params.chroma_offset.xy;
    let u = textureSample(u_tex, samp, c).r;
    let v = textureSample(v_tex, samp, c).r;
    return to_rgb(y, u, v);
}

// RGBA images: premultiplied alpha (converted at decode), times the layer opacity.
@fragment
fn fs_rgba(in: VsOut) -> @location(0) vec4<f32> {
    let suv = params.crop.xy + in.uv * params.crop.zw;
    if outside(suv) {
        return vec4<f32>(0.0);
    }
    return textureSample(y_tex, samp, suv) * params.chroma_offset.z;
}
