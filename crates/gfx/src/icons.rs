//! Line icons built from distance-field primitives, so they stay crisp at any scale.

use crate::geom::isqrt;
use crate::mask::{Mask, ONE, edge_coverage, rounded_box_sdf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Glyph {
    Power,
    Restart,
    Firmware,
    Lock,
    Unlock,
}

fn fx(v: f32) -> i64 {
    (v * ONE as f32) as i64
}

fn len(x: i64, y: i64) -> i64 {
    isqrt((x * x + y * y) as u64) as i64
}

/// An arc of radius `ra` and half-thickness `rb`, symmetric about +y (down on screen)
/// and spanning `±aperture` radians from it, with round caps.
struct Arc {
    s: i64,
    c: i64,
    ra: i64,
    rb: i64,
}

impl Arc {
    fn new(aperture: f32, ra: i64, rb: i64) -> Self {
        Self {
            s: fx(libm::sinf(aperture)),
            c: fx(libm::cosf(aperture)),
            ra,
            rb,
        }
    }

    fn sdf(&self, px: i64, py: i64) -> i64 {
        let px = px.abs();
        if self.c * px > self.s * py {
            len(px - self.s * self.ra / ONE, py - self.c * self.ra / ONE) - self.rb
        } else {
            (len(px, py) - self.ra).abs() - self.rb
        }
    }
}

fn segment_sdf(px: i64, py: i64, a: (i64, i64), b: (i64, i64), r: i64) -> i64 {
    let (pax, pay) = (px - a.0, py - a.1);
    let (bax, bay) = (b.0 - a.0, b.1 - a.1);
    let dd = (bax * bax + bay * bay).max(1);
    let h = ((pax * bax + pay * bay) * ONE / dd).clamp(0, ONE);
    len(pax - bax * h / ONE, pay - bay * h / ONE) - r
}

struct Rot {
    s: i64,
    c: i64,
}

impl Rot {
    fn new(angle: f32) -> Self {
        Self {
            s: fx(libm::sinf(angle)),
            c: fx(libm::cosf(angle)),
        }
    }

    /// Rotates by the inverse angle, mapping screen space into the shape's frame.
    fn inv(&self, x: i64, y: i64) -> (i64, i64) {
        (
            (x * self.c + y * self.s) / ONE,
            (-x * self.s + y * self.c) / ONE,
        )
    }
}

/// Renders `glyph` into a `size`×`size` mask with strokes `stroke` pixels wide.
pub fn render(glyph: Glyph, size: i32, stroke: f32) -> Mask {
    let u = size as i64 * ONE / 2;
    let rb = fx(stroke) / 2;
    match glyph {
        Glyph::Power => {
            let ra = u * 62 / 100;
            let arc = Arc::new(core::f32::consts::PI * 0.78, ra, rb);
            let top = (0, -u * 86 / 100);
            let mid = (0, -u * 18 / 100);
            Mask::from_fn(size, size, |x, y| {
                let d = arc.sdf(x, y).min(segment_sdf(x, y, top, mid, rb));
                edge_coverage(d)
            })
        }
        Glyph::Restart => {
            let ra = u * 62 / 100;
            let aperture = core::f32::consts::PI * 0.80;
            let arc = Arc::new(aperture, ra, rb);
            let rot = Rot::new(core::f32::consts::PI * 0.22);
            let (sa, ca) = (libm::sinf(aperture), libm::cosf(aperture));
            let ra_f = ra as f32;
            let end = (sa * ra_f, ca * ra_f);
            let tangent = (ca, -sa);
            let normal = (sa, ca);
            let head = ra_f * 0.42;
            let tip = (
                end.0 + tangent.0 * head * 0.75,
                end.1 + tangent.1 * head * 0.75,
            );
            let w1 = (end.0 + normal.0 * head * 0.6, end.1 + normal.1 * head * 0.6);
            let w2 = (end.0 - normal.0 * head * 0.6, end.1 - normal.1 * head * 0.6);
            let p = |v: (f32, f32)| (v.0 as i64, v.1 as i64);
            let (tip, w1, w2) = (p(tip), p(w1), p(w2));
            Mask::from_fn(size, size, |x, y| {
                let (x, y) = rot.inv(x, y);
                let d = arc
                    .sdf(x, y)
                    .min(segment_sdf(x, y, tip, w1, rb))
                    .min(segment_sdf(x, y, tip, w2, rb));
                edge_coverage(d)
            })
        }
        Glyph::Firmware => {
            let teeth: alloc::vec::Vec<Rot> = (0..8)
                .map(|i| Rot::new(i as f32 * core::f32::consts::PI / 4.0))
                .collect();
            let tooth_hw = u * 12 / 100;
            let tooth_hh = u * 14 / 100;
            let tooth_c = u * 70 / 100;
            let body = u * 58 / 100;
            let hole = u * 24 / 100;
            Mask::from_fn(size, size, |x, y| {
                let r = len(x, y);
                let mut solid = r - body;
                for t in &teeth {
                    let (tx, ty) = t.inv(x, y);
                    solid = solid.min(rounded_box_sdf(
                        tx,
                        ty + tooth_c,
                        tooth_hw,
                        tooth_hh,
                        rb / 2,
                    ));
                }
                edge_coverage(solid.max(hole - r))
            })
        }
        Glyph::Lock | Glyph::Unlock => {
            let open = glyph == Glyph::Unlock;
            let ra = u * 38 / 100;
            let cy = -u * 28 / 100 - if open { u * 18 / 100 } else { 0 };
            let arc = Arc::new(core::f32::consts::FRAC_PI_2, ra, rb);
            let left = segment_sdf_from((-ra, cy), (-ra, 0), rb);
            let right_end = if open { cy + u * 10 / 100 } else { 0 };
            let right = segment_sdf_from((ra, cy), (ra, right_end), rb);
            let (bcy, bhw, bhh) = (u * 38 / 100, u * 62 / 100, u * 42 / 100);
            let key = u * 12 / 100;
            Mask::from_fn(size, size, |x, y| {
                let shackle = arc.sdf(x, cy - y).min(left(x, y)).min(right(x, y));
                let body = rounded_box_sdf(x, y - bcy, bhw, bhh, u * 14 / 100);
                let body = body.max(key - len(x, y - bcy + u * 4 / 100));
                edge_coverage(shackle.min(body))
            })
        }
    }
}

fn segment_sdf_from(a: (i64, i64), b: (i64, i64), r: i64) -> impl Fn(i64, i64) -> i64 {
    move |x, y| segment_sdf(x, y, a, b, r)
}

/// Signed distance to a closed polygon: negative inside (even-odd rule).
fn polygon_sdf(px: i64, py: i64, pts: &[(i64, i64)]) -> i64 {
    let mut d = i64::MAX;
    let mut inside = false;
    for (i, &a) in pts.iter().enumerate() {
        let b = pts[(i + 1) % pts.len()];
        d = d.min(segment_sdf(px, py, a, b, 0));
        if (a.1 > py) != (b.1 > py) && px < a.0 + (b.0 - a.0) * (py - a.1) / (b.1 - a.1) {
            inside = !inside;
        }
    }
    if inside { -d } else { d }
}

/// The mouse pointer, an arrow `height` pixels tall, as fill and outline masks
/// of the same size. The tip is `pad` pixels in from the masks' top-left corner.
pub struct Cursor {
    pub fill: Mask,
    pub outline: Mask,
    pub pad: i32,
}

pub fn cursor(height: i32) -> Cursor {
    let pad = (height / 10).max(2);
    let (w, h) = (height * 13 / 20 + 2 * pad, height + 2 * pad);
    let unit = height as i64 * ONE / 20;
    let (ox, oy) = (
        pad as i64 * ONE - w as i64 * ONE / 2,
        pad as i64 * ONE - h as i64 * ONE / 2,
    );
    let pts: alloc::vec::Vec<(i64, i64)> = [
        (0.0, 0.0),
        (0.0, 16.0),
        (4.0, 12.5),
        (7.0, 19.0),
        (9.6, 17.9),
        (6.7, 11.6),
        (11.8, 11.6),
    ]
    .iter()
    .map(|&(x, y): &(f32, f32)| (ox + (x * unit as f32) as i64, oy + (y * unit as f32) as i64))
    .collect();
    let outline_w = (height as i64 * ONE / 16).max(ONE);
    Cursor {
        fill: Mask::from_fn(w, h, |x, y| edge_coverage(polygon_sdf(x, y, &pts))),
        outline: Mask::from_fn(w, h, |x, y| {
            edge_coverage(polygon_sdf(x, y, &pts) - outline_w)
        }),
        pad,
    }
}
