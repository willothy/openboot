use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use uefi::proto::device_path::DevicePathNodeEnum;
use uefi::proto::loaded_image::LoadedImage;
use uefi::runtime::{self, ResetType, VariableAttributes, VariableVendor};
use uefi::{Status, boot, cstr16, guid};

use crate::scan::Origin;

const VENDOR: VariableVendor = VariableVendor(guid!("6f9a3b0e-7d2c-4e1a-9b58-1c0d4e7a2f63"));
const OS_INDICATION_BOOT_TO_FW_UI: u64 = 1;

pub fn origin() -> Option<Origin> {
    let li = boot::open_protocol_exclusive::<LoadedImage>(boot::image_handle()).ok()?;
    let device = li.device()?;
    let mut path = String::new();
    for node in li.file_path()?.node_iter() {
        if let Ok(DevicePathNodeEnum::MediaFilePath(fp)) = node.as_enum() {
            let units: Vec<u16> = fp
                .path_name()
                .to_vec()
                .into_iter()
                .take_while(|&c| c != 0)
                .collect();
            let part = String::from_utf16_lossy(&units);
            if !path.is_empty() && !path.ends_with('\\') && !part.starts_with('\\') {
                path.push('\\');
            }
            path.push_str(&part);
        }
    }
    if !path.starts_with('\\') {
        path.insert(0, '\\');
    }
    Some(Origin { device, path })
}

pub fn last_entry() -> Option<String> {
    let (data, _) = runtime::get_variable_boxed(cstr16!("OpenbootLastEntry"), &VENDOR).ok()?;
    String::from_utf8(data.into_vec()).ok()
}

pub fn remember(key: &str) {
    let attrs = VariableAttributes::NON_VOLATILE
        | VariableAttributes::BOOTSERVICE_ACCESS
        | VariableAttributes::RUNTIME_ACCESS;
    if last_entry().as_deref() == Some(key) {
        return;
    }
    if let Err(e) =
        runtime::set_variable(cstr16!("OpenbootLastEntry"), &VENDOR, attrs, key.as_bytes())
    {
        log::warn!("can't save last entry: {:?}", e.status());
    }
}

fn read_u64(name: &uefi::CStr16) -> Option<u64> {
    let mut buf = [0u8; 8];
    let (data, _) = runtime::get_variable(name, &VariableVendor::GLOBAL_VARIABLE, &mut buf).ok()?;
    let mut v = [0u8; 8];
    v[..data.len().min(8)].copy_from_slice(&data[..data.len().min(8)]);
    Some(u64::from_le_bytes(v))
}

pub fn firmware_setup_supported() -> bool {
    read_u64(cstr16!("OsIndicationsSupported"))
        .is_some_and(|v| v & OS_INDICATION_BOOT_TO_FW_UI != 0)
}

pub fn reboot_to_firmware() -> Result<(), String> {
    let v = read_u64(cstr16!("OsIndications")).unwrap_or(0) | OS_INDICATION_BOOT_TO_FW_UI;
    let attrs = VariableAttributes::NON_VOLATILE
        | VariableAttributes::BOOTSERVICE_ACCESS
        | VariableAttributes::RUNTIME_ACCESS;
    runtime::set_variable(
        cstr16!("OsIndications"),
        &VariableVendor::GLOBAL_VARIABLE,
        attrs,
        &v.to_le_bytes(),
    )
    .map_err(|e| format!("can't request firmware setup: {:?}", e.status()))?;
    reset(ResetType::COLD)
}

pub fn reset(kind: ResetType) -> ! {
    runtime::reset(kind, Status::SUCCESS, None);
    loop {
        boot::stall(core::time::Duration::from_secs(1));
    }
}

/// e.g. `Wed 9 Dec  00:41`, from the RTC as the firmware reports it.
pub fn clock_text() -> Option<String> {
    let t = runtime::get_time().ok()?;
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let (y, m, d) = (t.year() as i32, t.month() as i32, t.day() as i32);
    if !(1..=12).contains(&m) {
        return None;
    }
    const OFF: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let yy = if m < 3 { y - 1 } else { y };
    let wd = (yy + yy / 4 - yy / 100 + yy / 400 + OFF[(m - 1) as usize] + d).rem_euclid(7);
    Some(format!(
        "{} {} {}  {:02}:{:02}",
        DAYS[wd as usize],
        d,
        MONTHS[(m - 1) as usize],
        t.hour(),
        t.minute()
    ))
}
