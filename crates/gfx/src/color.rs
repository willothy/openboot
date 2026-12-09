//! Colors are `0x00RRGGBB`, which is also the memory layout of a UEFI `BltPixel`
//! and of a `PixelBlueGreenRedReserved8BitPerColor` framebuffer.

pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) << 16 | (g as u32) << 8 | b as u32
}

pub const fn hex(v: u32) -> u32 {
    v & 0x00FF_FFFF
}

pub const fn channels(c: u32) -> (u32, u32, u32) {
    ((c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF)
}

/// `a * b / 255`, rounded, for two 0..=255 values.
#[inline(always)]
pub const fn mul8(a: u32, b: u32) -> u32 {
    let t = a * b + 128;
    (t + (t >> 8)) >> 8
}

/// Blends `src` over `dst` with `alpha` in 0..=255.
#[inline(always)]
pub const fn blend(dst: u32, src: u32, alpha: u32) -> u32 {
    let a = alpha + (alpha >> 7);
    let ia = 256 - a;
    let rb = (((src & 0xFF00FF) * a + (dst & 0xFF00FF) * ia) >> 8) & 0xFF00FF;
    let g = (((src & 0x00FF00) * a + (dst & 0x00FF00) * ia) >> 8) & 0x00FF00;
    rb | g
}

/// Scales every channel by `k / 256`, `k` in 0..=256.
#[inline(always)]
pub const fn scale(c: u32, k: u32) -> u32 {
    let rb = (((c & 0xFF00FF) * k) >> 8) & 0xFF00FF;
    let g = (((c & 0x00FF00) * k) >> 8) & 0x00FF00;
    rb | g
}

pub const fn lerp(a: u32, b: u32, t: u32) -> u32 {
    blend(a, b, t)
}

pub fn alpha_f(a: f32) -> u32 {
    let v = a * 255.0 + 0.5;
    if v <= 0.0 {
        0
    } else if v >= 255.0 {
        255
    } else {
        v as u32
    }
}

/// Parses `#rrggbb` or `rrggbb`.
pub fn parse_hex(s: &str) -> Option<u32> {
    let s = s.strip_prefix('#').unwrap_or(s);
    if s.len() != 6 {
        return None;
    }
    u32::from_str_radix(s, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blend_endpoints() {
        assert_eq!(blend(0x000000, 0xFFFFFF, 255), 0xFFFFFF);
        assert_eq!(blend(0x123456, 0xFFFFFF, 0), 0x123456);
        let mid = blend(0x000000, 0xFFFFFF, 128);
        assert_eq!(channels(mid), (128, 128, 128));
    }

    #[test]
    fn mul8_endpoints() {
        assert_eq!(mul8(255, 255), 255);
        assert_eq!(mul8(0, 255), 0);
        assert_eq!(mul8(128, 255), 128);
    }
}
