use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use uefi::Status;
use uefi::boot;
use uefi::proto::device_path::DevicePath;
use uefi::proto::device_path::build::{self, DevicePathBuilder};
use uefi::proto::loaded_image::LoadedImage;
use uefi::{CString16, Handle};

use crate::fs::{Volume, open_shared};

/// An image loaded into memory and ready to start.
pub struct Loaded {
    image: Handle,
    _options: Option<CString16>,
}

/// The full device path for `path` on `device`, so the started image can find
/// files relative to itself (shim, GRUB and systemd-boot rely on this).
pub fn device_path(device: Handle, path: &str, storage: &mut Vec<u8>) -> Result<(), String> {
    let dp = open_shared::<DevicePath>(device)
        .map_err(|e| format!("no device path ({:?})", e.status()))?;
    let path16 = CString16::try_from(path).map_err(|_| String::from("path is not valid UCS-2"))?;
    let mut b = DevicePathBuilder::with_vec(storage);
    for node in dp.node_iter() {
        b = b.push(&node).map_err(|e| format!("device path: {e:?}"))?;
    }
    b.push(&build::media::FilePath { path_name: &path16 })
        .and_then(|b| b.finalize())
        .map_err(|e| format!("device path: {e:?}"))?;
    Ok(())
}

fn as_device_path(storage: &[u8]) -> Result<&DevicePath, String> {
    <&DevicePath>::try_from(storage).map_err(|_| String::from("malformed device path"))
}

/// Reads `path` in chunks (reporting progress as a fraction) and loads it as an image.
pub fn load(
    device: Handle,
    path: &str,
    options: Option<&str>,
    mut progress: impl FnMut(f32),
) -> Result<Loaded, String> {
    let mut vol =
        Volume::open(device).map_err(|e| format!("can't open volume ({:?})", e.status()))?;
    let data = vol
        .read_all(path, |done, total| {
            progress(if total == 0 {
                1.0
            } else {
                done as f32 / total as f32
            })
        })
        .ok_or_else(|| format!("can't read {path}"))?;
    let mut dp = Vec::new();
    device_path(device, path, &mut dp)?;
    let image = crate::secureboot::load_image(&data, as_device_path(&dp)?)
        .map_err(|e| describe(e.status()))?;
    drop(data);

    let options = match options.filter(|o| !o.is_empty()) {
        Some(o) => {
            let o16 =
                CString16::try_from(o).map_err(|_| String::from("options are not valid UCS-2"))?;
            let mut li = boot::open_protocol_exclusive::<LoadedImage>(image)
                .map_err(|e| format!("{:?}", e.status()))?;
            let bytes = o16.num_bytes() as u32;
            // SAFETY: `o16` is stored in the returned `Loaded`, so it outlives the
            // image's use of its load options during `start_image`.
            unsafe { li.set_load_options(o16.as_ptr().cast(), bytes) };
            log::info!("options: {o}");
            Some(o16)
        }
        None => None,
    };
    Ok(Loaded {
        image,
        _options: options,
    })
}

fn describe(s: Status) -> String {
    if crate::secureboot::is_rejection(s) {
        String::from("rejected by Secure Boot (not signed by a trusted key)")
    } else {
        format!("{s:?}")
    }
}

/// Starts the image. Returns only if it exits back to us.
pub fn start(loaded: Loaded) -> Result<(), String> {
    let r = boot::start_image(loaded.image).map_err(|e| describe(e.status()));
    drop(loaded._options);
    r
}
