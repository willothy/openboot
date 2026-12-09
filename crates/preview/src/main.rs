//! Renders boot menu frames to PNG on the host, for iterating on the UI without a VM.
//!
//! Usage: openboot-preview [WIDTHxHEIGHT] [OUT_DIR]

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::Instant;

use openboot_gfx::catalog;
use openboot_gfx::text::Typography;
use openboot_gfx::ui::{Config, Entry, Input, Tool, Ui};
use openboot_gfx::Canvas;

const REGULAR: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");
const SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf");

fn entry(id: &str, title: &str, subtitle: &str) -> Entry {
    Entry {
        title: title.into(),
        subtitle: subtitle.into(),
        icon: catalog::icon(id, title),
    }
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
        entry("windows", "Windows Boot Manager", "\\EFI\\Microsoft\\Boot\\bootmgfw.efi"),
        entry("nixos", "NixOS 25.11 (Xantusia)", "Linux 6.18.4 · Unified kernel image"),
        entry("fedora", "Fedora Linux 43", "shimx64.efi · Fedora"),
        entry("shell", "UEFI Shell", "\\EFI\\tools\\shellx64.efi"),
    ];
    let tools = vec![Tool::Firmware, Tool::Restart, Tool::Shutdown];
    let typo = Typography::new(REGULAR, SEMIBOLD).expect("fonts");
    let t0 = Instant::now();
    let mut ui = Ui::new(w, h, typo, entries, tools, Config::default(), 0.0);
    ui.set_clock("Tue 8 Dec  23:41".into());
    eprintln!("init {w}x{h}: {:?}", t0.elapsed());
    let mut sim = Sim { ui, now: 0.0, frames: 0, painted: 0 };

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
    sim.ui.notify("Failed to start loader: Security Violation".into());
    sim.run_until(3.9);
    shot(&sim, "06-notice");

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
    eprintln!("wrote PNGs to {}", out.display());
}
