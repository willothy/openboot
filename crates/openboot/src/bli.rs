//! systemd's Boot Loader Interface (<https://systemd.io/BOOT_LOADER_INTERFACE/>).
//!
//! Exporting these variables lets `bootctl status`, `systemd-analyze` and
//! `gpt-auto` see which loader booted the system, from which partition, and how
//! long it took. Reading them lets `bootctl set-default`, `bootctl set-oneshot`,
//! `bootctl set-timeout` and `systemctl reboot --boot-loader-entry=…` /
//! `--boot-loader-menu=…` steer openboot. Boot counting reports the renamed
//! entry in `LoaderBootCountPath` for `systemd-bless-boot`.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use uefi::proto::device_path::DevicePath;
use uefi::proto::device_path::DevicePathNodeEnum;
use uefi::proto::device_path::media::PartitionSignature;
use uefi::runtime::{self, VariableAttributes, VariableVendor};
use uefi::{CStr16, cstr16, guid};

use crate::clock::Clock;
use crate::fs::open_shared;
use crate::scan::Origin;

const LOADER: VariableVendor = VariableVendor(guid!("4a67b082-0a4c-41cf-b6c7-440b29bb8c4f"));

const FEATURE_CONFIG_TIMEOUT: u64 = 1 << 0;
const FEATURE_CONFIG_TIMEOUT_ONE_SHOT: u64 = 1 << 1;
const FEATURE_ENTRY_DEFAULT: u64 = 1 << 2;
const FEATURE_ENTRY_ONESHOT: u64 = 1 << 3;
const FEATURE_BOOT_COUNTING: u64 = 1 << 4;
const FEATURE_LOAD_DRIVER: u64 = 1 << 7;
const FEATURE_SORT_KEY: u64 = 1 << 8;
const FEATURE_SAVED_ENTRY: u64 = 1 << 9;

/// Whether the default is `@saved`, so each boot records its entry.
static SAVE_LAST_BOOTED: AtomicBool = AtomicBool::new(false);

fn volatile() -> VariableAttributes {
    VariableAttributes::BOOTSERVICE_ACCESS | VariableAttributes::RUNTIME_ACCESS
}

fn utf16z(s: &str) -> Vec<u8> {
    s.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn set_raw(name: &CStr16, data: &[u8]) {
    if let Err(e) = runtime::set_variable(name, &LOADER, volatile(), data) {
        log::debug!("can't set {name}: {:?}", e.status());
    }
}

fn set_persistent_str(name: &CStr16, value: &str) {
    let attrs = volatile() | VariableAttributes::NON_VOLATILE;
    if get_str(name).as_deref() == Some(value) {
        return;
    }
    if let Err(e) = runtime::set_variable(name, &LOADER, attrs, &utf16z(value)) {
        log::warn!("can't set {name}: {:?}", e.status());
    }
}

fn set_str(name: &CStr16, value: &str) {
    set_raw(name, &utf16z(value));
}

fn get_str(name: &CStr16) -> Option<String> {
    let (data, _) = runtime::get_variable_boxed(name, &LOADER).ok()?;
    let units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    Some(String::from_utf16_lossy(&units))
}

/// Reads and deletes a one-shot variable.
fn take_str(name: &CStr16) -> Option<String> {
    let v = get_str(name)?;
    if let Err(e) = runtime::delete_variable(name, &LOADER) {
        log::warn!("can't clear {name}: {:?}", e.status());
    }
    Some(v)
}

/// The GPT partition GUID of the partition `device` is on, uppercase as systemd-boot writes it.
fn partition_uuid(device: uefi::Handle) -> Option<String> {
    let dp = open_shared::<DevicePath>(device).ok()?;
    dp.node_iter().find_map(|node| match node.as_enum() {
        Ok(DevicePathNodeEnum::MediaHardDrive(hd)) => match hd.partition_signature() {
            PartitionSignature::Guid(g) => Some(g.to_string().to_ascii_uppercase()),
            _ => None,
        },
        _ => None,
    })
}

/// Called as early as possible: start-up time, loader and firmware identity, and the ESP.
pub fn init(clock: &Clock, origin: &Origin) {
    set_str(
        cstr16!("LoaderTimeInitUSec"),
        &clock.since_reset_micros().to_string(),
    );
    set_str(
        cstr16!("LoaderInfo"),
        concat!("openboot ", env!("CARGO_PKG_VERSION")),
    );
    let rev = uefi::system::firmware_revision();
    set_str(
        cstr16!("LoaderFirmwareInfo"),
        &format!(
            "{} {}.{:02}",
            uefi::system::firmware_vendor(),
            rev >> 16,
            rev & 0xffff
        ),
    );
    let uefi_rev = uefi::system::uefi_revision();
    set_str(
        cstr16!("LoaderFirmwareType"),
        &format!("UEFI {}.{:02}", uefi_rev.major(), uefi_rev.minor()),
    );
    let features = FEATURE_CONFIG_TIMEOUT
        | FEATURE_CONFIG_TIMEOUT_ONE_SHOT
        | FEATURE_ENTRY_DEFAULT
        | FEATURE_ENTRY_ONESHOT
        | FEATURE_BOOT_COUNTING
        | FEATURE_LOAD_DRIVER
        | FEATURE_SORT_KEY
        | FEATURE_SAVED_ENTRY;
    set_raw(cstr16!("LoaderFeatures"), &features.to_le_bytes());
    set_str(cstr16!("LoaderImageIdentifier"), &origin.path);
    if let Some(uuid) = partition_uuid(origin.device) {
        set_str(cstr16!("LoaderDevicePartUUID"), &uuid);
    }
}

/// Every entry openboot can boot, by Boot Loader Specification id.
pub fn set_entries<'a>(ids: impl Iterator<Item = &'a str>) {
    let data: Vec<u8> = ids.flat_map(utf16z).collect();
    set_raw(cstr16!("LoaderEntries"), &data);
}

/// Recorded just before the chosen image is started.
pub fn selected(clock: &Clock, id: &str) {
    set_str(cstr16!("LoaderEntrySelected"), id);
    if SAVE_LAST_BOOTED.load(Ordering::Relaxed) {
        set_persistent_str(cstr16!("LoaderEntryLastBooted"), id);
    }
    set_str(
        cstr16!("LoaderTimeExecUSec"),
        &clock.since_reset_micros().to_string(),
    );
}

/// Has each boot record its entry for `@saved` to pick next time, and returns
/// the entry the last boot recorded.
pub fn use_saved() -> Option<String> {
    SAVE_LAST_BOOTED.store(true, Ordering::Relaxed);
    get_str(cstr16!("LoaderEntryLastBooted")).map(|s| s.to_ascii_lowercase())
}

/// Where a counted entry's file now is, so `systemd-bless-boot` can find it
/// and drop the counter once the system has booted successfully.
pub fn boot_count_path(path: &str) {
    set_str(cstr16!("LoaderBootCountPath"), path);
}

/// What the running OS asked of this boot.
#[derive(Debug, Default)]
pub struct Requests {
    /// `bootctl set-oneshot`, `systemctl reboot --boot-loader-entry=`: an id glob, consumed.
    pub oneshot: Option<String>,
    /// `bootctl set-default`: an id glob.
    pub default: Option<String>,
    /// `bootctl set-default @saved`: boot whatever booted last.
    pub saved: bool,
    /// `bootctl set-timeout`, in openboot's terms (seconds; 0 waits; -1 boots at once).
    pub timeout: Option<i32>,
    /// `systemctl reboot --boot-loader-menu=`: show the menu, with this timeout; consumed.
    pub timeout_oneshot: Option<i32>,
}

pub fn requests() -> Requests {
    let default = get_str(cstr16!("LoaderEntryDefault")).map(|s| s.to_ascii_lowercase());
    let saved = default.as_deref() == Some("@saved");
    let r = Requests {
        oneshot: take_str(cstr16!("LoaderEntryOneShot")).map(|s| s.to_ascii_lowercase()),
        default: default.filter(|_| !saved),
        saved,
        timeout: get_str(cstr16!("LoaderConfigTimeout")).and_then(|v| parse_timeout(&v)),
        timeout_oneshot: take_str(cstr16!("LoaderConfigTimeoutOneShot")).and_then(|v| {
            match parse_timeout(&v) {
                Some(t) if t > 0 => Some(t),
                Some(_) => Some(0),
                None => None,
            }
        }),
    };
    if r.oneshot.is_some()
        || r.default.is_some()
        || r.saved
        || r.timeout.is_some()
        || r.timeout_oneshot.is_some()
    {
        log::info!("boot loader interface: {r:?}");
    }
    r
}

/// systemd-boot's timeout values in openboot's convention.
pub fn parse_timeout(v: &str) -> Option<i32> {
    match v {
        "menu-force" => Some(0),
        "menu-hidden" | "menu-disabled" => Some(-1),
        n => match n.parse::<u32>().ok()? {
            0 => Some(-1),
            n => Some(n.min(i32::MAX as u32) as i32),
        },
    }
}

/// Glob matching as systemd-boot does for entry ids: `*`, `?` and `[...]`, on lowercased input.
pub fn glob(pattern: &str, s: &str) -> bool {
    fn go(p: &[char], s: &[char]) -> bool {
        match p.split_first() {
            None => s.is_empty(),
            Some(('*', rest)) => (0..=s.len()).any(|i| go(rest, &s[i..])),
            Some(('?', rest)) => !s.is_empty() && go(rest, &s[1..]),
            Some(('[', rest)) => {
                let Some(end) = rest.iter().position(|&c| c == ']') else {
                    return !s.is_empty() && s[0] == '[' && go(rest, &s[1..]);
                };
                let (set, after) = (&rest[..end], &rest[end + 1..]);
                let Some(&c) = s.first() else { return false };
                let mut hit = false;
                let mut i = 0;
                while i < set.len() {
                    if i + 2 < set.len() && set[i + 1] == '-' {
                        hit |= set[i] <= c && c <= set[i + 2];
                        i += 3;
                    } else {
                        hit |= set[i] == c;
                        i += 1;
                    }
                }
                hit && go(after, &s[1..])
            }
            Some((c, rest)) => s.first() == Some(c) && go(rest, &s[1..]),
        }
    }
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let s: Vec<char> = s.to_lowercase().chars().collect();
    go(&p, &s)
}
