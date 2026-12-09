use openboot_gfx::{Canvas, Rect};
use uefi::boot::{self, ScopedProtocol};
use uefi::proto::console::gop::{BltOp, BltPixel, BltRegion, GraphicsOutput, PixelFormat};

use crate::config::Resolution;
use crate::fs::open_shared;

pub struct Display {
    gop: ScopedProtocol<GraphicsOutput>,
    mode: u32,
    width: usize,
    height: usize,
    stride: usize,
    direct: bool,
}

impl Display {
    pub fn open(res: Resolution) -> Option<Self> {
        let handle = boot::get_handle_for_protocol::<GraphicsOutput>().ok()?;
        let mut gop = open_shared::<GraphicsOutput>(handle).ok()?;
        let current = gop.current_mode_info().resolution();
        let modes: alloc::vec::Vec<_> = gop.modes().collect();
        for (i, m) in modes.iter().enumerate() {
            let (w, h) = m.info().resolution();
            log::debug!("gop mode {i}: {w}x{h} {:?}", m.info().pixel_format());
        }
        let pick = match res {
            Resolution::Keep => None,
            Resolution::Max => modes.iter().max_by_key(|m| {
                let (w, h) = m.info().resolution();
                w * h
            }),
            Resolution::Exact(w, h) => modes.iter().find(|m| m.info().resolution() == (w, h)),
        };
        if let Some(m) = pick {
            if m.info().resolution() != current {
                if let Err(e) = gop.set_mode(m) {
                    log::warn!("set_mode {:?}: {:?}", m.info().resolution(), e.status());
                }
            }
        }
        let info = gop.current_mode_info();
        let (width, height) = info.resolution();
        let mode = gop.modes().position(|m| m.info().resolution() == (width, height)).unwrap_or(0) as u32;
        let direct = info.pixel_format() == PixelFormat::Bgr;
        log::info!("display {width}x{height}, {}", if direct { "direct framebuffer" } else { "blt" });
        Some(Self {
            gop,
            mode,
            width,
            height,
            stride: info.stride(),
            direct,
        })
    }

    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// Re-applies our mode if a loader that returned changed it.
    pub fn restore(&mut self) {
        if self.gop.current_mode_info().resolution() == (self.width, self.height) {
            return;
        }
        if let Some(m) = self.gop.modes().nth(self.mode as usize) {
            let _ = self.gop.set_mode(&m);
        }
    }

    pub fn present(&mut self, canvas: &Canvas, rects: &[Rect]) {
        let bounds = Rect::new(0, 0, self.width as i32, self.height as i32);
        if self.direct {
            let mut fb = self.gop.frame_buffer();
            let base = fb.as_mut_ptr().cast::<u32>();
            for r in rects.iter().map(|r| r.intersect(&bounds)).filter(|r| !r.is_empty()) {
                for y in r.y..r.bottom() {
                    let src = &canvas.row(y as usize)[r.x as usize..r.right() as usize];
                    // SAFETY: `r` lies within the mode's resolution, so each row segment
                    // is inside the framebuffer of `stride * height` pixels.
                    unsafe {
                        let dst = base.add(y as usize * self.stride + r.x as usize);
                        core::ptr::copy_nonoverlapping(src.as_ptr(), dst, src.len());
                    }
                }
            }
            return;
        }
        // SAFETY: `BltPixel` is four `u8`s laid out as B, G, R, reserved, which is
        // exactly the little-endian layout of our `0x00RRGGBB` pixels.
        let pixels = unsafe {
            core::slice::from_raw_parts(canvas.pixels().as_ptr().cast::<BltPixel>(), canvas.pixels().len())
        };
        for r in rects.iter().map(|r| r.intersect(&bounds)).filter(|r| !r.is_empty()) {
            let _ = self.gop.blt(BltOp::BufferToVideo {
                buffer: pixels,
                src: BltRegion::SubRectangle {
                    coords: (r.x as usize, r.y as usize),
                    px_stride: canvas.width(),
                },
                dest: (r.x as usize, r.y as usize),
                dims: (r.w as usize, r.h as usize),
            });
        }
    }
}
