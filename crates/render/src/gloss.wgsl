// The Frutiger Aero look (`gloss.rs`): a drawn sky behind the interface and
// rounded, shiny surfaces over it. Everything is computed, no pictures.

struct Globals { size: vec2f, ppp: f32, haze: f32 }
struct Surface {
    rect: vec4f,        // left, top, right, bottom, px
    shape: vec4f,       // radius, border width, opacity, kind (0 = surface, 1 = light only)
    top: vec4f,         // straight colour and alpha at the top edge
    bottom: vec4f,
    border: vec4f,
    gloss: vec4f,       // strength, share of the height, rim light, light pooled at the bottom
    shadow: vec4f,      // straight colour and alpha
    drop_: vec4f,        // softness px, offset px, well depth px, unused
    pointer: vec4f,     // x, y, strength, radius
}
@group(0) @binding(0) var<uniform> G: Globals;
@group(0) @binding(1) var S: sampler;
@group(1) @binding(0) var sky_tex: texture_2d<f32>;
@group(2) @binding(0) var<uniform> U: Surface;

struct Full { @builtin(position) pos: vec4f, @location(0) uv: vec2f }
@vertex fn vs_full(@builtin(vertex_index) i: u32) -> Full {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Full(vec4f(p * 2.0 - 1.0, 0.0, 1.0), vec2f(p.x, 1.0 - p.y));
}

fn hash(p: vec2f) -> f32 { return fract(sin(dot(p, vec2f(127.1, 311.7))) * 43758.5453); }

// A ribbon of light along a slow wave: soft below, sharp on its upper edge.
fn ribbon(p: vec2f, y0: f32, amp: f32, freq: f32, phase: f32, width: f32) -> f32 {
    let y = y0 + amp * sin(p.x * freq + phase) + amp * 0.4 * sin(p.x * freq * 2.3 + phase * 1.7);
    let d = p.y - y;
    return smoothstep(-0.004, 0.002, d) * exp(-max(d, 0.0) / width);
}

fn hill(x: f32, y0: f32, amp: f32, freq: f32, phase: f32) -> f32 {
    return y0 - amp * sin(x * freq + phase) - amp * 0.35 * sin(x * freq * 2.7 + phase * 2.0);
}

// The sky over meadow at `uv`; `detail` 0 leaves the bubbles out (behind panels).
fn scene(uv: vec2f, detail: f32) -> vec3f {
    let aspect = G.size.x / G.size.y;
    let p = vec2f(uv.x * aspect, uv.y);
    var c = mix(vec3f(0.10, 0.47, 0.80), vec3f(0.36, 0.73, 0.93), smoothstep(0.0, 0.45, uv.y));
    c = mix(c, vec3f(0.80, 0.95, 0.98), smoothstep(0.35, 0.86, uv.y));
    // The sun, up and to the right, and its wide glow.
    let sun = distance(p, vec2f(aspect * 0.80, 0.06));
    c += vec3f(1.0, 0.97, 0.82) * (0.55 * exp(-sun * 3.2) + 0.35 * exp(-sun * 12.0));
    // Ribbons of light.
    c += vec3f(0.55, 0.85, 0.95) * 0.30 * ribbon(p, 0.44, 0.10, 1.9, 0.6, 0.13);
    c += vec3f(0.60, 0.95, 0.80) * 0.26 * ribbon(p, 0.58, 0.08, 1.4, 2.4, 0.16);
    c += vec3f(1.0) * 0.16 * ribbon(p, 0.30, 0.07, 2.6, 4.2, 0.07);
    // Three meadows, the nearest the deepest green, each lit along its edge.
    for (var i = 0; i < 3; i++) {
        let k = f32(i);
        let y = hill(p.x, 0.80 + 0.075 * k, 0.045 - 0.008 * k, 1.6 + 0.7 * k, 0.8 + 2.1 * k);
        let inside = smoothstep(-0.0015, 0.0015, uv.y - y);
        let far = vec3f(0.62, 0.86, 0.52);
        let near = vec3f(0.25, 0.63, 0.17);
        var g = mix(far, near, k * 0.5);
        g = mix(g + 0.16, g * 0.72, smoothstep(0.0, 0.20, uv.y - y));
        c = mix(c, g, inside);
    }
    if detail > 0.0 {
        // Bubbles: a thin bright rim, a highlight, almost nothing inside.
        for (var i = 0; i < 16; i++) {
            let n = f32(i);
            let r = mix(0.010, 0.060, pow(hash(vec2f(n, 3.0)), 2.2));
            let at = vec2f(hash(vec2f(n, 1.0)) * aspect, mix(0.10, 0.96, hash(vec2f(n, 2.0))));
            let q = (p - at) / r;
            let d = length(q);
            if d < 1.05 {
                let edge = 1.0 - smoothstep(0.97, 1.03, d);
                let rim = pow(clamp(d, 0.0, 1.0), 7.0);
                let shine = exp(-dot(q - vec2f(-0.38, -0.45), q - vec2f(-0.38, -0.45)) * 14.0);
                let pool = exp(-dot(q - vec2f(0.3, 0.52), q - vec2f(0.3, 0.52)) * 5.0);
                c += edge * (vec3f(0.85, 0.97, 1.0) * (0.42 * rim + 0.05) + vec3f(0.80 * shine) + vec3f(0.7, 0.95, 0.85) * 0.16 * pool);
            }
        }
    }
    return clamp(c, vec3f(0.0), vec3f(1.0));
}

fn dither(at: vec2f) -> f32 { return (hash(at) - 0.5) / 255.0; }

@fragment fn fs_scene(v: Full) -> @location(0) vec4f {
    return vec4f(scene(v.uv, 1.0 - G.haze) + (1.0 - G.haze) * dither(v.pos.xy), 1.0);
}
@fragment fn fs_copy(v: Full) -> @location(0) vec4f {
    return vec4f(textureLoad(sky_tex, vec2i(v.pos.xy), 0).rgb, 1.0);
}

struct Out { @builtin(position) pos: vec4f }
@vertex fn vs_surface(@builtin(vertex_index) i: u32) -> Out {
    let grow = U.drop_.x * 1.6 + abs(U.drop_.y) + 2.0;
    let q = vec2f(f32(i & 1u), f32(i >> 1u));
    let p = mix(U.rect.xy - grow, U.rect.zw + grow, q) / G.size;
    return Out(vec4f(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0));
}

fn box_sdf(p: vec2f, half: vec2f, r: f32) -> f32 {
    let q = abs(p) - half + r;
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment fn fs_surface(v: Out) -> @location(0) vec4f {
    let half = (U.rect.zw - U.rect.xy) * 0.5;
    let p = v.pos.xy - (U.rect.xy + U.rect.zw) * 0.5;
    let r = min(U.shape.x, min(half.x, half.y));
    let d = box_sdf(p, half, r);
    let inside = clamp(0.5 - d, 0.0, 1.0);
    let t = clamp((p.y + half.y) / (2.0 * half.y), 0.0, 1.0);
    let light_only = U.shape.w > 0.5;

    var body = mix(U.top, U.bottom, smoothstep(0.0, 1.0, t));
    // What is behind shows through its own haze.
    if !light_only {
        let sky = textureSampleLevel(sky_tex, S, v.pos.xy / G.size, 0.0).rgb;
        body = vec4f(mix(sky, body.rgb, body.a), 1.0);
    } else {
        body = vec4f(body.rgb, body.a);
    }
    var rgb = body.rgb * body.a;
    var a = body.a;
    // Light pooled at the bottom of a shiny control.
    let pool = U.gloss.w * exp(-pow((1.0 - t) * 2.6, 2.0)) * (1.0 - 0.55 * pow(abs(p.x) / half.x, 2.0));
    rgb += vec3f(1.0) * pool * (1.0 - rgb) * max(a, 0.6);
    // The curved highlight over the top part: brightest at its lower edge's top, cut clean.
    let bow = 0.10 * (1.0 - pow(abs(p.x) / half.x, 2.0));
    let edge = U.gloss.y + bow * step(0.0, 1.0 - U.gloss.y) * 0.8;
    let cut = 1.0 - smoothstep(edge - 1.0 / max(half.y * 2.0, 1.0), edge + 1.0 / max(half.y * 2.0, 1.0), t);
    let inset = clamp(-d - 0.5, 0.0, 1.0);
    let g = U.gloss.x * cut * mix(1.0, 0.45, t / max(edge, 0.01)) * inset;
    rgb = rgb * (1.0 - g) + vec3f(g);
    a = a + g * (1.0 - a);
    // The pointer's light.
    if U.pointer.z > 0.0 {
        let q = distance(v.pos.xy, U.pointer.xy) / U.pointer.w;
        let l = U.pointer.z * exp(-q * q);
        rgb += (1.0 - rgb) * l * a;
    }
    // A well: shade falling from its top edge.
    if U.drop_.z > 0.0 {
        let s = 0.20 * exp(-max(p.y + half.y - 1.0, 0.0) / U.drop_.z) + 0.08 * exp(d / U.drop_.z);
        rgb *= 1.0 - s;
    }
    // A bright line just inside the border.
    let bw = U.shape.y;
    let rim = U.gloss.z * clamp(1.0 - abs(-d - bw - 0.5), 0.0, 1.0) * mix(1.0, 0.45, t);
    rgb = rgb * (1.0 - rim) + vec3f(rim);
    a = a + rim * (1.0 - a);
    let line = U.border.a * clamp(bw + 0.5 + d, 0.0, 1.0);
    rgb = rgb * (1.0 - line) + U.border.rgb * line;
    a = a + line * (1.0 - a);
    rgb *= inside;
    a *= inside;
    // The shadow, under and outside only.
    if U.shadow.a > 0.0 {
        let ds = box_sdf(p - vec2f(0.0, U.drop_.y), half, r);
        let s = U.shadow.a * (1.0 - smoothstep(-U.drop_.x, U.drop_.x * 1.5, ds)) * (1.0 - inside);
        rgb += U.shadow.rgb * s * (1.0 - a);
        a += s * (1.0 - a);
    }
    return vec4f(rgb, a) * U.shape.z;
}
