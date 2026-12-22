//! Colour grade and LUT in the layer shader, on a headless GPU (skipped without one).

use std::sync::Arc;
use void_core::lut::Cube;
use void_core::{ChromaKey, ChromaLocation, ColorGrade, ColorMatrix, ColorSpace, Crop, LutUse, PixelLayout, Vignette};
use void_render::{Compositor, FULL_FRAME, Grade, Layer, YuvImage, headless_device};

const N: u32 = 128;

fn color() -> ColorSpace {
    ColorSpace { matrix: ColorMatrix::Bt709, full_range: true, chroma: ChromaLocation::Left }
}

/// 8 × 8 swatches of 16 px: greys, primaries and in-between colours.
fn palette() -> Vec<[u8; 3]> {
    let mut v = vec![];
    for i in 0..16 {
        let g = (i * 17) as u8;
        v.push([g; 3]);
    }
    for r in [0u8, 128, 255] {
        for g in [0u8, 128, 255] {
            for b in [0u8, 128, 255] {
                if r == g && g == b {
                    continue;
                }
                v.push([r, g, b]);
            }
        }
    }
    for k in 0..(64 - v.len()) {
        let t = k as u8;
        v.push([40 + t * 3, 200 - t * 2, 90 + t * 2]);
    }
    v.truncate(64);
    v
}

fn picture(colors: &[[u8; 3]]) -> Vec<u8> {
    (0..N * N)
        .flat_map(|i| {
            let (x, y) = (i % N, i / N);
            colors[((y / 16) * 8 + x / 16) as usize].into_iter().chain([255])
        })
        .collect()
}

fn layer<'a>(data: &'a [u8], grade: Option<Grade>) -> Layer<'a> {
    Layer {
        slot: 1,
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
        crop: Crop::NONE,
        text: false,
        mix: None,
        vignette: None,
        grade,
        effects: None,
        glow: None,
        fill: None,
    }
}

fn render(layers: &[Layer]) -> Option<Vec<u8>> {
    let (device, queue) = headless_device()?;
    let mut comp = Compositor::new();
    comp.draw(&device, &queue, layers, N, N);
    comp.read_output(&device, &queue)
}

fn at(out: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * N + x) * 4) as usize;
    [out[i], out[i + 1], out[i + 2]]
}

fn sliders(p: ColorGrade) -> Option<Grade> {
    Some(Grade { params: p, lut: None })
}

macro_rules! gpu {
    ($e:expr) => {
        match $e {
            Some(v) => v,
            None => {
                eprintln!("SKIPPED: no GPU adapter");
                return;
            }
        }
    };
}

/// Worst per-channel difference between the centre of every swatch and the
/// CPU model of the grade (`ColorGrade::apply`, then `post` for LUTs).
fn worst_error(out: &[u8], colors: &[[u8; 3]], model: impl Fn([f32; 3]) -> [f32; 3]) -> i32 {
    let mut worst = 0;
    for (i, c) in colors.iter().enumerate() {
        let (x, y) = ((i as u32 % 8) * 16 + 8, (i as u32 / 8) * 16 + 8);
        let want = model(c.map(|v| v as f32 / 255.0));
        let got = at(out, x, y);
        for k in 0..3 {
            worst = worst.max((got[k] as i32 - (want[k] * 255.0).round() as i32).abs());
        }
    }
    worst
}

#[test]
fn neutral_values_leave_every_byte_alone() {
    let colors = palette();
    let data = picture(&colors);
    let plain = gpu!(render(&[layer(&data, None)]));
    // A grade that changes nothing: all sliders at 0, a LUT at intensity 0
    // (even with a cube attached), a LUT the sliders-only path doesn't see.
    let cube = Some(Arc::new(Cube::identity(2)));
    for g in [ColorGrade::default(), ColorGrade { lut: Some(LutUse { id: 1, intensity: 0.0 }), ..Default::default() }] {
        let out = render(&[layer(&data, Some(Grade { params: g, lut: cube.clone() }))]).unwrap();
        assert_eq!(out, plain, "{g:?} must render byte-identically to no grade");
    }
}

#[test]
fn the_grade_math_with_everything_at_zero_stays_within_a_level() {
    // Forces the whole graded path on with values too small to matter: this
    // is the round trip (linearise, adjust, re-encode, dither) at identity.
    let colors = palette();
    let data = picture(&colors);
    let g = ColorGrade { exposure: 1e-6, ..Default::default() };
    let out = gpu!(render(&[layer(&data, sliders(g))]));
    let worst = worst_error(&out, &colors, |c| c);
    assert!(worst <= 1, "identity grade drifted by {worst} levels");
}

#[test]
fn every_slider_matches_the_cpu_model() {
    let colors = palette();
    let data = picture(&colors);
    let grades = [
        ColorGrade { exposure: 1.0, ..Default::default() },
        ColorGrade { exposure: -1.5, ..Default::default() },
        ColorGrade { contrast: 0.6, ..Default::default() },
        ColorGrade { contrast: -0.5, ..Default::default() },
        ColorGrade { saturation: 0.7, ..Default::default() },
        ColorGrade { saturation: -1.0, ..Default::default() },
        ColorGrade { vibrance: 0.8, ..Default::default() },
        ColorGrade { temperature: 0.7, ..Default::default() },
        ColorGrade { temperature: -0.7, tint: 0.5, ..Default::default() },
        ColorGrade { highlights: -0.8, ..Default::default() },
        ColorGrade { shadows: 0.9, ..Default::default() },
        ColorGrade {
            exposure: 0.4,
            contrast: 0.2,
            saturation: 0.3,
            vibrance: 0.3,
            temperature: 0.2,
            tint: -0.2,
            highlights: -0.3,
            shadows: 0.3,
            lut: None,
            ..Default::default()
        },
    ];
    let (device, queue) = gpu!(headless_device());
    let mut comp = Compositor::new();
    for g in grades {
        comp.draw(&device, &queue, &[layer(&data, sliders(g))], N, N);
        let out = comp.read_output(&device, &queue).unwrap();
        let worst = worst_error(&out, &colors, |c| g.apply(c));
        assert!(worst <= 2, "{g:?}: GPU vs CPU worst {worst} levels");
        let plain = {
            comp.draw(&device, &queue, &[layer(&data, None)], N, N);
            comp.read_output(&device, &queue).unwrap()
        };
        assert_ne!(out, plain, "{g:?} should change the picture");
    }
}

#[test]
fn dither_keeps_a_stretched_gradient_smooth() {
    // A dark ramp stretched by +1 exposure and contrast: without noise the
    // output would step; with it each pixel stays within a level of the exact
    // value and neighbouring columns mix the two nearest levels.
    let ramp: Vec<u8> = (0..N * N).flat_map(|i| [(i % N) as u8 / 4; 3].into_iter().chain([255])).collect();
    let g = ColorGrade { exposure: 1.5, contrast: 0.5, ..Default::default() };
    let out = gpu!(render(&[layer(&ramp, sliders(g))]));
    let mut mixed_rows = 0;
    for x in 0..N {
        let want = g.apply([(x as u8 / 4) as f32 / 255.0; 3])[0] * 255.0;
        let col: Vec<i32> = (0..N).map(|y| at(&out, x, y)[0] as i32).collect();
        assert!(col.iter().all(|v| (*v as f32 - want).abs() <= 2.0), "column {x}");
        let (lo, hi) = (col.iter().min().unwrap(), col.iter().max().unwrap());
        mixed_rows += (hi > lo) as u32;
    }
    assert!(mixed_rows > N / 2, "dither should vary the levels inside a column ({mixed_rows})");
}

fn invert_cube() -> Cube {
    let mut c = Cube::identity(17);
    for v in &mut c.data {
        *v = v.map(|x| 1.0 - x);
    }
    c
}

#[test]
fn a_lut_is_sampled_in_gamma_space_and_mixed_by_its_intensity() {
    let colors = palette();
    let data = picture(&colors);
    let cube = Arc::new(invert_cube());
    let lut = |intensity| Grade {
        params: ColorGrade { lut: Some(LutUse { id: 1, intensity }), ..Default::default() },
        lut: Some(cube.clone()),
    };
    let (device, queue) = gpu!(headless_device());
    let mut comp = Compositor::new();
    for intensity in [1.0f32, 0.5, 0.25] {
        comp.draw(&device, &queue, &[layer(&data, Some(lut(intensity)))], N, N);
        let out = comp.read_output(&device, &queue).unwrap();
        // The 17-point inverting LUT is exact between its (linear) samples.
        let worst = worst_error(&out, &colors, |c| c.map(|v| v + (1.0 - 2.0 * v) * intensity));
        assert!(worst <= 2, "intensity {intensity}: worst {worst}");
    }
    // Identity cubes of any size leave the picture alone (half-texel mapping).
    for size in [2usize, 3, 33] {
        let g = Grade {
            params: ColorGrade { lut: Some(LutUse { id: 1, intensity: 1.0 }), ..Default::default() },
            lut: Some(Arc::new(Cube::identity(size))),
        };
        comp.draw(&device, &queue, &[layer(&data, Some(g))], N, N);
        let out = comp.read_output(&device, &queue).unwrap();
        assert!(worst_error(&out, &colors, |c| c) <= 2, "identity {size}");
    }
}

#[test]
fn swapping_a_lut_between_frames_takes_effect() {
    let colors = palette();
    let data = picture(&colors);
    let g = |cube: Cube| Grade {
        params: ColorGrade { lut: Some(LutUse { id: 1, intensity: 1.0 }), ..Default::default() },
        lut: Some(Arc::new(cube)),
    };
    let (device, queue) = gpu!(headless_device());
    let mut comp = Compositor::new();
    comp.draw(&device, &queue, &[layer(&data, Some(g(invert_cube())))], N, N);
    let inverted = comp.read_output(&device, &queue).unwrap();
    comp.draw(&device, &queue, &[layer(&data, Some(g(Cube::identity(5))))], N, N);
    let same = comp.read_output(&device, &queue).unwrap();
    comp.draw(&device, &queue, &[layer(&data, None)], N, N);
    let plain = comp.read_output(&device, &queue).unwrap();
    assert_ne!(inverted, same);
    assert!(worst_error(&same, &colors, |c| c) <= 2 && worst_error(&plain, &colors, |c| c) == 0);
}

#[test]
fn it_composes_with_crop_key_vignette_and_opacity() {
    let colors = palette();
    let data = picture(&colors);
    let g = ColorGrade { exposure: 0.8, saturation: -0.5, ..Default::default() };
    let (device, queue) = gpu!(headless_device());
    let mut comp = Compositor::new();
    // Crop: the cut half stays black, the rest is graded where it was.
    let crop = Crop { left: 0.5, ..Crop::NONE };
    comp.draw(&device, &queue, &[Layer { crop, ..layer(&data, sliders(g)) }], N, N);
    let out = comp.read_output(&device, &queue).unwrap();
    assert_eq!(at(&out, 20, 20), [0, 0, 0]);
    let want = g.apply(colors[8 + 90 / 16].map(|v| v as f32 / 255.0));
    let got = at(&out, 90, 20);
    for k in 0..3 {
        assert!((got[k] as i32 - (want[k] * 255.0).round() as i32).abs() <= 2);
    }
    // Opacity over black: the graded colour times the opacity.
    comp.draw(&device, &queue, &[Layer { opacity: 0.5, ..layer(&data, sliders(g)) }], N, N);
    let out = comp.read_output(&device, &queue).unwrap();
    let want = g.apply(colors[7 * 8 + 7].map(|v| v as f32 / 255.0));
    let got = at(&out, 7 * 16 + 8, 7 * 16 + 8);
    for k in 0..3 {
        assert!((got[k] as i32 - (want[k] * 127.5).round() as i32).abs() <= 2, "{got:?} vs {want:?}");
    }
    // Key: the key colour is removed from the *ungraded* picture (so the same
    // pixels are keyed with or without a grade), and what stays is graded.
    let key = ChromaKey { color: [0, 255, 0], tolerance: 0.1, softness: 0.05, spill: 0.0 };
    let swatch = (0..64).position(|i| colors[i] == [0, 255, 0]).expect("a green swatch");
    comp.draw(&device, &queue, &[Layer { key: Some(key), ..layer(&data, None) }], N, N);
    let plain_keyed = comp.read_output(&device, &queue).unwrap();
    comp.draw(&device, &queue, &[Layer { key: Some(key), ..layer(&data, sliders(g)) }], N, N);
    let keyed = comp.read_output(&device, &queue).unwrap();
    let (kx, ky) = ((swatch as u32 % 8) * 16 + 8, (swatch as u32 / 8) * 16 + 8);
    assert_eq!(at(&plain_keyed, kx, ky), [0, 0, 0]);
    assert_eq!(at(&keyed, kx, ky), [0, 0, 0], "keyed out, not graded back in");
    let other = 3 * 16 + 8;
    assert_ne!(at(&keyed, other, other), at(&plain_keyed, other, other));
    // Vignette: applied after the grade (the centre is untouched by it).
    let v = Vignette { amount: 1.0, softness: 0.5, ..Default::default() };
    comp.draw(&device, &queue, &[Layer { vignette: Some(v), ..layer(&data, sliders(g)) }], N, N);
    let out = comp.read_output(&device, &queue).unwrap();
    comp.draw(&device, &queue, &[layer(&data, sliders(g))], N, N);
    let graded = comp.read_output(&device, &queue).unwrap();
    let c = 4 * 16 + 8;
    assert_eq!(at(&out, c, c), at(&graded, c, c).map(|v| v), "centre is outside the falloff");
    assert!(at(&out, 1, 1).iter().sum::<u8>() < at(&graded, 1, 1).iter().sum::<u8>() / 2 + 3);
}

#[test]
fn a_transition_blends_the_already_graded_pictures() {
    use void_render::Mix;
    let a: Vec<[u8; 3]> = vec![[120, 90, 60]; 64];
    let b: Vec<[u8; 3]> = vec![[30, 60, 200]; 64];
    let (da, db) = (picture(&a), picture(&b));
    let g = ColorGrade { exposure: 1.0, saturation: 0.5, ..Default::default() };
    let half = Some((7, Mix { weight: 0.5, ..Mix::NONE }));
    let out = gpu!(render(&[
        Layer { slot: 1, mix: half, ..layer(&da, sliders(g)) },
        Layer { slot: 2, mix: half, ..layer(&db, None) },
    ]));
    let ga = g.apply([120.0 / 255.0, 90.0 / 255.0, 60.0 / 255.0]);
    let want = [0, 1, 2].map(|k| 0.5 * ga[k] * 255.0 + 0.5 * [30.0, 60.0, 200.0][k]);
    let got = at(&out, 64, 64);
    for k in 0..3 {
        assert!((got[k] as f32 - want[k]).abs() <= 2.5, "{got:?} vs {want:?}");
    }
}
