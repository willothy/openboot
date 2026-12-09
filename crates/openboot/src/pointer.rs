//! Mice (Simple Pointer) and touchscreens or tablets (Absolute Pointer), turned
//! into UI input in screen pixels.

use alloc::vec::Vec;

use openboot_gfx::ui::Input;
use uefi::Event;
use uefi::boot::{self, ScopedProtocol};
use uefi::proto::console::pointer::{AbsolutePointer, Pointer};
use uefi::proto::usb::io::UsbIo;

use crate::fs::open_shared;

/// Screen pixels per millimetre the firmware reports, at 1080 lines. EDK2-based
/// firmware claims 8 counts per millimetre for every USB mouse, so this is about
/// one pixel per count, like a desktop mouse without acceleration.
const PX_PER_MM: f32 = 8.0;

pub struct Pointers {
    mice: Vec<ScopedProtocol<Pointer>>,
    touch: Vec<ScopedProtocol<AbsolutePointer>>,
    /// Whether each absolute device has reported yet; the first report only
    /// places the pointer, so a resting tablet doesn't count as the user's touch.
    touch_seen: Vec<bool>,
    w: i32,
    h: i32,
    x: f32,
    y: f32,
    pressed: bool,
}

impl Pointers {
    pub fn open(w: usize, h: usize) -> Self {
        // Firmware often binds drivers only to the devices in its console path, so
        // a USB mouse has no pointer protocol until its driver is connected.
        for usb in boot::find_handles::<UsbIo>().unwrap_or_default() {
            let _ = boot::connect_controller(usb, &[], None, true);
        }
        let mice: Vec<_> = boot::find_handles::<Pointer>()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|h| open_shared::<Pointer>(h).ok())
            .collect();
        let touch: Vec<_> = boot::find_handles::<AbsolutePointer>()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|h| open_shared::<AbsolutePointer>(h).ok())
            .collect();
        log::info!(
            "pointers: {} relative, {} absolute",
            mice.len(),
            touch.len()
        );
        Self {
            mice,
            touch_seen: alloc::vec![false; touch.len()],
            touch,
            w: w as i32,
            h: h as i32,
            x: w as f32 / 2.0,
            y: h as f32 / 2.0,
            pressed: false,
        }
    }

    /// Events that signal pointer input, to wake an idle wait.
    pub fn events(&self) -> Vec<Event> {
        let mice = self
            .mice
            .iter()
            .filter_map(|p| p.wait_for_input_event().ok());
        let touch = self
            .touch
            .iter()
            .filter_map(|p| p.wait_for_input_event().ok());
        mice.chain(touch).collect()
    }

    /// Reads every device and appends what happened, in order: moves, then a
    /// click when the button goes down, then wheel turns.
    pub fn poll(&mut self, out: &mut Vec<Input>) {
        let (mut moved, mut down, mut wheel) = (false, None, 0);
        let px_per_mm = PX_PER_MM * self.h as f32 / 1080.0;
        for p in &mut self.mice {
            let mode = *p.mode();
            let Ok(Some(s)) = p.read_state() else {
                continue;
            };
            let scale = |counts: i32, res: u64| counts as f32 * px_per_mm / res.max(1) as f32;
            let (dx, dy) = (
                scale(s.relative_movement_x, mode.resolution_x),
                scale(s.relative_movement_y, mode.resolution_y),
            );
            if dx != 0.0 || dy != 0.0 {
                self.x = (self.x + dx).clamp(0.0, (self.w - 1) as f32);
                self.y = (self.y + dy).clamp(0.0, (self.h - 1) as f32);
                moved = true;
            }
            // UEFI's Z grows as the wheel turns away from the user; the UI's scroll is the reverse.
            wheel -= s.relative_movement_z.signum();
            down = Some(down.unwrap_or(false) | bool::from(s.left_button));
        }
        for (p, seen) in self.touch.iter_mut().zip(&mut self.touch_seen) {
            let mode = *p.mode();
            let Ok(Some(s)) = p.read_state() else {
                continue;
            };
            let span = |v: u64, min: u64, max: u64, size: i32| {
                (v.saturating_sub(min) as f32 / (max.saturating_sub(min)).max(1) as f32
                    * size as f32)
                    .clamp(0.0, (size - 1) as f32)
            };
            let x = span(
                s.current_x,
                mode.absolute_min_x,
                mode.absolute_max_x,
                self.w,
            );
            let y = span(
                s.current_y,
                mode.absolute_min_y,
                mode.absolute_max_y,
                self.h,
            );
            if !core::mem::replace(seen, true) {
                (self.x, self.y) = (x, y);
                continue;
            }
            if x != self.x || y != self.y {
                (self.x, self.y) = (x, y);
                moved = true;
            }
            down = Some(down.unwrap_or(false) | (s.active_buttons & 1 != 0));
        }
        if moved {
            out.push(Input::Pointer {
                x: self.x as i32,
                y: self.y as i32,
            });
        }
        if let Some(down) = down {
            if down && !self.pressed {
                if !moved {
                    out.push(Input::Pointer {
                        x: self.x as i32,
                        y: self.y as i32,
                    });
                }
                out.push(Input::Click);
            }
            self.pressed = down;
        }
        if wheel != 0 {
            out.push(Input::Scroll(wheel));
        }
    }
}
