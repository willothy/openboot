//! `openboot.toml`, read from the directory openboot was loaded from.
//! See `examples/openboot.toml` for every option.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Seconds before the default entry boots; 0 waits forever, -1 boots immediately.
    pub timeout: i32,
    pub default: DefaultEntry,
    /// Write `openboot.log` next to the binary before each boot.
    pub log: bool,
    pub display: Display,
    pub scan: Scan,
    #[serde(rename = "entry")]
    pub entries: Vec<ManualEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum DefaultEntry {
    /// 1-based position in the menu.
    Index(usize),
    /// `"last"`, or a substring of an entry's title or path.
    Name(String),
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Display {
    /// `"max"`, `"keep"`, or `"<width>x<height>"`.
    pub resolution: String,
    pub scale: Option<f32>,
    pub animations: bool,
    pub accent: Option<String>,
    pub clock: bool,
    /// Directory of PNG icons (rEFInd theme names work), relative to openboot's directory.
    pub icons: String,
    /// Put icons on app-style tiles instead of drawing them bare.
    pub icon_backdrop: bool,
    /// PNG drawn behind the menu, scaled to cover the screen.
    pub background: Option<String>,
    /// Darkening applied to the background image, 0.0 to 1.0.
    pub background_dim: f32,
}

#[derive(Debug, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Bls,
    Uki,
    Loaders,
    Kernels,
    Fallback,
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Scan {
    pub sources: Vec<Source>,
    /// Load filesystem drivers from `drivers/` and `drivers_<arch>/`.
    pub drivers: bool,
    /// Hide entries whose title or path contains any of these.
    pub hide: Vec<String>,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct ManualEntry {
    pub title: String,
    /// Path of the EFI binary or kernel.
    pub loader: String,
    /// Volume label to load from; defaults to openboot's own volume.
    pub volume: Option<String>,
    #[serde(default)]
    pub initrd: Vec<String>,
    pub options: Option<String>,
    /// Icon id such as `"arch"`, or a path to a PNG.
    pub icon: Option<String>,
}

pub enum Resolution {
    Max,
    Keep,
    Exact(usize, usize),
}

impl Default for Config {
    fn default() -> Self {
        Self {
            timeout: 5,
            default: DefaultEntry::Name(String::from("last")),
            log: false,
            display: Display::default(),
            scan: Scan::default(),
            entries: Vec::new(),
        }
    }
}

impl Default for Display {
    fn default() -> Self {
        Self {
            resolution: String::from("max"),
            scale: None,
            animations: true,
            accent: None,
            clock: true,
            icons: String::from("icons"),
            icon_backdrop: false,
            background: None,
            background_dim: 0.35,
        }
    }
}

impl Default for Scan {
    fn default() -> Self {
        Self {
            sources: vec![
                Source::Bls,
                Source::Uki,
                Source::Loaders,
                Source::Kernels,
                Source::Fallback,
            ],
            drivers: true,
            hide: Vec::new(),
        }
    }
}

impl Config {
    /// Parses `text`, falling back to defaults and returning the error on failure.
    pub fn parse(text: &str) -> (Self, Option<String>) {
        match toml::from_str(text) {
            Ok(cfg) => (cfg, None),
            Err(e) => {
                let msg = alloc::format!("openboot.toml: {}", e.message());
                log::warn!("{msg}");
                (Self::default(), Some(msg))
            }
        }
    }

    pub fn scans(&self, s: Source) -> bool {
        self.scan.sources.contains(&s)
    }

    pub fn resolution(&self) -> Resolution {
        match self.display.resolution.as_str() {
            "max" => Resolution::Max,
            "keep" => Resolution::Keep,
            s => s
                .split_once(['x', 'X'])
                .and_then(|(w, h)| {
                    Some(Resolution::Exact(
                        w.trim().parse().ok()?,
                        h.trim().parse().ok()?,
                    ))
                })
                .unwrap_or(Resolution::Max),
        }
    }
}
