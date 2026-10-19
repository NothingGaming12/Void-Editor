// Gamma-encoded R'G'B' (the compositor output) to NV12, BT.709 limited range,
// for export. Two passes: Y at full resolution; interleaved CbCr at half
// resolution with left (MPEG/H.264 default) chroma siting: horizontally a
// [1 2 1]/4 filter centred on the even luma column, vertically the average of
// the two rows.

@group(0) @binding(0) var rgb: texture_2d<f32>;

// BT.709 luma weights.
const KR: f32 = 0.2126;
const KB: f32 = 0.0722;
const KG: f32 = 0.7152;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: VsOut;
    out.pos = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    return out;
}

fn load(x: i32, y: i32) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(rgb));
    return textureLoad(rgb, clamp(vec2<i32>(x, y), vec2<i32>(0), size - 1), 0).rgb;
}

fn luma(c: vec3<f32>) -> f32 {
    return KR * c.r + KG * c.g + KB * c.b;
}

@fragment
fn fs_y(in: VsOut) -> @location(0) vec4<f32> {
    let p = vec2<i32>(in.pos.xy);
    let y = luma(load(p.x, p.y));
    return vec4<f32>((16.0 + 219.0 * y) / 255.0, 0.0, 0.0, 1.0);
}

@fragment
fn fs_uv(in: VsOut) -> @location(0) vec4<f32> {
    let p = vec2<i32>(in.pos.xy) * 2;
    var acc = vec3<f32>(0.0);
    for (var row = 0; row < 2; row++) {
        acc += 0.25 * load(p.x - 1, p.y + row) + 0.5 * load(p.x, p.y + row) + 0.25 * load(p.x + 1, p.y + row);
    }
    let c = acc * 0.5;
    let y = luma(c);
    let cb = (c.b - y) / (2.0 * (1.0 - KB));
    let cr = (c.r - y) / (2.0 * (1.0 - KR));
    return vec4<f32>((128.0 + 224.0 * cb) / 255.0, (128.0 + 224.0 * cr) / 255.0, 0.0, 1.0);
}
