// Vector shapes and callouts over the composited picture, as analytic signed
// distance fields in canvas pixels: rectangles, rounded rectangles, ellipses,
// lines, arrows and the highlight box. One full-screen-triangle pass per shape,
// scissored to the shape's bounds (the highlight box covers the output).
// Everything is display-referred R'G'B' (no sRGB conversion), output is
// premultiplied and blended over the picture.

struct Params {
    // Canvas fractions: a.xy, b.xy.
    ab: vec4<f32>,
    // Straight colours.
    fill: vec4<f32>,
    outline: vec4<f32>,
    shadow: vec4<f32>,
    // kind, both ends, reveal, opacity.
    misc: vec4<f32>,
    // outline width, corner radius (fraction of the shorter half side), shadow dx, dy (canvas px).
    geom: vec4<f32>,
    // shadow blur (canvas px), dim, output width, output height (px).
    more: vec4<f32>,
    // The canvas window the output shows: x, y, w, h (canvas fractions).
    window: vec4<f32>,
    // Canvas width, height (px).
    canvas: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: Params;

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

const PI: f32 = 3.14159265;

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
    return length(pa - ba * h);
}

fn sd_triangle(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, c: vec2<f32>) -> f32 {
    let e0 = b - a;
    let e1 = c - b;
    let e2 = a - c;
    let v0 = p - a;
    let v1 = p - b;
    let v2 = p - c;
    let pq0 = v0 - e0 * clamp(dot(v0, e0) / dot(e0, e0), 0.0, 1.0);
    let pq1 = v1 - e1 * clamp(dot(v1, e1) / dot(e1, e1), 0.0, 1.0);
    let pq2 = v2 - e2 * clamp(dot(v2, e2) / dot(e2, e2), 0.0, 1.0);
    let s = sign(e0.x * e2.y - e0.y * e2.x);
    let d0 = vec2<f32>(dot(pq0, pq0), s * (v0.x * e0.y - v0.y * e0.x));
    let d1 = vec2<f32>(dot(pq1, pq1), s * (v1.x * e1.y - v1.y * e1.x));
    let d2 = vec2<f32>(dot(pq2, pq2), s * (v2.x * e2.y - v2.y * e2.x));
    let d = min(min(d0, d1), d2);
    return -sqrt(d.x) * sign(d.y);
}

fn sd_round_box(p: vec2<f32>, h: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - h + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn sd_ellipse(p: vec2<f32>, h: vec2<f32>) -> f32 {
    return (length(p / max(h, vec2<f32>(0.5))) - 1.0) * min(h.x, h.y);
}

// x: fill distance, y: stroke distance (negative inside the stroke), z: sweep
// position of the point round the box (0..1 clockwise from the top, 0 for lines).
fn eval(p: vec2<f32>) -> vec3<f32> {
    let kind = i32(params.misc.x + 0.5);
    let w = params.geom.x;
    let a = params.ab.xy * params.canvas.xy;
    let b = params.ab.zw * params.canvas.xy;
    if kind == 3 || kind == 4 {
        let l = b - a;
        let len = max(length(l), 1e-4);
        let dir = l / len;
        let n = vec2<f32>(-dir.y, dir.x);
        let reveal = params.misc.z;
        var d = 1e6;
        if kind == 4 {
            let hl = min(max(w * 3.5, 14.0), len * 0.45);
            let hw = hl * 0.55;
            let hs = smoothstep(0.85, 1.0, reveal);
            let both = params.misc.y > 0.5;
            // The shaft runs inside the heads so no gap shows.
            let s0 = select(a, a + dir * hl * 0.6, both);
            let s1 = b - dir * hl * 0.6;
            let e = mix(s0, s1, reveal);
            d = sd_segment(p, s0, e) - w * 0.5;
            if hs > 0.001 {
                let base = b - dir * hl * hs;
                d = min(d, sd_triangle(p, b, base + n * hw * hs, base - n * hw * hs));
                if both {
                    let base0 = a + dir * hl * hs;
                    d = min(d, sd_triangle(p, a, base0 + n * hw * hs, base0 - n * hw * hs));
                }
            }
        } else {
            d = sd_segment(p, a, mix(a, b, reveal)) - w * 0.5;
        }
        return vec3<f32>(1e6, d, 0.0);
    }
    let c = (a + b) * 0.5;
    let h = max(abs(b - a) * 0.5, vec2<f32>(0.5));
    let q = p - c;
    var sd: f32;
    if kind == 2 {
        sd = sd_ellipse(q, h);
    } else {
        var r = 0.0;
        if kind == 1 || kind == 5 {
            r = params.geom.y * min(h.x, h.y);
        }
        sd = sd_round_box(q, h, r);
    }
    var ang = atan2(q.x, -q.y);
    if ang < 0.0 {
        ang = ang + 2.0 * PI;
    }
    return vec3<f32>(sd, abs(sd) - w * 0.5, ang / (2.0 * PI));
}

fn over(top: vec4<f32>, bottom: vec4<f32>) -> vec4<f32> {
    return top + bottom * (1.0 - top.a);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let kind = i32(params.misc.x + 0.5);
    let reveal = params.misc.z;
    let w = params.geom.x;
    let canvas = params.canvas.xy;
    let p = (params.window.xy + in.uv * params.window.zw) * canvas;
    // Output pixels per canvas pixel: one output pixel of anti-aliasing.
    let s = params.more.w / (params.window.w * canvas.y);
    let is_line = kind == 3 || kind == 4;
    let e = eval(p);
    var col = vec4<f32>(0.0);

    // Drop shadow, under everything: the stroke's shape, plus the fill's.
    if params.shadow.a > 0.0 && kind != 5 {
        let off = vec2<f32>(params.geom.z, params.geom.w);
        let es = eval(p - off);
        let blur = params.more.x;
        var ring = clamp(0.5 - es.y * s, 0.0, 1.0);
        var body = clamp(0.5 - (es.x - w * 0.5) * s, 0.0, 1.0);
        if blur > 0.5 {
            ring = 1.0 - smoothstep(-blur, blur, es.y);
            body = 1.0 - smoothstep(-blur, blur, es.x - w * 0.5);
        }
        var vis = 1.0;
        if !is_line {
            vis = smoothstep(0.5, 1.0, reveal);
        }
        let ring_on = select(0.0, 1.0, w > 0.0);
        let sa = params.shadow.a * max(ring * ring_on, body * params.fill.a * select(1.0, 0.0, is_line)) * vis;
        col = over(vec4<f32>(params.shadow.rgb * sa, sa), col);
    }

    // The highlight box dims everything outside it.
    if kind == 5 {
        let inside = clamp(0.5 - e.x * s, 0.0, 1.0);
        let da = params.more.y * reveal * (1.0 - inside);
        col = over(vec4<f32>(0.0, 0.0, 0.0, da), col);
    }

    // Fill (boxes only), fading in as the outline completes.
    if !is_line && kind != 5 && params.fill.a > 0.0 {
        let fa = params.fill.a * clamp(0.5 - e.x * s, 0.0, 1.0) * smoothstep(0.6, 1.0, reveal);
        col = over(vec4<f32>(params.fill.rgb * fa, fa), col);
    }

    // Stroke: a ring on the edge of a box (drawn round it as it reveals), or the line itself.
    if w > 0.0 && params.outline.a > 0.0 {
        var sweep = 1.0;
        if !is_line {
            sweep = select(clamp((reveal - e.z) / 0.004, 0.0, 1.0), 1.0, reveal >= 0.9999);
        }
        let oa = params.outline.a * clamp(0.5 - e.y * s, 0.0, 1.0) * sweep;
        col = over(vec4<f32>(params.outline.rgb * oa, oa), col);
    }
    return col * params.misc.w;
}
