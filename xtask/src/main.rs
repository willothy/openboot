//! Developer tasks.
//!
//!   cargo xtask build [--release] [--arch x86_64|aarch64]
//!   cargo xtask esp   [--release] [--demo] [--kernel PATH [--initrd PATH] [--cmdline STR]]
//!   cargo xtask run   [esp options] [--res WxH] [--headless] [--monitor SOCKET]
//!
//! `run` boots the ESP in QEMU with OVMF. Firmware is found via `$OVMF_CODE` and
//! `$OVMF_VARS`, `$OVMF_DIR`, or common distro paths. `--demo` adds copies of
//! openboot as fake vendor loaders so there is something to choose from;
//! `--kernel` adds a BLS entry for a real EFI-stub kernel.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{exit, Command};

struct Opts {
    release: bool,
    arch: String,
    demo: bool,
    kernel: Option<PathBuf>,
    initrd: Option<PathBuf>,
    cmdline: String,
    res: Option<(u32, u32)>,
    headless: bool,
    monitor: Option<PathBuf>,
}

fn usage() -> ! {
    eprintln!("usage: cargo xtask <build|esp|run> [--release] [--arch x86_64|aarch64] [--demo] [--kernel PATH] [--initrd PATH] [--cmdline STR] [--res WxH] [--headless] [--monitor SOCKET]");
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
        res: None,
        headless: false,
        monitor: None,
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
            "--monitor" => o.monitor = Some(val().into()),
            "--res" => {
                let v = val();
                let (w, h) = v.split_once('x').unwrap_or_else(|| usage());
                o.res = Some((w.parse().unwrap_or_else(|_| usage()), h.parse().unwrap_or_else(|_| usage())));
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
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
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
    cmd.current_dir(root()).args(["build", "-p", "openboot", "--target", &target]);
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
    copy(&bin, &esp.join(format!("EFI/BOOT/BOOT{}.EFI", suffix.to_uppercase())));
    copy(&root().join("examples/openboot.toml"), &esp.join("EFI/BOOT/openboot.toml"));

    if o.demo {
        for dir in ["fedora", "debian", "nixos"] {
            copy(&bin, &esp.join(format!("EFI/{dir}/grub{suffix}.efi")));
        }
        copy(&bin, &esp.join("EFI/Microsoft/Boot/bootmgfw.efi"));
    }
    if let Some(k) = &o.kernel {
        copy(k, &esp.join("vmlinuz-demo"));
        let mut entry = String::from("title Linux (xtask)\nversion demo\nsort-key linux\nlinux /vmlinuz-demo\n");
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
            &[("AAVMF_CODE.fd", "AAVMF_VARS.fd"), ("QEMU_EFI-pflash.raw", "vars-template-pflash.raw")],
            &["/usr/share/AAVMF", "/usr/share/edk2/aarch64", "/usr/share/qemu-efi-aarch64"],
        )
    } else {
        (
            &[("OVMF_CODE.fd", "OVMF_VARS.fd"), ("OVMF_CODE_4M.fd", "OVMF_VARS_4M.fd"), ("OVMF_CODE.4m.fd", "OVMF_VARS.4m.fd")],
            &["/usr/share/OVMF", "/usr/share/edk2/x64", "/usr/share/edk2-ovmf/x64", "/usr/share/edk2/ovmf"],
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
    let (code, vars_template) = firmware(&o.arch);
    let vars = root().join("target").join(format!("vars-{}.fd", o.arch));
    if !vars.exists() {
        copy(&vars_template, &vars);
        let mut perms = fs::metadata(&vars).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        fs::set_permissions(&vars, perms).unwrap();
    }

    let mut cmd = Command::new(format!("qemu-system-{}", o.arch));
    if o.arch == "aarch64" {
        cmd.args(["-machine", "virt", "-cpu", "max", "-device", "ramfb", "-device", "qemu-xhci", "-device", "usb-kbd"]);
    } else {
        cmd.args(["-machine", "q35"]);
        if Path::new("/dev/kvm").exists() {
            cmd.args(["-enable-kvm", "-cpu", "host"]);
        }
        let (w, h) = o.res.unwrap_or((1920, 1080));
        cmd.args(["-vga", "none", "-device", &format!("VGA,xres={w},yres={h},vgamem_mb=64")]);
        cmd.args(["-debugcon", &format!("file:{}", root().join("target/debugcon.log").display())]);
        cmd.args(["-global", "isa-debugcon.iobase=0xe9"]);
    }
    cmd.args(["-m", "1024", "-smp", "2", "-net", "none", "-serial", "stdio"])
        .args(["-drive", &format!("if=pflash,format=raw,readonly=on,file={}", code.display())])
        .args(["-drive", &format!("if=pflash,format=raw,file={}", vars.display())])
        .args(["-drive", &format!("format=raw,file=fat:rw:{}", esp.display())]);
    if o.headless {
        cmd.args(["-display", "none"]);
    }
    if let Some(m) = &o.monitor {
        cmd.args(["-monitor", &format!("unix:{},server,nowait", m.display())]);
    }
    run(&mut cmd);
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some((cmd, rest)) = args.split_first() else { usage() };
    let o = parse(rest);
    match cmd.as_str() {
        "build" => {
            let p = build(&o, false);
            println!("{}", p.display());
        }
        "esp" => {
            esp(&o, false);
        }
        "run" => qemu(&o),
        _ => usage(),
    }
}
