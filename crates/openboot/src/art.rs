//! PNG artwork discovery, compatible with rEFInd themes.
//!
//! An entry's icon is the first of: an explicit `icon = "*.png"` on a manual
//! entry; a PNG beside the loader (`grubx64.png`, `vmlinuz-linux.png`); or
//! `os_<id>.png` / `<id>.png` in the icon directory; then the built-in OS
//! icons. Tools use rEFInd's `func_*.png` names. Without a match the UI draws a
//! monogram tile.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use openboot_gfx::image::Image;
use openboot_gfx::ui::Tool;
use uefi::Handle;

use crate::fs::{Volume, join};
use crate::scan::{BootEntry, Origin};

mod builtin {
    include!(concat!(env!("OUT_DIR"), "/builtin_icons.rs"));
}

const MAX_FILE: u64 = 16 << 20;
const MAX_ICON: u32 = 1024;
const MAX_BACKGROUND: u32 = 4096;

pub struct Art {
    origin: Handle,
    icon_dir: String,
    base_dir: String,
    cache: BTreeMap<(usize, String), Option<Image>>,
}

fn aliases(id: &str) -> &'static [&'static str] {
    match id {
        "windows" => &["win", "win8", "windows"],
        "macos" => &["mac", "macos"],
        "shell" => &["shell"],
        "efi" => &["unknown"],
        "opensuse" => &["suse", "opensuse"],
        "rhel" => &["redhat", "rhel"],
        "linuxmint" | "mint" => &["mint", "linuxmint"],
        "systemd-boot" => &["systemd"],
        _ => &[],
    }
}

/// `\EFI\fedora\grubx64.efi` -> `\EFI\fedora\grubx64.png`; `\vmlinuz-linux` -> `\vmlinuz-linux.png`.
fn beside(path: &str) -> String {
    let lower = path.to_ascii_lowercase();
    match lower.strip_suffix(".efi") {
        Some(_) => format!("{}.png", &path[..path.len() - 4]),
        None => format!("{path}.png"),
    }
}

impl Art {
    /// `icon_dir` and relative paths resolve against openboot's own directory.
    pub fn new(origin: &Origin, icon_dir: &str) -> Self {
        let base_dir = String::from(origin.dir());
        Self {
            origin: origin.device,
            icon_dir: resolve(&base_dir, icon_dir),
            base_dir,
            cache: BTreeMap::new(),
        }
    }

    fn load(&mut self, device: Handle, path: &str, max: u32) -> Option<Image> {
        let key = (device.as_ptr() as usize, path.to_ascii_lowercase());
        if let Some(hit) = self.cache.get(&key) {
            return hit.clone();
        }
        let img = Volume::open(device).ok().and_then(|mut v| {
            let size = v.file_size(path)?;
            if size > MAX_FILE {
                log::warn!("{path}: {size} bytes is too large for an image");
                return None;
            }
            let bytes = v.read_all(path, |_, _| {})?;
            match Image::decode_png_limited(&bytes, max) {
                Ok(img) => {
                    log::info!("image {path}: {}x{}", img.width, img.height);
                    Some(img)
                }
                Err(e) => {
                    log::warn!("{path}: {e:?}");
                    None
                }
            }
        });
        self.cache.insert(key, img.clone());
        img
    }

    fn theme(&mut self, names: &[String]) -> Option<Image> {
        let dir = self.icon_dir.clone();
        names
            .iter()
            .find_map(|n| self.load(self.origin, &join(&dir, n), MAX_ICON))
    }

    fn builtin(&mut self, names: &[String]) -> Option<Image> {
        let (name, bytes) = names.iter().find_map(|n| {
            builtin::ICONS
                .iter()
                .find(|(b, _)| b.eq_ignore_ascii_case(n))
        })?;
        let key = (0, format!("builtin:{name}"));
        if let Some(hit) = self.cache.get(&key) {
            return hit.clone();
        }
        let img = Image::decode_png_limited(bytes, MAX_ICON).ok();
        self.cache.insert(key, img.clone());
        img
    }

    pub fn entry(&mut self, e: &BootEntry) -> Option<Image> {
        if let Some(p) = &e.icon_path {
            let path = resolve(&self.base_dir, p);
            return self
                .load(self.origin, &path, MAX_ICON)
                .or_else(|| self.load(e.device, &path, MAX_ICON));
        }
        if let Some(img) = self.load(e.device, &beside(&e.path), MAX_ICON) {
            return Some(img);
        }
        let id = e.os.to_ascii_lowercase();
        let mut names: Vec<String> = Vec::new();
        names.push(format!("os_{id}.png"));
        names.extend(aliases(&id).iter().map(|a| format!("os_{a}.png")));
        names.push(format!("{id}.png"));
        self.theme(&names).or_else(|| self.builtin(&names))
    }

    pub fn tool(&mut self, t: Tool) -> Option<Image> {
        let names: &[&str] = match t {
            Tool::Restart => &["func_reset.png", "restart.png"],
            Tool::Shutdown => &["func_shutdown.png", "shutdown.png"],
            Tool::Firmware => &["func_firmware.png", "firmware.png"],
        };
        let names: Vec<String> = names.iter().map(|n| String::from(*n)).collect();
        self.theme(&names)
    }

    pub fn background(&mut self, path: &str) -> Option<Image> {
        let path = resolve(&self.base_dir, path);
        self.load(self.origin, &path, MAX_BACKGROUND)
    }
}

/// Absolute (`\...` or `/...`) paths stay on openboot's volume; others are relative to `base`.
fn resolve(base: &str, p: &str) -> String {
    let p = p.replace('/', "\\");
    if p.starts_with('\\') {
        p
    } else {
        join(base, &p)
    }
}
