//! Decoded raster images, stored as premultiplied `0xAARRGGBB`.

use alloc::vec;
use alloc::vec::Vec;

/// Images larger than this in either dimension are rejected before decoding.
pub const MAX_DIMENSION: u32 = 4096;

#[derive(Clone, Debug)]
pub struct Image {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    Malformed,
    TooLarge,
}

const fn pack([r, g, b, a]: [u8; 4]) -> u32 {
    (a as u32) << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32
}

const fn unpack(p: u32) -> [u8; 4] {
    [(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8]
}

impl Image {
    pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Self {
        let pixels = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| {
                let a = c[3] as u32;
                let pm = |v: u8| crate::color::mul8(v as u32, a) as u8;
                pack([pm(c[0]), pm(c[1]), pm(c[2]), c[3]])
            })
            .collect();
        Self {
            width: width as i32,
            height: height as i32,
            pixels,
        }
    }

    pub fn decode_png(bytes: &[u8]) -> Result<Self, DecodeError> {
        Self::decode_png_limited(bytes, MAX_DIMENSION)
    }

    pub fn decode_png_limited(bytes: &[u8], max: u32) -> Result<Self, DecodeError> {
        let header = minipng::decode_png_header(bytes).map_err(|_| DecodeError::Malformed)?;
        if header.width() == 0 || header.height() == 0 {
            return Err(DecodeError::Malformed);
        }
        if header.width() > max || header.height() > max {
            return Err(DecodeError::TooLarge);
        }
        let mut buf = vec![0u8; header.required_bytes_rgba8bpc()];
        let mut data = minipng::decode_png(bytes, &mut buf).map_err(|_| DecodeError::Malformed)?;
        data.convert_to_rgba8bpc()
            .map_err(|_| DecodeError::Malformed)?;
        Ok(Self::from_rgba(data.width(), data.height(), data.pixels()))
    }

    /// True if no pixel is meaningfully transparent, i.e. the image is full-bleed artwork.
    pub fn is_opaque(&self) -> bool {
        let transparent = self.pixels.iter().filter(|&&p| (p >> 24) < 250).count();
        transparent * 100 <= self.pixels.len()
    }

    /// Resamples to exactly `w`×`h`: area averaging when shrinking, bilinear when growing.
    pub fn resize(&self, w: i32, h: i32) -> Image {
        let (w, h) = (w.max(1), h.max(1));
        if (w, h) == (self.width, self.height) {
            return self.clone();
        }
        let (sw, sh) = (self.width as usize, self.height as usize);
        let (dw, dh) = (w as usize, h as usize);
        let src: Vec<[u8; 4]> = self.pixels.iter().map(|&p| unpack(p)).collect();

        let mut horiz = vec![[0u8; 4]; dw * sh];
        for y in 0..sh {
            resample(&src[y * sw..(y + 1) * sw], &mut horiz[y * dw..(y + 1) * dw]);
        }
        let mut out = vec![[0u8; 4]; dw * dh];
        let mut col = vec![[0u8; 4]; sh];
        let mut col_out = vec![[0u8; 4]; dh];
        for x in 0..dw {
            for y in 0..sh {
                col[y] = horiz[y * dw + x];
            }
            resample(&col, &mut col_out);
            for y in 0..dh {
                out[y * dw + x] = col_out[y];
            }
        }
        Image {
            width: w,
            height: h,
            pixels: out.into_iter().map(pack).collect(),
        }
    }

    /// Scales to fit within `w`×`h`, preserving aspect ratio.
    pub fn contain(&self, w: i32, h: i32) -> Image {
        let (sw, sh) = (self.width as i64, self.height as i64);
        let (fw, fh) = if sw * h as i64 > sh * w as i64 {
            (w as i64, (sh * w as i64 / sw).max(1))
        } else {
            ((sw * h as i64 / sh).max(1), h as i64)
        };
        self.resize(fw as i32, fh as i32)
    }

    /// Scales to cover `w`×`h` and crops the centre, preserving aspect ratio.
    pub fn cover(&self, w: i32, h: i32) -> Image {
        let (sw, sh) = (self.width as i64, self.height as i64);
        let (cw, ch) = if sw * h as i64 > sh * w as i64 {
            ((sh * w as i64 / h as i64).max(1), sh)
        } else {
            (sw, (sw * h as i64 / w as i64).max(1))
        };
        let (cx, cy) = ((sw - cw) / 2, (sh - ch) / 2);
        let mut cropped = Vec::with_capacity((cw * ch) as usize);
        for y in cy..cy + ch {
            let row = (y * sw) as usize;
            cropped.extend_from_slice(&self.pixels[row + cx as usize..row + (cx + cw) as usize]);
        }
        Image {
            width: cw as i32,
            height: ch as i32,
            pixels: cropped,
        }
        .resize(w, h)
    }
}

fn resample(src: &[[u8; 4]], dst: &mut [[u8; 4]]) {
    let (sn, dn) = (src.len() as i64, dst.len() as i64);
    if sn == dn {
        dst.copy_from_slice(src);
    } else if dn > sn {
        for (i, d) in dst.iter_mut().enumerate() {
            let pos = ((2 * i as i64 + 1) * sn * 256 / (2 * dn) - 128).clamp(0, (sn - 1) * 256);
            let j = (pos >> 8) as usize;
            let f = (pos & 255) as u32;
            let a = src[j];
            let b = src[(j + 1).min(src.len() - 1)];
            for c in 0..4 {
                d[c] = ((a[c] as u32 * (256 - f) + b[c] as u32 * f + 128) >> 8) as u8;
            }
        }
    } else {
        for (i, d) in dst.iter_mut().enumerate() {
            let start = i as i64 * sn * 256 / dn;
            let end = (i as i64 + 1) * sn * 256 / dn;
            let mut acc = [0i64; 4];
            let mut k = start >> 8;
            while k * 256 < end {
                let lo = start.max(k * 256);
                let hi = end.min((k + 1) * 256);
                let w = hi - lo;
                let p = src[k as usize];
                for c in 0..4 {
                    acc[c] += p[c] as i64 * w;
                }
                k += 1;
            }
            let span = (end - start).max(1);
            for c in 0..4 {
                d[c] = ((acc[c] + span / 2) / span) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Image {
        let data: Vec<u8> = (0..w * h).flat_map(|_| rgba).collect();
        Image::from_rgba(w, h, &data)
    }

    #[test]
    fn premultiplies() {
        let img = solid(1, 1, [255, 255, 255, 128]);
        assert_eq!(unpack(img.pixels[0]), [128, 128, 128, 128]);
    }

    #[test]
    fn resize_preserves_solid_color() {
        let img = solid(37, 23, [200, 100, 50, 255]);
        for (w, h) in [(10, 7), (100, 80), (37, 23), (1, 1)] {
            let r = img.resize(w, h);
            assert_eq!((r.width, r.height), (w, h));
            assert!(r.pixels.iter().all(|&p| p == img.pixels[0]), "{w}x{h}");
        }
    }

    #[test]
    fn contain_and_cover_keep_aspect() {
        let img = solid(200, 100, [0, 0, 0, 255]);
        let c = img.contain(50, 50);
        assert_eq!((c.width, c.height), (50, 25));
        let c = img.cover(50, 50);
        assert_eq!((c.width, c.height), (50, 50));
    }

    #[test]
    fn opacity_detection() {
        assert!(solid(4, 4, [1, 2, 3, 255]).is_opaque());
        assert!(!solid(4, 4, [1, 2, 3, 0]).is_opaque());
    }
}

#[cfg(test)]
mod png_tests {
    use super::*;

    #[test]
    fn decodes_rgba_png_premultiplied() {
        let img = Image::decode_png(include_bytes!("../tests/fixtures/rgba-3x2.png")).unwrap();
        assert_eq!((img.width, img.height), (3, 2));
        assert_eq!(unpack(img.pixels[0]), [255, 0, 0, 255]);
        assert_eq!(unpack(img.pixels[1]), [0, 128, 0, 128]);
        assert_eq!(img.pixels[2], 0);
        assert_eq!(unpack(img.pixels[5]), [10, 20, 30, 255]);
    }

    #[test]
    fn decodes_rgb_png_as_opaque() {
        let img = Image::decode_png(include_bytes!("../tests/fixtures/rgb-2x1.png")).unwrap();
        assert_eq!(unpack(img.pixels[1]), [4, 5, 6, 255]);
        assert!(img.is_opaque());
    }

    #[test]
    fn rejects_garbage_and_oversized() {
        assert_eq!(
            Image::decode_png(b"not a png").unwrap_err(),
            DecodeError::Malformed
        );
        let png = include_bytes!("../tests/fixtures/rgba-3x2.png");
        assert_eq!(
            Image::decode_png_limited(png, 2).unwrap_err(),
            DecodeError::TooLarge
        );
    }
}
