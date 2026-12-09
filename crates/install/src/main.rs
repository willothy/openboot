//! Installs openboot to an EFI system partition, and optionally a Boot Loader
//! Specification entry for every NixOS generation, the way systemd-boot's
//! builder does (same file names, so switching between the two is seamless).
//!
//! Run by the NixOS module on every `nixos-rebuild boot|switch`.

mod bootspec;
mod efi;
mod entries;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, exit};

use crate::entries::Generation;

pub struct Opts {
    esp: PathBuf,
    efi: PathBuf,
    config: Option<PathBuf>,
    extra_files: Option<PathBuf>,
    arch: String,
    sign: Option<(PathBuf, PathBuf)>,
    entries: bool,
    limit: Option<usize>,
    sort_key: String,
    title: String,
    removable: bool,
    nvram: bool,
    generations: Vec<PathBuf>,
}

fn usage() -> ! {
    eprintln!(
        "usage: openboot-install --esp DIR --efi FILE [--config FILE] [--extra-files DIR] [--arch x64|aa64]
                        [--sign KEY CERT] [--entries] [--limit N] [--sort-key KEY] [--title TITLE]
                        [--removable] [--nvram] [GENERATION-LINK...]"
    );
    exit(2)
}

fn parse(args: impl Iterator<Item = String>) -> Opts {
    let mut args = args.peekable();
    let mut o = Opts {
        esp: PathBuf::new(),
        efi: PathBuf::new(),
        config: None,
        extra_files: None,
        arch: String::from(if cfg!(target_arch = "aarch64") {
            "aa64"
        } else {
            "x64"
        }),
        sign: None,
        entries: false,
        limit: None,
        sort_key: String::from("nixos"),
        title: String::from("NixOS"),
        removable: false,
        nvram: false,
        generations: Vec::new(),
    };
    while let Some(a) = args.next() {
        let mut val = || args.next().unwrap_or_else(|| usage());
        match a.as_str() {
            "--esp" => o.esp = val().into(),
            "--efi" => o.efi = val().into(),
            "--config" => o.config = Some(val().into()),
            "--extra-files" => o.extra_files = Some(val().into()),
            "--arch" => o.arch = val(),
            "--sign" => {
                let key = val();
                let cert = val();
                o.sign = Some((key.into(), cert.into()));
            }
            "--entries" => o.entries = true,
            "--limit" => o.limit = Some(val().parse().unwrap_or_else(|_| usage())),
            "--sort-key" => o.sort_key = val(),
            "--title" => o.title = val(),
            "--removable" => o.removable = true,
            "--nvram" => o.nvram = true,
            s if s.starts_with("--") => usage(),
            _ => o.generations.push(a.into()),
        }
    }
    if o.esp.as_os_str().is_empty() || o.efi.as_os_str().is_empty() {
        usage();
    }
    o
}

fn main() {
    let o = parse(std::env::args().skip(1));
    if let Err(e) = run(&o) {
        eprintln!("openboot-install: {e}");
        exit(1);
    }
}

fn run(o: &Opts) -> io::Result<()> {
    if !o.esp.join("EFI").is_dir() && !o.esp.is_dir() {
        return Err(io::Error::other(format!(
            "{} is not a mounted EFI system partition",
            o.esp.display()
        )));
    }
    let loader = format!("EFI/openboot/openboot{}.efi", o.arch);
    install_binary(o, &o.efi, &o.esp.join(&loader))?;
    install_support_files(o, &o.esp.join("EFI/openboot"))?;
    if o.removable {
        let fallback = format!("EFI/BOOT/BOOT{}.EFI", o.arch.to_uppercase());
        install_binary(o, &o.efi, &o.esp.join(&fallback))?;
        install_support_files(o, &o.esp.join("EFI/BOOT"))?;
    }
    if o.entries {
        let mut gens: Vec<Generation> = o
            .generations
            .iter()
            .filter_map(|p| Generation::from_link(p))
            .collect();
        gens.sort_by_key(|g| g.number);
        if let Some(limit) = o.limit {
            let skip = gens.len().saturating_sub(limit);
            gens.drain(..skip);
        }
        if gens.is_empty() {
            return Err(io::Error::other(
                "no bootable generations found; refusing to remove existing entries",
            ));
        }
        entries::install(o, &gens)?;
    }
    if o.nvram {
        if !Path::new("/sys/firmware/efi/efivars").is_dir() {
            eprintln!("warning: EFI variables are unavailable; not registering a boot option");
        } else if let Err(e) = efi::register(&o.esp, &format!("\\{}", loader.replace('/', "\\"))) {
            eprintln!("warning: could not register openboot as a boot option: {e}");
        }
    }
    sync(&o.esp);
    Ok(())
}

fn install_binary(o: &Opts, src: &Path, dst: &Path) -> io::Result<()> {
    let tmp = dst.with_extension("tmp");
    copy_file(src, &tmp)?;
    if let Some((key, cert)) = &o.sign {
        sign(key, cert, &tmp)?;
    }
    fs::rename(&tmp, dst)?;
    println!("installed {}", dst.display());
    Ok(())
}

fn install_support_files(o: &Opts, dir: &Path) -> io::Result<()> {
    if let Some(cfg) = &o.config {
        atomic_copy(cfg, &dir.join("openboot.toml"))?;
    }
    if let Some(extra) = &o.extra_files {
        copy_tree(extra, dir)?;
    }
    Ok(())
}

pub fn copy_file(src: &Path, dst: &Path) -> io::Result<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(src, dst)?;
    Ok(())
}

/// Copies through a temporary file, so a crash never leaves a truncated file on the ESP.
pub fn atomic_copy(src: &Path, dst: &Path) -> io::Result<()> {
    let tmp = dst.with_extension("tmp");
    copy_file(src, &tmp)?;
    fs::rename(&tmp, dst)
}

fn copy_tree(src: &Path, dst: &Path) -> io::Result<()> {
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let to = dst.join(entry.file_name());
        let path = fs::canonicalize(entry.path())?;
        if path.is_dir() {
            copy_tree(&path, &to)?;
        } else {
            atomic_copy(&path, &to)?;
        }
    }
    Ok(())
}

pub fn sign(key: &Path, cert: &Path, file: &Path) -> io::Result<()> {
    let signed = file.with_extension("signed");
    let status = Command::new("sbsign")
        .arg("--key")
        .arg(key)
        .arg("--cert")
        .arg(cert)
        .arg("--output")
        .arg(&signed)
        .arg(file)
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "sbsign failed for {}",
            file.display()
        )));
    }
    fs::rename(&signed, file)
}

fn sync(path: &Path) {
    if let Ok(f) = fs::File::open(path) {
        let _ = f.sync_all();
    }
    let _ = Command::new("sync").arg("-f").arg(path).status();
}
