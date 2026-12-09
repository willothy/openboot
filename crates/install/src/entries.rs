//! BLS type #1 entries for NixOS generations, compatible with systemd-boot's
//! builder: `loader/entries/nixos-generation-N[-specialisation-NAME].conf`, with
//! kernels and initrds copied to `EFI/nixos/<store-dir>-<file>.efi`.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;
use std::time::UNIX_EPOCH;

use crate::bootspec::{self, BootSpec, Document};
use crate::{Opts, sign};

const PREFIX: &str = "nixos-generation-";

pub struct Generation {
    pub number: u64,
    pub doc: Document,
    /// Seconds since the Unix epoch when the generation was created.
    pub built: u64,
}

impl Generation {
    /// Reads `/nix/var/nix/profiles/system-N-link`.
    pub fn from_link(link: &Path) -> Option<Self> {
        let name = link.file_name()?.to_str()?;
        let number = name
            .strip_prefix("system-")?
            .strip_suffix("-link")?
            .parse()
            .ok()?;
        let text = match fs::read_to_string(link.join("boot.json")) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("skipping generation {number}: no bootspec ({e})");
                return None;
            }
        };
        let doc = match bootspec::parse(&text) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("skipping generation {number}: malformed bootspec ({e})");
                return None;
            }
        };
        let built = fs::symlink_metadata(link)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        Some(Self { number, doc, built })
    }
}

pub struct Entry {
    pub title: String,
    pub version: String,
    pub sort_key: String,
    pub linux: String,
    pub initrds: Vec<String>,
    pub options: String,
}

impl Entry {
    pub fn render(&self) -> String {
        let mut s = format!(
            "title {}\nversion {}\nsort-key {}\nlinux {}\n",
            self.title, self.version, self.sort_key, self.linux
        );
        for i in &self.initrds {
            s.push_str(&format!("initrd {i}\n"));
        }
        s.push_str(&format!("options {}\n", self.options));
        s
    }
}

pub fn install(o: &Opts, gens: &[Generation]) -> io::Result<()> {
    let entries_dir = o.esp.join("loader/entries");
    let nixos_dir = o.esp.join("EFI/nixos");
    fs::create_dir_all(&entries_dir)?;
    fs::create_dir_all(&nixos_dir)?;

    let mut written = BTreeSet::new();
    for g in gens {
        let date = date(g.built);
        let mut specs: Vec<(String, String, &BootSpec)> =
            vec![(format!("{PREFIX}{}", g.number), o.title.clone(), &g.doc.v1)];
        for (name, s) in &g.doc.specialisations {
            specs.push((
                format!("{PREFIX}{}-specialisation-{name}", g.number),
                format!("{} ({name})", o.title),
                &s.v1,
            ));
        }
        for (name, title, spec) in specs {
            let title = format!(
                "{title} (Generation {} {}, built on {date})",
                g.number, spec.label
            );
            match entry(o, &nixos_dir, &name, title, g.number.to_string(), spec) {
                Ok(e) => {
                    write_atomic(&entries_dir.join(format!("{name}.conf")), &e.render())?;
                    written.insert(format!("{name}.conf"));
                }
                Err(err) => eprintln!("skipping {name}: {err}"),
            }
        }
    }
    println!(
        "{} boot entries for {} generations",
        written.len(),
        gens.len()
    );
    collect_garbage(&entries_dir, &nixos_dir, &written)
}

fn entry(
    o: &Opts,
    nixos_dir: &Path,
    name: &str,
    title: String,
    version: String,
    spec: &BootSpec,
) -> io::Result<Entry> {
    let linux = copy_store_file(o, nixos_dir, &spec.kernel, true)?;
    let mut initrds = Vec::new();
    if let Some(initrd) = &spec.initrd {
        initrds.push(copy_store_file(o, nixos_dir, initrd, false)?);
    }
    if let Some(append) = &spec.initrd_secrets {
        let file = format!("{name}-secrets.efi");
        let tmp = nixos_dir.join(format!("{file}.tmp"));
        let _ = fs::remove_file(&tmp);
        let status = Command::new(append).arg(&tmp).status()?;
        if !status.success() {
            return Err(io::Error::other("initrd secrets could not be appended"));
        }
        if tmp.exists() {
            fs::rename(&tmp, nixos_dir.join(&file))?;
            initrds.push(format!("/EFI/nixos/{file}"));
        }
    }
    let mut options = format!("init={}", spec.init.display());
    for p in &spec.kernel_params {
        options.push(' ');
        options.push_str(p);
    }
    Ok(Entry {
        title,
        version,
        sort_key: o.sort_key.clone(),
        linux,
        initrds,
        options,
    })
}

/// `/nix/store/abc-linux-6.18/bzImage` -> `abc-linux-6.18-bzImage.efi`.
pub fn store_file_name(path: &Path) -> Option<String> {
    let mut parts = path.strip_prefix("/nix/store").ok()?.components();
    let dir = parts.next()?.as_os_str().to_str()?;
    let rest: Vec<&str> = parts
        .map(|c| c.as_os_str().to_str())
        .collect::<Option<_>>()?;
    Some(format!("{dir}-{}.efi", rest.join("-")))
}

/// Copies a store file to `EFI/nixos` unless already there; store paths are immutable.
fn copy_store_file(o: &Opts, nixos_dir: &Path, src: &Path, signed: bool) -> io::Result<String> {
    let name = store_file_name(src)
        .ok_or_else(|| io::Error::other(format!("{} is not in the Nix store", src.display())))?;
    let dst = nixos_dir.join(&name);
    if !dst.exists() {
        let tmp = dst.with_extension("tmp");
        crate::copy_file(src, &tmp)?;
        if let (true, Some((key, cert))) = (signed, &o.sign) {
            sign(key, cert, &tmp)?;
        }
        fs::rename(&tmp, &dst)?;
    }
    Ok(format!("/EFI/nixos/{name}"))
}

fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}

/// Removes NixOS entries that were not just written (including systemd-boot's,
/// as its builder does), then any file in `EFI/nixos` no remaining entry refers to.
fn collect_garbage(
    entries_dir: &Path,
    nixos_dir: &Path,
    written: &BTreeSet<String>,
) -> io::Result<()> {
    let mut referenced = BTreeSet::new();
    for e in fs::read_dir(entries_dir)? {
        let path = e?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()).map(String::from) else {
            continue;
        };
        if !name.ends_with(".conf") {
            continue;
        }
        if name.starts_with("nixos-") && !written.contains(&name) {
            fs::remove_file(&path)?;
            continue;
        }
        let text = fs::read_to_string(&path).unwrap_or_default();
        referenced.extend(referenced_files(&text));
    }
    for e in fs::read_dir(nixos_dir)? {
        let path = e?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if path.is_file() && !referenced.contains(&name.to_ascii_lowercase()) {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// File names under `/EFI/nixos/` named by an entry's `linux`, `initrd` or `efi` lines, lowercased.
pub fn referenced_files(entry: &str) -> Vec<String> {
    entry
        .lines()
        .filter_map(|l| {
            let (k, v) = l.trim().split_once(char::is_whitespace)?;
            matches!(k, "linux" | "initrd" | "efi").then_some(v)
        })
        .flat_map(|v| v.split_whitespace())
        .filter_map(|p| {
            let p = p.replace('\\', "/").to_ascii_lowercase();
            p.strip_prefix("/efi/nixos/").map(String::from)
        })
        .collect()
}

/// `YYYY-MM-DD` in UTC.
pub fn date(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(951_782_400), "2000-02-29");
        assert_eq!(date(1_796_774_400), "2026-12-09");
    }

    #[test]
    fn store_names() {
        assert_eq!(
            store_file_name(Path::new("/nix/store/abc-linux-6.18/bzImage")).as_deref(),
            Some("abc-linux-6.18-bzImage.efi")
        );
        assert_eq!(store_file_name(Path::new("/boot/bzImage")), None);
    }

    #[test]
    fn renders_and_references() {
        let e = Entry {
            title: "NixOS (Generation 3 NixOS 25.11, built on 2026-12-09)".into(),
            version: "3".into(),
            sort_key: "nixos".into(),
            linux: "/EFI/nixos/abc-linux-bzImage.efi".into(),
            initrds: vec![
                "/EFI/nixos/def-initrd-initrd.efi".into(),
                "/EFI/nixos/nixos-generation-3-secrets.efi".into(),
            ],
            options: "init=/nix/store/x/init quiet".into(),
        };
        let text = e.render();
        assert!(text.contains("sort-key nixos\n"));
        assert_eq!(
            referenced_files(&text),
            [
                "abc-linux-bzimage.efi",
                "def-initrd-initrd.efi",
                "nixos-generation-3-secrets.efi"
            ]
        );
    }

    #[test]
    fn generation_number_from_link() {
        assert!(Generation::from_link(Path::new("/nonexistent/system-12-link")).is_none());
    }
}
