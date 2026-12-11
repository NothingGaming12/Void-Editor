//! The icon cache: each (icon, physical size) is rasterized once and packed
//! into a shared atlas texture, so drawing an icon is one textured quad and
//! never re-rasterizes. A change of `pixels_per_point` (another monitor, the
//! UI scale setting, `--zoom`) empties the cache: the next frame rasterizes
//! at the new sizes.

use super::Icon;
use egui::{Color32, ColorImage, Context, Pos2, Rect, TextureHandle, TextureId, TextureOptions, Vec2};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;

/// Atlas page size (texels). A page holds 49 icons of the largest common
/// size (36 px, 18 pt at 2x) and many more of the small ones.
const PAGE: usize = 256;
/// Empty texels between packed icons (no bleeding, whatever the sampler).
const GAP: usize = 1;

/// Where one rasterized icon lives.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Entry {
    pub texture: TextureId,
    /// Texel-exact UV rectangle.
    pub uv: Rect,
    /// Size in physical pixels.
    pub size_px: u32,
    /// [`super::raster::Mask::ink_offset`] of the rasterized icon, px.
    pub ink: [f32; 2],
}

/// Cache counters (tests and the playback bench).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Icons rasterized since start (a scale change rasterizes again).
    pub rasterized: u64,
    /// Lookups served from the cache.
    pub hits: u64,
    /// Icons in the cache now.
    pub cached: usize,
    /// Atlas pages (textures) now.
    pub pages: usize,
}

struct Page {
    texture: TextureHandle,
    /// Shelf packing: the current shelf's top, its height, and the next free x.
    shelf_y: usize,
    shelf_h: usize,
    x: usize,
}

impl Page {
    /// Room for a `size` square: its top-left texel, or `None` when full.
    fn place(&mut self, size: usize) -> Option<[usize; 2]> {
        if size + GAP > PAGE {
            return None;
        }
        if self.x + size + GAP > PAGE {
            self.shelf_y += self.shelf_h;
            self.shelf_h = 0;
            self.x = 0;
        }
        if self.shelf_y + size + GAP > PAGE {
            return None;
        }
        let at = [self.x + GAP, self.shelf_y + GAP];
        self.x += size + GAP;
        self.shelf_h = self.shelf_h.max(size + GAP);
        Some(at)
    }
}

#[derive(Default)]
pub struct Cache {
    ppp: f32,
    entries: HashMap<(Icon, u32), Entry>,
    pages: Vec<Page>,
    stats: Stats,
}

type Shared = Arc<Mutex<Cache>>;

fn shared(ctx: &Context) -> Shared {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Shared>(egui::Id::unique("void-icon-cache")).clone())
}

/// The cache's counters.
pub fn stats(ctx: &Context) -> Stats {
    let c = shared(ctx);
    let c = c.lock();
    Stats { cached: c.entries.len(), pages: c.pages.len(), ..c.stats }
}

/// `icon` at `size_px` physical pixels for a screen at `ppp`, rasterizing
/// and uploading it the first time. `None` only if the icon's SVG is broken.
pub fn get(ctx: &Context, icon: Icon, size_px: u32, ppp: f32) -> Option<Entry> {
    let size_px = size_px.clamp(1, (PAGE - 2 * GAP) as u32);
    let shared = shared(ctx);
    let mut c = shared.lock();
    if c.ppp != ppp {
        // A new scale: every size changes, so start over (dropping the pages frees their textures).
        c.entries.clear();
        c.pages.clear();
        c.ppp = ppp;
    }
    if let Some(e) = c.entries.get(&(icon, size_px)) {
        let e = *e;
        c.stats.hits += 1;
        return Some(e);
    }
    let mask = icon.rasterize(size_px)?;
    c.stats.rasterized += 1;
    let size = mask.size as usize;
    let ink = mask.ink_offset();
    // White, premultiplied by coverage: the mesh colour tints it (hover,
    // pressed, disabled and selected inks are just vertex colours).
    let pixels = mask.alpha.iter().map(|&a| Color32::from_rgba_premultiplied(a, a, a, a)).collect();
    let image = ColorImage::new([size, size], pixels);
    let at = match c.pages.last_mut().and_then(|p| p.place(size)) {
        Some(at) => at,
        None => {
            let n = c.pages.len();
            let texture = ctx.load_texture(
                format!("icons-{n}"),
                ColorImage::filled([PAGE, PAGE], Color32::TRANSPARENT),
                TextureOptions::NEAREST,
            );
            c.pages.push(Page { texture, shelf_y: 0, shelf_h: 0, x: 0 });
            c.pages.last_mut().expect("pushed").place(size).expect("an empty page fits any icon")
        }
    };
    let page = c.pages.last_mut().expect("a page");
    page.texture.set_partial(at, image, TextureOptions::NEAREST);
    let uv = Rect::from_min_size(
        Pos2::new(at[0] as f32, at[1] as f32) / PAGE as f32,
        Vec2::splat(size as f32 / PAGE as f32),
    );
    let entry = Entry { texture: page.texture.id(), uv, size_px, ink };
    c.entries.insert((icon, size_px), entry);
    Some(entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shelves_pack_without_overlap_and_report_full() {
        let ctx = Context::default();
        let texture = ctx.load_texture("t", ColorImage::filled([1, 1], Color32::TRANSPARENT), TextureOptions::NEAREST);
        let mut page = Page { texture, shelf_y: 0, shelf_h: 0, x: 0 };
        let mut rects: Vec<Rect> = vec![];
        let sizes = [14usize, 36, 16, 18, 28, 20];
        let mut i = 0;
        while let Some(at) = page.place(sizes[i % sizes.len()]) {
            let s = sizes[i % sizes.len()] as f32;
            let r = Rect::from_min_size(Pos2::new(at[0] as f32, at[1] as f32), Vec2::splat(s));
            assert!(r.max.x <= PAGE as f32 && r.max.y <= PAGE as f32, "{r:?}");
            for o in &rects {
                assert!(!o.expand(0.5).intersects(r), "{o:?} and {r:?} overlap or touch");
            }
            rects.push(r);
            i += 1;
        }
        assert!(rects.len() > 60, "a page holds plenty of icons: {}", rects.len());
        assert!(page.place(PAGE).is_none());
    }
}
