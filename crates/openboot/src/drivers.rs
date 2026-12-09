//! Loads UEFI drivers shipped next to openboot, e.g. ext4 or btrfs drivers, the
//! same way rEFInd's `drivers_<arch>` directory works.

use alloc::format;
use alloc::vec::Vec;

use uefi::boot::{self, LoadImageSource, SearchType};

use crate::fs::{join, Volume};
use crate::launch::device_path;
use crate::scan::{Origin, ARCH};

pub fn load(origin: &Origin) {
    let Ok(mut vol) = Volume::open(origin.device) else { return };
    let mut started = 0;
    for dir in [join(origin.dir(), "drivers"), join(origin.dir(), &format!("drivers_{ARCH}"))] {
        for f in vol.list(&dir) {
            if f.is_dir || !f.name.to_ascii_lowercase().ends_with(".efi") {
                continue;
            }
            let path = join(&dir, &f.name);
            let Some(data) = vol.read_all(&path, |_, _| {}) else { continue };
            let mut dp = Vec::new();
            if device_path(origin.device, &path, &mut dp).is_err() {
                continue;
            }
            let Ok(dp) = <&uefi::proto::device_path::DevicePath>::try_from(dp.as_slice()) else { continue };
            let image = boot::load_image(
                boot::image_handle(),
                LoadImageSource::FromBuffer {
                    buffer: &data,
                    file_path: Some(dp),
                },
            );
            match image.and_then(boot::start_image) {
                Ok(()) => {
                    log::info!("driver {path} started");
                    started += 1;
                }
                Err(e) => log::warn!("driver {path}: {:?}", e.status()),
            }
        }
    }
    if started > 0 {
        connect_all();
    }
}

fn connect_all() {
    let Ok(handles) = boot::locate_handle_buffer(SearchType::AllHandles) else { return };
    for &h in handles.iter() {
        let _ = boot::connect_controller(h, &[], None, true);
    }
}
