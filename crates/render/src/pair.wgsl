// Transitions that move, distort or tint the two pictures (see `pair.rs`).
// `a` is the outgoing picture and `b` the incoming one, each the whole canvas,
// premultiplied and transparent where the clip doesn't reach. Everything is
// computed in canvas positions (0..1), so a zoom or a crop of the canvas shows
// a part of the very same transition.

struct Params {
    // The canvas window the output shows: x, y, w, h (canvas fractions).
    window: vec4<f32>,
    // Canvas aspect (width / height), the pictures' size in pixels, kind.
    geom: vec4<f32>,
    // Progress 0..1, step of a time-seeded pattern.
    at: vec4<f32>,
    // rgb: the colour dipped or flashed to. For a move, xy: its direction.
    extra: vec4<f32>,
};

@group(0) @binding(0) var a_tex: texture_2d<f32>;
@group(0) @binding(1) var b_tex: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler; // linear, clamped to the edge
@group(0) @binding(3) var<uniform> params: Params;

const PUSH: i32 = 0;
const SLIDE: i32 = 1;
const ZOOM_IN: i32 = 2;
const ZOOM_OUT: i32 = 3;
const SPIN: i32 = 4;
const GLITCH: i32 = 5;
const RGB_SPLIT: i32 = 6;
const DISSOLVE: i32 = 7;
const DIP: i32 = 8;
const FLASH: i32 = 9;

const PI: f32 = 3.14159265;
// How much larger a picture gets in a zoom transition.
const ZOOM: f32 = 1.7;
// Samples along a motion streak.
const TAPS: i32 = 16;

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

fn hash3(p: vec3<u32>) -> f32 {
    var h = p.x * 1597334677u ^ p.y * 3812015801u ^ p.z * 2798796415u;
    h = (h ^ (h >> 16u)) * 2246822519u;
    h = (h ^ (h >> 13u)) * 3266489917u;
    h = h ^ (h >> 16u);
    return f32(h) * (1.0 / 4294967296.0);
}

// Picture `side` (0 = outgoing, 1 = incoming) at canvas position `c`.
fn side_at(side: i32, c: vec2<f32>) -> vec4<f32> {
    if side == 0 {
        return textureSampleLevel(a_tex, samp, c, 0.0);
    }
    return textureSampleLevel(b_tex, samp, c, 0.0);
}

// The same, going on past the canvas: mirrored where the picture reaches the
// edge opaquely, clear where it doesn't (a small overlay has no repeats).
fn beyond(side: i32, c: vec2<f32>) -> vec4<f32> {
    let here = side_at(side, c);
    if all(c >= vec2<f32>(0.0)) && all(c <= vec2<f32>(1.0)) {
        return here;
    }
    let t = c - 2.0 * floor(c * 0.5);
    return side_at(side, vec2<f32>(1.0) - abs(t - vec2<f32>(1.0))) * smoothstep(0.9, 1.0, here.a);
}

// How much of the canvas's own area there is at `c` (1 inside, 0 outside,
// with a one-pixel edge).
fn inside(c: vec2<f32>) -> f32 {
    let size = params.geom.yz;
    let lo = clamp(c * size + vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(1.0));
    let hi = clamp((vec2<f32>(1.0) - c) * size + vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(1.0));
    return lo.x * lo.y * hi.x * hi.y;
}

// Rises and falls once: 0 at both ends, 1 in the middle.
fn hump(p: f32) -> f32 {
    return 4.0 * p * (1.0 - p);
}

// Sample `i` of a streak, -0.5..0.5, shifted a little from pixel to pixel so
// the samples blend into a soft streak instead of showing as separate copies.
fn along(i: i32, c: vec2<f32>) -> f32 {
    let at = vec2<u32>(max(c, vec2<f32>(0.0)) * params.geom.yz);
    return (f32(i) + hash3(vec3<u32>(at, 29u))) / f32(TAPS) - 0.5;
}

fn zoomed(side: i32, c: vec2<f32>, scale: f32, streak: f32) -> vec4<f32> {
    var sum = vec4<f32>(0.0);
    for (var i = 0; i < TAPS; i = i + 1) {
        let k = scale * (1.0 + streak * along(i, c));
        sum += beyond(side, vec2<f32>(0.5) + (c - vec2<f32>(0.5)) / k);
    }
    return sum / f32(TAPS);
}

// Turned by `angle` about the centre, enlarged so the corners stay filled.
fn turned(side: i32, c: vec2<f32>, angle: f32, streak: f32) -> vec4<f32> {
    let aspect = params.geom.x;
    let v = (c - vec2<f32>(0.5)) * vec2<f32>(aspect, 1.0);
    var sum = vec4<f32>(0.0);
    for (var i = 0; i < TAPS; i = i + 1) {
        let r = angle + streak * along(i, c);
        let s = sin(r);
        let k = cos(r);
        let fit = abs(k) + max(aspect, 1.0 / aspect) * abs(s);
        let q = vec2<f32>(v.x * k + v.y * s, v.y * k - v.x * s) / fit;
        sum += beyond(side, vec2<f32>(0.5) + q / vec2<f32>(aspect, 1.0));
    }
    return sum / f32(TAPS);
}

fn glitch(c: vec2<f32>, p: f32) -> vec4<f32> {
    let step = u32(params.at.y);
    let amp = hump(p);
    // Slices of uneven height: a coarse and a fine row pattern.
    let coarse = u32(c.y * 9.0 + 3.0 * hash3(vec3<u32>(step, 1u, 7u)));
    let fine = u32(c.y * 40.0);
    let torn = hash3(vec3<u32>(coarse, step, 11u));
    let thin = hash3(vec3<u32>(fine, step, 13u));
    var shift = 0.0;
    if torn > 0.45 {
        shift = (hash3(vec3<u32>(coarse, step, 17u)) - 0.5) * 0.35;
    }
    if thin > 0.8 {
        shift += (hash3(vec3<u32>(fine, step, 19u)) - 0.5) * 0.2;
    }
    // Blocks that jump on their own.
    let cell = vec2<u32>(c * vec2<f32>(8.0 * params.geom.x, 8.0));
    let block = hash3(vec3<u32>(cell, step + 101u));
    var q = c + vec2<f32>(shift * amp, 0.0);
    if block > 1.0 - 0.18 * amp {
        q += (vec2<f32>(hash3(vec3<u32>(cell, step + 211u)), hash3(vec3<u32>(cell, step + 307u))) - vec2<f32>(0.5)) * 0.25 * amp;
    }
    // Every slice changes over at its own moment around the middle.
    let turn = 0.3 + 0.4 * hash3(vec3<u32>(coarse, fine / 5u, 23u));
    let side = select(0, 1, p >= turn);
    let split = vec2<f32>(0.018 * amp * (0.5 + torn), 0.0);
    let r = beyond(side, q - split);
    let g = beyond(side, q);
    let b = beyond(side, q + split);
    return vec4<f32>(r.r, g.g, b.b, max(r.a, max(g.a, b.a)));
}

fn rgb_split(c: vec2<f32>, p: f32) -> vec4<f32> {
    let d = vec2<f32>(0.07 * hump(p) * hump(p), 0.0);
    // Red changes over first, blue last.
    let w = smoothstep(vec3<f32>(0.32, 0.40, 0.48), vec3<f32>(0.52, 0.60, 0.68), vec3<f32>(p));
    let r = mix(beyond(0, c - d), beyond(1, c - d), w.r);
    let g = mix(beyond(0, c), beyond(1, c), w.g);
    let b = mix(beyond(0, c + d), beyond(1, c + d), w.b);
    return vec4<f32>(r.r, g.g, b.b, max(r.a, max(g.a, b.a)));
}

// `c` tinted towards the colour, in the shape of the picture.
fn tinted(c: vec4<f32>, k: f32) -> vec4<f32> {
    return vec4<f32>(mix(c.rgb, params.extra.rgb * c.a, k), c.a);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let c = params.window.xy + in.uv * params.window.zw;
    let p = params.at.x;
    var out: vec4<f32>;
    switch i32(params.geom.w) {
        case PUSH: {
            let ca = c - params.extra.xy * p;
            let cb = c - params.extra.xy * (p - 1.0);
            out = side_at(0, ca) * inside(ca) + side_at(1, cb) * inside(cb);
        }
        case SLIDE: {
            let cb = c - params.extra.xy * (p - 1.0);
            let k = inside(cb);
            out = side_at(0, c) * (1.0 - k) + side_at(1, cb) * k;
        }
        case ZOOM_IN: {
            let w = smoothstep(0.25, 0.75, p);
            let s = 0.25 * hump(p);
            out = mix(zoomed(0, c, pow(ZOOM, p), s), zoomed(1, c, pow(ZOOM, p - 1.0), s), w);
        }
        case ZOOM_OUT: {
            let w = smoothstep(0.25, 0.75, p);
            let s = 0.25 * hump(p);
            out = mix(zoomed(0, c, pow(ZOOM, -p), s), zoomed(1, c, pow(ZOOM, 1.0 - p), s), w);
        }
        case SPIN: {
            let w = smoothstep(0.35, 0.65, p);
            let s = 0.35 * hump(p);
            out = mix(turned(0, c, PI * p, s), turned(1, c, PI * (p - 1.0), s), w);
        }
        case GLITCH: {
            out = glitch(c, p);
        }
        case RGB_SPLIT: {
            out = rgb_split(c, p);
        }
        case DIP: {
            out = select(tinted(side_at(1, c), 2.0 - 2.0 * p), tinted(side_at(0, c), 2.0 * p), p < 0.5);
        }
        case FLASH: {
            // Up in the first third, then a slower fall.
            let fall = 1.0 - (p - 0.34) / 0.66;
            let rise = p / 0.34;
            out = select(tinted(side_at(1, c), fall * fall), tinted(side_at(0, c), rise * rise), p < 0.34);
        }
        default: {
            out = mix(side_at(0, c), side_at(1, c), p);
        }
    }
    // Outside the canvas (bars around a fitted export) there is nothing.
    return out * inside(c);
}
