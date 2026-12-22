//! Transition blending on a headless GPU (skipped without one).

use void_core::{ChromaLocation, ColorMatrix, ColorSpace, PixelLayout, Transform, TransitionKind};
use void_render::{Compositor, FULL_FRAME, Layer, Mix, YuvImage, headless_device, layer_rect, transition_mix};

const N: u32 = 64;

fn color() -> ColorSpace {
    ColorSpace { matrix: ColorMatrix::Bt709, full_range: true, chroma: ChromaLocation::Left }
}

fn flat(c: [u8; 3]) -> Vec<u8> {
    (0..N * N).flat_map(|_| c.into_iter().chain([255])).collect()
}

fn layer(slot: u64, data: &[u8], mix: Option<Mix>) -> Layer<'_> {
    Layer {
        slot,
        frame_id: 0,
        image: YuvImage {
            width: N,
            height: N,
            layout: PixelLayout::Rgba,
            planes: [(data, (N * 4) as usize), (&[], 0), (&[], 0)],
            color: color(),
        },
        rect: FULL_FRAME,
        opacity: 1.0,
        key: None,
        crop: Default::default(),
        text: false,
        mix: mix.map(|m| (7, m)),
        vignette: None,
        grade: None,
        effects: None,
        glow: None,
        fill: None,
    }
}

fn px(out: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * N + x) * 4) as usize;
    [out[i], out[i + 1], out[i + 2]]
}

fn near(a: [u8; 3], b: [u8; 3], tol: u8) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= tol)
}

const A: [u8; 3] = [200, 40, 20];
const B: [u8; 3] = [20, 60, 220];
const UNDER: [u8; 3] = [0, 255, 0];

/// The pair (outgoing A, incoming B) of `kind` at `p` over a green layer.
fn pair<'a>(kind: TransitionKind, p: f32, a: &'a [u8], b: &'a [u8], under: &'a [u8]) -> Vec<Layer<'a>> {
    let mut layers = vec![layer(1, under, None)];
    if let Some(m) = transition_mix(kind, p, false, [N, N]) {
        layers.push(layer(2, a, Some(m)));
    }
    if let Some(m) = transition_mix(kind, p, true, [N, N]) {
        layers.push(layer(3, b, Some(m)));
    }
    layers
}

fn run(comp: &mut Compositor, device: &wgpu::Device, queue: &wgpu::Queue, layers: &[Layer]) -> Vec<u8> {
    comp.compose(device, queue, layers, &[], FULL_FRAME, [N, N], N, N, None);
    comp.read_output(device, queue).unwrap()
}

#[test]
fn cross_dissolve_is_the_weighted_mean_with_no_leak_from_below() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let (a, b, under) = (flat(A), flat(B), flat(UNDER));
    let mut comp = Compositor::new();
    for p in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
        let out = run(&mut comp, &device, &queue, &pair(TransitionKind::CrossDissolve, p, &a, &b, &under));
        let want = [0, 1, 2].map(|i| (A[i] as f32 * (1.0 - p) + B[i] as f32 * p).round() as u8);
        // Opaque pictures cover the green layer completely at every point:
        // drawing one over the other would let up to a quarter of it through.
        assert!(near(px(&out, 32, 32), want, 2), "p={p}: {:?} vs {want:?}", px(&out, 32, 32));
    }
    // As the bottom layer too (cleared to black first, not left over).
    let layers = pair(TransitionKind::CrossDissolve, 0.5, &a, &b, &under);
    let out = run(&mut comp, &device, &queue, &layers[1..]);
    assert!(near(px(&out, 5, 60), [110, 50, 120], 2), "{:?}", px(&out, 5, 60));
}

#[test]
fn dissolve_between_differently_placed_layers_fades_each_where_it_is() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let (a, b, under) = (flat(A), flat(B), flat(UNDER));
    let at = |x: f32| layer_rect([N, N], [N, N], FULL_FRAME, &Transform { x, y: 0.0, scale: 0.5, opacity: 1.0 });
    let mut layers = pair(TransitionKind::CrossDissolve, 0.25, &a, &b, &under);
    layers[1].rect = at(-0.25); // left half-size picture, outgoing
    layers[2].rect = at(0.25); // right one, incoming
    let mut comp = Compositor::new();
    let out = run(&mut comp, &device, &queue, &layers);
    let mixed = |c: [u8; 3], w: f32| [0, 1, 2].map(|i| (c[i] as f32 * w + UNDER[i] as f32 * (1.0 - w)).round() as u8);
    assert!(near(px(&out, 16, 32), mixed(A, 0.75), 2), "{:?}", px(&out, 16, 32));
    assert!(near(px(&out, 48, 32), mixed(B, 0.25), 2), "{:?}", px(&out, 48, 32));
    assert_eq!(px(&out, 32, 4), UNDER, "outside both");
}

#[test]
fn dip_to_black_passes_through_black_and_keeps_coverage() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let (a, b, under) = (flat(A), flat(B), flat(UNDER));
    let mut comp = Compositor::new();
    let at = |comp: &mut Compositor, p: f32| {
        px(&run(comp, &device, &queue, &pair(TransitionKind::DipToBlack, p, &a, &b, &under)), 32, 32)
    };
    assert!(near(at(&mut comp, 0.0), A, 1));
    assert!(near(at(&mut comp, 0.25), A.map(|c| c / 2), 2));
    assert!(near(at(&mut comp, 0.5), [0, 0, 0], 1), "black, not the layer below");
    assert!(near(at(&mut comp, 0.75), B.map(|c| c / 2), 2));
    assert!(near(at(&mut comp, 1.0), B, 1));
}

#[test]
fn wipes_move_a_soft_edge_across_the_canvas() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let (a, b, under) = (flat(A), flat(B), flat(UNDER));
    let mut comp = Compositor::new();
    let mut shot = |kind, p: f32, window: [f32; 4]| {
        let layers = pair(kind, p, &a, &b, &under);
        comp.compose(&device, &queue, &layers, &[], window, [N, N], N, N, None);
        comp.read_output(&device, &queue).unwrap()
    };
    // Start and end: one picture only, everywhere.
    for kind in [TransitionKind::WipeLeft, TransitionKind::WipeRight, TransitionKind::WipeUp, TransitionKind::WipeDown]
    {
        let (start, end) = (shot(kind, 0.0, FULL_FRAME), shot(kind, 1.0, FULL_FRAME));
        for (x, y) in [(0, 0), (63, 0), (0, 63), (63, 63), (32, 32)] {
            assert!(near(px(&start, x, y), A, 1) && near(px(&end, x, y), B, 1), "{kind:?} at {x},{y}");
        }
    }
    // Half way: the incoming picture is behind the edge, in the direction of travel.
    let right = shot(TransitionKind::WipeRight, 0.5, FULL_FRAME);
    assert!(near(px(&right, 20, 32), B, 1) && near(px(&right, 44, 32), A, 1));
    let left = shot(TransitionKind::WipeLeft, 0.5, FULL_FRAME);
    assert!(near(px(&left, 20, 32), A, 1) && near(px(&left, 44, 32), B, 1));
    let down = shot(TransitionKind::WipeDown, 0.5, FULL_FRAME);
    assert!(near(px(&down, 32, 20), B, 1) && near(px(&down, 32, 44), A, 1));
    let up = shot(TransitionKind::WipeUp, 0.5, FULL_FRAME);
    assert!(near(px(&up, 32, 20), A, 1) && near(px(&up, 32, 44), B, 1));
    // The edge is a soft band about `WIPE_FEATHER_PX` wide, a 50/50 blend in
    // its middle, with no green from below anywhere in it.
    let row: Vec<[u8; 3]> = (0..N).map(|x| px(&right, x, 32)).collect();
    let band = row.iter().filter(|c| !near(**c, A, 2) && !near(**c, B, 2)).count();
    assert!((4..=9).contains(&band), "band of {band} px");
    assert!(row.iter().all(|c| c[1] <= 62), "nothing from the layer below: {row:?}");
    let centre = [px(&right, 31, 32), px(&right, 32, 32)];
    let mean = [0, 1, 2].map(|i| ((centre[0][i] as u16 + centre[1][i] as u16) / 2) as u8);
    assert!(near(mean, [110, 50, 120], 3), "{mean:?}");
    // In canvas space: zoomed 2× into the centre, the edge at the canvas
    // middle is still in the middle of the output and its band twice as wide.
    let zoomed = shot(TransitionKind::WipeRight, 0.5, [0.25, 0.25, 0.5, 0.5]);
    assert!(near(px(&zoomed, 12, 32), B, 1) && near(px(&zoomed, 52, 32), A, 1));
    let wide = (0..N).filter(|&x| !near(px(&zoomed, x, 32), A, 2) && !near(px(&zoomed, x, 32), B, 2)).count();
    assert!(wide > band && wide <= 2 * band + 2, "band {band} → {wide} px at 2×");
    // … and a quarter into the canvas, the edge is off the left of that view.
    let early = shot(TransitionKind::WipeRight, 0.125, [0.25, 0.25, 0.5, 0.5]);
    assert!((0..N).all(|x| near(px(&early, x, 32), A, 1)));
}

#[test]
fn layers_without_a_transition_render_exactly_as_before() {
    let Some((device, queue)) = headless_device() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    // A picture with detail, half transparent in places, scaled and moved.
    let top: Vec<u8> = (0..N * N)
        .flat_map(|i| {
            let (x, y) = (i % N, i / N);
            let a = if (x / 8 + y / 8) % 2 == 0 { 255u32 } else { 128 };
            [(x * 4 * a / 255) as u8, (y * 4 * a / 255) as u8, (90 * a / 255) as u8, a as u8]
        })
        .collect();
    let under = flat(UNDER);
    let rect = layer_rect([N, N], [N, N], FULL_FRAME, &Transform { x: 0.1, y: -0.05, scale: 0.7, opacity: 1.0 });
    let mut comp = Compositor::new();
    let plain = Layer { rect, opacity: 0.8, ..layer(2, &top, None) };
    let reference = run(&mut comp, &device, &queue, &[layer(1, &under, None), plain]);
    // The neutral mix is the identity, bit for bit.
    let neutral = Layer { rect, opacity: 0.8, ..layer(2, &top, Some(Mix::NONE)) };
    assert_eq!(run(&mut comp, &device, &queue, &[layer(1, &under, None), neutral]), reference);
    // A full-weight side of a pair next to a zero-weight one, through the
    // scratch texture: the same picture within rounding.
    let full = Layer { rect, opacity: 0.8, ..layer(2, &top, Some(Mix::NONE)) };
    let none = layer(3, &under, Some(Mix { weight: 0.0, ..Mix::NONE }));
    let out = run(&mut comp, &device, &queue, &[layer(1, &under, None), full, none]);
    let worst = out.iter().zip(&reference).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
    assert!(worst <= 1, "max difference {worst}");
}
