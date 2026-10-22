//! Image operations behind the text style: outline distance, blur, boxes.
//! All masks are `w × h` coverage values in 0…1.

const FAR: f32 = 1e20;

/// Squared distance from every pixel to the nearest pixel where `inked` is
/// true (exact Euclidean, Felzenszwalb & Huttenlocher; O(pixels)).
pub fn distance_squared(inked: &[bool], w: usize, h: usize) -> Vec<f32> {
    let mut d: Vec<f32> = inked.iter().map(|&i| if i { 0.0 } else { FAR }).collect();
    let n = w.max(h);
    let (mut f, mut out) = (vec![0.0f32; n], vec![0.0f32; n]);
    let (mut v, mut z) = (vec![0usize; n], vec![0.0f32; n + 1]);
    for x in 0..w {
        for y in 0..h {
            f[y] = d[y * w + x];
        }
        transform_1d(&f[..h], &mut out[..h], &mut v, &mut z);
        for y in 0..h {
            d[y * w + x] = out[y];
        }
    }
    for y in 0..h {
        f[..w].copy_from_slice(&d[y * w..(y + 1) * w]);
        transform_1d(&f[..w], &mut out[..w], &mut v, &mut z);
        d[y * w..(y + 1) * w].copy_from_slice(&out[..w]);
    }
    d
}

fn transform_1d(f: &[f32], d: &mut [f32], v: &mut [usize], z: &mut [f32]) {
    let n = f.len();
    let mut k = 0usize;
    v[0] = 0;
    z[0] = -FAR;
    z[1] = FAR;
    for q in 1..n {
        let mut s;
        loop {
            let p = v[k];
            s = ((f[q] + (q * q) as f32) - (f[p] + (p * p) as f32)) / (2.0 * (q as f32 - p as f32));
            if s <= z[k] && k > 0 {
                k -= 1;
            } else {
                break;
            }
        }
        if s <= z[k] {
            // k == 0: the new parabola replaces the first.
            v[0] = q;
            z[0] = -FAR;
            z[1] = FAR;
            continue;
        }
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = FAR;
    }
    k = 0;
    for (q, out) in d.iter_mut().enumerate() {
        while z[k + 1] < q as f32 {
            k += 1;
        }
        let p = v[k];
        let diff = q as f32 - p as f32;
        *out = diff * diff + f[p];
    }
}

/// An outline `radius` pixels wide around the inked (≥ 50 % covered) pixels
/// of `fill`: its edge lies `radius` pixels outside the fill's edge (a pixel
/// centre `radius` from an inked one is fully covered), one pixel of anti-aliasing.
pub fn outline(fill: &[f32], w: usize, h: usize, radius: f32) -> Vec<f32> {
    let inked: Vec<bool> = fill.iter().map(|&a| a >= 0.5).collect();
    distance_squared(&inked, w, h).into_iter().map(|d2| (radius + 1.0 - d2.sqrt()).clamp(0.0, 1.0)).collect()
}

/// Three box-blur passes of `radius` pixels each (a close match to a
/// Gaussian), in place.
pub fn blur(mask: &mut [f32], w: usize, h: usize, radius: usize) {
    if radius == 0 {
        return;
    }
    let mut tmp = vec![0.0f32; mask.len()];
    for _ in 0..3 {
        box_pass(mask, &mut tmp, w, h, radius, true);
        box_pass(&tmp, mask, w, h, radius, false);
    }
}

/// One moving-average pass along rows (`horizontal`) or columns.
fn box_pass(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize, horizontal: bool) {
    let (len, lines, step, line_step) = if horizontal { (w, h, 1, w) } else { (h, w, w, 1) };
    let norm = 1.0 / (2 * r + 1) as f32;
    for l in 0..lines {
        let base = l * line_step;
        let at = |i: isize| -> f32 { if i < 0 || i >= len as isize { 0.0 } else { src[base + i as usize * step] } };
        let mut sum: f32 = (-(r as isize)..=r as isize).map(at).sum();
        for i in 0..len as isize {
            dst[base + i as usize * step] = sum * norm;
            sum += at(i + r as isize + 1) - at(i - r as isize);
        }
    }
}

/// Coverage of a rounded rectangle `[x0, x1) × [y0, y1)` with corner `radius`
/// (anti-aliased).
pub fn rounded_rect(w: usize, h: usize, rect: [f32; 4], radius: f32) -> Vec<f32> {
    let [x0, y0, x1, y1] = rect;
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let (hx, hy) = ((x1 - x0) / 2.0, (y1 - y0) / 2.0);
    let r = radius.clamp(0.0, hx.min(hy));
    let mut out = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let (qx, qy) = (px.abs() - (hx - r), py.abs() - (hy - r));
            let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
            let sdf = outside + qx.max(qy).min(0.0) - r;
            out[y * w + x] = (0.5 - sdf).clamp(0.0, 1.0);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_is_euclidean() {
        let (w, h) = (9, 7);
        let mut inked = vec![false; w * h];
        inked[3 * w + 4] = true;
        let d = distance_squared(&inked, w, h);
        for y in 0..h {
            for x in 0..w {
                let want = ((x as i32 - 4).pow(2) + (y as i32 - 3).pow(2)) as f32;
                assert_eq!(d[y * w + x], want, "({x},{y})");
            }
        }
    }

    #[test]
    fn outline_grows_a_dot_into_a_disc() {
        let (w, h) = (21, 21);
        let mut fill = vec![0.0; w * h];
        fill[10 * w + 10] = 1.0;
        let o = outline(&fill, w, h, 5.0);
        assert_eq!(o[10 * w + 10], 1.0);
        assert_eq!(o[10 * w + 15], 1.0, "5 px away is inside");
        assert_eq!(o[10 * w + 16], 0.0, "6 px away is outside");
        assert!(o[10 * w + 5] > 0.99 && o[5 * w + 10] > 0.99);
        let diag = o[13 * w + 13]; // distance 4.24
        assert_eq!(diag, 1.0);
    }

    #[test]
    fn blur_keeps_total_coverage() {
        let (w, h) = (41, 41);
        let mut m = vec![0.0; w * h];
        m[20 * w + 20] = 1.0;
        blur(&mut m, w, h, 3);
        let sum: f32 = m.iter().sum();
        assert!((sum - 1.0).abs() < 1e-3, "{sum}");
        assert!(m[20 * w + 20] < 0.1 && m[20 * w + 20] > m[20 * w + 24]);
        assert_eq!(m[20 * w], 0.0, "reaches 3 × radius, no further");
    }

    #[test]
    fn rounded_rect_corners_are_cut() {
        let m = rounded_rect(40, 20, [2.0, 2.0, 38.0, 18.0], 6.0);
        assert_eq!(m[10 * 40 + 20], 1.0);
        assert_eq!(m[2 * 40 + 2], 0.0, "corner pixel is outside the arc");
        assert_eq!(m[2 * 40 + 20], 1.0, "straight edge is inside");
        assert_eq!(m[0], 0.0);
    }
}
