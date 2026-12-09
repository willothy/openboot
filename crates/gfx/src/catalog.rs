//! Default tile artwork keyed by `os-release` `ID` (or a few loader names).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::color::hex;
use crate::ui::Icon;

mod builtin {
    include!(concat!(env!("OUT_DIR"), "/builtin_icons.rs"));
}

/// The bundled rEFInd-style PNG icons, by file name (`os_arch.png`).
pub use builtin::ICONS;

const TABLE: &[(&str, &str, u32, u32)] = &[
    ("arch", "A", 0x2aa5e6, 0x0d5f94),
    ("alpine", "Al", 0x2f7fc8, 0x0d3d6e),
    ("cachyos", "C", 0x22d3b0, 0x0b7a6a),
    ("debian", "D", 0xe0335f, 0x8a0f33),
    ("elementary", "e", 0x5aa3e8, 0x2a5d9a),
    ("endeavouros", "E", 0xa65ee0, 0x5a2a9a),
    ("fedora", "F", 0x3c8ce0, 0x1a4b9a),
    ("gentoo", "G", 0x8a7cc8, 0x463c7a),
    ("kali", "K", 0x3a8fd8, 0x1a3f6e),
    ("linuxmint", "M", 0x9bd85a, 0x4a8a20),
    ("manjaro", "M", 0x3fd27a, 0x16804a),
    ("nixos", "N", 0x8ac4f0, 0x4a6ec8),
    ("opensuse", "S", 0x8fd04a, 0x3f7f1a),
    ("pop", "P", 0x5cd0dc, 0x1f8a98),
    ("rhel", "R", 0xf04a4a, 0x8a0f0f),
    ("rocky", "R", 0x2ad49a, 0x0d7a55),
    ("ubuntu", "U", 0xf47a3a, 0xb83a12),
    ("void", "V", 0x5fae8a, 0x2a6048),
    ("zorin", "Z", 0x3aa8f0, 0x165a9a),
    ("windows", "W", 0x2a9df0, 0x0a4fb0),
    ("macos", "M", 0xc8ccd6, 0x6a7080),
    ("shell", ">_", 0x5a6070, 0x2a2e38),
    ("systemd-boot", "sd", 0x50d08a, 0x1a6a4a),
    ("grub", "G", 0x7a8aa0, 0x3a4458),
    ("linux", "L", 0xf2c14a, 0xb37a10),
];

/// Icon for an `os-release` style ID, falling back to the first letter of `title`.
pub fn icon(id: &str, title: &str) -> Icon {
    let id = id.trim().trim_matches('"');
    let key = id.split(['-', '_']).next().unwrap_or(id);
    for &(name, mono, top, bottom) in TABLE {
        if name.eq_ignore_ascii_case(id) || name.eq_ignore_ascii_case(key) {
            return Icon {
                monogram: String::from(mono),
                top: hex(top),
                bottom: hex(bottom),
            };
        }
    }
    let mono = title
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| String::from("?"));
    Icon {
        monogram: mono,
        top: hex(0x6a7a96),
        bottom: hex(0x343c4e),
    }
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

/// File names an icon theme may use for `os`, most specific first:
/// `os_<id>.png`, rEFInd's aliases for it, then `<id>.png`.
pub fn icon_names(os: &str) -> Vec<String> {
    let id = os.to_ascii_lowercase();
    let mut names = Vec::new();
    names.push(format!("os_{id}.png"));
    names.extend(aliases(&id).iter().map(|a| format!("os_{a}.png")));
    names.push(format!("{id}.png"));
    names
}
