//! Secure Boot support.
//!
//! Images are loaded through the firmware's `LoadImage`, so with Secure Boot
//! enabled anything signed by a key in `db` just works. When openboot was
//! started by shim, loaders and kernels may instead be signed with a MOK or the
//! distribution's vendor key, which the firmware does not trust. For those we
//! ask shim to verify the exact buffer first, then load it while the firmware's
//! security protocols are wrapped so that only that verified buffer can pass a
//! failed firmware check (the same approach rEFInd takes). The original
//! handlers still run first, so measurements into the TPM are kept.

use core::cell::UnsafeCell;
use core::ffi::c_void;

use uefi::boot::{self, LoadImageSource, ScopedProtocol};
use uefi::proto::device_path::DevicePath;
use uefi::proto::shim::ShimLock;
use uefi::proto::unsafe_protocol;
use uefi::runtime::{self, VariableVendor};
use uefi::{CStr16, Handle, Status, cstr16};

use crate::fs::open_shared;

#[derive(Clone, Copy, Debug, Default)]
pub struct State {
    pub enabled: bool,
    pub setup_mode: bool,
    pub shim: bool,
}

fn read_u8(name: &CStr16) -> Option<u8> {
    let mut buf = [0u8; 1];
    runtime::get_variable(name, &VariableVendor::GLOBAL_VARIABLE, &mut buf)
        .ok()
        .map(|(d, _)| d.first().copied().unwrap_or(0))
}

fn shim() -> Option<ScopedProtocol<ShimLock>> {
    let handle = boot::get_handle_for_protocol::<ShimLock>().ok()?;
    open_shared::<ShimLock>(handle).ok()
}

pub fn state() -> State {
    State {
        enabled: read_u8(cstr16!("SecureBoot")) == Some(1),
        setup_mode: read_u8(cstr16!("SetupMode")) == Some(1),
        shim: shim().is_some(),
    }
}

/// Whether a load failure was a signature check rejecting the image.
pub fn is_rejection(s: Status) -> bool {
    matches!(s, Status::SECURITY_VIOLATION | Status::ACCESS_DENIED)
}

#[repr(C)]
#[unsafe_protocol("94ab2f58-1438-4ef1-9152-18941a3a0e68")]
struct Security2Arch {
    file_authentication: Auth2,
}

#[repr(C)]
#[unsafe_protocol("a46423e3-4617-49f1-b9ff-d1bfa9115839")]
struct SecurityArch {
    file_authentication_state: Auth1,
}

type Auth2 = unsafe extern "efiapi" fn(
    *const Security2Arch,
    *const c_void,
    *mut c_void,
    usize,
    u8,
) -> Status;
type Auth1 = unsafe extern "efiapi" fn(*const SecurityArch, u32, *const c_void) -> Status;

struct Override {
    auth2: Option<Auth2>,
    auth1: Option<Auth1>,
    buffer: usize,
    len: usize,
}

struct Global(UnsafeCell<Override>);

// SAFETY: boot services code runs single-threaded and the hooks are only
// installed for the duration of one `LoadImage` call.
unsafe impl Sync for Global {}

static OVERRIDE: Global = Global(UnsafeCell::new(Override {
    auth2: None,
    auth1: None,
    buffer: 0,
    len: 0,
}));

fn ovr() -> &'static mut Override {
    // SAFETY: see `Global`.
    unsafe { &mut *OVERRIDE.0.get() }
}

unsafe extern "efiapi" fn auth2_hook(
    this: *const Security2Arch,
    path: *const c_void,
    buffer: *mut c_void,
    size: usize,
    boot_policy: u8,
) -> Status {
    let o = ovr();
    let Some(orig) = o.auth2 else {
        return Status::SECURITY_VIOLATION;
    };
    // SAFETY: forwarding the firmware's own arguments to its original handler.
    let status = unsafe { orig(this, path, buffer, size, boot_policy) };
    if status.is_success() {
        return status;
    }
    if buffer as usize == o.buffer && size == o.len {
        log::info!("firmware rejected the image ({status:?}); accepting shim's verification");
        return Status::SUCCESS;
    }
    status
}

unsafe extern "efiapi" fn auth1_hook(
    this: *const SecurityArch,
    auth_status: u32,
    file: *const c_void,
) -> Status {
    let o = ovr();
    let Some(orig) = o.auth1 else {
        return Status::SECURITY_VIOLATION;
    };
    // SAFETY: forwarding the firmware's own arguments to its original handler.
    let status = unsafe { orig(this, auth_status, file) };
    if status.is_success() || o.len == 0 {
        return status;
    }
    Status::SUCCESS
}

/// Wraps the firmware security protocols while `f` runs, allowing exactly `verified`.
fn with_override<R>(verified: &[u8], f: impl FnOnce() -> R) -> R {
    let mut sec2 = boot::get_handle_for_protocol::<Security2Arch>()
        .ok()
        .and_then(|h| open_shared::<Security2Arch>(h).ok());
    let mut sec1 = boot::get_handle_for_protocol::<SecurityArch>()
        .ok()
        .and_then(|h| open_shared::<SecurityArch>(h).ok());
    let o = ovr();
    o.buffer = verified.as_ptr() as usize;
    o.len = verified.len();
    if let Some(p) = sec2.as_deref_mut() {
        o.auth2 = Some(p.file_authentication);
        p.file_authentication = auth2_hook;
    }
    if let Some(p) = sec1.as_deref_mut() {
        o.auth1 = Some(p.file_authentication_state);
        p.file_authentication_state = auth1_hook;
    }
    let r = f();
    if let (Some(p), Some(orig)) = (sec2.as_deref_mut(), o.auth2.take()) {
        p.file_authentication = orig;
    }
    if let (Some(p), Some(orig)) = (sec1.as_deref_mut(), o.auth1.take()) {
        p.file_authentication_state = orig;
    }
    o.buffer = 0;
    o.len = 0;
    r
}

/// Loads an image from memory, using shim's verification when shim is present.
pub fn load_image(data: &[u8], path: &DevicePath) -> uefi::Result<Handle> {
    let load = || {
        boot::load_image(
            boot::image_handle(),
            LoadImageSource::FromBuffer {
                buffer: data,
                file_path: Some(path),
            },
        )
    };
    if let Some(shim) = shim() {
        match shim.verify(data) {
            Ok(()) => {
                log::info!("shim verified the image");
                return with_override(data, load);
            }
            Err(e) => log::info!("shim did not verify the image: {:?}", e.status()),
        }
    }
    load()
}
