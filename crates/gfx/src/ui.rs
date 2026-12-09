//! The boot menu scene.
//!
//! Each frame the scene is laid out into a list of [`Node`]s. A node's key
//! captures everything that affects its pixels, so comparing keys and bounds
//! against the previous frame yields the damaged regions. Only those regions
//! are repainted (background copy plus every node touching them) and handed
//! back for presentation, which keeps 4K panels smooth on a software renderer.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::anim::{Spring, ease_in_out_cubic, ease_out_cubic, lerp, progress};
use crate::background::{self, Glow};
use crate::canvas::Canvas;
use crate::color::{alpha_f, hex, mul8};
use crate::geom::{Rect, coalesce};
use crate::icons;
use crate::image::Image;
use crate::mask::Mask;
use crate::text::{Typography, Weight};

#[derive(Clone, Debug)]
pub struct Icon {
    pub monogram: String,
    pub top: u32,
    pub bottom: u32,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub title: String,
    pub subtitle: String,
    pub icon: Icon,
    /// Bootable versions of this entry, newest first, e.g. NixOS generations.
    /// With more than one, the first boots by default and the rest are offered in
    /// a submenu.
    pub versions: Vec<String>,
    /// Artwork replacing the monogram. Opaque images fill the tile; images with
    /// transparency are drawn as a logo on a neutral tile (or bare, see `Config`).
    pub image: Option<Image>,
}

#[derive(Clone, Debug)]
pub struct ToolButton {
    pub tool: Tool,
    /// Replaces the built-in glyph.
    pub image: Option<Image>,
}

impl From<Tool> for ToolButton {
    fn from(tool: Tool) -> Self {
        Self { tool, image: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    Firmware,
    Restart,
    Shutdown,
}

impl Tool {
    pub fn label(self) -> &'static str {
        match self {
            Tool::Firmware => "Firmware settings",
            Tool::Restart => "Restart",
            Tool::Shutdown => "Shut down",
        }
    }

    fn glyph(self) -> icons::Glyph {
        match self {
            Tool::Firmware => icons::Glyph::Firmware,
            Tool::Restart => icons::Glyph::Restart,
            Tool::Shutdown => icons::Glyph::Power,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lock {
    Locked,
    Unlocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Left,
    Right,
    Up,
    Down,
    Enter,
    Escape,
    Home,
    End,
    /// Opens the versions submenu (Tab, F2 or Insert).
    Options,
    Char(char),
    /// The pointer moved to this screen position.
    Pointer {
        x: i32,
        y: i32,
    },
    /// The primary button was pressed, or the screen tapped, at the pointer.
    Click,
    /// The wheel turned by this many notches; positive is towards the user.
    Scroll(i32),
}

/// What is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Tile(usize),
    Version(usize),
    Tool(usize),
}

/// Where the footer's system actions and key hints go this frame.
struct Footer {
    hints: Vec<(&'static str, &'static str)>,
    /// Widths of each hint's keys and action.
    measured: Vec<(i32, i32)>,
    hints_x: i32,
    tools_x: i32,
    tool_y: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Boot { entry: usize, version: usize },
    Tool(Tool),
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub bg_top: u32,
    pub bg_bottom: u32,
    pub glows: Vec<Glow>,
    pub accent: u32,
    pub text: u32,
    pub text_dim: u32,
    /// Backdrop for transparent icons.
    pub tile_top: u32,
    pub tile_bottom: u32,
    /// Drawn over the gradient, scaled to cover the screen.
    pub wallpaper: Option<Image>,
    /// How much to darken the wallpaper for legibility, 0..=255.
    pub wallpaper_dim: u32,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            bg_top: hex(0x141828),
            bg_bottom: hex(0x06070c),
            glows: vec![
                Glow {
                    cx: 180,
                    cy: 80,
                    radius: 900,
                    color: hex(0x3b4fd8),
                    strength: 40,
                },
                Glow {
                    cx: 880,
                    cy: 980,
                    radius: 800,
                    color: hex(0x7a3bd8),
                    strength: 28,
                },
            ],
            accent: hex(0x8aa4ff),
            text: hex(0xf3f5fb),
            text_dim: hex(0x9098ad),
            tile_top: hex(0x3a4156),
            tile_bottom: hex(0x1c202c),
            wallpaper: None,
            wallpaper_dim: 90,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub brand: String,
    /// Seconds before the default entry boots; `None` waits forever.
    pub timeout: Option<f32>,
    pub default: usize,
    /// Which of the default entry's versions its tile boots, e.g. an older
    /// generation chosen with `bootctl set-oneshot`.
    pub default_version: usize,
    pub animations: bool,
    /// UI scale; `None` derives it from the vertical resolution.
    pub scale: Option<f32>,
    pub theme: Theme,
    /// Put icons on app-style tiles; by default they are drawn bare, rEFInd style.
    pub icon_backdrop: bool,
    /// Instead of fading out, leave the loading screen up with its bar this far
    /// along, for a boot splash that draws the same screen to carry on from.
    pub handoff: Option<f32>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            brand: String::new(),
            timeout: Some(5.0),
            default: 0,
            default_version: 0,
            animations: true,
            scale: None,
            theme: Theme::default(),
            icon_backdrop: false,
            handoff: None,
        }
    }
}

#[derive(Clone, Copy)]
struct Metrics {
    s: f32,
    margin: i32,
    tile: i32,
    radius: i32,
    gap: i32,
    ring_pad: i32,
    shadow_blur: i32,
    shadow_dy: i32,
    lift: f32,
    row_y: i32,
    mono_size: u16,
    title_size: u16,
    title_y: i32,
    subtitle_size: u16,
    subtitle_y: i32,
    countdown_size: u16,
    countdown_y: i32,
    tool_h: i32,
    tool_gap: i32,
    tool_pad_x: i32,
    tool_inner_gap: i32,
    tool_icon: i32,
    tool_label_size: u16,
    hint_size: u16,
    hint_gap: i32,
    hint_sep: i32,
    /// Baseline of the footer: system actions on the left, key hints on the right.
    footer_y: i32,
    brand_size: u16,
    header_y: i32,
    lock_size: i32,
    sub_row: i32,
    sub_w: i32,
    sub_top: i32,
    sub_bottom: i32,
    progress_w: i32,
    progress_h: i32,
}

impl Metrics {
    fn new(w: i32, h: i32, scale: Option<f32>) -> Self {
        let s = scale.unwrap_or_else(|| (h as f32 / 1080.0).clamp(0.75, 4.0));
        let px = |v: f32| (v * s + 0.5) as i32;
        let pt = |v: f32| (v * s + 0.5) as u16;
        let tile = px(148.0);
        let row_y = (h as f32 * 0.42) as i32 - tile / 2;
        let title_y = row_y + tile + px(80.0);
        let subtitle_y = title_y + px(34.0);
        let footer_y = h - px(52.0);
        Self {
            s,
            margin: px(72.0),
            tile,
            radius: px(36.0),
            gap: px(44.0),
            ring_pad: px(14.0),
            shadow_blur: px(30.0),
            shadow_dy: px(12.0),
            lift: 4.0 * s,
            row_y,
            mono_size: pt(58.0),
            title_size: pt(34.0),
            title_y,
            subtitle_size: pt(17.0),
            subtitle_y,
            countdown_size: pt(15.0),
            countdown_y: subtitle_y + px(40.0),
            tool_h: px(44.0),
            tool_gap: px(6.0),
            tool_pad_x: px(16.0),
            tool_inner_gap: px(10.0),
            tool_icon: px(20.0),
            tool_label_size: pt(15.0),
            hint_size: pt(14.0),
            hint_gap: px(7.0),
            hint_sep: px(28.0),
            footer_y,
            brand_size: pt(18.0),
            header_y: px(52.0),
            lock_size: px(22.0),
            sub_row: px(44.0),
            sub_w: px(720.0).min(w - 2 * px(72.0)),
            sub_top: title_y + px(30.0),
            sub_bottom: footer_y - px(64.0),
            progress_w: px(320.0),
            progress_h: px(6.0).max(3),
        }
    }

    fn px(&self, v: f32) -> i32 {
        (v * self.s + 0.5) as i32
    }
}

/// Entry artwork, pre-scaled to the tile once at start-up.
enum Art {
    Monogram,
    BareMonogram,
    Full(Image),
    Logo(Image),
    Bare(Image),
}

impl Art {
    fn prepare(img: Option<&Image>, m: &Metrics, backdrop: bool) -> Self {
        match img {
            None if backdrop => Art::Monogram,
            None => Art::BareMonogram,
            Some(img) if img.is_opaque() => Art::Full(img.cover(m.tile, m.tile)),
            Some(img) if backdrop => {
                let inner = m.tile * 62 / 100;
                Art::Logo(img.contain(inner, inner))
            }
            Some(img) => {
                let inner = m.tile * 86 / 100;
                Art::Bare(img.contain(inner, inner))
            }
        }
    }
}

struct Masks {
    tile: Mask,
    tile_edge: Mask,
    tile_shadow: Mask,
    ring: Mask,
    plate: Mask,
    tool_plates: Vec<Mask>,
    tool_rings: Vec<Mask>,
    tool_glyphs: Vec<Mask>,
    lock: Option<Mask>,
    cursor: icons::Cursor,
    sub_plate: Mask,
    progress: Mask,
}

impl Masks {
    fn new(m: &Metrics, tools: &[ToolButton], tool_w: &[i32]) -> Self {
        let ring_size = m.tile + 2 * m.ring_pad;
        let stroke = (2.5 * m.s).max(1.5);
        Self {
            tile: Mask::rounded_rect(m.tile, m.tile, m.radius),
            tile_edge: Mask::rounded_ring(m.tile, m.tile, m.radius, (1.0 * m.s).max(1.0)),
            tile_shadow: Mask::shadow(m.tile, m.tile, m.radius, m.shadow_blur),
            ring: Mask::rounded_ring(ring_size, ring_size, m.radius + m.ring_pad, stroke),
            plate: Mask::rounded_rect(ring_size, ring_size, m.radius + m.ring_pad),
            tool_plates: tool_w
                .iter()
                .map(|&w| Mask::rounded_rect(w, m.tool_h, m.tool_h / 2))
                .collect(),
            tool_rings: tool_w
                .iter()
                .map(|&w| Mask::rounded_ring(w, m.tool_h, m.tool_h / 2, stroke))
                .collect(),
            tool_glyphs: tools
                .iter()
                .map(|t| icons::render(t.tool.glyph(), m.tool_icon, (2.2 * m.s).max(1.5)))
                .collect(),
            lock: None,
            cursor: icons::cursor(m.px(24.0)),
            sub_plate: Mask::rounded_rect(m.sub_w, m.sub_row, m.px(12.0)),
            progress: Mask::rounded_rect(m.progress_w, m.progress_h, m.progress_h / 2),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Row {
    Entries,
    Tools,
}

#[derive(Clone, Copy, Debug)]
enum Phase {
    Intro { start: f32 },
    Menu,
    Booting(Boot),
}

#[derive(Clone, Copy, Debug)]
struct Boot {
    start: f32,
    entry: usize,
    from_x: f32,
    progress: f32,
    loaded_at: Option<f32>,
}

const INTRO: f32 = 0.9;
const BOOT_GLIDE: f32 = 0.45;
const BOOT_FADE: f32 = 0.35;
/// How far along the bar is when openboot hands off to a splash screen.
pub const HANDOFF: f32 = 0.15;
/// When every part of the loading screen has finished appearing.
const BOOT_SETTLE: f32 = 0.5;
const LABEL_IN: f32 = 0.22;
const LABEL_OUT: f32 = 0.12;
const NOTICE: f32 = 5.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Label {
    None,
    Entry(usize),
}

enum Kind {
    Plate {
        x: i32,
        y: i32,
        alpha: u32,
    },
    Tile {
        i: usize,
        x: i32,
        y: i32,
        alpha: u32,
        dim: u32,
    },
    Ring {
        x: i32,
        y: i32,
        alpha: u32,
    },
    Tool {
        i: usize,
        x: i32,
        y: i32,
        alpha: u32,
        focus: u32,
    },
    Lock {
        x: i32,
        y: i32,
        alpha: u32,
    },
    Cursor {
        x: i32,
        y: i32,
    },
    SubPlate {
        x: i32,
        y: i32,
        alpha: u32,
    },
    Text {
        weight: Weight,
        size: u16,
        x: i32,
        baseline: i32,
        text: String,
        color: u32,
        alpha: u32,
    },
    Progress {
        x: i32,
        y: i32,
        fill: i32,
        alpha: u32,
    },
}

struct Node {
    bbox: Rect,
    key: u64,
    kind: Kind,
}

struct Key(u64);

impl Key {
    fn new() -> Self {
        Key(0xcbf2_9ce4_8422_2325)
    }

    fn add(mut self, v: impl Into<i64>) -> Self {
        let v: i64 = v.into();
        for b in v.to_le_bytes() {
            self.0 = (self.0 ^ b as u64).wrapping_mul(0x0100_0000_01b3);
        }
        self
    }

    fn str(mut self, s: &str) -> Self {
        for b in s.bytes() {
            self.0 = (self.0 ^ b as u64).wrapping_mul(0x0100_0000_01b3);
        }
        self.add(s.len() as i64)
    }
}

pub struct Ui {
    w: i32,
    h: i32,
    cfg: Config,
    m: Metrics,
    masks: Masks,
    typo: Typography,
    bg: Canvas,
    frame: Canvas,
    entries: Vec<Entry>,
    tools: Vec<Tool>,
    /// Width of each system action button: icon, label and padding.
    tool_w: Vec<i32>,
    art: Vec<Art>,
    tool_art: Vec<Option<Image>>,

    phase: Phase,
    now: f32,
    row: Row,
    sel: usize,
    tool_sel: usize,
    focus: Vec<Spring>,
    tool_focus: Vec<Spring>,
    ring_x: Spring,
    scroll: Spring,
    entries_active: Spring,
    progress_shown: Spring,

    label: Label,
    label_prev: Label,
    label_at: f32,

    /// The open versions submenu: (entry, selected version).
    sub: Option<(usize, usize)>,
    /// The default tile and the version it boots instead of its newest.
    pinned: Option<(usize, usize)>,
    /// Entry whose submenu is shown, kept while it fades out.
    sub_entry: usize,
    sub_open: Spring,
    sub_y: Spring,
    sub_scroll: Spring,

    countdown: Option<(f32, f32)>,
    countdown_cancelled: Option<f32>,
    /// Seconds last shown by the countdown, kept while it fades out.
    countdown_secs: i32,
    notice: Option<(String, f32)>,
    clock: String,
    lock: Option<Lock>,
    /// Where the pointer is, while it is in use; hidden again by the keyboard.
    cursor: Option<(i32, i32)>,

    prev: Vec<(Rect, u64)>,
    prev_fade: u32,
    dirty: Vec<Rect>,
}

impl Ui {
    pub fn new(
        width: usize,
        height: usize,
        mut typo: Typography,
        entries: Vec<Entry>,
        tools: Vec<ToolButton>,
        cfg: Config,
        now: f32,
    ) -> Self {
        let (w, h) = (width as i32, height as i32);
        let m = Metrics::new(w, h, cfg.scale);
        let tool_w: Vec<i32> = tools
            .iter()
            .map(|t| {
                let label = typo.measure(Weight::Regular, m.tool_label_size, t.tool.label());
                2 * m.tool_pad_x + m.tool_icon + m.tool_inner_gap + label.width
            })
            .collect();
        let masks = Masks::new(&m, &tools, &tool_w);
        let mut bg = Canvas::new(width, height);
        background::paint(
            &mut bg,
            cfg.theme.bg_top,
            cfg.theme.bg_bottom,
            &cfg.theme.glows,
        );
        if let Some(wp) = &cfg.theme.wallpaper {
            bg.draw_image(&wp.cover(w, h), 0, 0, 255, None);
            bg.darken(bg.bounds(), 256 - cfg.theme.wallpaper_dim.min(255));
        }
        let art = entries
            .iter()
            .map(|e| Art::prepare(e.image.as_ref(), &m, cfg.icon_backdrop))
            .collect();
        let tool_art = tools
            .iter()
            .map(|t| {
                t.image
                    .as_ref()
                    .map(|img| img.contain(m.tool_icon, m.tool_icon))
            })
            .collect();
        let tools: Vec<Tool> = tools.into_iter().map(|t| t.tool).collect();
        let mut frame = Canvas::new(width, height);
        frame.fill(0);

        let sel = cfg.default.min(entries.len().saturating_sub(1));
        let pinned = entries
            .get(sel)
            .filter(|e| cfg.default_version > 0 && cfg.default_version < e.versions.len())
            .map(|_| (sel, cfg.default_version));
        let omega = if cfg.animations { 24.0 } else { 1e6 };
        let focus = (0..entries.len())
            .map(|i| Spring::new((i == sel) as u32 as f32, omega))
            .collect();
        let tool_focus = (0..tools.len()).map(|_| Spring::new(0.0, omega)).collect();
        let row = if entries.is_empty() && !tools.is_empty() {
            Row::Tools
        } else {
            Row::Entries
        };
        let countdown = if entries.is_empty() {
            None
        } else {
            cfg.timeout.map(|t| (now, t))
        };
        let phase = if cfg.animations {
            Phase::Intro { start: now }
        } else {
            Phase::Menu
        };
        let label = if entries.is_empty() {
            Label::None
        } else {
            Label::Entry(sel)
        };

        let mut ui = Self {
            w,
            h,
            m,
            masks,
            typo,
            bg,
            frame,
            entries,
            tools,
            tool_w,
            art,
            tool_art,
            phase,
            now,
            row,
            sel,
            tool_sel: 0,
            focus,
            tool_focus,
            ring_x: Spring::new(0.0, omega * 1.1),
            scroll: Spring::new(0.0, omega),
            entries_active: Spring::new((row == Row::Entries) as u32 as f32, omega),
            progress_shown: Spring::new(0.0, omega * 0.6),
            label,
            label_prev: Label::None,
            label_at: now - 10.0,
            sub: None,
            pinned,
            sub_entry: 0,
            sub_open: Spring::new(0.0, omega),
            sub_y: Spring::new(0.0, omega * 1.1),
            sub_scroll: Spring::new(0.0, omega),
            countdown,
            countdown_cancelled: None,
            countdown_secs: 0,
            notice: None,
            clock: String::new(),
            lock: None,
            cursor: None,
            prev: Vec::new(),
            prev_fade: u32::MAX,
            dirty: Vec::new(),
            cfg,
        };
        ui.retarget();
        ui.ring_x.snap(ui.ring_x.target);
        ui.scroll.snap(ui.scroll.target);
        if row == Row::Tools {
            ui.tool_focus[0].snap(1.0);
        }
        ui
    }

    pub fn frame(&self) -> &Canvas {
        &self.frame
    }

    pub fn width(&self) -> usize {
        self.w as usize
    }

    pub fn height(&self) -> usize {
        self.h as usize
    }

    pub fn selected(&self) -> usize {
        self.sel
    }

    pub fn set_clock(&mut self, s: String) {
        self.clock = s;
    }

    /// Shows a padlock in the header: closed for enforced Secure Boot, open for setup mode.
    pub fn set_lock(&mut self, lock: Option<Lock>) {
        self.lock = lock;
        self.masks.lock = lock.map(|l| {
            let glyph = match l {
                Lock::Locked => icons::Glyph::Lock,
                Lock::Unlocked => icons::Glyph::Unlock,
            };
            icons::render(glyph, self.m.lock_size, (1.8 * self.m.s).max(1.2))
        });
    }

    pub fn notify(&mut self, msg: String) {
        self.notice = Some((msg, self.now));
    }

    /// Where the loading screen draws its progress bar.
    pub fn progress_bar(&self) -> Rect {
        let m = &self.m;
        Rect::new(
            (self.w - m.progress_w) / 2,
            m.subtitle_y - m.progress_h,
            m.progress_w,
            m.progress_h,
        )
    }

    pub fn is_booting(&self) -> bool {
        matches!(self.phase, Phase::Booting(_))
    }

    pub fn countdown_active(&self) -> bool {
        self.countdown.is_some()
    }

    fn content_width(&self) -> i32 {
        let n = self.entries.len() as i32;
        (n * self.m.tile + (n - 1).max(0) * self.m.gap).max(0)
    }

    fn row_left(&self) -> i32 {
        let cw = self.content_width();
        if cw <= self.w - 2 * self.m.margin {
            (self.w - cw) / 2
        } else {
            self.m.margin
        }
    }

    fn tile_offset(&self, i: usize) -> f32 {
        (i as i32 * (self.m.tile + self.m.gap)) as f32
    }

    fn tools_width(&self) -> i32 {
        let n = self.tools.len() as i32;
        self.tool_w.iter().sum::<i32>() + (n - 1).max(0) * self.m.tool_gap
    }

    fn footer(&mut self) -> Footer {
        let m = self.m;
        let hints = self.hints();
        let measured: Vec<(i32, i32)> = hints
            .iter()
            .map(|(k, a)| {
                (
                    self.typo.measure(Weight::SemiBold, m.hint_size, k).width,
                    self.typo.measure(Weight::Regular, m.hint_size, a).width,
                )
            })
            .collect();
        let hints_w = measured
            .iter()
            .map(|(k, a)| k + m.hint_gap + a)
            .sum::<i32>()
            + (measured.len() as i32 - 1).max(0) * m.hint_sep;
        let tools_w = self.tools_width();
        // One line when it fits; otherwise the actions sit centred above the hints.
        let inline = 2 * m.margin - m.tool_pad_x + tools_w + m.px(48.0) + hints_w <= self.w;
        let (tools_x, tools_baseline, hints_x) = if inline {
            // The buttons' padding hangs into the margin so their icons align with it.
            (
                m.margin - m.tool_pad_x,
                m.footer_y,
                self.w - m.margin - hints_w,
            )
        } else {
            (
                (self.w - tools_w) / 2,
                m.footer_y - m.px(60.0),
                (self.w - hints_w) / 2,
            )
        };
        Footer {
            hints,
            measured,
            hints_x,
            tools_x,
            tool_y: tools_baseline - m.hint_size as i32 * 36 / 100 - m.tool_h / 2,
        }
    }

    fn tool_x(&self, footer: &Footer, i: usize) -> i32 {
        footer.tools_x + self.tool_w[..i].iter().sum::<i32>() + i as i32 * self.m.tool_gap
    }

    fn target_at(&mut self, x: i32, y: i32) -> Option<Target> {
        let m = self.m;
        if let Some((e, _)) = self.sub {
            let sx = (self.w - m.sub_w) / 2;
            let rows = ((m.sub_bottom - m.sub_top) / m.sub_row).max(1);
            let bottom = m.sub_top + rows * m.sub_row;
            if x >= sx && x < sx + m.sub_w && y >= m.sub_top && y < bottom {
                let v = ((y - m.sub_top) as f32 + self.sub_scroll.value) as i32 / m.sub_row;
                return (v >= 0 && (v as usize) < self.entries[e].versions.len())
                    .then_some(Target::Version(v as usize));
            }
        }
        let top = m.row_y - m.ring_pad;
        if y >= top && y < top + m.tile + 2 * m.ring_pad {
            let left = self.row_left() as f32 - self.scroll.value;
            let hit = (0..self.entries.len()).find(|&i| {
                let tx = (left + self.tile_offset(i)) as i32;
                x >= tx - m.gap / 2 && x < tx + m.tile + m.gap / 2
            });
            if let Some(i) = hit {
                return Some(Target::Tile(i));
            }
        }
        let footer = self.footer();
        if y >= footer.tool_y && y < footer.tool_y + m.tool_h {
            return (0..self.tools.len())
                .find(|&i| {
                    let tx = self.tool_x(&footer, i);
                    x >= tx && x < tx + self.tool_w[i]
                })
                .map(Target::Tool);
        }
        None
    }

    fn hover(&mut self, target: Option<Target>) {
        match (target, self.sub) {
            (Some(Target::Version(v)), Some((e, _))) => self.sub = Some((e, v)),
            (Some(Target::Tile(i)), None) => {
                self.row = Row::Entries;
                self.sel = i;
            }
            (Some(Target::Tool(i)), None) => {
                self.row = Row::Tools;
                self.tool_sel = i;
            }
            _ => {}
        }
    }

    fn pointer(&mut self, input: Input) -> Option<Action> {
        let (x, y) = match input {
            Input::Pointer { x, y } => {
                self.cursor = Some((x, y));
                (x, y)
            }
            _ => self.cursor?,
        };
        let target = self.target_at(x, y);
        match input {
            Input::Pointer { .. } => self.hover(target),
            Input::Click => {
                self.hover(target);
                match (target, self.sub) {
                    (Some(Target::Version(v)), Some((e, _))) => {
                        return Some(Action::Boot {
                            entry: e,
                            version: v,
                        });
                    }
                    (Some(Target::Tile(i)), None) => return Some(self.boot_tile(i)),
                    (Some(Target::Tool(i)), None) => return Some(Action::Tool(self.tools[i])),
                    (_, Some(_)) => self.sub = None,
                    _ => {}
                }
            }
            Input::Scroll(d) => match self.sub {
                Some((e, v)) => {
                    let last = self.entries[e].versions.len().saturating_sub(1) as i32;
                    self.sub = Some((e, (v as i32 + d).clamp(0, last) as usize));
                }
                None if !self.entries.is_empty() => {
                    self.row = Row::Entries;
                    let last = self.entries.len() as i32 - 1;
                    self.sel = (self.sel as i32 + d).clamp(0, last) as usize;
                }
                None => {}
            },
            _ => {}
        }
        self.retarget();
        None
    }

    /// Key hints for the current focus, as (keys, action).
    fn hints(&self) -> Vec<(&'static str, &'static str)> {
        if self.sub.is_some() {
            return vec![("↑ ↓", "Choose"), ("Enter", "Boot"), ("Esc", "Back")];
        }
        match self.row {
            Row::Entries => {
                let mut v = vec![("← →", "Choose"), ("Enter", "Boot")];
                if self
                    .entries
                    .get(self.sel)
                    .is_some_and(|e| e.versions.len() > 1)
                {
                    v.push(("Tab", "Versions"));
                }
                if !self.tools.is_empty() {
                    v.push(("↓", "System"));
                }
                v
            }
            Row::Tools => vec![("← →", "Choose"), ("Enter", "Select"), ("↑", "Back")],
        }
    }

    fn retarget(&mut self) {
        let cw = self.content_width();
        let avail = self.w - 2 * self.row_left();
        let max_scroll = (cw - avail).max(0) as f32;
        let centre = self.tile_offset(self.sel) + self.m.tile as f32 / 2.0 - avail as f32 / 2.0;
        self.scroll.set(centre.clamp(0.0, max_scroll));
        self.ring_x.set(self.tile_offset(self.sel));
        for (i, f) in self.focus.iter_mut().enumerate() {
            f.set((self.row == Row::Entries && i == self.sel) as u32 as f32);
        }
        for (i, f) in self.tool_focus.iter_mut().enumerate() {
            f.set((self.row == Row::Tools && i == self.tool_sel) as u32 as f32);
        }
        self.entries_active
            .set((self.row == Row::Entries) as u32 as f32);
        self.sub_open.set(self.sub.is_some() as u32 as f32);
        if let Some((e, v)) = self.sub {
            let m = self.m;
            let n = self.entries[e].versions.len() as i32;
            let visible = ((m.sub_bottom - m.sub_top) / m.sub_row).max(1);
            let max_first = (n - visible).max(0);
            let first = if self.cursor.is_some() {
                // Under the pointer the list only scrolls to keep the choice in view,
                // so rows don't slide beneath a still cursor.
                let current = (self.sub_scroll.target / m.sub_row as f32) as i32;
                current
                    .clamp(v as i32 - visible + 1, v as i32)
                    .clamp(0, max_first)
            } else {
                (v as i32 - visible / 2).clamp(0, max_first)
            };
            self.sub_y.set((v as i32 * m.sub_row) as f32);
            self.sub_scroll.set((first * m.sub_row) as f32);
        }
        let label = if self.entries.is_empty() {
            Label::None
        } else {
            Label::Entry(self.sel)
        };
        if label != self.label {
            self.label_prev = self.label;
            self.label = label;
            self.label_at = self.now;
        }
    }

    fn version_of(&self, entry: usize) -> usize {
        match self.pinned {
            Some((e, v)) if e == entry => v,
            _ => 0,
        }
    }

    fn boot_tile(&self, entry: usize) -> Action {
        Action::Boot {
            entry,
            version: self.version_of(entry),
        }
    }

    fn cancel_countdown(&mut self) {
        if self.countdown.take().is_some() {
            self.countdown_cancelled = Some(self.now);
        }
    }

    pub fn handle(&mut self, input: Input) -> Option<Action> {
        if self.is_booting() {
            return None;
        }
        self.cancel_countdown();
        if matches!(
            input,
            Input::Pointer { .. } | Input::Click | Input::Scroll(_)
        ) {
            return self.pointer(input);
        }
        self.cursor = None;
        if let Some((e, v)) = self.sub {
            let nv = self.entries[e].versions.len();
            match input {
                Input::Up if v > 0 => self.sub = Some((e, v - 1)),
                Input::Down if v + 1 < nv => self.sub = Some((e, v + 1)),
                Input::Home => self.sub = Some((e, 0)),
                Input::End => self.sub = Some((e, nv.saturating_sub(1))),
                Input::Enter => {
                    return Some(Action::Boot {
                        entry: e,
                        version: v,
                    });
                }
                Input::Escape | Input::Options | Input::Left | Input::Right => self.sub = None,
                _ => {}
            }
            self.retarget();
            return None;
        }
        let n = self.entries.len();
        let nt = self.tools.len();
        match (self.row, input) {
            (Row::Entries, Input::Left) if self.sel > 0 => self.sel -= 1,
            (Row::Entries, Input::Right) if self.sel + 1 < n => self.sel += 1,
            (Row::Entries, Input::Home) => self.sel = 0,
            (Row::Entries, Input::End) => self.sel = n.saturating_sub(1),
            (Row::Entries, Input::Down) if nt > 0 => self.row = Row::Tools,
            (Row::Entries, Input::Enter) if n > 0 => return Some(self.boot_tile(self.sel)),
            (Row::Entries, Input::Options)
                if self
                    .entries
                    .get(self.sel)
                    .is_some_and(|e| e.versions.len() > 1) =>
            {
                self.sub = Some((self.sel, self.version_of(self.sel)));
                self.sub_entry = self.sel;
                self.sub_y.snap(0.0);
                self.sub_scroll.snap(0.0);
            }
            (Row::Tools, Input::Left) if self.tool_sel > 0 => self.tool_sel -= 1,
            (Row::Tools, Input::Right) if self.tool_sel + 1 < nt => self.tool_sel += 1,
            (Row::Tools, Input::Home) => self.tool_sel = 0,
            (Row::Tools, Input::End) => self.tool_sel = nt.saturating_sub(1),
            (Row::Tools, Input::Up | Input::Escape) if n > 0 => self.row = Row::Entries,
            (Row::Tools, Input::Enter) if nt > 0 => {
                return Some(Action::Tool(self.tools[self.tool_sel]));
            }
            (_, Input::Char(c @ '1'..='9')) => {
                let i = c as usize - '1' as usize;
                if i < n {
                    self.row = Row::Entries;
                    self.sel = i;
                    self.retarget();
                    return Some(self.boot_tile(i));
                }
            }
            _ => {}
        }
        self.retarget();
        None
    }

    /// Advances animations to `now` (seconds). Returns the default entry when the
    /// countdown expires.
    pub fn update(&mut self, now: f32) -> Option<Action> {
        let dt = (now - self.now).clamp(0.0, 0.1);
        self.now = now;
        self.springs().for_each(|s| s.step(dt));

        if let Phase::Intro { start } = self.phase
            && now - start >= INTRO
        {
            self.phase = Phase::Menu;
        }
        if let Phase::Booting(b) = self.phase {
            self.progress_shown.set(b.progress);
            if self.handoff_settled(&b) {
                self.springs().for_each(Spring::finish);
            }
        }
        if self
            .notice
            .as_ref()
            .is_some_and(|(_, at)| now - at > NOTICE)
        {
            self.notice = None;
        }
        if let Some((start, dur)) = self.countdown
            && now - start >= dur
            && !self.is_booting()
        {
            self.countdown = None;
            return Some(self.boot_tile(self.sel));
        }
        None
    }

    pub fn is_animating(&self) -> bool {
        !matches!(self.phase, Phase::Menu)
            || self.countdown.is_some()
            || self.countdown_cancelled.is_some_and(|t| self.now - t < 0.3)
            || self.now - self.label_at < LABEL_IN.max(LABEL_OUT)
            || self.notice.is_some()
            || self
                .focus
                .iter()
                .chain(&self.tool_focus)
                .any(|s| !s.settled())
            || [
                &self.ring_x,
                &self.scroll,
                &self.entries_active,
                &self.sub_open,
                &self.sub_y,
                &self.sub_scroll,
            ]
            .iter()
            .any(|s| !s.settled())
    }

    pub fn begin_boot(&mut self, entry: usize) {
        self.cancel_countdown();
        self.sub = None;
        self.row = Row::Entries;
        self.sel = entry;
        self.retarget();
        let from_x = self.row_left() as f32 + self.tile_offset(entry) - self.scroll.value;
        self.progress_shown.snap(0.0);
        self.phase = Phase::Booting(Boot {
            start: self.now,
            entry,
            from_x,
            progress: 0.0,
            loaded_at: None,
        });
    }

    /// How far along the bar is once loading finishes.
    fn loaded_progress(&self) -> f32 {
        self.cfg.handoff.map_or(1.0, |h| h.clamp(0.0, 1.0))
    }

    pub fn set_progress(&mut self, p: f32) {
        let end = self.loaded_progress();
        if let Phase::Booting(b) = &mut self.phase {
            b.progress = p.clamp(0.0, 1.0) * end;
        }
    }

    pub fn finish_loading(&mut self) {
        let end = self.loaded_progress();
        if let Phase::Booting(b) = &mut self.phase {
            b.progress = end;
            b.loaded_at.get_or_insert(self.now);
        }
    }

    /// True once the hand-off animation has finished: faded out, or with
    /// `handoff`, settled on its last frame.
    pub fn ready_to_launch(&self) -> bool {
        let Phase::Booting(b) = self.phase else {
            return false;
        };
        if self.cfg.handoff.is_some() {
            return self.handoff_settled(&b);
        }
        match self.fade_out_start(&b) {
            Some(t) => !self.cfg.animations || self.now - t >= BOOT_FADE,
            None => false,
        }
    }

    /// With `handoff`, the loading screen has reached its last frame; springs
    /// still moving are jumped to their targets so the frame is exact.
    fn handoff_settled(&self, b: &Boot) -> bool {
        self.cfg.handoff.is_some() && b.loaded_at.is_some() && self.now - b.start >= BOOT_SETTLE
    }

    fn springs(&mut self) -> impl Iterator<Item = &mut Spring> {
        self.focus
            .iter_mut()
            .chain(self.tool_focus.iter_mut())
            .chain([
                &mut self.ring_x,
                &mut self.scroll,
                &mut self.entries_active,
                &mut self.progress_shown,
                &mut self.sub_open,
                &mut self.sub_y,
                &mut self.sub_scroll,
            ])
    }

    fn fade_out_start(&self, b: &Boot) -> Option<f32> {
        let loaded = b.loaded_at?;
        if !self.cfg.animations || self.cfg.handoff.is_some() {
            return Some(loaded);
        }
        let shown_full = self.progress_shown.value > self.loaded_progress() - 0.02;
        shown_full.then(|| loaded.max(b.start + BOOT_GLIDE))
    }

    /// Returns to the menu after a failed boot.
    pub fn abort_boot(&mut self, msg: String) {
        self.phase = Phase::Menu;
        self.prev_fade = u32::MAX;
        self.notify(msg);
    }

    fn global_fade(&self) -> f32 {
        match self.phase {
            Phase::Intro { start } => ease_out_cubic(progress(self.now, start, 0.35)),
            Phase::Booting(_) if self.cfg.handoff.is_some() => 1.0,
            Phase::Booting(b) => match self.fade_out_start(&b) {
                Some(t) if self.cfg.animations => {
                    1.0 - ease_in_out_cubic(progress(self.now, t, BOOT_FADE))
                }
                Some(_) => 0.0,
                None => 1.0,
            },
            Phase::Menu => 1.0,
        }
    }

    fn layout(&mut self) -> Vec<Node> {
        let m = self.m;
        let now = self.now;
        let mut nodes = Vec::new();

        let (others, intro_start, boot) = match self.phase {
            Phase::Intro { start } => (1.0, Some(start), None),
            Phase::Menu => (1.0, None, None),
            Phase::Booting(b) => (
                1.0 - ease_out_cubic(progress(now, b.start, 0.25)),
                None,
                Some(b),
            ),
        };
        let chrome = match intro_start {
            Some(st) => ease_out_cubic(progress(now, st + 0.3, 0.5)),
            None => 1.0,
        } * others;

        let left = self.row_left() as f32 - self.scroll.value;
        let lifted = |f: f32| m.row_y - (m.lift * f + 0.5) as i32;
        let tile_anim = |i: usize| -> (f32, i32) {
            match intro_start {
                Some(st) => {
                    let t = progress(now, st + 0.08 + i as f32 * 0.05, 0.55);
                    (
                        ease_out_cubic(t),
                        ((1.0 - ease_out_cubic(t)) * 48.0 * m.s) as i32,
                    )
                }
                None => (1.0, 0),
            }
        };

        let active = self.entries_active.value;
        let ring_alpha = match boot {
            Some(b) => 1.0 - ease_out_cubic(progress(now, b.start, 0.18)),
            None => {
                let (a, _) = tile_anim(self.sel);
                a * active
            }
        };
        let ring_x = (left + self.ring_x.value) as i32 - m.ring_pad;
        let ring_y = lifted(1.0) - m.ring_pad;
        let rs = m.tile + 2 * m.ring_pad;
        let tiles = self.cfg.icon_backdrop;
        if !self.entries.is_empty() && !tiles && ring_alpha > 0.0 {
            let a = alpha_f(ring_alpha);
            nodes.push(Node {
                bbox: Rect::new(ring_x, ring_y, rs, rs),
                key: Key::new().add(1).add(ring_x).add(ring_y).add(a).0,
                kind: Kind::Plate {
                    x: ring_x,
                    y: ring_y,
                    alpha: a,
                },
            });
        }

        for i in 0..self.entries.len() {
            let f = self.focus[i].value;
            let (a, dy) = tile_anim(i);
            let mut x = (left + self.tile_offset(i)) as i32;
            let y = lifted(f) + dy;
            let mut alpha = a;
            if let Some(b) = boot {
                if i == b.entry {
                    let t = ease_in_out_cubic(progress(now, b.start, BOOT_GLIDE));
                    x = lerp(b.from_x, ((self.w - m.tile) / 2) as f32, t) as i32;
                } else {
                    alpha *= others;
                }
            }
            if alpha <= 0.0 {
                continue;
            }
            let alpha = alpha_f(alpha);
            let dim_max = if tiles { 0.42 } else { 0.55 };
            let dim = alpha_f((1.0 - f) * dim_max * lerp(0.6, 1.0, active));
            let bbox = Rect::new(x, y, m.tile, m.tile).union(&Rect::new(
                x - m.shadow_blur,
                y - m.shadow_blur + m.shadow_dy,
                m.tile + 2 * m.shadow_blur,
                m.tile + 2 * m.shadow_blur,
            ));
            nodes.push(Node {
                bbox,
                key: Key::new()
                    .add(2)
                    .add(i as i64)
                    .add(x)
                    .add(y)
                    .add(alpha)
                    .add(dim)
                    .0,
                kind: Kind::Tile {
                    i,
                    x,
                    y,
                    alpha,
                    dim,
                },
            });
        }

        if !self.entries.is_empty() && tiles && ring_alpha > 0.0 {
            let a = alpha_f(ring_alpha);
            nodes.push(Node {
                bbox: Rect::new(ring_x, ring_y, rs, rs),
                key: Key::new().add(3).add(ring_x).add(ring_y).add(a).0,
                kind: Kind::Ring {
                    x: ring_x,
                    y: ring_y,
                    alpha: a,
                },
            });
        }

        let title_alpha = chrome * lerp(0.55, 1.0, active);
        let open = self.sub_open.value.clamp(0.0, 1.0);
        let closed = 1.0 - open;
        let text_w = self.w - 2 * m.margin;
        let label_in = ease_out_cubic(progress(now, self.label_at, LABEL_IN));
        let label_out = 1.0 - ease_out_cubic(progress(now, self.label_at, LABEL_OUT));
        if let Some(b) = boot {
            let a = ease_out_cubic(progress(now, b.start + 0.12, 0.3));
            let title = format!("Starting {}", self.entries[b.entry].title);
            self.push_centered(
                &mut nodes,
                10,
                Weight::SemiBold,
                m.title_size,
                m.title_y,
                &title,
                self.cfg.theme.text,
                a,
                text_w,
            );
            let bar_a = alpha_f(ease_out_cubic(progress(now, b.start + 0.18, 0.3)));
            let bar = self.progress_bar();
            let (bx, by) = (bar.x, bar.y);
            let fill = (self.progress_shown.value * bar.w as f32) as i32;
            nodes.push(Node {
                bbox: bar,
                key: Key::new().add(11).add(fill).add(bar_a).0,
                kind: Kind::Progress {
                    x: bx,
                    y: by,
                    fill,
                    alpha: bar_a,
                },
            });
        } else {
            for (label, a, dy) in [
                (self.label_prev, label_out, 0.0),
                (self.label, label_in, (1.0 - label_in) * 10.0 * m.s),
            ] {
                if a <= 0.0 {
                    continue;
                }
                if let Label::Entry(i) = label {
                    let e = &self.entries[i];
                    let (t, s) = (e.title.clone(), e.subtitle.clone());
                    let dy = dy as i32;
                    self.push_centered(
                        &mut nodes,
                        12,
                        Weight::SemiBold,
                        m.title_size,
                        m.title_y + dy,
                        &t,
                        self.cfg.theme.text,
                        a * title_alpha,
                        text_w,
                    );
                    self.push_centered(
                        &mut nodes,
                        13,
                        Weight::Regular,
                        m.subtitle_size,
                        m.subtitle_y + dy,
                        &s,
                        self.cfg.theme.text_dim,
                        a * title_alpha * closed,
                        text_w,
                    );
                }
            }
            if self.entries.is_empty() {
                self.push_centered(
                    &mut nodes,
                    12,
                    Weight::SemiBold,
                    m.title_size,
                    m.title_y,
                    "No boot entries found",
                    self.cfg.theme.text,
                    chrome,
                    text_w,
                );
                self.push_centered(
                    &mut nodes,
                    13,
                    Weight::Regular,
                    m.subtitle_size,
                    m.subtitle_y,
                    "Check openboot.conf and filesystem drivers",
                    self.cfg.theme.text_dim,
                    chrome,
                    text_w,
                );
            }
        }

        if open > 0.0 && boot.is_none() {
            self.push_submenu(&mut nodes, open * chrome);
        }

        let cd_alpha = match (self.countdown, self.countdown_cancelled) {
            (Some(_), _) => chrome,
            (None, Some(t)) => (1.0 - ease_out_cubic(progress(now, t, 0.3))) * others,
            _ => 0.0,
        };
        if let Some((start, dur)) = self.countdown {
            self.countdown_secs = libm::ceilf((dur - (now - start)).max(0.0)) as i32;
        }
        if cd_alpha > 0.0 && !self.entries.is_empty() && boot.is_none() {
            let text = format!("Starting in {}s", self.countdown_secs);
            self.push_centered(
                &mut nodes,
                14,
                Weight::Regular,
                m.countdown_size,
                m.countdown_y,
                &text,
                self.cfg.theme.text_dim,
                cd_alpha * closed,
                text_w,
            );
        }

        if let Some((msg, at)) = &self.notice {
            let a = ease_out_cubic(progress(now, *at, 0.2))
                * (1.0 - ease_out_cubic(progress(now, *at + NOTICE - 0.4, 0.4)));
            let msg = msg.clone();
            self.push_centered(
                &mut nodes,
                16,
                Weight::SemiBold,
                m.subtitle_size,
                m.countdown_y + m.px(48.0),
                &msg,
                hex(0xff8a8a),
                a * others * closed,
                text_w,
            );
        }

        let footer = self.footer();
        let tool_alpha = alpha_f(chrome * lerp(0.4, 1.0, closed));
        let tool_y = footer.tool_y;
        for i in 0..self.tools.len() {
            let x = self.tool_x(&footer, i);
            let w = self.tool_w[i];
            let focus = alpha_f(self.tool_focus[i].value);
            nodes.push(Node {
                bbox: Rect::new(x, tool_y, w, m.tool_h),
                key: Key::new()
                    .add(20)
                    .add(i as i64)
                    .add(x)
                    .add(tool_y)
                    .add(focus)
                    .add(tool_alpha)
                    .0,
                kind: Kind::Tool {
                    i,
                    x,
                    y: tool_y,
                    alpha: tool_alpha,
                    focus,
                },
            });
        }

        let mut x = footer.hints_x;
        for (i, ((k, a), (kw, aw))) in footer.hints.iter().zip(&footer.measured).enumerate() {
            let id = 50 + 2 * i as i64;
            self.push_text(
                &mut nodes,
                id,
                Weight::SemiBold,
                m.hint_size,
                x,
                m.footer_y,
                k,
                self.cfg.theme.text,
                chrome * 0.6,
            );
            x += kw + m.hint_gap;
            self.push_text(
                &mut nodes,
                id + 1,
                Weight::Regular,
                m.hint_size,
                x,
                m.footer_y,
                a,
                self.cfg.theme.text_dim,
                chrome * 0.8,
            );
            x += aw + m.hint_sep;
        }

        let brand = self.cfg.brand.clone();
        self.push_text(
            &mut nodes,
            30,
            Weight::SemiBold,
            m.brand_size,
            m.margin,
            m.header_y,
            &brand,
            self.cfg.theme.text,
            chrome * 0.85,
        );
        if !self.clock.is_empty() {
            let clock = self.clock.clone();
            let w = self
                .typo
                .measure(Weight::Regular, m.brand_size, &clock)
                .width;
            self.push_text(
                &mut nodes,
                31,
                Weight::Regular,
                m.brand_size,
                (self.w - w) / 2,
                m.header_y,
                &clock,
                self.cfg.theme.text_dim,
                chrome,
            );
        }
        if let Some(lock) = self.lock {
            let size = m.lock_size;
            let x = self.w - m.margin - size;
            let y = m.header_y - (m.brand_size as i32 * 36 / 100) - size / 2;
            let alpha = alpha_f(chrome * 0.85);
            nodes.push(Node {
                bbox: Rect::new(x, y, size, size),
                key: Key::new().add(33).add(lock as i64).add(alpha).0,
                kind: Kind::Lock { x, y, alpha },
            });
        }
        if let Some((x, y)) = self.cursor
            && boot.is_none()
        {
            let c = &self.masks.cursor;
            let (cx, cy) = (x - c.pad, y - c.pad);
            nodes.push(Node {
                bbox: Rect::new(cx, cy, c.fill.width, c.fill.height),
                key: Key::new().add(60).add(cx).add(cy).0,
                kind: Kind::Cursor { x: cx, y: cy },
            });
        }

        nodes
    }

    fn push_submenu(&mut self, nodes: &mut Vec<Node>, alpha: f32) {
        let m = self.m;
        let e = self.sub_entry;
        let versions = self.entries[e].versions.clone();
        let sel = self.sub.map(|(_, v)| v);
        let scroll = self.sub_scroll.value;
        let slide = (1.0 - alpha) * 12.0 * m.s;
        let x = (self.w - m.sub_w) / 2;
        let n = versions.len();
        let row = m.sub_row as f32;
        let bottom =
            m.sub_top as f32 + (((m.sub_bottom - m.sub_top) / m.sub_row).max(1) * m.sub_row) as f32;
        // Rows fade out past the edges; the outermost visible row is dimmed when more lie beyond it.
        let edge = |i: usize, top: f32| -> f32 {
            let from_top = (top - m.sub_top as f32) / row;
            let from_bottom = (bottom - top - row) / row;
            let t = if i == 0 { 1.0 } else { 0.4 + 0.6 * from_top };
            let b = if i + 1 == n {
                1.0
            } else {
                0.4 + 0.6 * from_bottom
            };
            t.min(b)
                .min(1.0 + from_top)
                .min(1.0 + from_bottom)
                .clamp(0.0, 1.0)
        };
        let plate_top = m.sub_top as f32 + self.sub_y.value - scroll + slide;
        let plate_alpha = match sel {
            Some(v) => alpha_f(alpha * edge(v, plate_top)),
            None => 0,
        };
        if plate_alpha > 0 {
            let y = plate_top as i32;
            nodes.push(Node {
                bbox: Rect::new(x, y, m.sub_w, m.sub_row),
                key: Key::new().add(40).add(y).add(plate_alpha).0,
                kind: Kind::SubPlate {
                    x,
                    y,
                    alpha: plate_alpha,
                },
            });
        }
        let size = m.subtitle_size + m.px(1.0) as u16;
        let baseline_in_row = m.sub_row / 2 + size as i32 * 36 / 100;
        for (i, label) in versions.iter().enumerate() {
            let top = m.sub_top as f32 + (i as i32 * m.sub_row) as f32 - scroll + slide;
            let a = alpha * edge(i, top);
            if a <= 0.0 {
                continue;
            }
            let color = if sel == Some(i) {
                self.cfg.theme.text
            } else {
                self.cfg.theme.text_dim
            };
            let inset = m.px(20.0);
            let baseline = top as i32 + baseline_in_row;
            let (name, details) = match label.split_once('\t') {
                Some((n, d)) => (n, d),
                None => (label.as_str(), ""),
            };
            let details_w = if details.is_empty() {
                0
            } else {
                let w = self.typo.measure(Weight::Regular, size, details).width;
                self.push_text(
                    nodes,
                    42,
                    Weight::Regular,
                    size,
                    x + m.sub_w - inset - w,
                    baseline,
                    details,
                    self.cfg.theme.text_dim,
                    a * if sel == Some(i) { 0.9 } else { 0.6 },
                );
                w + m.px(32.0)
            };
            let name =
                self.typo
                    .ellipsize(Weight::Regular, size, name, m.sub_w - 2 * inset - details_w);
            self.push_text(
                nodes,
                41,
                Weight::Regular,
                size,
                x + inset,
                baseline,
                &name,
                color,
                a,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_text(
        &mut self,
        nodes: &mut Vec<Node>,
        id: i64,
        weight: Weight,
        size: u16,
        x: i32,
        baseline: i32,
        text: &str,
        color: u32,
        alpha: f32,
    ) {
        if alpha <= 0.0 || text.is_empty() {
            return;
        }
        let b = self.typo.measure(weight, size, text);
        let pad = size as i32 / 4 + 2;
        let alpha = alpha_f(alpha);
        nodes.push(Node {
            bbox: Rect::new(
                x - pad,
                baseline + b.top - pad,
                b.width + 2 * pad,
                b.bottom - b.top + 2 * pad,
            ),
            key: Key::new()
                .add(id)
                .add(x)
                .add(baseline)
                .add(alpha)
                .add(color as i64)
                .str(text)
                .0,
            kind: Kind::Text {
                weight,
                size,
                x,
                baseline,
                text: String::from(text),
                color,
                alpha,
            },
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn push_centered(
        &mut self,
        nodes: &mut Vec<Node>,
        id: i64,
        weight: Weight,
        size: u16,
        baseline: i32,
        text: &str,
        color: u32,
        alpha: f32,
        max_w: i32,
    ) {
        let text = self.typo.ellipsize(weight, size, text, max_w);
        let w = self.typo.measure(weight, size, &text).width;
        self.push_text(
            nodes,
            id,
            weight,
            size,
            (self.w - w) / 2,
            baseline,
            &text,
            color,
            alpha,
        );
    }

    /// Renders the next frame, returning it with the regions that changed.
    pub fn render(&mut self) -> (&Canvas, &[Rect]) {
        let nodes = self.layout();
        let fade = (self.global_fade().clamp(0.0, 1.0) * 256.0 + 0.5) as u32;
        let full = self.bounds();

        self.dirty.clear();
        if fade != self.prev_fade || nodes.len() != self.prev.len() {
            self.dirty.push(full);
        } else {
            for (n, (pb, pk)) in nodes.iter().zip(&self.prev) {
                if n.key != *pk || n.bbox != *pb {
                    self.dirty.push(*pb);
                    self.dirty.push(n.bbox);
                }
            }
            coalesce(&mut self.dirty, self.m.px(8.0));
            let area: i64 = self.dirty.iter().map(|r| r.area()).sum();
            if area * 2 > full.area() {
                self.dirty.clear();
                self.dirty.push(full);
            }
        }
        for r in self.dirty.iter_mut() {
            *r = r.intersect(&full);
        }
        self.dirty.retain(|r| !r.is_empty());

        let Ui {
            frame,
            bg,
            typo,
            masks,
            entries,
            tools,
            art,
            tool_art,
            cfg,
            m,
            dirty,
            ..
        } = self;
        let mut p = Painter {
            frame,
            typo,
            masks,
            entries,
            tools,
            art,
            tool_art,
            theme: &cfg.theme,
            m,
            tiles: cfg.icon_backdrop,
        };
        for r in dirty.iter() {
            p.frame.set_clip(*r);
            if fade == 0 {
                p.frame.fill_rect(*r, 0, 255);
                continue;
            }
            p.frame.copy_from(bg, *r);
            for n in nodes.iter().filter(|n| n.bbox.intersects(r)) {
                p.draw(&n.kind);
            }
            p.frame.darken(*r, fade);
        }
        self.frame.reset_clip();

        self.prev = nodes.into_iter().map(|n| (n.bbox, n.key)).collect();
        self.prev_fade = fade;
        (&self.frame, &self.dirty)
    }

    fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.w, self.h)
    }
}

struct Painter<'a> {
    frame: &'a mut Canvas,
    typo: &'a mut Typography,
    masks: &'a Masks,
    entries: &'a [Entry],
    tools: &'a [Tool],
    art: &'a [Art],
    tool_art: &'a [Option<Image>],
    theme: &'a Theme,
    m: &'a Metrics,
    tiles: bool,
}

impl Painter<'_> {
    fn draw(&mut self, kind: &Kind) {
        let m = self.m;
        let mk = self.masks;
        match *kind {
            Kind::Plate { x, y, alpha } => {
                self.frame
                    .draw_mask(&mk.plate, x, y, self.theme.text, mul8(alpha, 26));
            }
            Kind::Tile {
                i,
                x,
                y,
                alpha,
                dim,
            } => {
                match &self.art[i] {
                    Art::Bare(img) => {
                        let (ix, iy) =
                            (x + (m.tile - img.width) / 2, y + (m.tile - img.height) / 2);
                        self.frame
                            .draw_image(img, ix, iy, mul8(alpha, 255 - dim), None);
                        return;
                    }
                    Art::Full(img) if !self.tiles => {
                        self.frame
                            .draw_image(img, x, y, mul8(alpha, 255 - dim), Some(&mk.tile));
                        return;
                    }
                    Art::BareMonogram => {
                        let icon = &self.entries[i].icon;
                        let b = self
                            .typo
                            .measure(Weight::Regular, m.mono_size, &icon.monogram);
                        let tx = x + (m.tile - b.width) / 2;
                        let baseline = y + m.tile / 2 - (b.top + b.bottom) / 2;
                        self.typo.draw(
                            self.frame,
                            Weight::Regular,
                            m.mono_size,
                            tx,
                            baseline,
                            &icon.monogram,
                            self.theme.text,
                            mul8(alpha, 255 - dim),
                        );
                        return;
                    }
                    _ => {}
                }
                self.frame.draw_mask(
                    &mk.tile_shadow,
                    x - m.shadow_blur,
                    y - m.shadow_blur + m.shadow_dy,
                    0,
                    mul8(alpha, 150),
                );
                match &self.art[i] {
                    Art::Monogram => {
                        let icon = &self.entries[i].icon;
                        self.frame.draw_mask_vgradient(
                            &mk.tile,
                            x,
                            y,
                            icon.top,
                            icon.bottom,
                            alpha,
                        );
                        let b = self
                            .typo
                            .measure(Weight::SemiBold, m.mono_size, &icon.monogram);
                        let tx = x + (m.tile - b.width) / 2;
                        let baseline = y + m.tile / 2 - (b.top + b.bottom) / 2;
                        self.typo.draw(
                            self.frame,
                            Weight::SemiBold,
                            m.mono_size,
                            tx,
                            baseline,
                            &icon.monogram,
                            0xFFFFFF,
                            alpha,
                        );
                    }
                    Art::Full(img) => self.frame.draw_image(img, x, y, alpha, Some(&mk.tile)),
                    Art::Logo(img) => {
                        self.frame.draw_mask_vgradient(
                            &mk.tile,
                            x,
                            y,
                            self.theme.tile_top,
                            self.theme.tile_bottom,
                            alpha,
                        );
                        let (ix, iy) =
                            (x + (m.tile - img.width) / 2, y + (m.tile - img.height) / 2);
                        self.frame.draw_image(img, ix, iy, alpha, None);
                    }
                    Art::Bare(_) | Art::BareMonogram => unreachable!(),
                }
                self.frame
                    .draw_mask(&mk.tile_edge, x, y, 0xFFFFFF, mul8(alpha, 46));
                if dim > 0 {
                    self.frame.draw_mask(&mk.tile, x, y, 0, mul8(alpha, dim));
                }
            }
            Kind::Ring { x, y, alpha } => {
                self.frame
                    .draw_mask(&mk.ring, x, y, self.theme.accent, alpha);
            }
            Kind::Tool {
                i,
                x,
                y,
                alpha,
                focus,
            } => {
                if self.tiles {
                    self.frame
                        .draw_mask(&mk.tool_plates[i], x, y, 0xFFFFFF, mul8(alpha, 16));
                    if focus > 0 {
                        self.frame.draw_mask(
                            &mk.tool_rings[i],
                            x,
                            y,
                            self.theme.accent,
                            mul8(alpha, focus),
                        );
                    }
                } else if focus > 0 {
                    self.frame.draw_mask(
                        &mk.tool_plates[i],
                        x,
                        y,
                        self.theme.text,
                        mul8(alpha, mul8(focus, 26)),
                    );
                }
                let ix = x + m.tool_pad_x;
                let icon_alpha = mul8(alpha, 150 + mul8(focus, 105));
                if let Some(img) = &self.tool_art[i] {
                    let (gx, gy) = (
                        ix + (m.tool_icon - img.width) / 2,
                        y + (m.tool_h - img.height) / 2,
                    );
                    self.frame.draw_image(img, gx, gy, icon_alpha, None);
                } else {
                    let g = &mk.tool_glyphs[i];
                    let (gx, gy) = (
                        ix + (m.tool_icon - g.width) / 2,
                        y + (m.tool_h - g.height) / 2,
                    );
                    self.frame.draw_mask(g, gx, gy, self.theme.text, icon_alpha);
                }
                let label = self.tools[i].label();
                let color = crate::color::lerp(self.theme.text_dim, self.theme.text, focus);
                let baseline = y + m.tool_h / 2 + m.tool_label_size as i32 * 36 / 100;
                self.typo.draw(
                    self.frame,
                    Weight::Regular,
                    m.tool_label_size,
                    ix + m.tool_icon + m.tool_inner_gap,
                    baseline,
                    label,
                    color,
                    alpha,
                );
            }
            Kind::SubPlate { x, y, alpha } => {
                self.frame
                    .draw_mask(&mk.sub_plate, x, y, self.theme.text, mul8(alpha, 26));
            }
            Kind::Cursor { x, y } => {
                self.frame
                    .draw_mask(&mk.cursor.outline, x, y, 0x101218, 220);
                self.frame.draw_mask(&mk.cursor.fill, x, y, 0xFFFFFF, 255);
            }
            Kind::Lock { x, y, alpha } => {
                if let Some(g) = &mk.lock {
                    self.frame.draw_mask(g, x, y, self.theme.text_dim, alpha);
                }
            }
            Kind::Text {
                weight,
                size,
                x,
                baseline,
                ref text,
                color,
                alpha,
            } => {
                self.typo
                    .draw(self.frame, weight, size, x, baseline, text, color, alpha);
            }
            Kind::Progress { x, y, fill, alpha } => {
                let mask = &mk.progress;
                self.frame.draw_mask(mask, x, y, 0xFFFFFF, mul8(alpha, 36));
                let accent = self.theme.accent;
                self.frame.clipped(Rect::new(x, y, fill, mask.height), |c| {
                    c.draw_mask(mask, x, y, accent, alpha);
                });
            }
        }
    }
}
