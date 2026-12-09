// The blurred backdrop behind glass UI surfaces (docs/design-system.md 6.2):
// a dual-Kawase blur of the preview picture. UI only; it reads the
// compositor's output and never writes anything the export sees.
//
// `fs_down` halves the size with a 5-tap filter; `fs_up` doubles it with an
// 8-tap tent and applies `saturation` (1 = unchanged; only the last up pass
// uses another value).

struct Params {
    // Half a texel of the SOURCE texture, times the blur offset.
    half_texel: vec2<f32>,
    saturation: f32,
    _pad: f32,
};

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> p: Params;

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

fn tap(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(src, samp, uv, 0.0).rgb;
}

@fragment
fn fs_down(in: VsOut) -> @location(0) vec4<f32> {
    let o = p.half_texel;
    var s = tap(in.uv) * 4.0;
    s += tap(in.uv - o);
    s += tap(in.uv + o);
    s += tap(in.uv + vec2<f32>(o.x, -o.y));
    s += tap(in.uv - vec2<f32>(o.x, -o.y));
    return vec4<f32>(s / 8.0, 1.0);
}

@fragment
fn fs_up(in: VsOut) -> @location(0) vec4<f32> {
    let o = p.half_texel;
    var s = tap(in.uv + vec2<f32>(-o.x * 2.0, 0.0));
    s += tap(in.uv + vec2<f32>(-o.x, o.y)) * 2.0;
    s += tap(in.uv + vec2<f32>(0.0, o.y * 2.0));
    s += tap(in.uv + vec2<f32>(o.x, o.y)) * 2.0;
    s += tap(in.uv + vec2<f32>(o.x * 2.0, 0.0));
    s += tap(in.uv + vec2<f32>(o.x, -o.y)) * 2.0;
    s += tap(in.uv + vec2<f32>(0.0, -o.y * 2.0));
    s += tap(in.uv + vec2<f32>(-o.x, -o.y)) * 2.0;
    s = s / 12.0;
    let luma = dot(s, vec3<f32>(0.2126, 0.7152, 0.0722));
    let c = clamp(mix(vec3<f32>(luma), s, p.saturation), vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(c, 1.0);
}
