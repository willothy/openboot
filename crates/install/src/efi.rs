//! Registers openboot as a UEFI boot option and puts it first in BootOrder.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

const LABEL: &str = "openboot";

/// The whole-disk device and partition number backing the filesystem at `mount`.
fn partition_of(mount: &Path) -> io::Result<(PathBuf, u32)> {
    let out = Command::new("findmnt")
        .args(["-n", "-o", "SOURCE", "--target"])
        .arg(mount)
        .output()?;
    let source = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if source.is_empty() {
        return Err(io::Error::other(format!(
            "can't find the device mounted at {}",
            mount.display()
        )));
    }
    let dev = fs::canonicalize(&source)?;
    let name = dev
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| io::Error::other("bad device name"))?;
    let sys = fs::canonicalize(Path::new("/sys/class/block").join(name))?;
    let part: u32 = fs::read_to_string(sys.join("partition"))?
        .trim()
        .parse()
        .map_err(|_| io::Error::other(format!("{source} is not a partition")))?;
    let disk = sys
        .parent()
        .and_then(|p| p.file_name())
        .ok_or_else(|| io::Error::other("no parent disk"))?;
    Ok((Path::new("/dev").join(disk), part))
}

struct BootOptions {
    order: Vec<String>,
    /// (number, description line) per `BootXXXX`.
    entries: Vec<(String, String)>,
}

fn parse_efibootmgr(text: &str) -> BootOptions {
    let mut order = Vec::new();
    let mut entries = Vec::new();
    for line in text.lines() {
        if let Some(o) = line.strip_prefix("BootOrder:") {
            order = o
                .trim()
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        } else if let Some(rest) = line.strip_prefix("Boot")
            && rest.len() > 4
            && rest[..4].chars().all(|c| c.is_ascii_hexdigit())
        {
            entries.push((rest[..4].to_string(), rest[4..].to_string()));
        }
    }
    BootOptions { order, entries }
}

fn efibootmgr(args: &[&str]) -> io::Result<String> {
    let out = Command::new("efibootmgr").args(args).output()?;
    if !out.status.success() {
        return Err(io::Error::other(format!(
            "efibootmgr {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Ensures a boot option for `loader` (an ESP path like `\EFI\openboot\openbootx64.efi`) exists and boots first.
pub fn register(esp: &Path, loader: &str) -> io::Result<()> {
    let opts = parse_efibootmgr(&efibootmgr(&["-v"])?);
    let needle = loader.to_ascii_lowercase();
    let relative = needle.trim_start_matches('\\');
    let existing = opts
        .entries
        .iter()
        .find(|(_, desc)| desc.to_ascii_lowercase().contains(relative))
        .map(|(n, desc)| (n.clone(), desc.to_ascii_lowercase().contains(&needle)));
    let num = match existing {
        Some((n, true)) => n,
        found => {
            // Older installers registered the path without its leading backslash, which
            // some firmware won't load; replace that option rather than add a second one.
            if let Some((n, false)) = found {
                efibootmgr(&["-b", &n, "-B"])?;
                println!("removed Boot{n}, registered with a relative path");
            }
            let (disk, part) = partition_of(esp)?;
            let disk = disk.to_string_lossy().into_owned();
            efibootmgr(&[
                "-c",
                "-d",
                &disk,
                "-p",
                &part.to_string(),
                "-L",
                LABEL,
                "-l",
                loader,
            ])?;
            println!("created boot option {LABEL} for {loader}, first in BootOrder");
            return Ok(());
        }
    };
    if opts.order.first() != Some(&num) {
        let order: Vec<String> = std::iter::once(num.clone())
            .chain(opts.order.into_iter().filter(|n| *n != num))
            .collect();
        efibootmgr(&["-o", &order.join(",")])?;
        println!("moved Boot{num} ({LABEL}) to the front of BootOrder");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_boot_options() {
        let o = parse_efibootmgr(
            "BootCurrent: 0001\nTimeout: 0 seconds\nBootOrder: 0001,0003,0000\n\
             Boot0000* UiApp\tFvVol(7cb8bdc9)/FvFile(462caa21)\n\
             Boot0001* Linux Boot Manager\tHD(1,GPT,..)/File(\\EFI\\systemd\\systemd-bootx64.efi)\n\
             Boot0003* openboot\tHD(1,GPT,..)/File(\\EFI\\openboot\\openbootx64.efi)\n",
        );
        assert_eq!(o.order, ["0001", "0003", "0000"]);
        assert_eq!(o.entries.len(), 3);
        assert!(o.entries[2].1.contains("openbootx64.efi"));
    }
}
