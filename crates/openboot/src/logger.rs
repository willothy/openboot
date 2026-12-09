//! Warnings and errors go to the text console until graphics take over. Every
//! level goes to a memory buffer that can be written to the ESP, and to QEMU's
//! debugcon port when built with the `debugcon` feature.

use alloc::string::String;
use core::cell::UnsafeCell;
use core::fmt::Write;
use core::sync::atomic::{AtomicBool, Ordering};

use log::{Level, LevelFilter, Log, Metadata, Record};

const CAPACITY: usize = 64 * 1024;

struct Buffer(UnsafeCell<String>);

// SAFETY: UEFI boot services run on a single processor without preemption of
// application code, so the buffer is never accessed concurrently.
unsafe impl Sync for Buffer {}

static BUFFER: Buffer = Buffer(UnsafeCell::new(String::new()));
static CONSOLE: AtomicBool = AtomicBool::new(true);
static LOGGER: Logger = Logger;

struct Logger;

impl Log for Logger {
    fn enabled(&self, _: &Metadata) -> bool {
        true
    }

    fn log(&self, record: &Record) {
        // SAFETY: see `Buffer`.
        let buf = unsafe { &mut *BUFFER.0.get() };
        if buf.len() < CAPACITY {
            let _ = writeln!(buf, "[{:5}] {}", record.level(), record.args());
        }
        if record.level() <= Level::Warn && CONSOLE.load(Ordering::Relaxed) {
            uefi::system::with_stdout(|out| {
                let _ = writeln!(out, "[{:5}] {}", record.level(), record.args());
            });
        }
        #[cfg(all(feature = "debugcon", target_arch = "x86_64"))]
        {
            let mut port = Debugcon;
            let _ = writeln!(port, "[{:5}] {}", record.level(), record.args());
        }
    }

    fn flush(&self) {}
}

#[cfg(all(feature = "debugcon", target_arch = "x86_64"))]
struct Debugcon;

#[cfg(all(feature = "debugcon", target_arch = "x86_64"))]
impl Write for Debugcon {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for b in s.bytes() {
            // SAFETY: port 0xE9 is QEMU's debugcon; this feature is only enabled for VM builds.
            unsafe {
                core::arch::asm!("out 0xe9, al", in("al") b, options(nomem, nostack, preserves_flags))
            };
        }
        Ok(())
    }
}

pub fn init() {
    let _ = log::set_logger(&LOGGER);
    log::set_max_level(LevelFilter::Debug);
}

/// Stops writing to the text console, which would otherwise draw over the UI.
pub fn graphics_started() {
    CONSOLE.store(false, Ordering::Relaxed);
}

pub fn contents() -> &'static str {
    // SAFETY: see `Buffer`.
    unsafe { &*BUFFER.0.get() }
}
