use alloc::vec;
use alloc::vec::Vec;

use crate::color::{blend, mul8, scale};
use crate::geom::Rect;
use crate::image::Image;
use crate::mask::Mask;

/// A `0x00RRGGBB` pixel buffer with a clip rectangle applied to every draw.
pub struct Canvas {
    width: i32,
    height: i32,
    pixels: Vec<u32>,
    clip: Rect,
}

impl Canvas {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width: width as i32,
            height: height as i32,
            pixels: vec![0; width * height],
            clip: Rect::new(0, 0, width as i32, height as i32),
        }
    }

    pub fn width(&self) -> usize {
        self.width as usize
    }

    pub fn height(&self) -> usize {
        self.height as usize
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    pub fn pixels_mut(&mut self) -> &mut [u32] {
        &mut self.pixels
    }

    pub fn row(&self, y: usize) -> &[u32] {
        let w = self.width as usize;
        &self.pixels[y * w..(y + 1) * w]
    }

    pub fn clip(&self) -> Rect {
        self.clip
    }

    pub fn set_clip(&mut self, r: Rect) {
        self.clip = r.intersect(&self.bounds());
    }

    pub fn reset_clip(&mut self) {
        self.clip = self.bounds();
    }

    /// Runs `f` with the clip narrowed to `r`, restoring the previous clip afterwards.
    pub fn clipped(&mut self, r: Rect, f: impl FnOnce(&mut Canvas)) {
        let saved = self.clip;
        self.clip = saved.intersect(&r);
        f(self);
        self.clip = saved;
    }

    pub fn fill(&mut self, color: u32) {
        self.fill_rect(self.bounds(), color, 255);
    }

    pub fn fill_rect(&mut self, r: Rect, color: u32, alpha: u32) {
        let r = r.intersect(&self.clip);
        if r.is_empty() || alpha == 0 {
            return;
        }
        let w = self.width as usize;
        for y in r.y..r.bottom() {
            let row = &mut self.pixels[y as usize * w + r.x as usize..][..r.w as usize];
            if alpha >= 255 {
                row.fill(color);
            } else {
                for p in row {
                    *p = blend(*p, color, alpha);
                }
            }
        }
    }

    /// Copies the same rectangle from `src`, which must have identical dimensions.
    pub fn copy_from(&mut self, src: &Canvas, r: Rect) {
        debug_assert_eq!((src.width, src.height), (self.width, self.height));
        let r = r.intersect(&self.clip);
        if r.is_empty() {
            return;
        }
        let w = self.width as usize;
        for y in r.y..r.bottom() {
            let off = y as usize * w + r.x as usize;
            self.pixels[off..off + r.w as usize]
                .copy_from_slice(&src.pixels[off..off + r.w as usize]);
        }
    }

    /// Multiplies every channel in `r` by `keep / 256`.
    pub fn darken(&mut self, r: Rect, keep: u32) {
        let r = r.intersect(&self.clip);
        if r.is_empty() || keep >= 256 {
            return;
        }
        let w = self.width as usize;
        for y in r.y..r.bottom() {
            for p in &mut self.pixels[y as usize * w + r.x as usize..][..r.w as usize] {
                *p = scale(*p, keep);
            }
        }
    }

    pub fn draw_mask(&mut self, mask: &Mask, x: i32, y: i32, color: u32, alpha: u32) {
        self.draw_coverage(&mask.data, mask.width, mask.height, x, y, alpha, |_| color);
    }

    /// Draws `mask` filled with a vertical gradient from `top` to `bottom`.
    pub fn draw_mask_vgradient(
        &mut self,
        mask: &Mask,
        x: i32,
        y: i32,
        top: u32,
        bottom: u32,
        alpha: u32,
    ) {
        let h = mask.height.max(1) as u32;
        self.draw_coverage(&mask.data, mask.width, mask.height, x, y, alpha, |row| {
            crate::color::lerp(top, bottom, (row as u32 * 255) / h)
        });
    }

    /// Blends an 8-bit coverage bitmap of size `cw`×`ch` at (`x`, `y`).
    /// `row_color` gives the color for each source row, so gradients cost nothing extra.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_coverage(
        &mut self,
        cov: &[u8],
        cw: i32,
        ch: i32,
        x: i32,
        y: i32,
        alpha: u32,
        row_color: impl Fn(i32) -> u32,
    ) {
        if alpha == 0 {
            return;
        }
        let dst = Rect::new(x, y, cw, ch).intersect(&self.clip);
        if dst.is_empty() {
            return;
        }
        let w = self.width as usize;
        let sx0 = (dst.x - x) as usize;
        let n = dst.w as usize;
        for dy in dst.y..dst.bottom() {
            let sy = dy - y;
            let color = row_color(sy);
            let src = &cov[sy as usize * cw as usize + sx0..][..n];
            let out = &mut self.pixels[dy as usize * w + dst.x as usize..][..n];
            for (p, &c) in out.iter_mut().zip(src) {
                if c == 0 {
                    continue;
                }
                let a = if alpha >= 255 {
                    c as u32
                } else {
                    mul8(c as u32, alpha)
                };
                *p = if a >= 255 { color } else { blend(*p, color, a) };
            }
        }
    }

    /// Composites a premultiplied image at (`x`, `y`) with `alpha` opacity. If given,
    /// `mask` (anchored at the same origin) further limits coverage, e.g. to round corners.
    pub fn draw_image(&mut self, img: &Image, x: i32, y: i32, alpha: u32, mask: Option<&Mask>) {
        if alpha == 0 {
            return;
        }
        let dst = Rect::new(x, y, img.width, img.height).intersect(&self.clip);
        if dst.is_empty() {
            return;
        }
        let w = self.width as usize;
        for dy in dst.y..dst.bottom() {
            let sy = (dy - y) as usize;
            let src = &img.pixels[sy * img.width as usize..][..img.width as usize];
            let mrow = mask.map(|m| {
                &m.data[sy.min(m.height as usize - 1) * m.width as usize..][..m.width as usize]
            });
            let out = &mut self.pixels[dy as usize * w..][..w];
            for dx in dst.x..dst.right() {
                let sx = (dx - x) as usize;
                let s = src[sx];
                if s == 0 {
                    continue;
                }
                let k = match mrow {
                    Some(m) => mul8(m.get(sx).copied().unwrap_or(0) as u32, alpha),
                    None => alpha,
                };
                if k == 0 {
                    continue;
                }
                let p = &mut out[dx as usize];
                *p = over(*p, s, k);
            }
        }
    }
}

/// Premultiplied source-over with extra opacity `k` (0..=255).
#[inline]
fn over(dst: u32, src: u32, k: u32) -> u32 {
    if k >= 255 && src >> 24 == 255 {
        return src & 0x00FF_FFFF;
    }
    let a = mul8(src >> 24, k);
    let ia = 255 - a;
    let ch = |shift: u32| {
        let s = mul8((src >> shift) & 0xFF, k);
        let d = mul8((dst >> shift) & 0xFF, ia);
        (s + d).min(255) << shift
    };
    ch(16) | ch(8) | ch(0)
}
