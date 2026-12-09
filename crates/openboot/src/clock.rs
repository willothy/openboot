use core::time::Duration;

use uefi::boot;

/// Monotonic time from the CPU counter, calibrated against firmware `Stall()`.
pub struct Clock {
    start: u64,
    hz: u64,
}

#[cfg(target_arch = "x86_64")]
fn counter() -> u64 {
    // SAFETY: RDTSC has no side effects and is available on every x86_64 CPU.
    unsafe { core::arch::x86_64::_rdtsc() }
}

#[cfg(target_arch = "aarch64")]
fn counter() -> u64 {
    let v: u64;
    // SAFETY: the virtual counter is readable at EL1/EL2 where UEFI runs.
    unsafe { core::arch::asm!("isb", "mrs {}, cntvct_el0", out(reg) v, options(nomem, nostack)) };
    v
}

#[cfg(target_arch = "aarch64")]
fn architected_hz() -> Option<u64> {
    let v: u64;
    // SAFETY: CNTFRQ_EL0 is a read-only register describing the counter rate.
    unsafe { core::arch::asm!("mrs {}, cntfrq_el0", out(reg) v, options(nomem, nostack)) };
    (v != 0).then_some(v)
}

#[cfg(not(target_arch = "aarch64"))]
fn architected_hz() -> Option<u64> {
    None
}

impl Clock {
    pub fn new() -> Self {
        let hz = architected_hz().unwrap_or_else(|| {
            let a = counter();
            boot::stall(Duration::from_millis(20));
            let b = counter();
            (b.wrapping_sub(a) * 50).max(1)
        });
        log::debug!("clock: {} MHz", hz / 1_000_000);
        Self {
            start: counter(),
            hz,
        }
    }

    pub fn micros(&self) -> u64 {
        let ticks = counter().wrapping_sub(self.start) as u128;
        (ticks * 1_000_000 / self.hz as u128) as u64
    }

    /// Time since the counter started, roughly since reset: systemd's `LoaderTime*USec` base.
    pub fn since_reset_micros(&self) -> u64 {
        (counter() as u128 * 1_000_000 / self.hz as u128) as u64
    }

    pub fn now(&self) -> f32 {
        self.micros() as f32 / 1_000_000.0
    }
}
