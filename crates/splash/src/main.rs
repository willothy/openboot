//! Renders a Plymouth theme that carries on from openboot's loading screen.
//!
//! With `display.splash`, openboot leaves its loading screen up when it starts
//! the OS. This draws that same frame with openboot's renderer and settings,
//! so the theme starts on exactly the pixels openboot left, and the progress
//! bar continues from where openboot stopped it.
//!
//! Usage: openboot-splash --out DIR [--config openboot.toml] [--dir ESP_DIR]
//!        [--size WIDTHxHEIGHT] [--title NixOS] [--os nixos]

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::process::exit;

use openboot_config::{Config, Resolution};
use openboot_gfx::image::Image;
use openboot_gfx::text::Typography;
use openboot_gfx::ui::{self, Entry, Ui};
use openboot_gfx::{Rect, catalog};

const REGULAR: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");
const SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf");
const SCRIPT: &str = include_str!("openboot.script");
const NAME: &str = "openboot";

struct Opts {
    out: PathBuf,
    config: Option<PathBuf>,
    dir: Option<PathBuf>,
    size: Option<(usize, usize)>,
    title: String,
    os: String,
}

fn usage() -> ! {
    eprintln!(
        "usage: openboot-splash --out DIR [--config openboot.toml] [--dir ESP_DIR] \
         [--size WIDTHxHEIGHT] [--title NixOS] [--os nixos]"
    );
    exit(2)
}

fn fail(msg: impl std::fmt::Display) -> ! {
    eprintln!("openboot-splash: {msg}");
    exit(1)
}

fn parse_size(s: &str) -> Option<(usize, usize)> {
    let (w, h) = s.split_once(['x', 'X'])?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

fn parse() -> Opts {
    let mut o = Opts {
        out: PathBuf::new(),
        config: None,
        dir: None,
        size: None,
        title: "NixOS".into(),
        os: "nixos".into(),
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut val = || args.next().unwrap_or_else(|| usage());
        match a.as_str() {
            "--out" => o.out = val().into(),
            "--config" => o.config = Some(val().into()),
            "--dir" => o.dir = Some(val().into()),
            "--size" => o.size = Some(parse_size(&val()).unwrap_or_else(|| usage())),
            "--title" => o.title = val(),
            "--os" => o.os = val(),
            _ => usage(),
        }
    }
    if o.out.as_os_str().is_empty() {
        usage();
    }
    o
}

fn load_png(path: &Path) -> Option<Image> {
    let bytes = std::fs::read(path).ok()?;
    match Image::decode_png(&bytes) {
        Ok(img) => Some(img),
        Err(e) => fail(format!("{}: {e:?}", path.display())),
    }
}

/// The icon openboot would show for `os`: the icon theme's, else the built-in one.
fn icon(cfg: &Config, dir: Option<&Path>, os: &str) -> Option<Image> {
    let names = catalog::icon_names(os);
    let themed = dir
        .map(|d| d.join(&cfg.display.icons))
        .and_then(|icons| names.iter().find_map(|n| load_png(&icons.join(n))));
    themed.or_else(|| {
        names.iter().find_map(|n| {
            let (_, bytes) = catalog::ICONS
                .iter()
                .find(|(b, _)| b.eq_ignore_ascii_case(n))?;
            Image::decode_png(bytes).ok()
        })
    })
}

/// The frame openboot leaves up once loading reaches `progress` of the bar.
fn render(
    cfg: &Config,
    wallpaper: Option<Image>,
    entry: Entry,
    size: (usize, usize),
    progress: f32,
) -> (Vec<u32>, Rect) {
    let typo = Typography::new(REGULAR, SEMIBOLD).expect("bundled fonts are valid");
    let ui_cfg = ui::Config {
        timeout: None,
        handoff: Some(progress),
        ..cfg.ui(wallpaper)
    };
    let mut ui = Ui::new(size.0, size.1, typo, vec![entry], Vec::new(), ui_cfg, 0.0);
    let frame = 1.0 / 60.0;
    let mut now = 0.0;
    while now < 1.5 {
        now += frame;
        ui.update(now);
        ui.render();
    }
    ui.begin_boot(0);
    ui.finish_loading();
    let start = now;
    while !ui.ready_to_launch() {
        if now - start > 10.0 {
            fail("the loading screen never settled");
        }
        now += frame;
        ui.update(now);
        ui.render();
    }
    let bar = ui.progress_bar();
    (ui.frame().pixels().to_vec(), bar)
}

/// The pixels of `r` in a `width`-wide frame, as 8-bit RGB.
fn rgb(frame: &[u32], width: i32, r: Rect) -> Vec<u8> {
    let mut out = Vec::with_capacity((r.w * r.h * 3) as usize);
    for y in r.y..r.bottom() {
        let row = (y * width) as usize;
        for &p in &frame[row + r.x as usize..row + r.right() as usize] {
            out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
        }
    }
    out
}

fn write_png(path: &Path, w: i32, h: i32, rgb: &[u8]) {
    let file = File::create(path).unwrap_or_else(|e| fail(format!("{}: {e}", path.display())));
    let mut enc = png::Encoder::new(BufWriter::new(file), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .and_then(|mut w| w.write_image_data(rgb))
        .unwrap_or_else(|e| fail(format!("{}: {e}", path.display())));
}

fn main() {
    let o = parse();
    let cfg = match &o.config {
        Some(p) => {
            let text = std::fs::read_to_string(p)
                .unwrap_or_else(|e| fail(format!("{}: {e}", p.display())));
            match Config::parse(&text) {
                (cfg, None) => cfg,
                (_, Some(e)) => fail(e),
            }
        }
        None => Config::default(),
    };
    let size = o.size.or(match cfg.resolution() {
        Resolution::Exact(w, h) => Some((w, h)),
        _ => None,
    });
    let Some(size) = size else {
        fail("pass --size, or set display.resolution to the screen's WIDTHxHEIGHT");
    };
    let dir = o.dir.as_deref();
    let wallpaper = cfg
        .display
        .background
        .as_ref()
        .and_then(|p| dir.map(|d| d.join(p)))
        .and_then(|p| load_png(&p));
    let entry = Entry {
        title: o.title.clone(),
        subtitle: String::new(),
        icon: catalog::icon(&o.os, &o.title),
        versions: Vec::new(),
        image: icon(&cfg, dir, &o.os),
    };

    let (frame, bar) = render(&cfg, wallpaper.clone(), entry.clone(), size, 0.0);
    let (full, _) = render(&cfg, wallpaper, entry, size, 1.0);
    let theme = cfg.ui(None).theme;

    std::fs::create_dir_all(&o.out).unwrap_or_else(|e| fail(format!("{}: {e}", o.out.display())));
    let (w, h) = (size.0 as i32, size.1 as i32);
    write_png(
        &o.out.join("background.png"),
        w,
        h,
        &rgb(&frame, w, Rect::new(0, 0, w, h)),
    );
    write_png(&o.out.join("bar.png"), bar.w, bar.h, &rgb(&full, w, bar));

    let channel = |shift: u32| format!("{:.4}", ((theme.text >> shift) & 0xFF) as f32 / 255.0);
    let script = SCRIPT
        .replace("@WIDTH@", &w.to_string())
        .replace("@HEIGHT@", &h.to_string())
        .replace("@BAR_X@", &bar.x.to_string())
        .replace("@BAR_Y@", &bar.y.to_string())
        .replace("@START@", &ui::HANDOFF.to_string())
        .replace("@TEXT_R@", &channel(16))
        .replace("@TEXT_G@", &channel(8))
        .replace("@TEXT_B@", &channel(0));
    std::fs::write(o.out.join(format!("{NAME}.script")), script).unwrap_or_else(|e| fail(e));
    let dir = std::path::absolute(&o.out).unwrap_or_else(|e| fail(e));
    std::fs::write(
        o.out.join(format!("{NAME}.plymouth")),
        format!(
            "[Plymouth Theme]\nName=openboot\nDescription=Carries on from openboot's loading screen\nModuleName=script\n\n\
             [script]\nImageDir={d}\nScriptFile={d}/{NAME}.script\n",
            d = dir.display()
        ),
    )
    .unwrap_or_else(|e| fail(e));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The theme's first frame, the background with the bar cropped to where
    /// openboot stopped it, is exactly the frame openboot leaves up.
    #[test]
    fn theme_starts_on_openboots_last_frame() {
        let cfg = Config::default();
        let size = (1280, 800);
        let entry = Entry {
            title: "NixOS".into(),
            subtitle: String::new(),
            icon: catalog::icon("nixos", "NixOS"),
            versions: Vec::new(),
            image: icon(&cfg, None, "nixos"),
        };
        let (mut composed, bar) = render(&cfg, None, entry.clone(), size, 0.0);
        let (full, _) = render(&cfg, None, entry.clone(), size, 1.0);
        let (handoff, _) = render(&cfg, None, entry, size, ui::HANDOFF);
        let fill = (ui::HANDOFF as f64 * bar.w as f64).floor() as i32;
        assert!(fill > 0);
        let w = size.0 as i32;
        for y in bar.y..bar.bottom() {
            let row = (y * w) as usize;
            let span = row + bar.x as usize..row + (bar.x + fill) as usize;
            composed[span.clone()].copy_from_slice(&full[span]);
        }
        assert!(
            composed == handoff,
            "the theme's first frame differs from openboot's"
        );
    }
}
