use crate::canvas::Canvas;
use crate::color::channels;

/// A soft radial light added on top of the base gradient.
#[derive(Clone, Copy, Debug)]
pub struct Glow {
    /// Centre as a fraction of the screen, in 1/1000ths.
    pub cx: i32,
    pub cy: i32,
    /// Radius as a fraction of the screen height, in 1/1000ths.
    pub radius: i32,
    pub color: u32,
    /// Peak strength, 0..=255.
    pub strength: u32,
}

const BAYER: [[u32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// Paints a vertical gradient plus glows, computed at 8.8 precision per channel and
/// ordered-dithered down to 8 bits so large smooth areas do not band.
pub fn paint(canvas: &mut Canvas, top: u32, bottom: u32, glows: &[Glow]) {
    let w = canvas.width() as i64;
    let h = canvas.height() as i64;
    let (tr, tg, tb) = channels(top);
    let (br, bg, bb) = channels(bottom);

    struct G {
        cx: i64,
        cy: i64,
        r2: i64,
        c: (u32, u32, u32),
        s: i64,
    }
    let gs: alloc::vec::Vec<G> = glows
        .iter()
        .map(|g| {
            let r = h * g.radius as i64 / 1000;
            G {
                cx: w * g.cx as i64 / 1000,
                cy: h * g.cy as i64 / 1000,
                r2: (r * r).max(1),
                c: channels(g.color),
                s: g.strength as i64,
            }
        })
        .collect();

    let px = canvas.pixels_mut();
    for y in 0..h {
        let t = (y * 256 / h.max(1)) as u32;
        let base = (
            (tr * (256 - t) + br * t),
            (tg * (256 - t) + bg * t),
            (tb * (256 - t) + bb * t),
        );
        let bayer = &BAYER[(y & 3) as usize];
        let row = &mut px[(y * w) as usize..((y + 1) * w) as usize];
        for (x, p) in row.iter_mut().enumerate() {
            let (mut r, mut g, mut b) = base;
            for gl in &gs {
                let dx = x as i64 - gl.cx;
                let dy = y - gl.cy;
                let d2 = dx * dx + dy * dy;
                if d2 >= gl.r2 {
                    continue;
                }
                let f = 256 - (d2 * 256 / gl.r2);
                let k = (f * f / 256) * gl.s / 255;
                let k = k as u32;
                r = r * (256 - k) / 256 + gl.c.0 * k;
                g = g * (256 - k) / 256 + gl.c.1 * k;
                b = b * (256 - k) / 256 + gl.c.2 * k;
            }
            let d = bayer[x & 3] * 16 + 8;
            let q = |v: u32| ((v + d) >> 8).min(255);
            *p = q(r) << 16 | q(g) << 8 | q(b);
        }
    }
}
