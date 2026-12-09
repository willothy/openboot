#![no_std]
#![no_main]

extern crate alloc;

mod art;
mod bli;
mod clock;
mod config;
mod display;
mod drivers;
mod fs;
mod input;
mod launch;
mod logger;
mod pointer;
mod sbat;
mod scan;
mod secureboot;
mod system;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::time::Duration;

use openboot_gfx::catalog;
use openboot_gfx::text::Typography;
use openboot_gfx::ui::{self, Action, Tool, Ui};
use uefi::boot;
use uefi::prelude::*;
use uefi::runtime::ResetType;

use crate::art::Art;
use crate::clock::Clock;
use crate::config::{Config, DefaultEntry};
use crate::display::Display;
use crate::scan::{BootEntry, Found, Origin};

const REGULAR: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");
const SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf");
const FRAME: Duration = Duration::from_micros(16_667);

#[entry]
fn main() -> Status {
    logger::init();
    let _ = boot::set_watchdog_timer(0, 0x10000, None);
    log::info!("openboot {}", env!("CARGO_PKG_VERSION"));

    let Some(origin) = system::origin() else {
        log::error!("can't determine where openboot was loaded from");
        return Status::LOAD_ERROR;
    };
    log::info!("loaded from {}", origin.path);
    let clock = Clock::new();
    bli::init(&clock, &origin);

    let sb = secureboot::state();
    log::info!(
        "secure boot: {}{}{}",
        if sb.enabled { "enabled" } else { "disabled" },
        if sb.setup_mode { ", setup mode" } else { "" },
        if sb.shim { ", started by shim" } else { "" }
    );
    let (mut cfg, cfg_error) = load_config(&origin);
    let requests = bli::requests();
    if let Some(t) = requests.timeout_oneshot.or(requests.timeout) {
        cfg.timeout = t;
    }
    if cfg.scan.drivers {
        drivers::load(&origin);
    }
    let mut volumes = fs::volumes();
    let found = scan::scan(&mut volumes, &origin, &cfg);
    drop(volumes);
    bli::set_entries(found.entries.iter().map(|e| e.id.as_str()));
    let groups = scan::group(&found.entries);
    let (default, pinned) = default_index(&cfg, &requests, &found);
    let default = if pinned {
        default
    } else {
        groups
            .iter()
            .find(|g| g.contains(&default))
            .map_or(default, |g| g[0])
    };
    let default = if found.entries.get(default).is_some_and(BootEntry::bad) {
        // Boot counting gave up on it: fall back to the newest entry of its family
        // that still boots (group heads are), or any that does.
        let fallback = groups
            .iter()
            .find(|g| g.contains(&default))
            .map(|g| g[0])
            .filter(|&i| !found.entries[i].bad())
            .or_else(|| found.entries.iter().position(|e| !e.bad()))
            .unwrap_or(default);
        log::warn!(
            "{} failed to boot; defaulting to {}",
            found.entries[default].id,
            found.entries[fallback].id
        );
        fallback
    } else {
        default
    };
    log::info!("{} entries, default {default}", found.entries.len());

    if cfg.timeout < 0 && !found.entries.is_empty() && input::poll().is_none() {
        boot_now(&found, default, &cfg, &origin, &clock);
    }

    let Some(display) = Display::open(cfg.resolution()) else {
        log::warn!("no graphics output; booting the default entry");
        return text_fallback(&found, default, &cfg, &origin, &clock);
    };
    logger::graphics_started();
    let mut app = App::new(display, clock, &found, &groups, default, &cfg, &origin);
    app.ui.set_lock(if sb.setup_mode {
        Some(ui::Lock::Unlocked)
    } else if sb.enabled {
        Some(ui::Lock::Locked)
    } else {
        None
    });
    if let Some(e) = cfg_error {
        app.ui.notify(e);
    }
    app.run(&found, &groups, &cfg, &origin)
}

fn load_config(origin: &Origin) -> (Config, Option<String>) {
    let path = fs::join(origin.dir(), "openboot.toml");
    match fs::Volume::open(origin.device)
        .ok()
        .and_then(|mut v| v.read_string(&path, 64 * 1024))
    {
        Some(text) => Config::parse(&text),
        None => {
            log::info!("no {path}; using defaults");
            (Config::default(), None)
        }
    }
}

/// The entry to boot by default, and whether the OS asked for exactly that one
/// rather than for its tile.
fn default_index(cfg: &Config, requests: &bli::Requests, found: &Found) -> (usize, bool) {
    let entries = &found.entries;
    let by_id = |pattern: &Option<String>| {
        let pattern = pattern.as_deref()?;
        let i = entries.iter().position(|e| bli::glob(pattern, &e.id));
        if i.is_none() {
            log::warn!("no entry matches {pattern}");
        }
        i
    };
    // Even a one-shot boot is recorded for @saved, so this comes first.
    let saved = requests.saved || matches!(&cfg.default, DefaultEntry::Name(n) if n == "@saved");
    let last_booted = if saved { bli::use_saved() } else { None };
    if let Some(i) = by_id(&requests.oneshot)
        .or_else(|| by_id(&requests.default))
        .or_else(|| by_id(&last_booted))
    {
        return (i, true);
    }
    let by_key = |key: &str| {
        entries
            .iter()
            .zip(&found.labels)
            .position(|(e, label)| e.key(label) == key)
    };
    let pick = match &cfg.default {
        DefaultEntry::Index(i) => Some(i.saturating_sub(1)),
        DefaultEntry::Name(n) if n == "last" || n == "@saved" => {
            system::last_entry().and_then(|k| by_key(&k))
        }
        DefaultEntry::Name(n) => {
            let n = n.to_ascii_lowercase();
            entries.iter().position(|e| {
                e.title.to_ascii_lowercase().contains(&n)
                    || e.path.to_ascii_lowercase().contains(&n)
            })
        }
    };
    (pick.filter(|&i| i < entries.len()).unwrap_or(0), false)
}

fn ui_entry(found: &Found, group: &[usize], art: &mut Art) -> ui::Entry {
    let e = &found.entries[group[0]];
    // A row is `name\tdetails`; a specialisation's name gains what its title adds, e.g. "(gaming)".
    let label = |m: &BootEntry| {
        let (name, mut details) = match &m.version {
            Some(v) => scan::version_columns(v),
            None => (m.subtitle.clone(), None),
        };
        if m.bad() {
            details = Some(match details {
                Some(d) => format!("Failed to boot · {d}"),
                None => String::from("Failed to boot"),
            });
        }
        let name = match m.title.strip_prefix(e.title.as_str()) {
            _ if m.title == e.title => name,
            Some(extra) => format!("{name}{extra}"),
            None => format!("{} · {name}", m.title),
        };
        match details {
            Some(d) => format!("{name}\t{d}"),
            None => name,
        }
    };
    ui::Entry {
        title: e.title.clone(),
        subtitle: e.subtitle.clone(),
        icon: catalog::icon(&e.os, &e.title),
        versions: if group.len() > 1 {
            group.iter().map(|&i| label(&found.entries[i])).collect()
        } else {
            Vec::new()
        },
        image: art.entry(e),
    }
}

/// Counts this boot against the entry's tries by renaming its file.
fn count_boot(e: &BootEntry) {
    let Some(c) = &e.counter else { return };
    let next = c.next_name();
    let renamed = fs::Volume::open(e.device).and_then(|mut v| v.rename(&c.path, &next));
    match renamed {
        Ok(()) => {
            let path = fs::join(fs::parent(&c.path), &next);
            log::info!("boot counting: {} -> {path}", c.path);
            bli::boot_count_path(&path);
        }
        Err(err) => log::warn!("boot counting: can't rename {}: {:?}", c.path, err.status()),
    }
}

fn before_launch(found: &Found, i: usize, cfg: &Config, origin: &Origin, clock: &Clock) {
    count_boot(&found.entries[i]);
    system::remember(&found.entries[i].key(&found.labels[i]));
    bli::selected(clock, &found.entries[i].id);
    if cfg.log {
        write_log(origin);
    }
}

fn write_log(origin: &Origin) {
    use uefi::proto::media::file::{File, FileAttribute, FileMode};
    use uefi::proto::media::fs::SimpleFileSystem;
    let path = fs::join(origin.dir(), "openboot.log");
    let Ok(mut sfs) = fs::open_shared::<SimpleFileSystem>(origin.device) else {
        return;
    };
    let Ok(mut root) = sfs.open_volume() else {
        return;
    };
    let Ok(name) = uefi::CString16::try_from(path.as_str()) else {
        return;
    };
    if let Ok(f) = root.open(&name, FileMode::Read, FileAttribute::empty()) {
        let _ = f.delete();
    }
    if let Some(mut f) = root
        .open(&name, FileMode::CreateReadWrite, FileAttribute::empty())
        .ok()
        .and_then(|f| f.into_regular_file())
    {
        let _ = f.write(logger::contents().as_bytes());
        let _ = f.flush();
    }
}

fn boot_now(found: &Found, i: usize, cfg: &Config, origin: &Origin, clock: &Clock) {
    let e = &found.entries[i];
    log::info!("booting {} ({})", e.title, e.path);
    match launch::load(e.device, &e.path, e.options.as_deref(), |_| {}) {
        Ok(loaded) => {
            before_launch(found, i, cfg, origin, clock);
            if let Err(err) = launch::start(loaded) {
                log::error!("{}: {err}", e.title);
            }
        }
        Err(err) => log::error!("{}: {err}", e.title),
    }
}

fn text_fallback(
    found: &Found,
    default: usize,
    cfg: &Config,
    origin: &Origin,
    clock: &Clock,
) -> Status {
    if found.entries.is_empty() {
        log::error!("no boot entries found");
        boot::stall(Duration::from_secs(10));
        return Status::NOT_FOUND;
    }
    for (i, e) in found.entries.iter().enumerate() {
        log::info!("  {}. {} — {}", i + 1, e.title, e.subtitle);
    }
    let mut choice = default;
    if cfg.timeout != 0 {
        input::wait(Duration::from_secs(cfg.timeout.max(1) as u64), &[]);
    }
    if let Some(ui::Input::Char(c @ '1'..='9')) = input::poll() {
        choice = (c as usize - '1' as usize).min(found.entries.len() - 1);
    }
    boot_now(found, choice, cfg, origin, clock);
    Status::LOAD_ERROR
}

struct App {
    display: Display,
    ui: Ui,
    clock: Clock,
    clock_enabled: bool,
    last_tick: u64,
    slow_frames: u32,
    pointers: pointer::Pointers,
    pointer_events: Vec<uefi::Event>,
}

impl App {
    fn new(
        display: Display,
        clock: Clock,
        found: &Found,
        groups: &[Vec<usize>],
        default: usize,
        cfg: &Config,
        origin: &Origin,
    ) -> Self {
        let (w, h) = display.size();
        let typo = Typography::new(REGULAR, SEMIBOLD).expect("bundled fonts are valid");
        let mut art = Art::new(origin, &cfg.display.icons);
        let mut entries: Vec<ui::Entry> = groups
            .iter()
            .map(|g| ui_entry(found, g, &mut art))
            .collect();
        let (default, default_version) = groups
            .iter()
            .enumerate()
            .find_map(|(g, members)| Some((g, members.iter().position(|&i| i == default)?)))
            .unwrap_or((0, 0));
        if default_version > 0 {
            let e = &found.entries[groups[default][default_version]];
            entries[default].subtitle = e
                .version
                .as_deref()
                .map_or_else(|| e.subtitle.clone(), scan::generation_detail);
        }
        let mut tools = Vec::new();
        if system::firmware_setup_supported() {
            tools.push(Tool::Firmware);
        }
        tools.push(Tool::Restart);
        tools.push(Tool::Shutdown);

        let mut theme = ui::Theme::default();
        if let Some(c) = cfg
            .display
            .accent
            .as_deref()
            .and_then(openboot_gfx::color::parse_hex)
        {
            theme.accent = c;
        }
        theme.wallpaper = cfg
            .display
            .background
            .as_deref()
            .and_then(|p| art.background(p));
        theme.wallpaper_dim = (cfg.display.background_dim.clamp(0.0, 1.0) * 255.0) as u32;
        let ui_cfg = ui::Config {
            timeout: (cfg.timeout > 0).then_some(cfg.timeout as f32),
            default,
            default_version,
            animations: cfg.display.animations,
            scale: cfg.display.scale,
            theme,
            icon_backdrop: cfg.display.icon_backdrop,
            ..ui::Config::default()
        };
        let t0 = clock.micros();
        let tools = tools
            .into_iter()
            .map(|tool| ui::ToolButton {
                tool,
                image: art.tool(tool),
            })
            .collect();
        let mut ui = Ui::new(w, h, typo, entries, tools, ui_cfg, clock.now());
        log::info!("ui ready in {} ms", (clock.micros() - t0) / 1000);
        if cfg.display.clock {
            ui.set_clock(system::clock_text().unwrap_or_default());
        }
        let pointers = pointer::Pointers::open(w, h);
        let pointer_events = pointers.events();
        Self {
            display,
            ui,
            pointers,
            pointer_events,
            clock_enabled: cfg.display.clock,
            last_tick: clock.micros(),
            slow_frames: 0,
            clock,
        }
    }

    fn frame(&mut self) -> Option<Action> {
        let now = self.clock.micros();
        if self.clock_enabled && now - self.last_tick > 1_000_000 {
            self.last_tick = now;
            if let Some(t) = system::clock_text() {
                self.ui.set_clock(t);
            }
        }
        let action = self.ui.update(now as f32 / 1_000_000.0);
        let (frame, dirty) = self.ui.render();
        let area: i64 = dirty.iter().map(|r| r.area()).sum();
        self.display.present(frame, dirty);
        let spent = self.clock.micros() - now;
        if spent > 40_000 && self.slow_frames < 20 {
            self.slow_frames += 1;
            log::debug!("slow frame: {} ms, {area} px", spent / 1000);
        }
        action
    }

    fn pace(&self, started: u64) {
        let spent = self.clock.micros().saturating_sub(started);
        let budget = FRAME.as_micros() as u64;
        if spent < budget {
            boot::stall(Duration::from_micros(budget - spent));
        }
    }

    fn run(&mut self, found: &Found, groups: &[Vec<usize>], cfg: &Config, origin: &Origin) -> ! {
        loop {
            let started = self.clock.micros();
            let mut inputs = Vec::new();
            while let Some(i) = input::poll() {
                inputs.push(i);
            }
            self.pointers.poll(&mut inputs);
            let mut action = None;
            for i in inputs {
                if !matches!(i, ui::Input::Pointer { .. }) {
                    log::debug!("input {i:?}");
                }
                action = action.or(self.ui.handle(i));
            }
            action = action.or(self.frame());
            match action {
                Some(Action::Boot { entry, version }) => {
                    if let Some(&i) = groups.get(entry).and_then(|g| g.get(version)) {
                        self.boot(found, i, entry, cfg, origin);
                    }
                }
                Some(Action::Tool(t)) => self.tool(t),
                None => {}
            }
            if self.ui.is_animating() {
                self.pace(started);
            } else {
                input::wait(Duration::from_millis(250), &self.pointer_events);
            }
        }
    }

    /// Boots `found.entries[i]`, animating tile `tile` of the menu.
    fn boot(&mut self, found: &Found, i: usize, tile: usize, cfg: &Config, origin: &Origin) {
        let e = &found.entries[i];
        log::info!("booting {} ({})", e.title, e.path);
        self.ui.begin_boot(tile);
        let loaded = {
            let App {
                display, ui, clock, ..
            } = self;
            launch::load(e.device, &e.path, e.options.as_deref(), |p| {
                ui.set_progress(p);
                ui.update(clock.now());
                let (frame, dirty) = ui.render();
                display.present(frame, dirty);
            })
        };
        let loaded = match loaded {
            Ok(l) => l,
            Err(err) => {
                log::error!("{}: {err}", e.title);
                self.ui
                    .abort_boot(format!("Couldn't load {}: {err}", e.title));
                return;
            }
        };
        self.ui.finish_loading();
        while !self.ui.ready_to_launch() {
            let started = self.clock.micros();
            self.frame();
            self.pace(started);
        }
        before_launch(found, i, cfg, origin, &self.clock);
        let result = launch::start(loaded);
        self.display.restore();
        let msg = match result {
            Ok(()) => format!("{} exited", e.title),
            Err(err) => format!("{} failed: {err}", e.title),
        };
        log::warn!("{msg}");
        self.ui.abort_boot(msg);
    }

    fn tool(&mut self, t: Tool) {
        match t {
            Tool::Restart => system::reset(ResetType::COLD),
            Tool::Shutdown => system::reset(ResetType::SHUTDOWN),
            Tool::Firmware => {
                if let Err(e) = system::reboot_to_firmware() {
                    self.ui.notify(e);
                }
            }
        }
    }
}
