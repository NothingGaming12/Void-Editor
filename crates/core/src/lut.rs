//! 3D LUTs in the Adobe/Resolve `.cube` text format.
//!
//! [`parse_cube`] reads a file into a [`Cube`] (red index varies fastest, as
//! in the format). [`load_cached`] keeps parsed cubes by path for the preview
//! and export, which ask for one every frame: use [`forget`] after a file was
//! replaced or relinked.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// Largest edge length accepted (a 129³ cube is 17 MB on the GPU).
pub const MAX_SIZE: usize = 129;

/// A parsed 3D LUT.
#[derive(Clone, Debug, PartialEq)]
pub struct Cube {
    pub title: String,
    /// Samples per edge (`LUT_3D_SIZE`, 2 … [`MAX_SIZE`]).
    pub size: usize,
    /// `size³` colours, red fastest, then green, then blue.
    pub data: Vec<[f32; 3]>,
    /// Input range mapped to 0…1 (`DOMAIN_MIN` / `DOMAIN_MAX`).
    pub domain_min: [f32; 3],
    pub domain_max: [f32; 3],
}

impl Cube {
    /// The output for an input colour (trilinear), the CPU twin of the GPU
    /// sampling (tests, checks).
    pub fn sample(&self, rgb: [f32; 3]) -> [f32; 3] {
        let n = self.size;
        let mut f = [0.0f32; 3];
        for i in 0..3 {
            let span = (self.domain_max[i] - self.domain_min[i]).max(1e-6);
            f[i] = ((rgb[i] - self.domain_min[i]) / span).clamp(0.0, 1.0) * (n - 1) as f32;
        }
        let lo = f.map(|v| (v.floor() as usize).min(n - 1));
        let hi = lo.map(|v| (v + 1).min(n - 1));
        let t = [f[0] - lo[0] as f32, f[1] - lo[1] as f32, f[2] - lo[2] as f32];
        let at = |r: usize, g: usize, b: usize| self.data[r + n * (g + n * b)];
        let mut out = [0.0f32; 3];
        for (corner, weight) in (0..8).map(|k| {
            let (dr, dg, db) = (k & 1, (k >> 1) & 1, (k >> 2) & 1);
            let w = [
                if dr == 1 { t[0] } else { 1.0 - t[0] },
                if dg == 1 { t[1] } else { 1.0 - t[1] },
                if db == 1 { t[2] } else { 1.0 - t[2] },
            ];
            let pick = |d: usize, i: usize| if d == 1 { hi[i] } else { lo[i] };
            (at(pick(dr, 0), pick(dg, 1), pick(db, 2)), w[0] * w[1] * w[2])
        }) {
            for i in 0..3 {
                out[i] += corner[i] * weight;
            }
        }
        out
    }

    /// A cube that maps every colour to itself (tests).
    pub fn identity(size: usize) -> Cube {
        let n = size.max(2);
        let s = (n - 1) as f32;
        let mut data = Vec::with_capacity(n * n * n);
        for b in 0..n {
            for g in 0..n {
                for r in 0..n {
                    data.push([r as f32 / s, g as f32 / s, b as f32 / s]);
                }
            }
        }
        Cube { title: String::new(), size: n, data, domain_min: [0.0; 3], domain_max: [1.0; 3] }
    }
}

/// Parse the text of a `.cube` file.
pub fn parse_cube(text: &str) -> Result<Cube, String> {
    let mut title = String::new();
    let mut size = None;
    let mut domain_min = [0.0; 3];
    let mut domain_max = [1.0; 3];
    let mut data: Vec<[f32; 3]> = vec![];
    let triple = |rest: &str, what: &str| -> Result<[f32; 3], String> {
        let v: Vec<f32> = rest
            .split_whitespace()
            .map(|x| x.parse::<f32>().map_err(|_| format!("bad {what}")))
            .collect::<Result<_, _>>()?;
        <[f32; 3]>::try_from(v).map_err(|_| format!("{what} needs three numbers"))
    };
    for (n, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let first = line.split_whitespace().next().unwrap_or("");
        let rest = line[first.len()..].trim();
        match first {
            "TITLE" => title = rest.trim_matches('"').to_string(),
            "LUT_3D_SIZE" => {
                let s: usize = rest.parse().map_err(|_| format!("line {}: bad LUT_3D_SIZE", n + 1))?;
                if !(2..=MAX_SIZE).contains(&s) {
                    return Err(format!("LUT_3D_SIZE {s} is outside 2 to {MAX_SIZE}"));
                }
                size = Some(s);
            }
            "LUT_1D_SIZE" => return Err("this is a 1D LUT; only 3D LUTs are supported".into()),
            "DOMAIN_MIN" => domain_min = triple(rest, "DOMAIN_MIN").map_err(|e| format!("line {}: {e}", n + 1))?,
            "DOMAIN_MAX" => domain_max = triple(rest, "DOMAIN_MAX").map_err(|e| format!("line {}: {e}", n + 1))?,
            k if k.starts_with("LUT_") || k.starts_with("DOMAIN_") => {} // unknown keyword: ignore
            _ => {
                let v = triple(line, "colour").map_err(|e| format!("line {}: {e}", n + 1))?;
                if v.iter().any(|x| !x.is_finite()) {
                    return Err(format!("line {}: not a number", n + 1));
                }
                data.push(v);
            }
        }
    }
    let size = size.ok_or("missing LUT_3D_SIZE")?;
    if data.len() != size * size * size {
        return Err(format!("expected {} colours for size {size}, found {}", size * size * size, data.len()));
    }
    if (0..3).any(|i| domain_max[i] <= domain_min[i]) {
        return Err("DOMAIN_MAX must be above DOMAIN_MIN".into());
    }
    Ok(Cube { title, size, data, domain_min, domain_max })
}

type Cache = Mutex<HashMap<PathBuf, Option<Arc<Cube>>>>;

fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Read and parse `path`, once: later calls return the same `Arc` (a missing
/// or bad file is remembered too, so a frame loop doesn't retry the disk).
pub fn load_cached(path: &Path) -> Option<Arc<Cube>> {
    let mut map = cache().lock().unwrap_or_else(|e| e.into_inner());
    map.entry(path.to_path_buf())
        .or_insert_with(|| {
            match std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|t| parse_cube(&t)) {
                Ok(c) => Some(Arc::new(c)),
                Err(_) => None,
            }
        })
        .clone()
}

/// Forget what is cached for `path` (the file changed or was relinked).
pub fn forget(path: &Path) {
    cache().lock().unwrap_or_else(|e| e.into_inner()).remove(path);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube_text(n: usize, f: impl Fn([f32; 3]) -> [f32; 3]) -> String {
        let mut s = format!("# made by a test\nTITLE \"t\"\nLUT_3D_SIZE {n}\n");
        for b in 0..n {
            for g in 0..n {
                for r in 0..n {
                    let o = f([r as f32, g as f32, b as f32].map(|v| v / (n - 1) as f32));
                    s += &format!("{} {} {}\n", o[0], o[1], o[2]);
                }
            }
        }
        s
    }

    #[test]
    fn parses_and_samples_an_identity_cube() {
        let c = parse_cube(&cube_text(5, |c| c)).unwrap();
        assert_eq!((c.size, c.title.as_str(), c.data.len()), (5, "t", 125));
        for v in [[0.0; 3], [0.3, 0.6, 0.9], [1.0, 0.2, 0.7]] {
            let o = c.sample(v);
            for i in 0..3 {
                assert!((o[i] - v[i]).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn red_varies_fastest() {
        // Swap red and blue: the file order matters.
        let c = parse_cube(&cube_text(3, |c| [c[2], c[1], c[0]])).unwrap();
        let o = c.sample([1.0, 0.0, 0.0]);
        assert!((o[2] - 1.0).abs() < 1e-5 && o[0].abs() < 1e-5);
    }

    #[test]
    fn rejects_bad_files() {
        assert!(parse_cube("LUT_1D_SIZE 4\n0 0 0\n").unwrap_err().contains("1D"));
        assert!(parse_cube("0 0 0\n").unwrap_err().contains("LUT_3D_SIZE"));
        assert!(parse_cube("LUT_3D_SIZE 2\n0 0 0\n").unwrap_err().contains("expected 8"));
        assert!(parse_cube("LUT_3D_SIZE 1\n").is_err());
        assert!(parse_cube("LUT_3D_SIZE 2\n0 0\n").is_err());
        assert!(parse_cube("LUT_3D_SIZE 2\nDOMAIN_MIN 1 1 1\nDOMAIN_MAX 0 0 0\n").is_err());
    }

    #[test]
    fn domain_is_mapped_to_unit() {
        let text = cube_text(2, |c| c).replace("LUT_3D_SIZE 2", "LUT_3D_SIZE 2\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 2 2 2");
        let c = parse_cube(&text).unwrap();
        let o = c.sample([1.0, 1.0, 1.0]); // halfway through the domain
        assert!((o[0] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn cache_returns_one_arc_and_forgets() {
        let dir = std::env::temp_dir().join(format!("void-lut-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.cube");
        std::fs::write(&p, cube_text(2, |c| c)).unwrap();
        let a = load_cached(&p).unwrap();
        assert!(Arc::ptr_eq(&a, &load_cached(&p).unwrap()));
        forget(&p);
        assert!(!Arc::ptr_eq(&a, &load_cached(&p).unwrap()));
        assert!(load_cached(&dir.join("missing.cube")).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }
}
