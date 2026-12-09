//! Developer tasks.
//!
//!   cargo xtask build [--release] [--arch x86_64|aarch64]
//!   cargo xtask esp   [--release] [--demo] [--kernel PATH [--initrd PATH] [--cmdline STR]]
//!   cargo xtask disk  [esp options]
//!   cargo xtask run   [esp options] [--disk] [--fresh] [--secure-boot] [--shim] [--res WxH|max] [--headless] [--monitor SOCKET] [--log PATH]
//!
//! Secure Boot (esp and run): `--secure-boot` creates test keys in target/sb,
//! enrolls them into the VM's NVRAM, signs openboot and the demo loaders with the
//! db key and adds an unsigned loader that must be rejected. `--shim` also boots
//! through shim (`$SHIM_EFI`): shim is signed with db, while openboot and the demo
//! loaders are signed only with the enrolled MOK key, exercising shim
//! verification. Needs openssl, sbsign, virt-fw-vars and a Secure Boot OVMF
//! (`$OVMF_SB_CODE`, `$OVMF_SB_VARS`).
//!
//! `run` boots the ESP in QEMU with OVMF. Firmware is found via `$OVMF_CODE` and
//! `$OVMF_VARS`, `$OVMF_DIR`, or common distro paths. `--demo` adds copies of
//! openboot as fake vendor loaders so there is something to choose from;
//! `--kernel` adds a BLS entry for a real EFI-stub kernel. `--disk` boots from a
//! GPT disk image with a FAT32 ESP (needs sgdisk, mkfs.vfat and mcopy) instead of
//! QEMU's virtual FAT folder, so device paths look like real hardware. `--fresh`
//! resets the VM's NVRAM.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, exit};

struct Opts {
    release: bool,
    arch: String,
    demo: bool,
    kernel: Option<PathBuf>,
    initrd: Option<PathBuf>,
    cmdline: String,
    /// Guest resolution; `None` lets openboot pick the largest mode.
    res: Option<(u32, u32)>,
    headless: bool,
    monitor: Option<PathBuf>,
    /// Where the firmware debug console (openboot's log) goes.
    log: Option<PathBuf>,
    disk: bool,
    fresh: bool,
    secure_boot: bool,
    shim: bool,
}

fn usage() -> ! {
    eprintln!(
        "usage: cargo xtask <build|esp|disk|run> [--release] [--arch x86_64|aarch64] [--demo] [--kernel PATH] [--initrd PATH] [--cmdline STR] [--disk] [--fresh] [--secure-boot] [--shim] [--res WxH|max] [--headless] [--monitor SOCKET] [--log PATH]"
    );
    exit(2)
}

fn parse(args: &[String]) -> Opts {
    let mut o = Opts {
        release: false,
        arch: String::from("x86_64"),
        demo: false,
        kernel: None,
        initrd: None,
        cmdline: String::from("console=ttyS0 console=tty0"),
        res: Some((1920, 1080)),
        headless: false,
        monitor: None,
        log: None,
        disk: false,
        fresh: false,
        secure_boot: false,
        shim: false,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().unwrap_or_else(|| usage());
        match a.as_str() {
            "--release" => o.release = true,
            "--arch" => o.arch = val(),
            "--demo" => o.demo = true,
            "--kernel" => o.kernel = Some(val().into()),
            "--initrd" => o.initrd = Some(val().into()),
            "--cmdline" => o.cmdline = val(),
            "--headless" => o.headless = true,
            "--disk" => o.disk = true,
            "--fresh" => o.fresh = true,
            "--secure-boot" => o.secure_boot = true,
            "--shim" => {
                o.secure_boot = true;
                o.shim = true;
            }
            "--monitor" => o.monitor = Some(val().into()),
            "--log" => o.log = Some(val().into()),
            "--res" => {
                let v = val();
                o.res = if v == "max" {
                    None
                } else {
                    let (w, h) = v.split_once('x').unwrap_or_else(|| usage());
                    Some((
                        w.parse().unwrap_or_else(|_| usage()),
                        h.parse().unwrap_or_else(|_| usage()),
                    ))
                };
            }
            _ => usage(),
        }
    }
    if !matches!(o.arch.as_str(), "x86_64" | "aarch64") {
        usage();
    }
    o
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn run(cmd: &mut Command) {
    let status = cmd.status().unwrap_or_else(|e| {
        eprintln!("failed to run {:?}: {e}", cmd.get_program());
        exit(1)
    });
    if !status.success() {
        exit(status.code().unwrap_or(1));
    }
}

fn efi_suffix(arch: &str) -> &'static str {
    if arch == "aarch64" { "aa64" } else { "x64" }
}

fn build(o: &Opts, debugcon: bool) -> PathBuf {
    let target = format!("{}-unknown-uefi", o.arch);
    let mut cmd = Command::new(env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    cmd.current_dir(root())
        .args(["build", "-p", "openboot", "--target", &target]);
    if o.release {
        cmd.arg("--release");
    }
    if debugcon && o.arch == "x86_64" {
        cmd.args(["--features", "debugcon"]);
    }
    run(&mut cmd);
    root()
        .join("target")
        .join(&target)
        .join(if o.release { "release" } else { "debug" })
        .join("openboot.efi")
}

/// NixOS-style BLS entries (as systemd-boot's builder writes them) that chainload
/// an openboot copy, so generation grouping and the submenu can be tried out.
fn demo_generations(esp: &Path) {
    let dir = esp.join("loader/entries");
    fs::create_dir_all(&dir).unwrap();
    for g in 37..=42 {
        let entry = |name: &str, title: &str| {
            let text = format!(
                "title {title} (Generation {g} NixOS Xantusia 25.11.20261{g:03} (Linux 6.18.{g}), built on 2026-11-{:02})\nversion {g}\nsort-key nixos\nefi /demo/generation.efi\n",
                g - 20
            );
            fs::write(dir.join(format!("{name}.conf")), text).unwrap();
        };
        entry(&format!("nixos-generation-{g}"), "NixOS");
        if g == 41 {
            entry(
                &format!("nixos-generation-{g}-specialisation-gaming"),
                "NixOS (gaming)",
            );
        }
    }
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    fs::copy(from, to).unwrap_or_else(|e| {
        eprintln!("copy {} -> {}: {e}", from.display(), to.display());
        exit(1)
    });
}

fn esp(o: &Opts, debugcon: bool) -> PathBuf {
    let bin = build(o, debugcon);
    let esp = root().join("target").join("esp");
    let _ = fs::remove_dir_all(&esp);
    let suffix = efi_suffix(&o.arch);
    let boot = esp.join(format!("EFI/BOOT/BOOT{}.EFI", suffix.to_uppercase()));
    let loader_key = if o.shim { Key::Mok } else { Key::Db };
    if o.shim {
        let shim = env::var("SHIM_EFI").unwrap_or_else(|_| {
            eprintln!("--shim needs $SHIM_EFI pointing at an unsigned shim{suffix}.efi (`nix develop` sets it)");
            exit(1)
        });
        copy(Path::new(&shim), &boot);
        sign(&boot, Key::Db);
        let second = esp.join(format!("EFI/BOOT/grub{suffix}.efi"));
        copy(&bin, &second);
        sign(&second, Key::Mok);
    } else {
        copy(&bin, &boot);
        if o.secure_boot {
            sign(&boot, Key::Db);
        }
    }
    let mut config = fs::read_to_string(root().join("examples/openboot.toml")).unwrap();
    if let Some((w, h)) = o.res {
        config = config.replace("resolution = \"max\"", &format!("resolution = \"{w}x{h}\""));
    }
    fs::create_dir_all(esp.join("EFI/BOOT")).unwrap();
    fs::write(esp.join("EFI/BOOT/openboot.toml"), config).unwrap();
    // OVMF ships no mouse drivers; the dev shell builds EDK2's USB mouse and tablet drivers.
    if let Ok(dir) = env::var("EDK2_MOUSE_DRIVERS")
        && o.arch == "x86_64"
    {
        for d in ["UsbMouseDxe.efi", "UsbMouseAbsolutePointerDxe.efi"] {
            let dst = esp.join(format!("EFI/BOOT/drivers_{suffix}/{d}"));
            copy(&Path::new(&dir).join("X64").join(d), &dst);
            if o.secure_boot {
                sign(&dst, Key::Db);
            }
        }
    }

    if o.demo {
        let mut loaders: Vec<PathBuf> = ["fedora", "debian"]
            .iter()
            .map(|dir| esp.join(format!("EFI/{dir}/grub{suffix}.efi")))
            .collect();
        loaders.push(esp.join("EFI/Microsoft/Boot/bootmgfw.efi"));
        loaders.push(esp.join("demo/generation.efi"));
        demo_generations(&esp);
        for l in &loaders {
            copy(&bin, l);
            if o.secure_boot {
                sign(l, loader_key);
            }
        }
        if o.secure_boot {
            copy(&bin, &esp.join(format!("EFI/unsigned/loader{suffix}.efi")));
        }
    }
    if let Some(k) = &o.kernel {
        copy(k, &esp.join("vmlinuz-demo"));
        if o.secure_boot {
            sign(&esp.join("vmlinuz-demo"), loader_key);
        }
        let mut entry = String::from(
            "title Linux (xtask)\nversion demo\nsort-key linux\nlinux /vmlinuz-demo\n",
        );
        if let Some(i) = &o.initrd {
            copy(i, &esp.join("initrd-demo.img"));
            entry.push_str("initrd /initrd-demo.img\n");
        }
        entry.push_str(&format!("options {}\n", o.cmdline));
        fs::create_dir_all(esp.join("loader/entries")).unwrap();
        fs::write(esp.join("loader/entries/xtask.conf"), entry).unwrap();
    }
    println!("ESP assembled at {}", esp.display());
    esp
}

#[derive(Clone, Copy)]
enum Key {
    Pk,
    Kek,
    Db,
    Mok,
}

impl Key {
    fn name(self) -> &'static str {
        match self {
            Key::Pk => "PK",
            Key::Kek => "KEK",
            Key::Db => "db",
            Key::Mok => "MOK",
        }
    }
}

/// Owner GUID recorded with the enrolled test certificates.
const OWNER: &str = "6f9a3b0e-7d2c-4e1a-9b58-1c0d4e7a2f63";

/// Returns (key, certificate) for a test signing key, creating it if needed.
fn key(k: Key) -> (PathBuf, PathBuf) {
    let dir = root().join("target/sb");
    let (key, crt) = (
        dir.join(format!("{}.key", k.name())),
        dir.join(format!("{}.crt", k.name())),
    );
    if !key.exists() || !crt.exists() {
        fs::create_dir_all(&dir).unwrap();
        run(Command::new("openssl")
            .args([
                "req", "-new", "-x509", "-newkey", "rsa:2048", "-nodes", "-sha256", "-days", "3650",
            ])
            .args(["-subj", &format!("/CN=openboot test {}/", k.name())])
            .arg("-keyout")
            .arg(&key)
            .arg("-out")
            .arg(&crt)
            .stderr(std::process::Stdio::null()));
    }
    (key, crt)
}

fn sign(path: &Path, k: Key) {
    let (key, crt) = key(k);
    let signed = path.with_extension("signed");
    run(Command::new("sbsign")
        .arg("--key")
        .arg(&key)
        .arg("--cert")
        .arg(&crt)
        .arg("--output")
        .arg(&signed)
        .arg(path)
        .stderr(std::process::Stdio::null()));
    fs::rename(&signed, path).unwrap();
}

/// NVRAM with the test PK, KEK and db enrolled (and MOK for shim), Secure Boot on.
fn secure_vars(template: &Path, out: &Path, mok: bool) {
    let cert = |k| key(k).1;
    let mut cmd = Command::new("virt-fw-vars");
    cmd.arg("--input").arg(template).arg("--output").arg(out);
    cmd.args(["--set-pk", OWNER]).arg(cert(Key::Pk));
    cmd.args(["--add-kek", OWNER]).arg(cert(Key::Kek));
    cmd.args(["--add-db", OWNER]).arg(cert(Key::Db));
    if mok {
        cmd.args(["--add-mok", OWNER]).arg(cert(Key::Mok));
    }
    cmd.arg("--sb");
    run(cmd.stdout(std::process::Stdio::null()));
}

fn dir_size(p: &Path) -> u64 {
    fs::read_dir(p)
        .map(|rd| {
            rd.flatten()
                .map(|e| match e.metadata() {
                    Ok(m) if m.is_dir() => dir_size(&e.path()),
                    Ok(m) => m.len(),
                    Err(_) => 0,
                })
                .sum()
        })
        .unwrap_or(0)
}

/// Builds a GPT disk image whose first partition is a FAT32 ESP holding `esp`.
fn disk(esp: &Path, arch: &str) -> PathBuf {
    const MIB: u64 = 1 << 20;
    let img = root().join("target").join(format!("disk-{arch}.img"));
    let esp_mib = (dir_size(esp) / MIB + 64).max(100);
    let total = (esp_mib + 2) * MIB;
    let _ = fs::remove_file(&img);
    fs::File::create(&img)
        .and_then(|f| f.set_len(total))
        .unwrap_or_else(|e| {
            eprintln!("create {}: {e}", img.display());
            exit(1)
        });
    let img_s = img.display().to_string();
    run(Command::new("sgdisk").args([
        "-o",
        "-n",
        &format!("1:2048:+{esp_mib}M"),
        "-t",
        "1:ef00",
        "-c",
        "1:EFI system partition",
        &img_s,
    ]));
    let offset = 2048 * 512;
    run(Command::new("mkfs.vfat").args([
        "-F",
        "32",
        "-n",
        "ESP",
        "--offset",
        "2048",
        &img_s,
        &(esp_mib * 1024).to_string(),
    ]));
    let target = format!("{img_s}@@{offset}");
    for entry in fs::read_dir(esp).unwrap().flatten() {
        run(Command::new("mcopy")
            .args(["-s", "-Q", "-i", &target])
            .arg(entry.path())
            .arg("::/"));
    }
    println!("disk image at {}", img.display());
    img
}

fn firmware(arch: &str) -> (PathBuf, PathBuf) {
    if let (Ok(c), Ok(v)) = (env::var("OVMF_CODE"), env::var("OVMF_VARS")) {
        return (c.into(), v.into());
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(d) = env::var("OVMF_DIR") {
        dirs.push(d.into());
    }
    let (names, defaults): (&[(&str, &str)], &[&str]) = if arch == "aarch64" {
        (
            &[
                ("AAVMF_CODE.fd", "AAVMF_VARS.fd"),
                ("QEMU_EFI-pflash.raw", "vars-template-pflash.raw"),
            ],
            &[
                "/usr/share/AAVMF",
                "/usr/share/edk2/aarch64",
                "/usr/share/qemu-efi-aarch64",
            ],
        )
    } else {
        (
            &[
                ("OVMF_CODE.fd", "OVMF_VARS.fd"),
                ("OVMF_CODE_4M.fd", "OVMF_VARS_4M.fd"),
                ("OVMF_CODE.4m.fd", "OVMF_VARS.4m.fd"),
            ],
            &[
                "/usr/share/OVMF",
                "/usr/share/edk2/x64",
                "/usr/share/edk2-ovmf/x64",
                "/usr/share/edk2/ovmf",
            ],
        )
    };
    dirs.extend(defaults.iter().map(PathBuf::from));
    for d in &dirs {
        for (c, v) in names {
            if d.join(c).exists() && d.join(v).exists() {
                return (d.join(c), d.join(v));
            }
        }
    }
    eprintln!("OVMF not found: set OVMF_CODE and OVMF_VARS, or OVMF_DIR (`nix develop` sets them)");
    exit(1)
}

fn qemu(o: &Opts) {
    let esp = esp(o, true);
    let (code, vars_template) = if o.secure_boot {
        match (env::var("OVMF_SB_CODE"), env::var("OVMF_SB_VARS")) {
            (Ok(c), Ok(v)) => (PathBuf::from(c), PathBuf::from(v)),
            _ => {
                eprintln!(
                    "--secure-boot needs $OVMF_SB_CODE and $OVMF_SB_VARS (`nix develop` sets them)"
                );
                exit(1)
            }
        }
    } else {
        firmware(&o.arch)
    };
    let vars = root().join("target").join(format!(
        "vars-{}{}.fd",
        o.arch,
        if o.shim {
            "-shim"
        } else if o.secure_boot {
            "-sb"
        } else {
            ""
        }
    ));
    if o.fresh || (o.secure_boot && !vars.exists()) {
        let _ = fs::remove_file(&vars);
        if o.secure_boot {
            secure_vars(&vars_template, &vars, o.shim);
        }
    }
    if !vars.exists() {
        copy(&vars_template, &vars);
        let mut perms = fs::metadata(&vars).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        fs::set_permissions(&vars, perms).unwrap();
    }

    let mut cmd = Command::new(format!("qemu-system-{}", o.arch));
    if o.arch == "aarch64" {
        cmd.args([
            "-machine",
            "virt",
            "-cpu",
            "max",
            "-device",
            "ramfb",
            "-device",
            "qemu-xhci",
            "-device",
            "usb-kbd",
        ]);
    } else {
        if o.secure_boot {
            cmd.args([
                "-machine",
                "q35,smm=on",
                "-global",
                "driver=cfi.pflash01,property=secure,value=on",
            ]);
        } else {
            cmd.args(["-machine", "q35"]);
        }
        if Path::new("/dev/kvm").exists() {
            cmd.args(["-enable-kvm", "-cpu", "host"]);
        }
        let (w, h) = o.res.unwrap_or((3840, 2160));
        cmd.args([
            "-vga",
            "none",
            "-device",
            &format!("VGA,xres={w},yres={h},vgamem_mb=64"),
        ]);
        cmd.args([
            "-debugcon",
            &format!(
                "file:{}",
                o.log
                    .clone()
                    .unwrap_or_else(|| root().join("target/debugcon.log"))
                    .display()
            ),
        ]);
        cmd.args(["-global", "isa-debugcon.iobase=0xe9"]);
        cmd.args([
            "-device",
            "qemu-xhci",
            "-device",
            "usb-mouse",
            "-device",
            "usb-tablet",
        ]);
    }
    cmd.args([
        "-m", "1024", "-smp", "2", "-net", "none", "-serial", "stdio",
    ])
    .args([
        "-drive",
        &format!("if=pflash,format=raw,readonly=on,file={}", code.display()),
    ])
    .args([
        "-drive",
        &format!("if=pflash,format=raw,file={}", vars.display()),
    ]);
    if o.disk {
        let img = disk(&esp, &o.arch);
        cmd.args([
            "-drive",
            &format!("if=none,id=boot,format=raw,file={}", img.display()),
        ])
        .args(["-device", "virtio-blk-pci,drive=boot,bootindex=0"]);
    } else {
        cmd.args([
            "-drive",
            &format!("format=raw,file=fat:rw:{}", esp.display()),
        ]);
    }
    if o.headless {
        cmd.args(["-display", "none"]);
    }
    if let Some(m) = &o.monitor {
        cmd.args(["-monitor", &format!("unix:{},server,nowait", m.display())]);
    }
    let shown: Vec<String> = cmd
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    eprintln!(
        "+ {} {}",
        cmd.get_program().to_string_lossy(),
        shown.join(" ")
    );
    exec(cmd);
}

/// Replaces this process with `cmd`, so stopping xtask stops the VM too.
#[cfg(unix)]
fn exec(mut cmd: Command) -> ! {
    use std::os::unix::process::CommandExt;
    let err = cmd.exec();
    eprintln!("failed to run {:?}: {err}", cmd.get_program());
    exit(1)
}

#[cfg(not(unix))]
fn exec(mut cmd: Command) -> ! {
    run(&mut cmd);
    exit(0)
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some((cmd, rest)) = args.split_first() else {
        usage()
    };
    let o = parse(rest);
    match cmd.as_str() {
        "build" => {
            let p = build(&o, false);
            println!("{}", p.display());
        }
        "esp" => {
            esp(&o, false);
        }
        "disk" => {
            let e = esp(&o, false);
            disk(&e, &o.arch);
        }
        "run" => qemu(&o),
        _ => usage(),
    }
}
