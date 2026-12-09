//! 8-bit coverage masks generated from signed distance functions.
//!
//! Distances are fixed point with 8 fractional bits (`ONE` = 1 pixel).
//! Masks are built once and cached; drawing them is a plain alpha blit.

use alloc::vec::Vec;

use crate::geom::isqrt;

pub const ONE: i64 = 256;

#[derive(Clone, Debug)]
pub struct Mask {
    pub width: i32,
    pub height: i32,
    pub data: Vec<u8>,
}

/// Signed distance from (`px`, `py`), relative to the box centre, to a rounded box
/// with half extents `hw`×`hh` and corner radius `r`. All values are 8.8 fixed point.
pub fn rounded_box_sdf(px: i64, py: i64, hw: i64, hh: i64, r: i64) -> i64 {
    let qx = px.abs() - hw + r;
    let qy = py.abs() - hh + r;
    let ox = qx.max(0);
    let oy = qy.max(0);
    let outside = isqrt((ox * ox + oy * oy) as u64) as i64;
    let inside = qx.max(qy).min(0);
    outside + inside - r
}

pub fn circle_sdf(px: i64, py: i64, r: i64) -> i64 {
    isqrt((px * px + py * py) as u64) as i64 - r
}

/// Coverage of a shape edge for a pixel whose centre is `d` (8.8) from the edge.
#[inline]
pub fn edge_coverage(d: i64) -> u8 {
    let c = (ONE / 2 - d).clamp(0, ONE);
    (c * 255 / ONE) as u8
}

/// Smoothstep on 0..=ONE.
#[inline]
pub fn smoothstep(t: i64) -> i64 {
    let t = t.clamp(0, ONE);
    t * t * (3 * ONE - 2 * t) / (ONE * ONE)
}

impl Mask {
    pub fn empty(width: i32, height: i32) -> Self {
        Self {
            width,
            height,
            data: alloc::vec![0; (width.max(0) * height.max(0)) as usize],
        }
    }

    /// Builds a mask by sampling `f` at every pixel centre, given in 8.8 relative
    /// to the mask centre.
    pub fn from_fn(width: i32, height: i32, f: impl Fn(i64, i64) -> u8) -> Self {
        let mut m = Self::empty(width, height);
        let cx = width as i64 * ONE / 2;
        let cy = height as i64 * ONE / 2;
        for y in 0..height {
            let py = y as i64 * ONE + ONE / 2 - cy;
            for x in 0..width {
                let px = x as i64 * ONE + ONE / 2 - cx;
                m.data[(y * width + x) as usize] = f(px, py);
            }
        }
        m
    }

    pub fn rounded_rect(w: i32, h: i32, radius: i32) -> Self {
        let (hw, hh, r) = half(w, h, radius);
        Self::from_fn(w, h, |x, y| edge_coverage(rounded_box_sdf(x, y, hw, hh, r)))
    }

    /// A stroke of `thickness` pixels lying just inside the rounded rect's edge.
    pub fn rounded_ring(w: i32, h: i32, radius: i32, thickness: f32) -> Self {
        let (hw, hh, r) = half(w, h, radius);
        let t = (thickness * ONE as f32) as i64;
        Self::from_fn(w, h, |x, y| {
            let d = rounded_box_sdf(x, y, hw, hh, r);
            edge_coverage((d + t / 2).abs() - t / 2)
        })
    }

    /// A soft shadow for a `w`×`h` rounded rect, padded by `blur` on every side.
    /// Draw it at the rect's position minus `blur`.
    pub fn shadow(w: i32, h: i32, radius: i32, blur: i32) -> Self {
        let (hw, hh, r) = half(w, h, radius);
        let b = (blur.max(1) as i64) * ONE;
        Self::from_fn(w + 2 * blur, h + 2 * blur, |x, y| {
            let d = rounded_box_sdf(x, y, hw, hh, r);
            let t = (d + b / 3) * ONE / (b + b / 3);
            let k = ONE - smoothstep(t);
            ((k * k / ONE) * 255 / ONE) as u8
        })
    }

    /// Like [`Mask::shadow`], but empty inside the rect, so it reads as a glow
    /// around transparent content too.
    pub fn glow(w: i32, h: i32, radius: i32, blur: i32) -> Self {
        let mut m = Self::shadow(w, h, radius, blur);
        let (hw, hh, r) = half(w, h, radius);
        let (cx, cy) = (m.width as i64 * ONE / 2, m.height as i64 * ONE / 2);
        for y in 0..m.height {
            let py = y as i64 * ONE + ONE / 2 - cy;
            for x in 0..m.width {
                let px = x as i64 * ONE + ONE / 2 - cx;
                let inside = edge_coverage(rounded_box_sdf(px, py, hw, hh, r)) as u32;
                let i = (y * m.width + x) as usize;
                m.data[i] = (m.data[i] as u32 * (255 - inside) / 255) as u8;
            }
        }
        m
    }

    pub fn circle(d: i32) -> Self {
        let r = d as i64 * ONE / 2;
        Self::from_fn(d, d, |x, y| edge_coverage(circle_sdf(x, y, r)))
    }
}

fn half(w: i32, h: i32, radius: i32) -> (i64, i64, i64) {
    let hw = w as i64 * ONE / 2;
    let hh = h as i64 * ONE / 2;
    let r = (radius as i64 * ONE).min(hw).min(hh);
    (hw, hh, r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_rect_is_solid_inside_and_clear_in_corner() {
        let m = Mask::rounded_rect(40, 40, 10);
        assert_eq!(m.data[20 * 40 + 20], 255);
        assert_eq!(m.data[0], 0);
        assert_eq!(m.data[20], 255);
    }

    #[test]
    fn glow_is_hollow() {
        let m = Mask::glow(40, 40, 8, 16);
        let row = (16 + 20) as usize * m.width as usize;
        assert_eq!(m.data[row + 16 + 20], 0);
        assert!(m.data[row + 16 + 41] > 0);
    }

    #[test]
    fn shadow_fades_outward() {
        let m = Mask::shadow(40, 40, 8, 16);
        let row = (16 + 20) as usize * m.width as usize;
        let inner = m.data[row + 16 + 20];
        let edge = m.data[row + 16 + 40];
        let outer = m.data[row + 2];
        assert!(inner > edge && edge > outer, "{inner} {edge} {outer}");
    }
}
