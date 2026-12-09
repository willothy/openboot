use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use fontdue::{Font, FontSettings};

use crate::canvas::Canvas;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Weight {
    Regular,
    SemiBold,
}

struct Glyph {
    width: i32,
    height: i32,
    xmin: i32,
    ymin: i32,
    advance: f32,
    coverage: Vec<u8>,
}

/// Ink extents of a run of text relative to its baseline origin.
#[derive(Clone, Copy, Debug, Default)]
pub struct TextBounds {
    pub width: i32,
    pub top: i32,
    pub bottom: i32,
}

/// Fonts plus a cache of rasterized glyphs keyed by weight, pixel size and char.
pub struct Typography {
    regular: Font,
    semibold: Font,
    cache: BTreeMap<(Weight, u16, char), Glyph>,
}

impl Typography {
    pub fn new(regular: &[u8], semibold: &[u8]) -> Result<Self, &'static str> {
        let settings = FontSettings::default();
        Ok(Self {
            regular: Font::from_bytes(regular, settings)?,
            semibold: Font::from_bytes(semibold, settings)?,
            cache: BTreeMap::new(),
        })
    }

    fn font(&self, w: Weight) -> &Font {
        match w {
            Weight::Regular => &self.regular,
            Weight::SemiBold => &self.semibold,
        }
    }

    fn glyph(&mut self, w: Weight, size: u16, ch: char) -> &Glyph {
        let font = match w {
            Weight::Regular => &self.regular,
            Weight::SemiBold => &self.semibold,
        };
        self.cache.entry((w, size, ch)).or_insert_with(|| {
            let (m, coverage) = font.rasterize(ch, size as f32);
            Glyph {
                width: m.width as i32,
                height: m.height as i32,
                xmin: m.xmin,
                ymin: m.ymin,
                advance: m.advance_width,
                coverage,
            }
        })
    }

    fn kern(&self, w: Weight, size: u16, a: char, b: char) -> f32 {
        self.font(w)
            .horizontal_kern(a, b, size as f32)
            .unwrap_or(0.0)
    }

    /// Ascent above the baseline for this size, in pixels.
    pub fn ascent(&self, w: Weight, size: u16) -> i32 {
        self.font(w)
            .horizontal_line_metrics(size as f32)
            .map(|m| m.ascent as i32)
            .unwrap_or(size as i32)
    }

    pub fn measure(&mut self, w: Weight, size: u16, s: &str) -> TextBounds {
        let mut pen = 0.0f32;
        let mut top = 0;
        let mut bottom = 0;
        let mut prev = None;
        for ch in s.chars() {
            if let Some(p) = prev {
                pen += self.kern(w, size, p, ch);
            }
            let g = self.glyph(w, size, ch);
            if g.height > 0 {
                top = top.min(-(g.height + g.ymin));
                bottom = bottom.max(-g.ymin);
            }
            pen += g.advance;
            prev = Some(ch);
        }
        TextBounds {
            width: (pen + 0.5) as i32,
            top,
            bottom,
        }
    }

    /// Draws `s` with its baseline origin at (`x`, `baseline`) and returns the advance width.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        canvas: &mut Canvas,
        w: Weight,
        size: u16,
        x: i32,
        baseline: i32,
        s: &str,
        color: u32,
        alpha: u32,
    ) -> i32 {
        let mut pen = x as f32;
        let mut prev = None;
        for ch in s.chars() {
            if let Some(p) = prev {
                pen += self.kern(w, size, p, ch);
            }
            let g = self.glyph(w, size, ch);
            if g.width > 0 && g.height > 0 {
                let gx = (pen + 0.5) as i32 + g.xmin;
                let gy = baseline - g.height - g.ymin;
                canvas.draw_coverage(&g.coverage, g.width, g.height, gx, gy, alpha, |_| color);
            }
            pen += g.advance;
            prev = Some(ch);
        }
        (pen + 0.5) as i32 - x
    }

    /// Shortens `s` with an ellipsis until it fits in `max_width`.
    pub fn ellipsize(
        &mut self,
        w: Weight,
        size: u16,
        s: &str,
        max_width: i32,
    ) -> alloc::string::String {
        use alloc::string::String;
        if self.measure(w, size, s).width <= max_width {
            return String::from(s);
        }
        let chars: Vec<char> = s.chars().collect();
        let mut n = chars.len();
        while n > 0 {
            n -= 1;
            let mut t: String = chars[..n].iter().collect();
            t.push('…');
            if self.measure(w, size, &t).width <= max_width {
                return t;
            }
        }
        String::from("…")
    }
}
