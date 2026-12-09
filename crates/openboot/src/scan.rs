//! Boot entry discovery.
//!
//! Per volume, in order: Boot Loader Specification type #1 entries
//! (`\loader\entries\*.conf`), unified kernel images (`\EFI\Linux\*.efi`, named
//! from their `.osrel` section), vendor loaders under `\EFI\*`, EFI-stub
//! kernels with auto-detected initrds and command lines, macOS, and the
//! removable-media fallback loader.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use uefi::Handle;

use crate::fs::{Volume, file_name, join, parent};
use openboot_config::{Config, ManualEntry, Source};

#[cfg(target_arch = "x86_64")]
pub const ARCH: &str = "x64";
#[cfg(target_arch = "aarch64")]
pub const ARCH: &str = "aa64";

#[derive(Clone, Debug)]
pub struct BootEntry {
    /// The Boot Loader Specification id: the entry's file name, or `auto-*` for
    /// discovered firmware tools and OSes, as systemd-boot names them.
    pub id: String,
    pub title: String,
    pub subtitle: String,
    /// Icon id, usually an `os-release` `ID`.
    pub os: String,
    pub device: Handle,
    pub path: String,
    /// Load options passed to the image, e.g. a kernel command line.
    pub options: Option<String>,
    /// Explicit PNG icon, from a manual entry.
    pub icon_path: Option<String>,
    /// Entries of one family (a BLS `sort-key`, a UKI `ID`) share a tile, with
    /// the newest booting by default and the rest in a submenu.
    pub family: Option<String>,
    /// How this entry is labelled in its family's submenu, e.g. "Generation 42, ...".
    pub version: Option<String>,
    /// Boot counting (<https://systemd.io/AUTOMATIC_BOOT_ASSESSMENT/>), from a
    /// `+LEFT-DONE` suffix on the entry's file name.
    pub counter: Option<Counter>,
}

#[derive(Clone, Debug)]
pub struct Counter {
    /// The file carrying the counter: a `.conf` entry or a UKI.
    pub path: String,
    pub left: u32,
    pub done: u32,
}

impl Counter {
    /// The file's name once this boot is counted: one try fewer, one more done.
    pub fn next_name(&self) -> String {
        let name = file_name(&self.path);
        let (base, ext) = split_counter(name).0;
        format!(
            "{base}+{}-{}{ext}",
            self.left.saturating_sub(1),
            self.done.saturating_add(1)
        )
    }
}

/// Splits `name+LEFT-DONE.ext` (DONE optional) into (`name`, `.ext`) and the counts.
pub fn split_counter(file: &str) -> ((&str, &str), Option<(u32, u32)>) {
    let (stem, ext) = match file.rfind('.') {
        Some(at) => file.split_at(at),
        None => (file, ""),
    };
    let parsed = stem.rsplit_once('+').and_then(|(base, counts)| {
        let (left, done) = counts.split_once('-').unwrap_or((counts, "0"));
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if base.is_empty() || !digits(left) || !digits(done) {
            return None;
        }
        Some((base, (left.parse().ok()?, done.parse().ok()?)))
    });
    match parsed {
        Some((base, counts)) => ((base, ext), Some(counts)),
        None => ((stem, ext), None),
    }
}

/// A file name without its boot counter, as systemd-boot names entries.
fn without_counter(file: &str) -> String {
    let ((base, ext), _) = split_counter(file);
    format!("{base}{ext}")
}

fn counter(path: &str) -> Option<Counter> {
    let (left, done) = split_counter(file_name(path)).1?;
    Some(Counter {
        path: path.to_string(),
        left,
        done,
    })
}

impl BootEntry {
    /// A stable identity used to remember the last booted entry; boot counting
    /// renames files, so it leaves the counter out.
    pub fn key(&self, volume: &str) -> String {
        let path = join(parent(&self.path), &without_counter(file_name(&self.path)));
        format!("{volume}:{}", path.to_ascii_lowercase())
    }

    /// Boot counting gave up on this entry: it failed to boot every try it had.
    pub fn bad(&self) -> bool {
        self.counter.as_ref().is_some_and(|c| c.left == 0)
    }
}

/// Where openboot itself was loaded from.
pub struct Origin {
    pub device: Handle,
    pub path: String,
}

impl Origin {
    pub fn dir(&self) -> &str {
        parent(&self.path)
    }

    fn is(&self, device: Handle, path: &str) -> bool {
        self.device == device && self.path.eq_ignore_ascii_case(path)
    }
}

pub struct Found {
    pub entries: Vec<BootEntry>,
    /// Volume label for each entry, kept for `BootEntry::key`.
    pub labels: Vec<String>,
}

pub fn scan(volumes: &mut [Volume], origin: &Origin, cfg: &Config) -> Found {
    let mut found = Found {
        entries: Vec::new(),
        labels: Vec::new(),
    };
    for m in &cfg.entries {
        if let Some((e, label)) = manual(volumes, origin, m) {
            found.entries.push(e);
            found.labels.push(label);
        }
    }

    let order = {
        let mut idx: Vec<usize> = (0..volumes.len()).collect();
        idx.sort_by_key(|&i| volumes[i].handle != origin.device);
        idx
    };
    for i in order {
        let vol = &mut volumes[i];
        let mut s = VolumeScan {
            vol,
            origin,
            out: Vec::new(),
            sizes: Vec::new(),
            kernels_claimed: Vec::new(),
        };
        if cfg.scans(Source::Bls) {
            s.bls();
        }
        if cfg.scans(Source::Uki) {
            s.ukis();
        }
        if cfg.scans(Source::Loaders) {
            s.loaders();
            s.macos();
            s.shells();
        }
        if cfg.scans(Source::Kernels) {
            s.kernels();
        }
        if cfg.scans(Source::Fallback) {
            s.fallback();
        }
        let label = s.vol.label.clone();
        log::info!("volume {:?}: {} entries", label, s.out.len());
        for e in s.out {
            found.labels.push(label.clone());
            found.entries.push(e);
        }
    }

    let hidden = |e: &BootEntry| {
        cfg.scan
            .hide
            .iter()
            .any(|h| !h.is_empty() && (contains_ci(&e.title, h) || contains_ci(&e.path, h)))
    };
    let mut i = 0;
    while i < found.entries.len() {
        if hidden(&found.entries[i]) {
            found.entries.remove(i);
            found.labels.remove(i);
        } else {
            i += 1;
        }
    }
    found
}

/// Splits NixOS's systemd-boot titles, `NixOS (gaming) (Generation 42 NixOS 25.11 (Linux 6.18), built on ...)`,
/// into the name and the generation description.
fn split_generation(title: &str) -> Option<(String, String)> {
    let at = title.find(" (Generation ")?;
    let inner = title[at + 2..].strip_suffix(')')?;
    Some((title[..at].to_string(), inner.to_string()))
}

/// Splits a version label into what tells versions apart and the details, for
/// the two columns of the versions list:
/// `Generation 42 NixOS 26.05 (Linux 6.18.67), built on 2026-12-08` becomes
/// `Generation 42` and `Linux 6.18.67 · 2026-12-08`; lanzaboote's
/// `Generation 42, 2026-12-08 14:03:11` becomes `Generation 42` and the date.
pub fn version_columns(v: &str) -> (String, Option<String>) {
    let Some(rest) = v.strip_prefix("Generation ") else {
        return (v.to_string(), None);
    };
    let n_end = rest.find([' ', ',']).unwrap_or(rest.len());
    let name = format!("Generation {}", &rest[..n_end]);
    let rest = &rest[n_end..];
    let kernel = rest.find("(Linux ").and_then(|at| {
        let k = &rest[at + 1..];
        Some(&k[..k.find(')')?])
    });
    let date = match rest.find("built on ") {
        Some(at) => Some(rest[at + 9..].trim()),
        None => rest.strip_prefix(", ").map(str::trim),
    };
    let details: Vec<&str> = [kernel, date]
        .into_iter()
        .flatten()
        .filter(|d| !d.is_empty())
        .collect();
    (name, (!details.is_empty()).then(|| details.join(" · ")))
}

/// Groups entries of the same family on the same volume, each group newest first.
/// Groups keep the position of their first member.
pub fn group(entries: &[BootEntry]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        let existing = e.family.as_ref().and_then(|f| {
            groups.iter().position(|g| {
                let head = &entries[g[0]];
                head.device == e.device && head.family.as_ref() == Some(f)
            })
        });
        match existing {
            Some(g) => groups[g].push(i),
            None => groups.push(alloc::vec![i]),
        }
    }
    for g in &mut groups {
        g.sort_by(|&a, &b| newer_first(&entries[a], &entries[b]));
    }
    groups
}

/// Puts entries that failed boot counting last, so the newest one that boots
/// leads its group, then orders by the first number in the version (a NixOS generation, a kernel's
/// major version) descending, puts specialisations (a `specialisation` path, or a
/// longer title such as "NixOS (gaming)") after their base entry, then
/// falls back to a descending natural sort.
fn newer_first(a: &BootEntry, b: &BootEntry) -> core::cmp::Ordering {
    let label = |e: &BootEntry| {
        e.version
            .clone()
            .unwrap_or_else(|| String::from(file_name(&e.path)))
    };
    let (la, lb) = (label(a), label(b));
    let first_number = |s: &str| -> u64 {
        let digits: String = s
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(|c| c.is_ascii_digit())
            .collect();
        digits.parse().unwrap_or(0)
    };
    let special = |e: &BootEntry| contains_ci(&e.path, "specialisation");
    a.bad()
        .cmp(&b.bad())
        .then(first_number(&lb).cmp(&first_number(&la)))
        .then(special(a).cmp(&special(b)))
        .then(a.title.len().cmp(&b.title.len()))
        .then_with(|| version_cmp(&lb, &la))
}

fn manual(volumes: &mut [Volume], origin: &Origin, m: &ManualEntry) -> Option<(BootEntry, String)> {
    let vol = match &m.volume {
        Some(label) => volumes.iter().find(|v| v.label.eq_ignore_ascii_case(label)),
        None => volumes.iter().find(|v| v.handle == origin.device),
    };
    let Some(vol) = vol else {
        log::warn!("entry {:?}: volume {:?} not found", m.title, m.volume);
        return None;
    };
    let path = backslashes(&m.loader);
    let mut opts: Vec<String> = m
        .initrd
        .iter()
        .map(|i| format!("initrd={}", backslashes(i)))
        .collect();
    opts.extend(m.options.clone());
    let icon_path = m
        .icon
        .clone()
        .filter(|i| i.to_ascii_lowercase().ends_with(".png"));
    let os = match (&m.icon, &icon_path) {
        (Some(id), None) => id.clone(),
        _ => guess_os(&m.title),
    };
    Some((
        BootEntry {
            id: format!("manual-{}", m.title.to_ascii_lowercase().replace(' ', "-")),
            title: m.title.clone(),
            subtitle: format!("{} · {}", file_name(&path), display_label(&vol.label)),
            os,
            device: vol.handle,
            path,
            options: (!opts.is_empty()).then(|| opts.join(" ")),
            icon_path,
            family: None,
            version: None,
            counter: None,
        },
        vol.label.clone(),
    ))
}

struct VolumeScan<'a> {
    vol: &'a mut Volume,
    origin: &'a Origin,
    out: Vec<BootEntry>,
    /// Sizes of loaders already found, to spot the fallback loader being a copy.
    sizes: Vec<u64>,
    kernels_claimed: Vec<String>,
}

impl VolumeScan<'_> {
    fn label(&self) -> String {
        display_label(&self.vol.label)
    }

    /// Adds an entry unless it is openboot itself, returning it for further details.
    fn push(
        &mut self,
        title: String,
        detail: &str,
        os: String,
        path: String,
        options: Option<String>,
    ) -> Option<&mut BootEntry> {
        if self.origin.is(self.vol.handle, &path) {
            return None;
        }
        if let Some(sz) = self.vol.file_size(&path) {
            self.sizes.push(sz);
        }
        log::info!("  {title} -> {path}");
        self.out.push(BootEntry {
            id: file_name(&path).to_ascii_lowercase(),
            // The volume only matters when it isn't the one openboot runs from.
            subtitle: if self.vol.handle == self.origin.device {
                detail.to_string()
            } else {
                format!("{detail} · {}", self.label())
            },
            title,
            os,
            device: self.vol.handle,
            path,
            options,
            icon_path: None,
            family: None,
            version: None,
            counter: None,
        });
        self.out.last_mut()
    }

    fn bls(&mut self) {
        let dir = "\\loader\\entries";
        struct Found {
            title: String,
            detail: String,
            os: String,
            path: String,
            opts: Option<String>,
            sort: String,
            id: String,
            counter: Option<Counter>,
            family: String,
            version: Option<String>,
        }
        let mut found: Vec<Found> = Vec::new();
        for f in self.vol.list(dir) {
            if f.is_dir || !f.name.to_ascii_lowercase().ends_with(".conf") {
                continue;
            }
            let Some(text) = self.vol.read_string(&join(dir, &f.name), 16 * 1024) else {
                continue;
            };
            let bls = Bls::parse(&text);
            let (path, mut opts) = match (&bls.linux, &bls.efi) {
                (Some(linux), _) => {
                    let mut o: Vec<String> = bls
                        .initrd
                        .iter()
                        .map(|i| format!("initrd={}", backslashes(i)))
                        .collect();
                    o.extend(bls.options.clone());
                    (backslashes(linux), o)
                }
                (None, Some(efi)) => (backslashes(efi), bls.options.clone().into_iter().collect()),
                _ => continue,
            };
            if !self.vol.exists(&path) {
                log::warn!("{}: {} missing", f.name, path);
                continue;
            }
            self.kernels_claimed.push(path.to_ascii_lowercase());
            let title = bls
                .title
                .clone()
                .unwrap_or_else(|| f.name.trim_end_matches(".conf").to_string());
            let (title, version) = match split_generation(&title) {
                Some((t, g)) => (t, Some(g)),
                None => (title, bls.version.clone()),
            };
            let detail = match &version {
                Some(v) if v.starts_with("Generation") => generation_detail(v),
                Some(v) => format!("Linux {}", trim_arch(v)),
                None => kernel_detail(file_name(&path)),
            };
            let sort = version
                .clone()
                .unwrap_or_else(|| file_name(&path).to_string());
            let os = match (guess_os(&title), &bls.sort_key) {
                (g, Some(k)) if g == "linux" => k.clone(),
                (g, _) => g,
            };
            let opts = (!opts.is_empty()).then(|| core::mem::take(&mut opts).join(" "));
            let family = bls.sort_key.clone().unwrap_or_else(|| title.clone());
            found.push(Found {
                title,
                detail,
                os,
                path,
                opts,
                sort,
                id: without_counter(&f.name).to_ascii_lowercase(),
                counter: counter(&join(dir, &f.name)),
                family,
                version,
            });
        }
        found.sort_by(|a, b| version_cmp(&b.sort, &a.sort));
        for f in found {
            if let Some(e) = self.push(f.title, &f.detail, f.os, f.path, f.opts) {
                e.id = f.id;
                e.counter = f.counter;
                e.family = Some(f.family);
                e.version = f.version;
            }
        }
    }

    fn ukis(&mut self) {
        let dir = "\\EFI\\Linux";
        for f in self.vol.list(dir) {
            if f.is_dir || !f.name.to_ascii_lowercase().ends_with(".efi") {
                continue;
            }
            let path = join(dir, &f.name);
            let osrel = pe_section(self.vol, &path, ".osrel")
                .map(|b| OsRelease::parse(&String::from_utf8_lossy(&b)));
            let Some(r) = osrel else {
                self.push(
                    f.name.trim_end_matches(".efi").to_string(),
                    "Unified kernel image",
                    String::from("linux"),
                    path,
                    None,
                );
                continue;
            };
            let mut title = r.pretty_name.or(r.name).unwrap_or_else(|| f.name.clone());
            let mut version = r.version_id;
            // Lanzaboote puts the generation in PRETTY_NAME as "<label> (<VERSION_ID>)".
            if let Some(v) = &version
                && let Some(t) = title.strip_suffix(&format!(" ({v})"))
            {
                title = t.to_string();
                if let Some((t, v)) = lanzaboote_label(&title, v) {
                    title = t;
                    version = Some(v);
                }
            }
            let id = r.id.unwrap_or_else(|| String::from("linux"));
            let os = match guess_os(&title) {
                g if g == "linux" => id.clone(),
                g => g,
            };
            let uname = pe_section(self.vol, &path, ".uname")
                .map(|b| {
                    String::from_utf8_lossy(&b)
                        .trim_end_matches('\0')
                        .trim()
                        .to_string()
                })
                .filter(|u| !u.is_empty());
            let detail = match (&version, uname) {
                (Some(v), _) if v.starts_with("Generation") => generation_detail(v),
                (_, Some(u)) => format!("Linux {}", trim_arch(&u)),
                (Some(v), None) => format!("Version {v}"),
                (None, None) => String::from("Unified kernel image"),
            };
            if let Some(e) = self.push(title, &detail, os, path, None) {
                e.family = Some(id);
                e.version = version;
                e.id = without_counter(&e.id);
                e.counter = counter(&e.path);
            }
        }
    }

    fn loaders(&mut self) {
        let own_dir = self.origin.dir().to_ascii_lowercase();
        for d in self.vol.list("\\EFI") {
            if !d.is_dir {
                continue;
            }
            let lower = d.name.to_ascii_lowercase();
            // \EFI\nixos holds kernels and initrds for BLS entries and lanzaboote, not loaders.
            if matches!(lower.as_str(), "boot" | "linux" | "tools" | "nixos") {
                continue;
            }
            let dir = join("\\EFI", &d.name);
            if self.vol.handle == self.origin.device && dir.to_ascii_lowercase() == own_dir {
                continue;
            }
            if lower == "microsoft" {
                let p = "\\EFI\\Microsoft\\Boot\\bootmgfw.efi";
                if self.vol.exists(p)
                    && let Some(e) = self.push(
                        String::from("Windows"),
                        "Windows Boot Manager",
                        String::from("windows"),
                        p.to_string(),
                        None,
                    )
                {
                    e.id = String::from("auto-windows");
                }
                continue;
            }
            let files: Vec<String> = self
                .vol
                .list(&dir)
                .into_iter()
                .filter(|f| !f.is_dir && f.name.to_ascii_lowercase().ends_with(".efi"))
                .map(|f| f.name)
                .filter(|n| !is_helper(n))
                .filter(|n| {
                    !self
                        .kernels_claimed
                        .contains(&join(&dir, n).to_ascii_lowercase())
                })
                .collect();
            let has_shim = files
                .iter()
                .any(|n| n.to_ascii_lowercase().starts_with("shim"));
            for name in &files {
                let l = name.to_ascii_lowercase();
                if has_shim && l.starts_with("grub") {
                    continue;
                }
                if l.starts_with("shim") && !l.contains(ARCH) && files.len() > 1 {
                    continue;
                }
                let (title, os) = loader_identity(&d.name, name);
                let has_grub = files
                    .iter()
                    .any(|n| n.to_ascii_lowercase().starts_with("grub"));
                let detail = loader_detail(name, has_grub);
                self.push(title, &detail, os, join(&dir, name), None);
            }
        }
    }

    fn macos(&mut self) {
        let p = "\\System\\Library\\CoreServices\\boot.efi";
        if self.vol.exists(p)
            && let Some(e) = self.push(
                String::from("macOS"),
                "Apple boot loader",
                String::from("macos"),
                p.to_string(),
                None,
            )
        {
            e.id = String::from("auto-osx");
        }
    }

    fn shells(&mut self) {
        let candidates = [
            format!("\\EFI\\tools\\shell{ARCH}.efi"),
            String::from("\\EFI\\tools\\shell.efi"),
            format!("\\shell{ARCH}.efi"),
        ];
        for p in candidates {
            if self.vol.exists(&p) {
                if let Some(e) = self.push(
                    String::from("UEFI Shell"),
                    "Command line",
                    String::from("shell"),
                    p,
                    None,
                ) {
                    e.id = String::from("auto-efi-shell");
                }
                break;
            }
        }
    }

    fn kernels(&mut self) {
        let osrel = ["\\etc\\os-release", "\\usr\\lib\\os-release"]
            .iter()
            .find_map(|p| self.vol.read_string(p, 8192))
            .map(|t| OsRelease::parse(&t));
        let root = self
            .vol
            .read_string("\\etc\\fstab", 32 * 1024)
            .and_then(|t| fstab_root(&t));

        for dir in ["\\", "\\boot"] {
            let listing = self.vol.list(dir);
            let names: Vec<&str> = listing
                .iter()
                .filter(|f| !f.is_dir)
                .map(|f| f.name.as_str())
                .collect();
            let conf = listing
                .iter()
                .find(|f| f.name.eq_ignore_ascii_case("refind_linux.conf"))
                .and_then(|f| self.vol.read_string(&join(dir, &f.name), 16 * 1024))
                .and_then(|t| refind_linux_options(&t));

            for &name in &names {
                let Some(suffix) = kernel_suffix(name) else {
                    continue;
                };
                let path = join(dir, name);
                if self.kernels_claimed.contains(&path.to_ascii_lowercase()) {
                    continue;
                }
                let mut opts: Vec<String> = Vec::new();
                for uc in ["intel-ucode.img", "amd-ucode.img"] {
                    if let Some(n) = names.iter().find(|n| n.eq_ignore_ascii_case(uc)) {
                        opts.push(format!("initrd={}", join(dir, n)));
                    }
                }
                if let Some(initrd) = find_initrd(&names, suffix) {
                    opts.push(format!("initrd={}", join(dir, initrd)));
                }
                match (&conf, &root) {
                    (Some(c), _) => opts.push(c.clone()),
                    (None, Some(r)) => opts.push(format!("root={r} rw")),
                    (None, None) => {
                        log::warn!("{path}: no refind_linux.conf or fstab; booting without root=")
                    }
                }
                let (title, os) = match &osrel {
                    Some(r) => (
                        r.pretty_name
                            .clone()
                            .or(r.name.clone())
                            .unwrap_or_else(|| String::from("Linux")),
                        r.id.clone().unwrap_or_else(|| guess_os(name)),
                    ),
                    None => (String::from("Linux"), guess_os(name)),
                };
                self.push(title, name, os, path, Some(opts.join(" ")));
            }
        }
    }

    fn fallback(&mut self) {
        let p = format!("\\EFI\\BOOT\\BOOT{}.EFI", ARCH.to_ascii_uppercase());
        let Some(size) = self.vol.file_size(&p) else {
            return;
        };
        if self.sizes.contains(&size) {
            return;
        }
        let name = file_name(&p).to_string();
        self.push(
            String::from("Fallback boot loader"),
            &name,
            String::from("efi"),
            p,
            None,
        );
    }
}

/// Splits lanzaboote's label, `NixOS Zokor 26.05.20261206.f13cc22 (Linux 6.18.67)`,
/// into the distribution's name for the title and a version in NixOS's own form,
/// `Generation 42 (Linux 6.18.67), built on 2026-12-08`. The kernel and release
/// differ between generations, so leaving them in the title would split them up.
fn lanzaboote_label(label: &str, version_id: &str) -> Option<(String, String)> {
    let (generation, date) = version_id.split_once(", ")?;
    if !generation.starts_with("Generation ") {
        return None;
    }
    let (rest, kernel) = label.strip_suffix(')')?.rsplit_once(" (Linux ")?;
    let name = rest.split_whitespace().next()?;
    Some((
        name.to_string(),
        format!("{generation} (Linux {kernel}), built on {date}"),
    ))
}

/// `Generation 42 · Linux 6.18.67 · 2026-12-08`, from NixOS's or lanzaboote's label.
pub fn generation_detail(v: &str) -> String {
    match version_columns(v) {
        (name, Some(details)) => format!("{name} · {details}"),
        (name, None) => name,
    }
}

/// Drops the architecture suffix distributions add to kernel versions, e.g. `.x86_64`.
fn trim_arch(v: &str) -> &str {
    [".x86_64", ".aarch64", "-x86_64", "-aarch64"]
        .iter()
        .find_map(|a| v.strip_suffix(a))
        .unwrap_or(v)
}

/// A kernel named by its file: `vmlinuz-linux-lts` is `Linux kernel (linux-lts)`,
/// `vmlinuz-6.12.4-200.fc43.x86_64` is `Linux 6.12.4-200.fc43`.
fn kernel_detail(file: &str) -> String {
    let stem = file.strip_suffix(".efi").unwrap_or(file);
    match stem
        .strip_prefix("vmlinuz-")
        .or_else(|| stem.strip_prefix("vmlinuz"))
    {
        Some("" | "linux") => String::from("Linux kernel"),
        Some(v) if v.starts_with(|c: char| c.is_ascii_digit()) => format!("Linux {}", trim_arch(v)),
        Some(flavour) => format!("Linux kernel ({})", flavour.trim_start_matches('-')),
        None => file.to_string(),
    }
}

/// What a loader is, rather than its file name.
fn loader_detail(file: &str, has_grub: bool) -> String {
    let l = file.to_ascii_lowercase();
    let what = if l.starts_with("grub") {
        "GRUB"
    } else if l.starts_with("shim") {
        if has_grub { "GRUB via shim" } else { "Shim" }
    } else if l.starts_with("systemd-boot") || l.starts_with("refind") {
        "Boot manager"
    } else if l == "bootmgfw.efi" {
        "Windows Boot Manager"
    } else {
        return file.to_string();
    };
    String::from(what)
}

fn display_label(label: &str) -> String {
    if label.trim().is_empty() {
        String::from("EFI volume")
    } else {
        label.to_string()
    }
}

fn backslashes(p: &str) -> String {
    let p = p.trim().replace('/', "\\");
    if p.starts_with('\\') {
        p
    } else {
        format!("\\{p}")
    }
}

fn contains_ci(hay: &str, needle: &str) -> bool {
    hay.to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

/// Shim and firmware helpers that sit beside real loaders but are not boot targets.
fn is_helper(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    [
        "mm",
        "fb",
        "mokmanager",
        "hashtool",
        "keytool",
        "fwupd",
        "bootmgr",
        "fallback",
    ]
    .iter()
    .any(|p| l.starts_with(p))
}

fn loader_identity(dir: &str, file: &str) -> (String, String) {
    let d = dir.to_ascii_lowercase();
    let f = file.to_ascii_lowercase();
    if f.starts_with("systemd-boot") {
        return (String::from("systemd-boot"), String::from("systemd-boot"));
    }
    let known: &[(&str, &str, &str)] = &[
        ("arch", "Arch Linux", "arch"),
        ("debian", "Debian", "debian"),
        ("ubuntu", "Ubuntu", "ubuntu"),
        ("fedora", "Fedora", "fedora"),
        ("centos", "CentOS", "rhel"),
        ("redhat", "Red Hat Enterprise Linux", "rhel"),
        ("rocky", "Rocky Linux", "rocky"),
        ("opensuse", "openSUSE", "opensuse"),
        ("nixos", "NixOS", "nixos"),
        ("gentoo", "Gentoo", "gentoo"),
        ("manjaro", "Manjaro", "manjaro"),
        ("pop", "Pop!_OS", "pop"),
        ("endeavouros", "EndeavourOS", "endeavouros"),
        ("refind", "rEFInd", "efi"),
        ("grub", "GRUB", "grub"),
    ];
    for &(k, title, os) in known {
        if d.starts_with(k) {
            return (String::from(title), String::from(os));
        }
    }
    (dir.to_string(), guess_os(dir))
}

fn guess_os(s: &str) -> String {
    let l = s.to_ascii_lowercase();
    for id in [
        "kubuntu",
        "arch",
        "debian",
        "ubuntu",
        "fedora",
        "nixos",
        "gentoo",
        "manjaro",
        "opensuse",
        "pop",
        "mint",
        "void",
        "alpine",
        "endeavouros",
        "cachyos",
        "windows",
        "centos",
        "kali",
        "elementary",
        "deepin",
        "zorin",
        "solus",
        "antergos",
        "parabola",
        "android",
        "freebsd",
        "openbsd",
    ] {
        if l.contains(id) {
            return String::from(id);
        }
    }
    if l.contains("vmlinuz-linux") {
        return String::from("arch");
    }
    String::from("linux")
}

/// The part of a kernel file name after its prefix, e.g. `-linux` for `vmlinuz-linux`.
fn kernel_suffix(name: &str) -> Option<&str> {
    let l = name.to_ascii_lowercase();
    if [".sig", ".bak", ".old", ".asc", ".signed", ".hmac"]
        .iter()
        .any(|s| l.ends_with(s))
    {
        return None;
    }
    ["vmlinuz", "bzimage", "kernel"]
        .iter()
        .find_map(|p| l.starts_with(p).then(|| &name[p.len()..]))
}

fn find_initrd<'a>(names: &[&'a str], suffix: &str) -> Option<&'a str> {
    let ver = suffix.trim_start_matches(['-', '.']).to_ascii_lowercase();
    names
        .iter()
        .filter(|n| {
            let l = n.to_ascii_lowercase();
            (l.starts_with("initramfs") || l.starts_with("initrd"))
                && !l.contains("fallback")
                && !l.contains("ucode")
                && (ver.is_empty() || strip_initrd_affixes(&l) == ver)
        })
        .min_by_key(|n| n.len())
        .copied()
}

fn strip_initrd_affixes(l: &str) -> &str {
    let l = l
        .trim_start_matches("initramfs")
        .trim_start_matches("initrd")
        .trim_start_matches(".img");
    let l = l.trim_start_matches(['-', '.']);
    l.trim_end_matches(".img").trim_end_matches(".gz")
}

fn refind_linux_options(text: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let quoted: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
        if let Some(opts) = quoted.get(1) {
            return Some(opts.to_string());
        }
    }
    None
}

fn fstab_root(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .find_map(|l| {
            let mut f = l.split_whitespace();
            let dev = f.next()?;
            (f.next()? == "/").then(|| dev.to_string())
        })
}

#[derive(Default)]
struct Bls {
    title: Option<String>,
    version: Option<String>,
    sort_key: Option<String>,
    linux: Option<String>,
    efi: Option<String>,
    initrd: Vec<String>,
    options: Option<String>,
}

impl Bls {
    fn parse(text: &str) -> Self {
        let mut b = Bls::default();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once(char::is_whitespace) else {
                continue;
            };
            let v = v.trim().to_string();
            match k {
                "title" => b.title = Some(v),
                "version" => b.version = Some(v),
                "sort-key" => b.sort_key = Some(v),
                "linux" => b.linux = Some(v),
                "efi" => b.efi = Some(v),
                "initrd" => b.initrd.extend(v.split_whitespace().map(String::from)),
                "options" => {
                    b.options = Some(match b.options.take() {
                        Some(o) => format!("{o} {v}"),
                        None => v,
                    })
                }
                _ => {}
            }
        }
        b
    }
}

#[derive(Default)]
struct OsRelease {
    id: Option<String>,
    name: Option<String>,
    pretty_name: Option<String>,
    version_id: Option<String>,
}

impl OsRelease {
    fn parse(text: &str) -> Self {
        let mut r = OsRelease::default();
        for line in text.lines() {
            let Some((k, v)) = line.trim().split_once('=') else {
                continue;
            };
            let v = v.trim().trim_matches(['"', '\'']).to_string();
            match k {
                "ID" => r.id = Some(v),
                "NAME" => r.name = Some(v),
                "PRETTY_NAME" => r.pretty_name = Some(v),
                "VERSION_ID" => r.version_id = Some(v),
                _ => {}
            }
        }
        r
    }
}

/// Reads one section of a PE image without loading the whole file.
fn pe_section(vol: &mut Volume, path: &str, name: &str) -> Option<Vec<u8>> {
    let head = vol.read_head(path, 4096)?;
    let u16_at = |o: usize| Some(u16::from_le_bytes(head.get(o..o + 2)?.try_into().ok()?));
    let u32_at = |o: usize| Some(u32::from_le_bytes(head.get(o..o + 4)?.try_into().ok()?));
    if head.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32_at(0x3c)? as usize;
    if head.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let sections = u16_at(pe + 6)? as usize;
    let opt_size = u16_at(pe + 20)? as usize;
    let table = pe + 24 + opt_size;
    for i in 0..sections.min(96) {
        let s = table + i * 40;
        let raw = head.get(s..s + 8)?;
        let sname = core::str::from_utf8(raw).ok()?.trim_end_matches('\0');
        if sname == name {
            let size = u32_at(s + 16)?.min(u32_at(s + 8)?.max(1)) as usize;
            let offset = u32_at(s + 20)? as u64;
            return vol.read_at(path, offset, size.min(64 * 1024));
        }
    }
    None
}

/// Orders strings with embedded numbers numerically, so `6.10` sorts after `6.9`.
fn version_cmp(a: &str, b: &str) -> core::cmp::Ordering {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    loop {
        match (a.first(), b.first()) {
            (None, None) => return core::cmp::Ordering::Equal,
            (None, _) => return core::cmp::Ordering::Less,
            (_, None) => return core::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let na = a.iter().take_while(|c| c.is_ascii_digit()).count();
                let nb = b.iter().take_while(|c| c.is_ascii_digit()).count();
                let va = core::str::from_utf8(&a[..na])
                    .ok()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                let vb = core::str::from_utf8(&b[..nb])
                    .ok()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                if va != vb {
                    return va.cmp(&vb);
                }
                a = &a[na..];
                b = &b[nb..];
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(y);
                }
                a = &a[1..];
                b = &b[1..];
            }
        }
    }
}
