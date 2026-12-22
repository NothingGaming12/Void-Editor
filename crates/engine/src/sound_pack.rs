//! The sounds that come with the editor. Every one is synthesized here, by
//! this project's own code: no recordings, no samples, nothing to license
//! beyond the program itself, and both packages carry the pack because the
//! program does.
//!
//! [`install`] writes the pack as ordinary WAV files (48 kHz, 16 bit) into the
//! data folder the first time the Sounds tab needs it; the browser then scans
//! that folder like any other. A file that exists is left alone, so an update
//! never changes a sound that is there.

use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const RATE: f32 = 48_000.0;
/// Peak of every sound, about -3 dBFS.
const PEAK: f32 = 0.7;

/// One sound: `<category>/<name>.wav`.
pub struct PackSound {
    pub category: &'static str,
    pub name: &'static str,
    make: fn() -> Vec<f32>,
}

/// Where the pack lives: `<local data>/sounds/library`.
pub fn folder() -> Option<PathBuf> {
    Some(void_media::paths::local_data()?.join("sounds").join("library"))
}

/// Write the sounds missing from `dir`. A sound appears whole or not at all.
pub fn install(dir: &Path, cancel: &AtomicBool) -> std::io::Result<()> {
    for s in &PACK {
        if cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        let path = dir.join(s.category).join(format!("{}.wav", s.name));
        if path.is_file() {
            continue;
        }
        std::fs::create_dir_all(dir.join(s.category))?;
        void_core::file::write_atomic(&path, &wav(&s.render()))?;
    }
    Ok(())
}

impl PackSound {
    /// The finished samples: mono, clean ends, every sound equally loud at its peak.
    pub fn render(&self) -> Vec<f32> {
        let mut s = (self.make)();
        // No click at either end, no offset, one peak level.
        let mean = s.iter().sum::<f32>() / s.len().max(1) as f32;
        let n = s.len();
        let edge = (0.003 * RATE) as usize;
        for (i, v) in s.iter_mut().enumerate() {
            let e = ((i + 1).min(n - i) as f32 / edge as f32).min(1.0);
            *v = (*v - mean) * e;
        }
        let peak = s.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-6);
        s.iter_mut().for_each(|v| *v *= PEAK / peak);
        s
    }
}

fn wav(samples: &[f32]) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let rate = RATE as u32;
    let mut b = Vec::with_capacity(44 + data as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    b
}

// ------------------------------------------------------------------ the synth

/// `secs` of `f(t, x)`: t in seconds, x from 0 to 1.
fn gen_with(secs: f32, mut f: impl FnMut(f32, f32) -> f32) -> Vec<f32> {
    let n = (secs * RATE) as usize;
    (0..n).map(|i| f(i as f32 / RATE, i as f32 / n as f32)).collect()
}

/// White noise, the same for the same seed.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        // xorshift32
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

/// Wave shapes of an [`osc`].
#[derive(Clone, Copy)]
enum Wave {
    Sine,
    Tri,
    Square,
    Saw,
}

/// An oscillator whose frequency is `freq(t, x)` and level `amp(t, x)`.
fn osc(secs: f32, wave: Wave, freq: impl Fn(f32, f32) -> f32, amp: impl Fn(f32, f32) -> f32) -> Vec<f32> {
    let mut p = 0.0f32;
    gen_with(secs, |t, x| {
        p = (p + freq(t, x) / RATE).fract();
        let v = match wave {
            Wave::Sine => (p * TAU).sin(),
            Wave::Tri => 1.0 - 4.0 * (p - 0.5).abs(),
            Wave::Square => {
                if p < 0.5 {
                    0.6
                } else {
                    -0.6
                }
            }
            Wave::Saw => (p * 2.0 - 1.0) * 0.7,
        };
        v * amp(t, x)
    })
}

/// A state-variable filter with a moving cutoff `cut(x)`; `q` is the
/// resonance (0.7 none, 10 ringing). `band`: band-pass, else low-pass.
fn filter(s: &[f32], q: f32, band: bool, cut: impl Fn(f32) -> f32) -> Vec<f32> {
    let (mut ic1, mut ic2) = (0.0f32, 0.0f32);
    let n = s.len() as f32;
    s.iter()
        .enumerate()
        .map(|(i, v)| {
            let g = (std::f32::consts::PI * cut(i as f32 / n).clamp(20.0, 18_000.0) / RATE).tan();
            let k = 1.0 / q;
            let a1 = 1.0 / (1.0 + g * (g + k));
            let v3 = v - ic2;
            let v1 = a1 * ic1 + g * a1 * v3;
            let v2 = ic2 + g * a1 * ic1 + g * g * a1 * v3;
            ic1 = 2.0 * v1 - ic1;
            ic2 = 2.0 * v2 - ic2;
            if band { v1 * k } else { v2 }
        })
        .collect()
}

/// Filtered noise: the cutoff runs through `cut(x)`, the level through `amp(x)`.
fn air(secs: f32, seed: u32, q: f32, cut: impl Fn(f32) -> f32, amp: impl Fn(f32) -> f32) -> Vec<f32> {
    let mut n = Noise(seed.wrapping_mul(2_654_435_761) | 1);
    let raw = gen_with(secs, |_, _| n.next());
    let len = raw.len() as f32;
    filter(&raw, q, true, cut).into_iter().enumerate().map(|(i, v)| v * amp(i as f32 / len)).collect()
}

/// From `a` to `b` in equal ratios.
fn sweep(a: f32, b: f32, x: f32) -> f32 {
    a * (b / a).powf(x)
}

/// An even rise to a peak at `at` and fall after it.
fn hump(x: f32, at: f32) -> f32 {
    let v = if x < at { x / at } else { (1.0 - x) / (1.0 - at) };
    v * v * (3.0 - 2.0 * v)
}

/// Exponential decay: 1 at the start, 5 % after `secs`.
fn decay(t: f32, secs: f32) -> f32 {
    (-3.0 * t / secs).exp()
}

/// Add `b`, scaled by `level`, `at` seconds into `a`.
fn mix(mut a: Vec<f32>, b: &[f32], at: f32, level: f32) -> Vec<f32> {
    let o = (at * RATE) as usize;
    if a.len() < o + b.len() {
        a.resize(o + b.len(), 0.0);
    }
    for (d, s) in a[o..].iter_mut().zip(b) {
        *d += s * level;
    }
    a
}

/// A small room: four combs and two all-passes (Schroeder), `tail` seconds longer.
fn room(dry: Vec<f32>, tail: f32, wet: f32) -> Vec<f32> {
    let n = dry.len() + (tail * RATE) as usize;
    let mut out = vec![0.0f32; n];
    for d in [1687usize, 1601, 2053, 2251] {
        let gain = 10f32.powf(-3.0 * d as f32 / RATE / tail.max(0.05));
        let mut line = vec![0.0f32; d];
        let mut low = 0.0f32;
        for (i, o) in out.iter_mut().enumerate() {
            let y = line[i % d];
            low = low * 0.3 + y * 0.7; // walls take the highs first
            line[i % d] = dry.get(i).copied().unwrap_or(0.0) + low * gain;
            *o += y * 0.25;
        }
    }
    for d in [241usize, 83] {
        let mut line = vec![0.0f32; d];
        for (i, o) in out.iter_mut().enumerate() {
            let z = line[i % d];
            let v = *o + z * 0.7;
            line[i % d] = v;
            *o = z - v * 0.7;
        }
    }
    let len = n as f32;
    for (i, o) in out.iter_mut().enumerate() {
        let fade = ((len - i as f32) / (0.2 * len)).min(1.0);
        *o = dry.get(i).copied().unwrap_or(0.0) + *o * wet * fade;
    }
    out
}

/// Soft clipping: louder and rougher with `drive`.
fn drive(s: Vec<f32>, drive: f32) -> Vec<f32> {
    s.into_iter().map(|v| (v * drive).tanh()).collect()
}

/// Notes one after another: (frequency, start, length).
fn notes(list: &[(f32, f32, f32)], wave: Wave) -> Vec<f32> {
    list.iter().fold(vec![], |a, &(f, at, len)| {
        let n = osc(len, wave, |_, _| f, |t, _| (t / 0.004).min(1.0) * decay(t, len));
        mix(a, &n, at, 0.5)
    })
}

/// A struck bell: partials that die away at their own pace.
fn bell(f: f32, secs: f32) -> Vec<f32> {
    [(1.0, 1.0, 1.0), (2.0, 0.6, 0.7), (2.76, 0.4, 0.5), (5.4, 0.25, 0.25), (8.9, 0.12, 0.12)].iter().fold(
        vec![],
        |a, &(ratio, level, long)| {
            let p = osc(secs, Wave::Sine, |_, _| f * ratio, |t, _| (t / 0.002).min(1.0) * decay(t, secs * long));
            mix(a, &p, 0.0, level)
        },
    )
}

/// A drop in pitch with a body: the base of the impacts.
fn thump(from: f32, to: f32, secs: f32) -> Vec<f32> {
    osc(secs, Wave::Sine, |t, _| to + (from - to) * decay(t, 0.12), |t, _| decay(t, secs * 0.8))
}

/// A burst of noise that is gone after `secs`.
fn crack(secs: f32, seed: u32, cut: f32) -> Vec<f32> {
    air(secs, seed, 0.8, |_| cut, |x| (1.0 - x).powi(4))
}

fn whoosh(secs: f32, seed: u32, lo: f32, hi: f32, at: f32) -> Vec<f32> {
    air(secs, seed, 1.6, |x| sweep(lo, hi, hump(x, at)), |x| hump(x, at).powf(1.4))
}

/// Short bursts of tones and noise, switching every few milliseconds.
fn digital(secs: f32, seed: u32, step: f32, tones: bool) -> Vec<f32> {
    let mut n = Noise(seed.wrapping_mul(747_796_405) | 1);
    let (mut until, mut f, mut level, mut p, mut noisy) = (0.0, 440.0, 0.0f32, 0.0f32, false);
    gen_with(secs, |t, x| {
        if t >= until {
            until = t + step * (0.4 + 0.6 * n.next().abs());
            f = sweep(120.0, 5000.0, n.next().abs());
            level = if n.next() > -0.3 { 0.5 + 0.5 * n.next().abs() } else { 0.0 };
            noisy = !tones || n.next() > 0.4;
        }
        p = (p + f / RATE).fract();
        let v = if noisy { n.next() * 0.7 } else { if p < 0.5 { 0.6 } else { -0.6 } };
        v * level * (1.0 - x * 0.4)
    })
}

macro_rules! pack {
    ($($category:literal { $($name:literal => $make:expr;)* })*) => {
        /// Every sound, by category.
        pub static PACK: [PackSound; [$($($name),*),*].len()] =
            [$($(PackSound { category: $category, name: $name, make: || $make }),*),*];
    };
}

pack! {
    "Ambience" {
        "Room tone" => air(4.0, 90, 0.6, |_| 300.0, |x| hump(x, 0.5).sqrt());
        "Wind" => {
            let a = air(4.0, 91, 2.5, |x| 500.0 + 250.0 * (x * 9.0).sin(), |x| hump(x, 0.5).sqrt() * (0.7 + 0.3 * (x * 14.0).sin()));
            mix(a, &air(4.0, 92, 0.7, |_| 200.0, |x| hump(x, 0.5)), 0.0, 0.8)
        };
        "Static" => air(2.0, 93, 0.5, |_| 6000.0, |_| 1.0);
    }
    "Cartoon" {
        "Boing" => osc(0.7, Wave::Tri, |t, _| 180.0 + 90.0 * (t * 70.0).sin() * decay(t, 0.6), |t, _| decay(t, 0.6));
        "Slide up" => osc(0.6, Wave::Sine, |_, x| sweep(300.0, 1500.0, x), |_, x| hump(x, 0.3).sqrt());
        "Slide down" => osc(0.7, Wave::Sine, |_, x| sweep(1400.0, 220.0, x), |_, x| hump(x, 0.2).sqrt());
        "Squeak" => osc(0.22, Wave::Tri, |_, x| 900.0 + 900.0 * hump(x, 0.6), |_, x| hump(x, 0.4));
        "Wobble" => osc(0.9, Wave::Sine, |t, _| 260.0 + 80.0 * (t * 45.0).sin(), |_, x| hump(x, 0.1).sqrt() * (1.0 - x * 0.5));
        "Sad trombone" => {
            let n = |f: f32, len: f32, bend: f32| filter(
                &osc(len, Wave::Saw, |t, x| f * (1.0 - bend * x) * (1.0 + 0.012 * (t * 35.0).sin()), |_, x| hump(x, 0.15).sqrt()),
                1.2, false, |x| 500.0 + 1500.0 * hump(x, 0.3));
            let a = mix(vec![], &n(233.0, 0.38, 0.02), 0.0, 1.0);
            let a = mix(a, &n(220.0, 0.38, 0.02), 0.4, 1.0);
            let a = mix(a, &n(208.0, 0.38, 0.02), 0.8, 1.0);
            mix(a, &n(196.0, 1.1, 0.1), 1.2, 1.0)
        };
        "Drum roll" => (0..42).fold(vec![], |a, i| {
            let level = 0.45 + 0.55 * i as f32 / 42.0;
            mix(mix(a, &crack(0.07, 200 + i, 2500.0), i as f32 * 0.042, level), &thump(220.0, 170.0, 0.06), i as f32 * 0.042, level * 0.5)
        });
        "Rimshot" => {
            let a = mix(crack(0.12, 71, 3000.0), &thump(260.0, 190.0, 0.12), 0.0, 0.7);
            let a = mix(a, &mix(crack(0.12, 72, 2600.0), &thump(230.0, 160.0, 0.14), 0.0, 0.7), 0.16, 1.0);
            mix(a, &air(0.9, 73, 0.6, |_| 8500.0, |x| (1.0 - x).powi(3)), 0.36, 0.9)
        };
    }
    "Clicks and pops" {
        "Click" => crack(0.03, 1, 3200.0);
        "Click soft" => mix(crack(0.04, 2, 1300.0), &thump(500.0, 260.0, 0.04), 0.0, 0.5);
        "Key press" => mix(mix(crack(0.03, 3, 2400.0), &thump(320.0, 180.0, 0.05), 0.0, 0.4), &crack(0.03, 4, 3400.0), 0.07, 0.5);
        "Typing" => (0..9).fold(vec![], |a, i| {
            let at = i as f32 * 0.13 + 0.03 * ((i * 7) % 5) as f32 / 5.0;
            mix(a, &mix(crack(0.03, 20 + i, 2200.0 + 200.0 * (i % 4) as f32), &thump(320.0, 180.0, 0.05), 0.0, 0.4), at, 0.7 + 0.1 * (i % 3) as f32)
        });
        "Pop" => osc(0.09, Wave::Sine, |_, x| sweep(300.0, 900.0, x), |_, x| (1.0 - x).powi(2));
        "Pop low" => osc(0.12, Wave::Sine, |_, x| sweep(160.0, 420.0, x), |_, x| (1.0 - x).powi(2));
        "Bubble" => osc(0.16, Wave::Sine, |_, x| sweep(420.0, 1600.0, x * x), |_, x| hump(x, 0.25));
        "Tick" => osc(0.03, Wave::Sine, |_, _| 2400.0, |_, x| (1.0 - x).powi(3));
        "Switch" => mix(crack(0.025, 8, 1800.0), &crack(0.03, 9, 4200.0), 0.045, 0.9);
        "Camera shutter" => {
            let a = mix(crack(0.05, 10, 2800.0), &air(0.09, 11, 1.0, |_| 1400.0, |x| hump(x, 0.5)), 0.03, 0.6);
            mix(a, &crack(0.06, 12, 2200.0), 0.12, 0.9)
        };
    }
    "Game" {
        "Coin" => notes(&[(988.0, 0.0, 0.08), (1319.0, 0.08, 0.45)], Wave::Square);
        "Jump" => osc(0.24, Wave::Square, |_, x| sweep(220.0, 760.0, x), |_, x| 1.0 - x);
        "Laser" => osc(0.28, Wave::Saw, |_, x| sweep(2600.0, 180.0, x.sqrt()), |_, x| 1.0 - x);
        "Hit" => mix(osc(0.18, Wave::Square, |_, x| sweep(420.0, 70.0, x), |_, x| 1.0 - x), &crack(0.12, 31, 1800.0), 0.0, 0.9);
        "Explosion 8-bit" => filter(&digital(0.9, 32, 0.0004, false), 0.8, false, |x| sweep(5000.0, 160.0, x)).into_iter().enumerate()
            .map(|(i, v)| v * decay(i as f32 / RATE, 0.8)).collect();
        "Power up" => notes(&[(392.0, 0.0, 0.1), (523.0, 0.08, 0.1), (659.0, 0.16, 0.1), (784.0, 0.24, 0.1), (1047.0, 0.32, 0.4)], Wave::Square);
        "Level complete" => notes(&[(523.0, 0.0, 0.14), (523.0, 0.13, 0.14), (523.0, 0.26, 0.14), (698.0, 0.39, 0.3), (880.0, 0.62, 0.8), (1047.0, 0.62, 0.8)], Wave::Tri);
        "Game over" => notes(&[(523.0, 0.0, 0.25), (494.0, 0.22, 0.25), (466.0, 0.44, 0.25), (440.0, 0.66, 0.9), (220.0, 0.66, 0.9)], Wave::Square);
        "Menu move" => notes(&[(660.0, 0.0, 0.07)], Wave::Square);
        "Menu select" => notes(&[(660.0, 0.0, 0.07), (990.0, 0.06, 0.15)], Wave::Square);
    }
    "Glitch" {
        "Glitch short" => digital(0.25, 41, 0.03, true);
        "Glitch long" => digital(0.9, 42, 0.05, true);
        "Data burst" => digital(0.6, 43, 0.012, true);
        "Signal lost" => mix(digital(0.35, 44, 0.03, false), &osc(0.8, Wave::Sine, |_, _| 1000.0, |_, x| (1.0 - x).sqrt()), 0.35, 0.5);
        "Tape stop" => filter(&osc(1.0, Wave::Saw, |_, x| 330.0 * (1.0 - x).powi(2) + 12.0, |_, x| (1.0 - x).sqrt()), 0.9, false, |x| sweep(5000.0, 300.0, x));
        "Stutter" => (0..8).fold(vec![], |a, i| mix(a, &osc(0.05, Wave::Square, |_, _| 330.0, |_, x| 1.0 - x), i as f32 * 0.075, 1.0));
    }
    "Impacts" {
        "Boom" => room(drive(mix(thump(150.0, 42.0, 1.1), &crack(0.15, 51, 700.0), 0.0, 0.5), 1.6), 1.2, 0.5);
        "Boom deep" => room(drive(mix(thump(95.0, 30.0, 1.6), &air(0.8, 52, 0.7, |x| sweep(400.0, 80.0, x), |x| (1.0 - x).powi(2)), 0.0, 0.8), 1.8), 1.8, 0.6);
        "Hit cinematic" => {
            let a = mix(drive(thump(180.0, 38.0, 1.3), 1.8), &crack(0.25, 53, 1500.0), 0.0, 0.9);
            room(mix(a, &air(1.2, 54, 0.7, |x| sweep(3500.0, 300.0, x), |x| (1.0 - x).powi(3)), 0.0, 0.6), 2.0, 0.8)
        };
        "Punch" => drive(mix(thump(240.0, 60.0, 0.22), &crack(0.09, 55, 1100.0), 0.0, 1.1), 2.0);
        "Thud" => mix(thump(120.0, 55.0, 0.3), &crack(0.06, 56, 420.0), 0.0, 0.7);
        "Slam" => room(drive(mix(thump(170.0, 70.0, 0.35), &crack(0.2, 57, 900.0), 0.0, 1.2), 1.8), 0.7, 0.6);
        "Metal hit" => room(mix(mix(bell(410.0, 0.9), &bell(587.0, 0.7), 0.0, 0.7), &crack(0.05, 58, 4000.0), 0.0, 1.2), 0.8, 0.4);
        "Snap" => room(crack(0.07, 59, 2100.0), 0.25, 0.5);
    }
    "Notifications" {
        "Ding" => bell(1175.0, 1.2);
        "Bell" => room(bell(660.0, 1.8), 0.8, 0.3);
        "Chime" => mix(mix(bell(1047.0, 1.2), &bell(1319.0, 1.2), 0.12, 0.9), &bell(1568.0, 1.4), 0.24, 0.9);
        "Message" => notes(&[(880.0, 0.0, 0.12), (1175.0, 0.09, 0.3)], Wave::Sine);
        "Success" => notes(&[(523.0, 0.0, 0.2), (659.0, 0.1, 0.2), (784.0, 0.2, 0.6)], Wave::Tri);
        "Error" => notes(&[(311.0, 0.0, 0.18), (233.0, 0.16, 0.4)], Wave::Square);
        "Wrong answer" => mix(osc(0.6, Wave::Saw, |_, _| 116.0, |_, x| hump(x, 0.05).sqrt()), &osc(0.6, Wave::Saw, |_, _| 123.0, |_, x| hump(x, 0.05).sqrt()), 0.0, 1.0);
        "Alarm" => (0..3).fold(vec![], |a, i| mix(a, &notes(&[(960.0, 0.0, 0.3), (770.0, 0.2, 0.3)], Wave::Square), i as f32 * 0.42, 1.0));
    }
    "Risers" {
        "Riser short" => air(1.2, 61, 2.0, |x| sweep(300.0, 7000.0, x), |x| x.powi(2));
        "Riser long" => mix(air(3.0, 62, 2.0, |x| sweep(200.0, 8000.0, x), |x| x.powi(2)), &osc(3.0, Wave::Saw, |_, x| sweep(80.0, 640.0, x), |_, x| x.powi(2)), 0.0, 0.25);
        "Riser tone" => osc(2.0, Wave::Tri, |t, x| sweep(160.0, 1280.0, x) * (1.0 + 0.01 * (t * 40.0).sin()), |_, x| x.powf(1.5));
        "Reverse cymbal" => air(1.6, 63, 0.6, |_| 8000.0, |x| x.powi(4));
        "Downlifter" => air(2.0, 64, 2.0, |x| sweep(7000.0, 180.0, x), |x| (1.0 - x).powf(1.5));
        "Heartbeat" => (0..3).fold(vec![], |a, i| {
            let beat = mix(thump(95.0, 45.0, 0.22), &thump(80.0, 40.0, 0.2), 0.24, 0.7);
            mix(a, &beat, i as f32 * 0.85, 1.0)
        });
    }
    "Whooshes" {
        "Whoosh" => whoosh(0.55, 81, 300.0, 2600.0, 0.55);
        "Whoosh fast" => whoosh(0.28, 82, 500.0, 4200.0, 0.55);
        "Whoosh slow" => whoosh(1.2, 83, 180.0, 1500.0, 0.6);
        "Whoosh deep" => whoosh(0.8, 84, 90.0, 700.0, 0.55);
        "Whoosh airy" => whoosh(0.7, 85, 1500.0, 8000.0, 0.5);
        "Swish" => whoosh(0.18, 86, 1200.0, 6000.0, 0.5);
        "Swipe" => air(0.22, 87, 2.2, |x| sweep(900.0, 5500.0, x), |x| hump(x, 0.65));
        "Page turn" => mix(air(0.3, 88, 0.9, |x| 2500.0 + 2500.0 * x, |x| hump(x, 0.6)), &air(0.12, 89, 0.9, |_| 3500.0, |x| (1.0 - x).powi(2)), 0.26, 0.7);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pack_is_sound() {
        assert!((40..=80).contains(&PACK.len()), "{}", PACK.len());
        let mut seen = std::collections::BTreeSet::new();
        let mut bytes = 0;
        for s in &PACK {
            assert!(seen.insert((s.category, s.name.to_lowercase())), "{} twice", s.name);
            let r = s.render();
            assert!(r.iter().all(|v| v.is_finite()), "{}", s.name);
            let peak = r.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            assert!((peak - PEAK).abs() < 1e-3, "{}: peak {peak}", s.name);
            assert!(r[0].abs() < 0.02 && r[r.len() - 1].abs() < 0.02, "{} clicks at an end", s.name);
            // Not silence with one spike in it.
            let rms = (r.iter().map(|v| v * v).sum::<f32>() / r.len() as f32).sqrt();
            assert!(rms > 0.02, "{}: rms {rms}", s.name);
            assert!(r.len() as f32 / RATE <= 5.0, "{} is too long", s.name);
            assert_eq!(r, s.render(), "{} differs between runs", s.name);
            bytes += 44 + r.len() * 2;
        }
        assert!(bytes < 15_000_000, "{bytes}");
    }

    #[test]
    fn installing_fills_gaps_and_keeps_files() {
        let dir = std::env::temp_dir().join(format!("void-pack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let go = AtomicBool::new(false);
        install(&dir, &go).unwrap();
        let coin = dir.join("Game/Coin.wav");
        std::fs::write(&coin, "kept").unwrap();
        std::fs::remove_file(dir.join("Glitch/Stutter.wav")).unwrap();
        install(&dir, &go).unwrap();
        assert_eq!(std::fs::read(&coin).unwrap(), b"kept");
        assert_eq!(crate::sounds::walk(&dir, &go).len(), PACK.len());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
