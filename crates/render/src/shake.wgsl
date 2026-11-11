// Shake: the composited picture (copied to `src`) drawn back moved, rotated
// about the frame centre and scaled. Outside the moved picture: opaque black.

struct Params {
    // Offset x, y (frame heights), angle (radians), scale.
    motion: vec4<f32>,
    // Output aspect (width / height).
    frame: vec4<f32>,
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

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let aspect = params.frame.x;
    let p = vec2<f32>((in.uv.x - 0.5) * aspect, in.uv.y - 0.5) - params.motion.xy;
    let c = cos(params.motion.z);
    let s = sin(params.motion.z);
    let q = vec2<f32>(c * p.x + s * p.y, -s * p.x + c * p.y) / params.motion.w;
    let suv = vec2<f32>(q.x / aspect + 0.5, q.y + 0.5);
    if any(suv < vec2<f32>(0.0)) || any(suv > vec2<f32>(1.0)) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    return vec4<f32>(textureSampleLevel(src, samp, suv, 0.0).rgb, 1.0);
}
