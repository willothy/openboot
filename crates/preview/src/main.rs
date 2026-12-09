//! Renders boot menu frames to PNG on the host, for iterating on the UI without a VM.
//!
//! Usage: openboot-preview [WIDTHxHEIGHT] [OUT_DIR]

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::Instant;

use openboot_gfx::Canvas;
use openboot_gfx::catalog;
use openboot_gfx::image::Image;
use openboot_gfx::text::Typography;
use openboot_gfx::ui::{Config, Entry, Input, Lock, Tool, Ui};

const REGULAR: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");
const SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf");

fn entry(id: &str, title: &str, subtitle: &str) -> Entry {
    Entry {
        title: title.into(),
        subtitle: subtitle.into(),
        icon: catalog::icon(id, title),
        versions: Vec::new(),
        image: builtin_icon(id),
    }
}

/// The icon openboot embeds for `id`, as a real install would show it.
fn builtin_icon(id: &str) -> Option<Image> {
    let name = match id {
        "windows" => "win",
        other => other,
    };
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../assets/icons/os_{name}.png"));
    Image::decode_png(&std::fs::read(path).ok()?).ok()
}

fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(rgba).unwrap();
    out
}

/// A transparent "logo": a ring with a dot, like a typical rEFInd os_*.png.
fn logo_png() -> Vec<u8> {
    let n = 128u32;
    let mut px = vec![0u8; (n * n * 4) as usize];
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 - 63.5, y as f32 - 63.5);
            let d = (dx * dx + dy * dy).sqrt();
            let ring = (1.0 - ((d - 44.0).abs() - 8.0).clamp(0.0, 1.0)) * 255.0;
            let dot = (1.0 - (d - 16.0).clamp(0.0, 1.0)) * 255.0;
            let a = ring.max(dot) as u8;
            let i = ((y * n + x) * 4) as usize;
            px[i..i + 4].copy_from_slice(&[120, 200, 255, a]);
        }
    }
    encode_png(n, n, &px)
}

/// Opaque full-bleed artwork.
fn art_png() -> Vec<u8> {
    let n = 256u32;
    let mut px = vec![0u8; (n * n * 4) as usize];
    for y in 0..n {
        for x in 0..n {
            let i = ((y * n + x) * 4) as usize;
            let stripe = if (x + y) / 32 % 2 == 0 { 40 } else { 0 };
            px[i..i + 4].copy_from_slice(&[
                (230 - y / 3) as u8,
                (90 + x / 4 + stripe) as u8,
                (60 + y / 2) as u8,
                255,
            ]);
        }
    }
    encode_png(n, n, &px)
}

fn wallpaper_png(w: u32, h: u32) -> Vec<u8> {
    let mut px = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            px[i..i + 4].copy_from_slice(&[
                (x * 90 / w) as u8 + 20,
                (y * 120 / h) as u8 + 40,
                110,
                255,
            ]);
        }
    }
    encode_png(w, h, &px)
}

fn save(canvas: &Canvas, path: &Path) {
    let file = BufWriter::new(File::create(path).expect("create png"));
    let mut enc = png::Encoder::new(file, canvas.width() as u32, canvas.height() as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    let mut data = Vec::with_capacity(canvas.width() * canvas.height() * 3);
    for p in canvas.pixels() {
        data.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
    }
    w.write_image_data(&data).expect("png data");
}

struct Sim {
    ui: Ui,
    now: f32,
    frames: u32,
    painted: u64,
}

impl Sim {
    fn run_until(&mut self, t: f32) {
        while self.now < t {
            self.now += 1.0 / 60.0;
            self.ui.update(self.now);
            let px: i64 = self.ui.render().1.iter().map(|r| r.area()).sum();
            self.painted += px as u64;
            self.frames += 1;
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (w, h) = args
        .next()
        .and_then(|s| {
            let (a, b) = s.split_once('x')?;
            Some((a.parse().ok()?, b.parse().ok()?))
        })
        .unwrap_or((1920usize, 1080usize));
    let out = PathBuf::from(args.next().unwrap_or_else(|| "target/preview".into()));
    std::fs::create_dir_all(&out).expect("create out dir");

    let entries = vec![
        entry("arch", "Arch Linux", "vmlinuz-linux · ESP"),
        entry(
            "windows",
            "Windows Boot Manager",
            "\\EFI\\Microsoft\\Boot\\bootmgfw.efi",
        ),
        entry(
            "nixos",
            "NixOS",
            "Generation 42 NixOS 26.05 (Linux 6.18.67), built on 2026-12-08",
        ),
        entry("fedora", "Fedora Linux 43", "shimx64.efi · Fedora"),
        entry("shell", "UEFI Shell", "\\EFI\\tools\\shellx64.efi"),
    ];
    let tools = [Tool::Firmware, Tool::Restart, Tool::Shutdown];
    let logo = Image::decode_png(&logo_png()).expect("logo png");
    let art = Image::decode_png(&art_png()).expect("art png");
    let mut entries = entries;
    entries[2].versions = (30..=42)
        .rev()
        .flat_map(|g| {
            let day = g - 12;
            let kernel = if g > 38 { "6.18.67" } else { "6.18.4" };
            let details = format!("Linux {kernel} · 2026-12-{day:02}");
            let base = format!("Generation {g}\t{details}");
            if g == 41 {
                vec![base, format!("Generation {g} (gaming)\t{details}")]
            } else {
                vec![base]
            }
        })
        .collect();
    let typo = Typography::new(REGULAR, SEMIBOLD).expect("fonts");
    let t0 = Instant::now();
    let mut ui = Ui::new(
        w,
        h,
        typo,
        entries.clone(),
        tools.iter().map(|&t| t.into()).collect(),
        Config::default(),
        0.0,
    );
    ui.set_clock("Tue 8 Dec  23:41".into());
    ui.set_lock(Some(Lock::Locked));
    eprintln!("init {w}x{h}: {:?}", t0.elapsed());
    let mut sim = Sim {
        ui,
        now: 0.0,
        frames: 0,
        painted: 0,
    };

    let shot = |sim: &Sim, name: &str| save(sim.ui.frame(), &out.join(format!("{name}.png")));

    sim.run_until(0.25);
    shot(&sim, "01-intro");
    sim.run_until(1.2);
    shot(&sim, "02-menu");

    let t1 = Instant::now();
    let (f0, p0) = (sim.frames, sim.painted);
    sim.ui.handle(Input::Right);
    sim.run_until(1.3);
    shot(&sim, "03-moving");
    sim.run_until(2.0);
    let frames = sim.frames - f0;
    eprintln!(
        "selection change: {frames} frames, {:.1}% of screen repainted per frame, {:?}/frame",
        (sim.painted - p0) as f64 / frames as f64 / (w * h) as f64 * 100.0,
        t1.elapsed() / frames
    );
    shot(&sim, "04-selected");

    sim.ui.handle(Input::Down);
    sim.ui.handle(Input::Right);
    sim.run_until(2.8);
    shot(&sim, "05-tools");

    sim.ui.handle(Input::Up);
    sim.run_until(3.5);
    sim.ui
        .notify("Failed to start loader: Security Violation".into());
    sim.run_until(3.9);
    shot(&sim, "06-notice");

    sim.ui.handle(Input::Right);
    sim.run_until(4.6);
    sim.ui.handle(Input::Options);
    sim.run_until(4.75);
    shot(&sim, "06b-submenu-opening");
    sim.run_until(5.3);
    shot(&sim, "06c-submenu");
    for _ in 0..9 {
        sim.ui.handle(Input::Down);
    }
    sim.run_until(6.2);
    shot(&sim, "06d-submenu-scrolled");
    sim.ui.handle(Input::Escape);
    sim.run_until(6.9);

    let (wi, hi) = (w as i32, h as i32);
    sim.ui.handle(Input::Pointer {
        x: wi * 60 / 100,
        y: hi * 43 / 100,
    });
    sim.run_until(7.4);
    shot(&sim, "09-pointer-tile");
    sim.ui.handle(Input::Pointer {
        x: wi * 17 / 100,
        y: hi - hi * 52 / 1080,
    });
    sim.run_until(7.9);
    shot(&sim, "10-pointer-tool");
    sim.ui.handle(Input::Pointer {
        x: wi / 2,
        y: hi * 42 / 100,
    });
    sim.run_until(8.2);
    sim.ui.handle(Input::Options);
    sim.ui.handle(Input::Pointer {
        x: wi * 45 / 100,
        y: hi * 72 / 100,
    });
    sim.run_until(8.8);
    shot(&sim, "11-pointer-versions");
    sim.ui.handle(Input::Escape);
    sim.ui.handle(Input::Pointer {
        x: wi / 2,
        y: hi * 42 / 100,
    });
    sim.run_until(9.4);

    sim.ui.begin_boot(sim.ui.selected());
    for i in 0..10 {
        sim.ui.set_progress(i as f32 / 10.0);
        sim.run_until(sim.now + 0.04);
    }
    shot(&sim, "07-loading");
    sim.ui.finish_loading();
    let start = sim.now;
    while !sim.ui.ready_to_launch() && sim.now - start < 3.0 {
        sim.run_until(sim.now + 1.0 / 60.0);
    }
    eprintln!("handoff fade finished {:.2}s after load", sim.now - start);

    let mut cfg = Config {
        icon_backdrop: true,
        ..Config::default()
    };
    cfg.theme.wallpaper = Some(Image::decode_png(&wallpaper_png(640, 360)).expect("wallpaper png"));
    entries[3].image = Some(art.clone());
    for e in &mut entries {
        e.image.get_or_insert_with(|| logo.clone());
    }
    let typo = Typography::new(REGULAR, SEMIBOLD).expect("fonts");
    let mut tiles = Sim {
        ui: Ui::new(
            w,
            h,
            typo,
            entries,
            tools.iter().map(|&t| t.into()).collect(),
            cfg,
            0.0,
        ),
        now: 0.0,
        frames: 0,
        painted: 0,
    };
    tiles.ui.handle(Input::Right);
    tiles.run_until(1.5);
    shot(&tiles, "08-tiles-wallpaper");
    eprintln!("wrote PNGs to {}", out.display());
}
