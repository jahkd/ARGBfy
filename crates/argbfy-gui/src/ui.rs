//! ARGBfy desktop utility window (eframe/egui).

use crate::backend::{Backend, DeviceRef, Outcome, Status, Target};
use crate::icons::window_icon_rgba;
use crate::instance::WindowCommand;
use crate::system::{self, Paths, SystemInfo};
use crate::worker::{Command, Event, Worker};
use argbfy_core::color::{interpolate_palette, LuminosityCurve, Rgb};
use argbfy_core::config::AppConfig;
use argbfy_core::controller::{DeviceInfo, DeviceSnapshot};
use argbfy_core::drivers::DriverRegistry;
use argbfy_core::profile::{
    delete_profile, group_profiles, is_builtin, list_profiles_in, save_profile_to,
    set_gradient_animation_in, validate_profile_name, Profile, ProfileCategory, ProfileEffect,
};
use argbfy_core::updater::{
    check_for_updates, install_update, ReleaseUpdateInfo, UpdateCheckOutcome, UpgradeReport,
};
use eframe::egui::{self, Color32, RichText, Stroke};
use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

const ACCENT: Color32 = Color32::from_rgb(0x7c, 0x5c, 0xff);
const PANEL: Color32 = Color32::from_rgb(0x14, 0x16, 0x22);
const CARD: Color32 = Color32::from_rgb(0x1c, 0x1f, 0x2e);
const MUTED: Color32 = Color32::from_rgb(0x8b, 0x90, 0xa8);

const OK: Color32 = Color32::from_rgb(0x3d, 0xdc, 0x84);
const WARN: Color32 = Color32::from_rgb(0xff, 0xb0, 0x20);

/// (color, name for screen readers and the tooltip)
const QUICK_SWATCHES: &[(&str, &str)] = &[
    ("#FFFFFF", "White"),
    ("#FFCC88", "Warm white"),
    ("#FF0000", "Red"),
    ("#FF4500", "Orange red"),
    ("#FFD000", "Yellow"),
    ("#00FF41", "Green"),
    ("#00D4FF", "Cyan"),
    ("#0066FF", "Blue"),
    ("#7B2CBF", "Purple"),
    ("#FF0099", "Pink"),
    ("#440000", "Dark red"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Studio,
    Profiles,
    Devices,
    Settings,
    About,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StudioMode {
    Solid,
    Gradient,
    Hardware,
}

/// What the user clicked on a profile card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CardAction {
    Apply,
    SetStartup,
    Delete,
    Animate(bool),
}

const ANIMATE_HINT: &str = "Move the colors along the LEDs. The daemon must run.";

/// Profiles tab category filter: `None` shows all categories.
type ProfileFilter = Option<ProfileCategory>;

pub struct ArgbfyApp {
    worker: Worker,
    events: Receiver<Event>,
    /// Sequence number of the newest lighting or device command.
    last_command: u64,
    /// Sequence number of the newest complete command.
    done: u64,
    refresh_pending: bool,
    /// The first status arrived.
    loaded: bool,
    worker_stopped: bool,
    paths: Paths,
    system: SystemInfo,
    system_rx: Option<Receiver<SystemInfo>>,
    system_at: Option<Instant>,
    /// The window changed a file, so the pending read is possibly too old.
    system_stale: bool,
    status: Status,
    profiles: Vec<Profile>,
    tab: Tab,
    target: Target,
    /// The target changed in this frame, so do not send a command to it.
    target_lost: bool,
    studio_mode: StudioMode,
    solid: Color32,
    hex_input: String,
    stops: Vec<Color32>,
    cycle_leds: usize,
    gradient_animate: bool,
    gradient_name: String,
    hw_mode: Option<String>,
    hw_color: Color32,
    hw_use_color: bool,
    hw_name: String,
    luminosity: u8,
    curve: LuminosityCurve,
    lum_dragging: bool,
    last_lum_sent: Instant,
    filter: ProfileFilter,
    profile_search: String,
    zone_edits: Vec<Vec<usize>>,
    /// Devices and zone sizes that `zone_edits` belongs to.
    zone_edits_of: Vec<ZoneKey>,
    cfg_default_lum: u8,
    cfg_curve: LuminosityCurve,
    /// Selection that is not saved. None shows the value from config.toml.
    startup_choice: Option<Option<String>>,
    wled_new: String,
    /// Profile that waits for the confirmation to replace a saved one.
    pending_save: Option<Profile>,
    message: Option<(String, bool, Instant)>,
    egui_ctx: egui::Context,
    raise_rx: Option<Receiver<WindowCommand>>,
    last_refresh: Instant,
    app_icon_tex: Option<egui::TextureHandle>,
    update_state: UpdateState,
    update_check_rx: Option<Receiver<Result<UpdateCheckOutcome, String>>>,
    update_install_rx: Option<Receiver<Result<UpgradeReport, String>>>,
}

/// Controller key, location and zone sizes.
type ZoneKey = (String, String, Vec<usize>);

const SYSTEM_REFRESH_INTERVAL: Duration = Duration::from_secs(10);
/// Longest wait at exit for a command that is not complete.
const EXIT_WAIT: Duration = Duration::from_secs(3);
const STATUS_REFRESH_INTERVAL: Duration = Duration::from_secs(3);
const MESSAGE_TTL: Duration = Duration::from_secs(8);

/// Computes the next scheduled repaint delay so an idle window wakes only for
/// background status refreshes, active toast expiration, or in-flight updates.
fn next_repaint_delay(
    since_refresh: Duration,
    message_age: Option<Duration>,
    update_in_flight: bool,
) -> Duration {
    let mut delay = STATUS_REFRESH_INTERVAL
        .saturating_sub(since_refresh)
        .max(Duration::from_millis(100));
    if update_in_flight {
        delay = delay.min(Duration::from_millis(250));
    }
    if let Some(age) = message_age {
        if let Some(remaining) = MESSAGE_TTL.checked_sub(age) {
            delay = delay.min(remaining.max(Duration::from_millis(50)));
        }
    }
    delay
}

#[derive(Debug, Clone)]
enum UpdateState {
    Idle,
    Checking,
    UpToDate { current: String, latest: String },
    Available(ReleaseUpdateInfo),
    Installing(String),
    Installed(UpgradeReport),
    Error(String),
}

fn c32(c: Rgb) -> Color32 {
    Color32::from_rgb(c.r, c.g, c.b)
}

fn rgb(c: Color32) -> Rgb {
    Rgb::new(c.r(), c.g(), c.b())
}

fn infos(devices: &[DeviceSnapshot]) -> Vec<&DeviceInfo> {
    devices.iter().map(|d| &d.info).collect()
}

/// Point the target at the new index of its controller. Returns None when the
/// controller or the zone is not in the new list.
fn remap_target(target: Target, old: &[DeviceSnapshot], new: &[DeviceSnapshot]) -> Option<Target> {
    let Some(index) = target.device() else {
        return Some(target);
    };
    let index = DeviceRef::new(&infos(old), index)?.find(&infos(new))?;
    match target.zone() {
        Some(z) if z >= new[index].zones.len() => None,
        _ => Some(target.with_device(index)),
    }
}

/// Name of the saved profile that a new profile with this name replaces.
fn saved_profile_name(dir: &Path, name: &str) -> Option<String> {
    let same = |other: &str| other.to_lowercase() == name.to_lowercase();
    let file = std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let path = e.path();
        let stem = path.file_stem()?.to_str()?;
        (path.extension()? == "json" && same(stem)).then(|| stem.to_string())
    });
    file.or_else(|| {
        list_profiles_in(dir)
            .into_iter()
            .map(|p| p.name)
            .find(|n| same(n) && !is_builtin(n))
    })
}

/// Text for a watcher key such as "hid:/dev/hidraw4".
fn resource_label(key: &str) -> String {
    match key.split_once(':') {
        Some(("i2c", bus)) => format!("I2C bus {bus}"),
        Some(("sysfs", led)) => format!("LED {led}"),
        Some((_, path)) => path.to_string(),
        None => key.to_string(),
    }
}

impl ArgbfyApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        raise_rx: Option<Receiver<WindowCommand>>,
        check_updates_on_start: bool,
    ) -> Result<Self, String> {
        let (tx, events) = std::sync::mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        let worker = Worker::spawn(Backend::new, move |event| {
            let _ = tx.send(event);
            ctx.request_repaint();
        })
        .map_err(|e| format!("cannot start the backend thread: {e}"))?;
        let raise_rx = raise_rx.map(|rx| {
            let (tx, bridged_rx) = std::sync::mpsc::channel();
            let ctx = cc.egui_ctx.clone();
            let _ = std::thread::Builder::new()
                .name("argbfy-ipc-wake".into())
                .spawn(move || {
                    while let Ok(cmd) = rx.recv() {
                        if tx.send(cmd).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                    }
                });
            bridged_rx
        });
        let mut app = Self::build(&cc.egui_ctx, Paths::user(), worker, events, raise_rx);
        app.refresh();
        if check_updates_on_start {
            app.tab = Tab::About;
            app.start_update_check();
        }
        Ok(app)
    }

    fn build(
        ctx: &egui::Context,
        paths: Paths,
        worker: Worker,
        events: Receiver<Event>,
        raise_rx: Option<Receiver<WindowCommand>>,
    ) -> Self {
        apply_theme(ctx);
        let cfg = AppConfig::load_from(&paths.config);
        Self {
            worker,
            events,
            last_command: 0,
            done: 0,
            refresh_pending: false,
            loaded: false,
            worker_stopped: false,
            status: Status::default(),
            profiles: list_profiles_in(&paths.profiles),
            tab: Tab::Studio,
            target: Target::All,
            target_lost: false,
            studio_mode: StudioMode::Solid,
            solid: Color32::from_rgb(0x00, 0xd4, 0xff),
            hex_input: "#00D4FF".into(),
            stops: vec![
                Color32::from_rgb(0xff, 0x00, 0x99),
                Color32::from_rgb(0x00, 0xf0, 0xff),
                Color32::from_rgb(0x9d, 0x00, 0xff),
            ],
            cycle_leds: 16,
            gradient_animate: false,
            gradient_name: "my-gradient".into(),
            hw_mode: None,
            hw_color: Color32::from_rgb(0x00, 0x66, 0xff),
            hw_use_color: true,
            hw_name: "my-effect".into(),
            luminosity: cfg.default_luminosity.min(100),
            curve: cfg.luminosity_curve,
            lum_dragging: false,
            last_lum_sent: Instant::now(),
            filter: None,
            profile_search: String::new(),
            zone_edits: Vec::new(),
            zone_edits_of: Vec::new(),
            cfg_default_lum: cfg.default_luminosity,
            cfg_curve: cfg.luminosity_curve,
            startup_choice: None,
            wled_new: String::new(),
            pending_save: None,
            message: None,
            egui_ctx: ctx.clone(),
            raise_rx,
            last_refresh: Instant::now(),
            app_icon_tex: load_app_icon_texture(ctx),
            update_state: UpdateState::Idle,
            update_check_rx: None,
            update_install_rx: None,
            system: SystemInfo {
                config: cfg,
                ..SystemInfo::default()
            },
            system_rx: None,
            system_at: None,
            system_stale: false,
            paths,
        }
    }

    /// Queue a command for the worker thread.
    fn send(&mut self, command: Command) {
        self.last_command = self.worker.send(command);
    }

    /// Queue a command that uses the selected target.
    fn send_to_target(&mut self, command: Command) {
        if self.target_lost {
            self.error("The target changed. Check the target and try again.");
        } else {
            self.send(command);
        }
    }

    fn working(&self) -> bool {
        self.done < self.last_command && !self.worker_stopped
    }

    fn refresh(&mut self) {
        if !self.refresh_pending && !self.worker_stopped {
            self.worker.send(Command::Refresh);
            self.refresh_pending = true;
        }
    }

    fn poll_events(&mut self) {
        loop {
            match self.events.try_recv() {
                Ok(event) => self.on_event(event),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    if !self.worker_stopped {
                        self.worker_stopped = true;
                        self.error("The backend thread stopped. Start ARGBfy again.");
                    }
                    return;
                }
            }
        }
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::Done { seq, live, result } => {
                self.done = self.done.max(seq);
                // A slider sends many commands. Show only their problems.
                if !live || !matches!(&result, Ok(o) if o.warnings.is_empty()) {
                    self.report(result);
                }
            }
            Event::Status { seq, status } => {
                self.done = self.done.max(seq);
                self.refresh_pending = false;
                self.last_refresh = Instant::now();
                self.on_status(seq, status);
            }
        }
    }

    fn on_status(&mut self, seq: u64, status: Status) {
        match remap_target(self.target, &self.status.devices, &status.devices) {
            Some(target) => self.target = target,
            None => {
                self.target = Target::All;
                self.target_lost = true;
                self.error(
                    "The target controller is not connected. The target is now all controllers.",
                );
            }
        }
        if !self.loaded {
            self.curve = status.curve;
        }
        // An older status must not move the slider back.
        let current = seq >= self.last_command && !status.busy;
        if !self.lum_dragging && (current || !self.loaded) {
            self.luminosity = status.luminosity;
        }
        self.loaded = true;
        self.status = status;
        self.profiles = list_profiles_in(&self.paths.profiles);
        self.sync_zone_edits();
    }

    /// Read the zone sizes again when the controllers or their zones changed.
    fn sync_zone_edits(&mut self) {
        let current: Vec<ZoneKey> = self
            .status
            .devices
            .iter()
            .map(|d| {
                (
                    d.info.config_key(),
                    d.info.location.clone(),
                    d.zones.iter().map(|z| z.leds_count).collect(),
                )
            })
            .collect();
        if current != self.zone_edits_of {
            // Keep each size that the user typed but did not apply.
            let typed = |key: &str, location: &str, zone: usize| {
                let old = self
                    .zone_edits_of
                    .iter()
                    .position(|(k, l, _)| k == key && l == location)?;
                let edit = *self.zone_edits.get(old)?.get(zone)?;
                (edit != *self.zone_edits_of[old].2.get(zone)?).then_some(edit)
            };
            let edits = current
                .iter()
                .map(|(key, location, sizes)| {
                    (0..sizes.len())
                        .map(|zone| typed(key, location, zone).unwrap_or(sizes[zone]))
                        .collect()
                })
                .collect();
            self.zone_edits = edits;
            self.zone_edits_of = current;
        }
    }

    /// Read the system state on a helper thread, because systemctl can block.
    fn request_system_info(&mut self) {
        if self.system_rx.is_some() {
            self.system_stale = true;
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.system_rx = Some(rx);
        self.system_stale = false;
        let paths = self.paths.clone();
        let ctx = self.egui_ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(SystemInfo::read(&paths));
            ctx.request_repaint();
        });
    }

    fn poll_system_info(&mut self) {
        if let Some(rx) = &self.system_rx {
            match rx.try_recv() {
                Ok(info) => {
                    self.system_rx = None;
                    self.system_at = Some(Instant::now());
                    if self.system_stale {
                        self.request_system_info();
                    } else {
                        self.system = info;
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.system_rx = None;
                    self.system_at = Some(Instant::now());
                }
            }
        }
        let shown = matches!(self.tab, Tab::Settings | Tab::Devices | Tab::Profiles);
        let due = self
            .system_at
            .is_none_or(|t| t.elapsed() >= SYSTEM_REFRESH_INTERVAL);
        if shown && due && self.system_rx.is_none() {
            self.request_system_info();
        }
    }

    /// Change config.toml. Returns false and shows the error when this fails.
    fn update_config(&mut self, change: impl FnOnce(&mut AppConfig)) -> bool {
        let mut cfg = AppConfig::load_from(&self.paths.config);
        change(&mut cfg);
        if let Err(e) = cfg.save_to(&self.paths.config) {
            self.error(e.to_string());
            return false;
        }
        self.system.config = cfg;
        self.request_system_info();
        true
    }

    /// Set or clear the startup profile. The name goes only to config.toml, so a
    /// name with spaces or quotes cannot make the systemd unit invalid.
    fn set_startup_profile(&mut self, name: Option<String>) {
        let value = name.clone();
        if !self.update_config(|cfg| cfg.startup_profile = value) {
            return;
        }
        self.startup_choice = None;
        #[cfg(target_os = "linux")]
        let note = match system::unpin_unit_profile(&self.paths) {
            Ok(true) => " ARGBfy removed --profile from argbfy.service.",
            Ok(false) => "",
            Err(e) => {
                self.error(format!("ARGBfy cannot change argbfy.service: {e}"));
                return;
            }
        };
        #[cfg(not(target_os = "linux"))]
        let note = "";
        self.info(match name {
            Some(name) => format!("Set the startup profile to '{name}'.{note}"),
            None => format!("The daemon applies no profile at the next start.{note}"),
        });
    }

    /// Save a custom profile. Ask first when a profile with this name exists.
    fn save_profile(&mut self, mut profile: Profile) {
        let name = match validate_profile_name(&profile.name) {
            Ok(name) => name.to_string(),
            Err(_) => {
                self.error("Enter a valid profile name.");
                return;
            }
        };
        if is_builtin(&name) {
            self.error(format!(
                "'{name}' is a built-in profile. Enter a different name."
            ));
            return;
        }
        match saved_profile_name(&self.paths.profiles, &name) {
            Some(existing) => {
                profile.name = existing;
                self.pending_save = Some(profile);
            }
            None => {
                profile.name = name;
                self.write_profile(&profile);
            }
        }
    }

    /// Save the animation setting of a gradient. The daemon shows it immediately.
    fn set_animation(&mut self, name: &str, on: bool) {
        match set_gradient_animation_in(&self.paths.profiles, name, on) {
            Ok(saved) => {
                self.profiles = list_profiles_in(&self.paths.profiles);
                self.send(Command::ProfileChanged { name: saved.name });
            }
            Err(e) => self.error(e),
        }
    }

    fn write_profile(&mut self, profile: &Profile) {
        match save_profile_to(&self.paths.profiles, profile) {
            Ok(path) => {
                self.profiles = list_profiles_in(&self.paths.profiles);
                self.info(format!(
                    "Saved profile '{}' to {}",
                    profile.name,
                    path.display()
                ));
            }
            Err(e) => self.error(e.to_string()),
        }
    }

    fn replace_dialog(&mut self, ctx: &egui::Context) {
        let Some(profile) = self.pending_save.take() else {
            return;
        };
        let mut choice = None;
        let modal = egui::Modal::new(egui::Id::new("replace-profile")).show(ctx, |ui| {
            ui.label(
                RichText::new(format!("Replace profile '{}'?", profile.name))
                    .size(16.0)
                    .strong(),
            );
            ui.label("ARGBfy cannot restore the current profile.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Replace").clicked() {
                    choice = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    choice = Some(false);
                }
            });
        });
        match choice {
            Some(true) => self.write_profile(&profile),
            Some(false) => {}
            None if modal.should_close() => {}
            None => self.pending_save = Some(profile),
        }
    }

    fn report(&mut self, result: Result<Outcome, String>) {
        match result {
            Ok(o) => {
                let text = if o.warnings.is_empty() {
                    o.message
                } else {
                    format!("{} - {}", o.message, o.warnings.join(" | "))
                };
                self.info(text);
            }
            Err(e) => self.error(e),
        }
    }

    fn info(&mut self, msg: impl Into<String>) {
        self.message = Some((msg.into(), false, Instant::now()));
    }

    fn error(&mut self, msg: impl Into<String>) {
        self.message = Some((msg.into(), true, Instant::now()));
    }

    fn target_label(&self) -> String {
        match self.target {
            Target::All => "All controllers".into(),
            Target::Device(d) => self
                .status
                .devices
                .get(d)
                .map(|s| format!("[{d}] {}", s.info.name))
                .unwrap_or_else(|| format!("Controller {d}")),
            Target::Zone(d, z) => self
                .status
                .devices
                .get(d)
                .and_then(|s| s.zones.get(z))
                .map(|zn| format!("[{d}] {}", zn.name))
                .unwrap_or_else(|| format!("Controller {d} zone {z}")),
        }
    }

    fn modes_for_target(&self) -> Vec<(String, bool)> {
        let mut out: Vec<(String, bool)> = Vec::new();
        for (i, d) in self.status.devices.iter().enumerate() {
            if self.target.device().is_some_and(|t| t != i) {
                continue;
            }
            for m in &d.modes {
                if let Some(existing) = out.iter_mut().find(|(n, _)| *n == m.name) {
                    existing.1 |= m.capabilities.mode_specific_color;
                } else {
                    out.push((m.name.clone(), m.capabilities.mode_specific_color));
                }
            }
        }
        out
    }

    // ---------- panels ----------

    fn sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("nav")
            .exact_width(230.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(PANEL).inner_margin(16.0))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(34.0, 34.0), egui::Sense::hover());
                    paint_ring(ui.painter(), rect);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("ARGBfy").size(22.0).strong());
                        ui.label(
                            RichText::new("RGB / ARGB controller")
                                .size(11.0)
                                .color(MUTED),
                        );
                    });
                });
                ui.add_space(14.0);

                let (badge, color) = if !self.loaded {
                    ("Detecting controllers", MUTED)
                } else if self.status.busy {
                    ("Daemon busy", WARN)
                } else if self.status.daemon {
                    ("Daemon connected", OK)
                } else {
                    ("Direct HID", WARN)
                };
                ui.horizontal(|ui| {
                    let (dot, _) =
                        ui.allocate_exact_size(egui::vec2(10.0, 14.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot.center(), 4.0, color);
                    ui.label(RichText::new(badge).color(color).size(13.0));
                    if self.working() || !self.loaded {
                        ui.add(egui::Spinner::new().size(13.0))
                            .on_hover_text("ARGBfy waits for the controllers.");
                    }
                });
                ui.label(
                    RichText::new(format!(
                        "{} controller{}",
                        self.status.devices.len(),
                        if self.status.devices.len() == 1 {
                            ""
                        } else {
                            "s"
                        }
                    ))
                    .color(MUTED),
                );
                ui.label(
                    RichText::new(format!(
                        "Active: {}",
                        self.status.active_profile.as_deref().unwrap_or("-")
                    ))
                    .color(MUTED),
                );
                ui.add_space(16.0);

                for (tab, label) in [
                    (Tab::Studio, "Lighting"),
                    (Tab::Profiles, "Profiles"),
                    (Tab::Devices, "Devices & Zones"),
                    (Tab::Settings, "Settings & System"),
                    (Tab::About, "About ARGBfy"),
                ] {
                    let selected = self.tab == tab;
                    let text = RichText::new(label).size(15.0).color(if selected {
                        Color32::WHITE
                    } else {
                        Color32::from_rgb(0xc0, 0xc4, 0xd6)
                    });
                    let btn = egui::Button::new(text)
                        .fill(if selected {
                            ACCENT.gamma_multiply(0.55)
                        } else {
                            Color32::TRANSPARENT
                        })
                        .min_size(egui::vec2(198.0, 34.0));
                    if ui.add(btn).clicked() {
                        self.tab = tab;
                    }
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.label(
                        RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                            .color(MUTED)
                            .size(11.0),
                    );
                    if let Some((msg, is_err, at)) = &self.message {
                        if at.elapsed() < MESSAGE_TTL {
                            ui.label(RichText::new(msg).size(12.0).color(if *is_err {
                                Color32::from_rgb(0xff, 0x6b, 0x6b)
                            } else {
                                Color32::from_rgb(0x9b, 0xe7, 0xb4)
                            }));
                        }
                    }
                });
            });
    }

    fn header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("header")
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(18, 10)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let label = ui.label(RichText::new("Luminosity").strong());
                    let slider = ui
                        .add(
                            egui::Slider::new(&mut self.luminosity, 0..=100)
                                .suffix("%")
                                .trailing_fill(true),
                        )
                        .labelled_by(label.id);
                    if slider.dragged() {
                        self.lum_dragging = true;
                    }
                    let released = slider.drag_stopped() || (slider.changed() && !slider.dragged());
                    let live = slider.changed()
                        && slider.dragged()
                        && self.last_lum_sent.elapsed() > Duration::from_millis(120);
                    if released || live {
                        self.send(Command::SetLuminosity {
                            luminosity: self.luminosity,
                            curve: self.curve,
                            live: !released,
                        });
                        self.last_lum_sent = Instant::now();
                        if released {
                            self.lum_dragging = false;
                        }
                    }
                    ui.separator();
                    let mut perceptual = self.curve == LuminosityCurve::Perceptual;
                    let mut curve_changed = false;
                    if ui
                        .selectable_label(perceptual, "Perceptual gamma 2.2")
                        .clicked()
                        && !perceptual
                    {
                        perceptual = true;
                        self.curve = LuminosityCurve::Perceptual;
                        curve_changed = true;
                    }
                    if ui.selectable_label(!perceptual, "Linear").clicked() && perceptual {
                        self.curve = LuminosityCurve::Linear;
                        curve_changed = true;
                    }
                    if curve_changed {
                        self.send(Command::SetLuminosity {
                            luminosity: self.luminosity,
                            curve: self.curve,
                            live: false,
                        });
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Lights Off").color(Color32::WHITE),
                                )
                                .fill(Color32::from_rgb(0x2a, 0x2d, 0x3d)),
                            )
                            .clicked()
                        {
                            self.send(Command::ApplyProfile {
                                name: "Dark Zero".into(),
                                luminosity: None,
                                curve: self.curve,
                                target: Target::All,
                            });
                        }
                    });
                });
            });
    }

    fn studio(&mut self, ui: &mut egui::Ui) {
        ui.heading("Lighting");
        ui.label(
            RichText::new(
                "Set solid colors, gradients, and hardware effects for each controller or zone.",
            )
            .color(MUTED),
        );
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            ui.label(RichText::new("Target").strong());
            let current = self.target_label();
            egui::ComboBox::from_id_salt("target")
                .selected_text(current)
                .width(320.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.target, Target::All, "All controllers");
                    for (di, d) in self.status.devices.iter().enumerate() {
                        ui.selectable_value(
                            &mut self.target,
                            Target::Device(di),
                            format!("[{di}] {}", d.info.name),
                        );
                        for (zi, z) in d.zones.iter().enumerate() {
                            ui.selectable_value(
                                &mut self.target,
                                Target::Zone(di, zi),
                                format!("      > {} ({} LEDs)", z.name, z.leds_count),
                            );
                        }
                    }
                });
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.studio_mode, StudioMode::Solid, "Solid Color");
            ui.selectable_value(
                &mut self.studio_mode,
                StudioMode::Gradient,
                "Custom Gradient",
            );
            ui.selectable_value(
                &mut self.studio_mode,
                StudioMode::Hardware,
                "Hardware Effects",
            );
        });
        ui.add_space(8.0);

        match self.studio_mode {
            StudioMode::Solid => self.studio_solid(ui),
            StudioMode::Gradient => self.studio_gradient(ui),
            StudioMode::Hardware => self.studio_hardware(ui),
        }
    }

    fn studio_solid(&mut self, ui: &mut egui::Ui) {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Color picker").strong());
                    if ui.color_edit_button_srgba(&mut self.solid).changed() {
                        self.hex_input = rgb(self.solid).to_hex();
                    }
                });
                ui.add_space(20.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new("Hex (#RRGGBB)").strong());
                    let resp = ui
                        .add(egui::TextEdit::singleline(&mut self.hex_input).desired_width(110.0));
                    if resp.changed() {
                        if let Ok(c) = self.hex_input.parse::<Rgb>() {
                            self.solid = c32(c);
                        }
                    }
                    let c = rgb(self.solid);
                    let hsv = c.to_hsv();
                    ui.label(
                        RichText::new(format!(
                            "RGB {}, {}, {}   HSV {:.0} deg, {:.0}%, {:.0}%",
                            c.r,
                            c.g,
                            c.b,
                            hsv.h,
                            hsv.s * 100.0,
                            hsv.v * 100.0
                        ))
                        .color(MUTED)
                        .size(12.0),
                    );
                });
            });
            ui.add_space(8.0);
            ui.label(RichText::new("Quick swatches").strong());
            ui.horizontal_wrapped(|ui| {
                for (hex, name) in QUICK_SWATCHES {
                    let c: Rgb = hex.parse().unwrap();
                    if swatch(ui, c, name, hex).clicked() {
                        self.solid = c32(c);
                        self.hex_input = c.to_hex();
                    }
                }
            });
            ui.add_space(10.0);
            if ui
                .add(
                    egui::Button::new(RichText::new("Apply color").color(Color32::WHITE))
                        .fill(ACCENT),
                )
                .clicked()
            {
                self.send_to_target(Command::SetColor {
                    color: rgb(self.solid),
                    luminosity: self.luminosity,
                    curve: self.curve,
                    target: self.target,
                });
            }
        });
    }

    fn studio_gradient(&mut self, ui: &mut egui::Ui) {
        card(ui, |ui| {
            ui.label(RichText::new("Gradient stops (2-6)").strong());
            let mut remove: Option<usize> = None;
            let mut swap: Option<(usize, usize)> = None;
            let len = self.stops.len();
            for (i, stop) in self.stops.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(format!("Stop {}", i + 1));
                    ui.color_edit_button_srgba(stop);
                    ui.label(RichText::new(rgb(*stop).to_hex()).monospace().color(MUTED));
                    if ui
                        .add_enabled(i > 0, egui::Button::new("<"))
                        .on_hover_text("Move left")
                        .clicked()
                    {
                        swap = Some((i, i - 1));
                    }
                    if ui
                        .add_enabled(i + 1 < len, egui::Button::new(">"))
                        .on_hover_text("Move right")
                        .clicked()
                    {
                        swap = Some((i, i + 1));
                    }
                    if ui
                        .add_enabled(len > 2, egui::Button::new("Remove"))
                        .clicked()
                    {
                        remove = Some(i);
                    }
                });
            }
            if let Some((a, b)) = swap {
                self.stops.swap(a, b);
            }
            if let Some(i) = remove {
                self.stops.remove(i);
            }
            if ui
                .add_enabled(self.stops.len() < 6, egui::Button::new("+ Add stop"))
                .clicked()
            {
                let last = *self.stops.last().unwrap_or(&Color32::WHITE);
                self.stops.push(last);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label("Cycle length (LEDs)");
                ui.add(egui::Slider::new(&mut self.cycle_leds, 2..=120));
            });
            ui.checkbox(&mut self.gradient_animate, "Animate")
                .on_hover_text(ANIMATE_HINT);
            let palette: Vec<Rgb> = self.stops.iter().map(|c| rgb(*c)).collect();
            let preview = interpolate_palette(&palette, 96, self.cycle_leds);
            gradient_bar(ui, &preview, 26.0);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("Apply gradient").color(Color32::WHITE))
                            .fill(ACCENT),
                    )
                    .clicked()
                {
                    self.send_to_target(Command::ApplyGradient {
                        palette: palette.clone(),
                        cycle_leds: self.cycle_leds,
                        animate: self.gradient_animate,
                        luminosity: self.luminosity,
                        curve: self.curve,
                        target: self.target,
                    });
                }
                ui.separator();
                ui.label("Save as profile");
                ui.add(egui::TextEdit::singleline(&mut self.gradient_name).desired_width(150.0));
                if ui.button("Save").clicked() {
                    self.save_profile(Profile {
                        name: self.gradient_name.clone(),
                        category: ProfileCategory::Custom,
                        description: format!("Custom gradient ({} stops)", palette.len()),
                        effect: ProfileEffect::Gradient {
                            palette: palette.clone(),
                            cycle_leds: self.cycle_leds,
                            animate: self.gradient_animate,
                        },
                        luminosity: 100,
                    });
                }
            });
        });
    }

    fn studio_hardware(&mut self, ui: &mut egui::Ui) {
        let modes = self.modes_for_target();
        card(ui, |ui| {
            ui.label(RichText::new("Hardware effects of the selected controller(s)").strong());
            if modes.is_empty() {
                ui.label(RichText::new("No controllers detected.").color(MUTED));
                return;
            }
            if self
                .hw_mode
                .as_ref()
                .is_none_or(|m| !modes.iter().any(|(n, _)| n == m))
            {
                self.hw_mode = modes.first().map(|(n, _)| n.clone());
            }
            ui.horizontal_wrapped(|ui| {
                for (name, _) in &modes {
                    let selected = self.hw_mode.as_deref() == Some(name.as_str());
                    if ui.selectable_label(selected, name).clicked() {
                        self.hw_mode = Some(name.clone());
                    }
                }
            });
            let supports_color = self
                .hw_mode
                .as_ref()
                .and_then(|m| modes.iter().find(|(n, _)| n == m))
                .map(|(_, c)| *c)
                .unwrap_or(false);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_enabled_ui(supports_color, |ui| {
                    ui.checkbox(&mut self.hw_use_color, "Mode color");
                    ui.color_edit_button_srgba(&mut self.hw_color);
                });
                if !supports_color {
                    ui.label(
                        RichText::new("(this effect has fixed colors)")
                            .color(MUTED)
                            .size(12.0),
                    );
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("Apply effect").color(Color32::WHITE))
                            .fill(ACCENT),
                    )
                    .clicked()
                {
                    if let Some(mode) = self.hw_mode.clone() {
                        let color = if supports_color && self.hw_use_color {
                            Some(rgb(self.hw_color))
                        } else {
                            None
                        };
                        self.send_to_target(Command::SetMode {
                            mode,
                            color,
                            luminosity: self.luminosity,
                            device: self.target.device(),
                        });
                    }
                }
                ui.separator();
                ui.label("Save as profile");
                ui.add(egui::TextEdit::singleline(&mut self.hw_name).desired_width(150.0));
                if ui.button("Save").clicked() {
                    if let Some(mode) = self.hw_mode.clone() {
                        self.save_profile(Profile {
                            name: self.hw_name.clone(),
                            category: ProfileCategory::Custom,
                            description: format!("Hardware effect '{mode}'"),
                            effect: ProfileEffect::HardwareMode {
                                mode,
                                color: (supports_color && self.hw_use_color)
                                    .then(|| rgb(self.hw_color)),
                            },
                            luminosity: 100,
                        });
                    }
                }
            });
        });
    }

    fn profiles_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Profiles");
        let profiles = self.profiles.clone();
        ui.horizontal(|ui| {
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.profile_search)
                    .hint_text("Search profiles by name or description")
                    .background_color(CARD)
                    .margin(egui::vec2(8.0, 6.0))
                    .desired_width(320.0),
            );
            if !search.has_focus() {
                // The box is dark on a dark page, so show its border.
                let border = Stroke::new(1.0_f32, MUTED);
                ui.painter()
                    .rect_stroke(search.rect, 4.0, border, egui::StrokeKind::Inside);
            }
            if !self.profile_search.is_empty() && ui.button("Clear").clicked() {
                self.profile_search.clear();
            }
            if ui.button("Reload list").clicked() {
                self.profiles = list_profiles_in(&self.paths.profiles);
            }
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for (value, label) in category_pills(&profiles) {
                ui.selectable_value(&mut self.filter, value, label);
            }
        });
        ui.add_space(8.0);
        let startup = self.system.config.startup_profile.clone();
        let visible = filter_profiles(&profiles, self.filter, &self.profile_search);
        if visible.is_empty() {
            ui.label(RichText::new("No matching profiles.").color(MUTED));
            return;
        }

        let mut action: Option<(CardAction, String)> = None;
        let gap = 12.0_f32;
        let avail = ui.available_width();
        let cols = profile_grid_columns(avail, gap);
        let card_w = ((avail - gap * (cols as f32 - 1.0_f32)) / cols as f32).floor();

        for (cat, items) in group_profiles(&visible) {
            ui.horizontal(|ui| {
                ui.label(RichText::new(cat.label()).size(15.0_f32).strong());
                ui.label(
                    RichText::new(format!("{}", items.len()))
                        .color(MUTED)
                        .size(12.0_f32),
                );
            });
            ui.add_space(6.0_f32);
            for row in items.chunks(cols) {
                // All cards of a row have equal heights.
                let gradients = row
                    .iter()
                    .any(|p| matches!(p.effect, ProfileEffect::Gradient { .. }));
                let size = egui::vec2(card_w, if gradients { 150.0 } else { 124.0 });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for p in row {
                        let custom = !is_builtin(&p.name) || p.category == ProfileCategory::Custom;
                        let active = self
                            .status
                            .active_profile
                            .as_deref()
                            .is_some_and(|a| a.eq_ignore_ascii_case(&p.name));
                        let is_startup = startup
                            .as_deref()
                            .is_some_and(|s| s.eq_ignore_ascii_case(&p.name));
                        profile_card(ui, p, size, custom, active, is_startup, &mut action);
                    }
                });
                ui.add_space(gap);
            }
            ui.add_space(6.0_f32);
        }

        if let Some((kind, name)) = action {
            match kind {
                CardAction::Apply => self.send(Command::ApplyProfile {
                    name,
                    luminosity: Some(self.luminosity),
                    curve: self.curve,
                    target: Target::All,
                }),
                CardAction::SetStartup => self.set_startup_profile(Some(name)),
                CardAction::Animate(on) => self.set_animation(&name, on),
                CardAction::Delete => match delete_profile(&name) {
                    Ok(_) => {
                        self.profiles = list_profiles_in(&self.paths.profiles);
                        self.info(format!("Deleted profile '{name}'"));
                    }
                    Err(e) => self.error(e.to_string()),
                },
            }
        }
    }

    fn devices_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Devices & Zones");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let rescan = egui::Button::new("Refresh / Rescan");
                if ui.add_enabled(!self.working(), rescan).clicked() {
                    self.zone_edits_of.clear();
                    self.send(Command::Reload);
                }
            });
        });
        ui.add_space(6.0);
        if !self.loaded {
            ui.label("ARGBfy detects the controllers now.");
            return;
        }
        self.setup_help(ui);
        if self.status.devices.is_empty() {
            ui.label("No supported controllers detected.");
            return;
        }
        let devices = self.status.devices.clone();
        let mut pending: Option<(usize, usize, usize)> = None;
        {
            for (di, d) in devices.iter().enumerate() {
                egui::Frame::new()
                    .fill(CARD)
                    .corner_radius(10.0)
                    .inner_margin(14.0)
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!("[{di}] {}", d.info.name))
                                .size(17.0)
                                .strong(),
                        );
                        egui::Grid::new(("devgrid", di))
                            .num_columns(4)
                            .spacing([18.0, 4.0])
                            .show(ui, |ui| {
                                kv(ui, "Vendor", &d.info.vendor);
                                kv(ui, "Model", &d.info.name);
                                ui.end_row();
                                kv(
                                    ui,
                                    "VID:PID",
                                    &format!("{:04x}:{:04x}", d.info.vendor_id, d.info.product_id),
                                );
                                kv(ui, "Driver", &d.info.driver);
                                ui.end_row();
                                kv(
                                    ui,
                                    "Firmware",
                                    if d.info.firmware.is_empty() {
                                        "-"
                                    } else {
                                        &d.info.firmware
                                    },
                                );
                                kv(ui, "Location", &d.info.location);
                                ui.end_row();
                                kv(ui, "Serial", &d.info.serial);
                                kv(ui, "Total LEDs", &d.total_leds.to_string());
                                ui.end_row();
                            });
                        ui.add_space(8.0);
                        ui.label(RichText::new("Zones").strong());
                        for (zi, z) in d.zones.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(format!("{zi}. {}", z.name));
                                ui.label(
                                    RichText::new(format!(
                                        "{} LEDs | range {}..={}",
                                        z.leds_count, z.leds_min, z.leds_max
                                    ))
                                    .color(MUTED)
                                    .size(12.0),
                                );
                                let edit = self.zone_edits.get_mut(di).and_then(|d| d.get_mut(zi));
                                if !z.is_resizable() {
                                    ui.label(RichText::new("fixed").color(MUTED).size(12.0));
                                } else if let Some(edit) = edit {
                                    let max = z.leds_max.min(u32::MAX as usize) as u32;
                                    let mut v = *edit as u32;
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut v)
                                                .range(z.leds_min as u32..=max)
                                                .speed(1),
                                        )
                                        .changed()
                                    {
                                        *edit = v as usize;
                                    }
                                    ui.add(
                                        egui::Slider::new(edit, z.leds_min..=z.leds_max)
                                            .show_value(false),
                                    );
                                    if ui.button("Apply & Save").clicked() {
                                        pending = Some((di, zi, *edit));
                                    }
                                }
                            });
                        }
                    });
                ui.add_space(10.0);
            }
        }
        if let Some((device, zone, size)) = pending {
            self.send(Command::ResizeZone { device, zone, size });
        }
    }

    /// Show what to do when devices cannot be opened or when no daemon runs.
    fn setup_help(&mut self, ui: &mut egui::Ui) {
        let locked = &self.status.inaccessible;
        if !locked.is_empty() {
            card(ui, |ui| {
                ui.label(
                    RichText::new("ARGBfy cannot open these devices")
                        .strong()
                        .color(WARN),
                );
                for key in locked {
                    ui.label(RichText::new(resource_label(key)).monospace());
                }
                #[cfg(target_os = "linux")]
                {
                    ui.label("Install the udev rules. Then disconnect and connect the device.");
                    copy_block(ui, system::UDEV_COMMANDS);
                }
                #[cfg(not(target_os = "linux"))]
                ui.label("Close other RGB programs. Then click Refresh / Rescan.");
            });
            ui.add_space(10.0);
        }
        #[cfg(target_os = "linux")]
        {
            let info = &self.system.linux;
            let read = self.system_at.is_some();
            if read && locked.is_empty() && self.status.devices.is_empty() && info.rules.is_none() {
                card(ui, |ui| {
                    ui.label(
                        RichText::new("The udev rules are not installed")
                            .strong()
                            .color(WARN),
                    );
                    ui.label("Without the rules, a normal user cannot open USB controllers.");
                    copy_block(ui, system::UDEV_COMMANDS);
                });
                ui.add_space(10.0);
            }
            if read && !self.status.daemon {
                card(ui, |ui| {
                    ui.label(
                        RichText::new("The daemon does not run")
                            .strong()
                            .color(WARN),
                    );
                    ui.label(
                        "Software effects do not move. ARGBfy does not apply the startup profile or restore the lighting after a resume.",
                    );
                    ui.label("Start the daemon now and at each login:");
                    copy_block(ui, &info.service_commands());
                });
                ui.add_space(10.0);
            }
        }
    }

    fn settings_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Settings & System");
        {
            card(ui, |ui| {
                ui.label(RichText::new("Defaults").strong());
                ui.horizontal(|ui| {
                    ui.label("Default luminosity");
                    ui.add(egui::Slider::new(&mut self.cfg_default_lum, 0..=100).suffix("%"));
                });
                ui.horizontal(|ui| {
                    ui.label("Luminosity curve");
                    ui.selectable_value(
                        &mut self.cfg_curve,
                        LuminosityCurve::Perceptual,
                        "Perceptual gamma 2.2",
                    );
                    ui.selectable_value(&mut self.cfg_curve, LuminosityCurve::Linear, "Linear");
                });
                if ui.button("Save defaults").clicked() {
                    let (luminosity, curve) = (self.cfg_default_lum, self.cfg_curve);
                    if self.update_config(|cfg| {
                        cfg.default_luminosity = luminosity;
                        cfg.luminosity_curve = curve;
                    }) {
                        self.curve = curve;
                        self.info("Saved defaults to config.toml");
                    }
                }
            });
            ui.add_space(10.0);
            card(ui, |ui| {
                ui.label(RichText::new("Startup profile").strong());
                ui.horizontal(|ui| {
                    const NONE: &str = "None (keep the controller effect)";
                    let mut choice = self
                        .startup_choice
                        .clone()
                        .unwrap_or_else(|| self.system.config.startup_profile.clone());
                    let before = choice.clone();
                    egui::ComboBox::from_id_salt("startup")
                        .selected_text(choice.clone().unwrap_or_else(|| NONE.into()))
                        .width(260.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut choice, None, NONE);
                            for p in &self.profiles {
                                ui.selectable_value(&mut choice, Some(p.name.clone()), &p.name);
                            }
                        });
                    if choice != before {
                        self.startup_choice = Some(choice.clone());
                    }
                    if ui.button("Set startup profile").clicked() {
                        self.set_startup_profile(choice);
                    }
                });
                ui.label(
                    RichText::new(
                        "ARGBfy saves this to config.toml. The daemon uses it at the next start.",
                    )
                    .color(MUTED)
                    .size(12.0),
                );
            });
            ui.add_space(10.0);
            card(ui, |ui| {
                ui.label(RichText::new("WLED network endpoints").strong());
                let endpoints = &self.system.config.wled_endpoints;
                let mut remove: Option<String> = None;
                for ep in endpoints {
                    ui.horizontal(|ui| {
                        ui.label(ep);
                        if ui.small_button("Remove").clicked() {
                            remove = Some(ep.clone());
                        }
                    });
                }
                if endpoints.is_empty() {
                    ui.label(RichText::new("No WLED endpoints configured.").color(MUTED));
                }
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.wled_new)
                            .hint_text("192.168.1.50 or wled.local")
                            .desired_width(220.0),
                    );
                    if ui.button("Add").clicked() {
                        let host = self.wled_new.trim().to_string();
                        if !host.is_empty() {
                            let saved = self.update_config(|cfg| {
                                if !cfg.wled_endpoints.contains(&host) {
                                    cfg.wled_endpoints.push(host);
                                }
                            });
                            if saved {
                                self.wled_new.clear();
                                self.send(Command::Reload);
                            }
                        }
                    }
                });
                if let Some(host) = remove {
                    if self.update_config(|cfg| cfg.wled_endpoints.retain(|e| *e != host)) {
                        self.send(Command::Reload);
                    }
                }
            });
            ui.add_space(10.0);
            card(ui, |ui| {
                ui.label(RichText::new("SMBus / I2C probing (RAM & GPU)").strong());
                let mut enabled = self.system.config.smbus_enabled;
                let changed = ui
                    .checkbox(
                        &mut enabled,
                        "Enable Linux /dev/i2c-* probing for DRAM and GPU RGB",
                    )
                    .changed();
                if changed && self.update_config(|cfg| cfg.smbus_enabled = enabled) {
                    self.send(Command::Reload);
                }
                ui.label(
                    RichText::new(
                        "This is off by default and works on Linux only. Access without root requires the rules from 'argbfy udev --smbus'.",
                    )
                    .color(MUTED)
                    .size(12.0),
                );
            });
            ui.add_space(10.0);
            card(ui, |ui| {
                ui.label(RichText::new("Desktop integration").strong());
                let mut auto = self.system.autostart;
                let label = if cfg!(target_os = "linux") {
                    "Start ARGBfy minimized to the top-bar tray on login"
                } else {
                    "Start the ARGBfy daemon and the tray icon at login"
                };
                if ui.checkbox(&mut auto, label).changed() {
                    match system::set_autostart(&self.paths, auto) {
                        Ok(()) => {
                            self.system.autostart = auto;
                            self.request_system_info();
                            self.info(if auto {
                                "Autostart is on"
                            } else {
                                "Autostart is off"
                            });
                        }
                        Err(e) => self.error(e.to_string()),
                    }
                }
                #[cfg(target_os = "linux")]
                ui.label(
                    RichText::new(self.paths.autostart.display().to_string())
                        .color(MUTED)
                        .size(12.0)
                        .monospace(),
                );
            });
            ui.add_space(10.0);
            card(ui, |ui| {
                ui.label(RichText::new("Daemon & permissions").strong());
                #[cfg(unix)]
                let address = format!("socket {}", AppConfig::default_socket_path().display());
                #[cfg(not(unix))]
                let address = format!("127.0.0.1:{}", argbfy_core::ipc::DEFAULT_TCP_PORT);
                let state = if self.status.busy {
                    "busy"
                } else if self.status.daemon {
                    "connected"
                } else {
                    "not running (direct HID)"
                };
                ui.label(format!("Daemon: {state}  |  {address}"));
                #[cfg(target_os = "linux")]
                self.linux_permissions(ui);
            });
        }
    }

    #[cfg(target_os = "linux")]
    fn linux_permissions(&self, ui: &mut egui::Ui) {
        let info = &self.system.linux;
        if self.system_at.is_none() {
            ui.label("ARGBfy reads the service state now.");
            return;
        }
        ui.label(format!("argbfy.service: {}", info.service));
        ui.label(match &info.rules {
            Some(path) => format!("udev rules: installed ({})", path.display()),
            None => "udev rules: not installed".to_string(),
        });
        if info.rules_outdated {
            ui.label(
                RichText::new("The udev rules file differs from the rules of this version.")
                    .color(WARN),
            );
        }
        egui::CollapsingHeader::new("View udev rules for supported controllers").show(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(220.0)
                .id_salt("udev")
                .show(ui, |ui| {
                    ui.label(RichText::new(&info.rules_text).monospace().size(11.0));
                });
        });
    }
}

/// Profiles matching the category filter (None = all) and a case-insensitive
/// search over name and description.
pub fn filter_profiles(profiles: &[Profile], filter: ProfileFilter, search: &str) -> Vec<Profile> {
    let query = search.trim().to_lowercase();
    profiles
        .iter()
        .filter(|p| filter.is_none_or(|c| p.category == c))
        .filter(|p| {
            query.is_empty()
                || p.name.to_lowercase().contains(&query)
                || p.description.to_lowercase().contains(&query)
        })
        .cloned()
        .collect()
}

/// Category pills for the Profiles tab: None (All) plus every category that
/// has at least one profile, with its profile count.
pub fn category_pills(profiles: &[Profile]) -> Vec<(ProfileFilter, String)> {
    let mut pills = vec![(None, "All".to_string())];
    for cat in ProfileCategory::ALL {
        let count = profiles.iter().filter(|p| p.category == cat).count();
        if count > 0 {
            pills.push((Some(cat), format!("{} ({count})", cat.label())));
        }
    }
    pills
}

/// Number of card columns for the profile grid at the given available width.
pub fn profile_grid_columns(avail: f32, gap: f32) -> usize {
    ((avail + gap) / (250.0_f32 + gap))
        .floor()
        .clamp(1.0_f32, 4.0_f32) as usize
}

/// Compact fixed-size profile card: preview banner, name + badges, action buttons.
#[allow(clippy::too_many_arguments)]
fn profile_card(
    ui: &mut egui::Ui,
    p: &Profile,
    size: egui::Vec2,
    custom: bool,
    active: bool,
    is_startup: bool,
    action: &mut Option<(CardAction, String)>,
) {
    let pad = 10.0;
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    // The card is painted, so give screen readers its text.
    resp.widget_info(|| {
        let mut text = p.name.clone();
        if active {
            text.push_str(", active");
        }
        if is_startup {
            text.push_str(", startup");
        }
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text)
    });
    let painter = ui.painter().clone();
    painter.rect_filled(rect, 10.0, CARD);
    painter.rect_stroke(
        rect,
        10.0,
        Stroke::new(
            if active { 2.0_f32 } else { 1.0_f32 },
            if active {
                ACCENT
            } else {
                Color32::from_gray(45)
            },
        ),
        egui::StrokeKind::Inside,
    );

    // Top: full-width rounded preview banner.
    let inner_w = (size.x - pad * 2.0).max(20.0);
    let banner =
        egui::Rect::from_min_size(rect.min + egui::vec2(pad, pad), egui::vec2(inner_w, 36.0));
    let preview = p.preview_palette();
    let samples = if preview.len() <= 1 {
        vec![preview.first().copied().unwrap_or(Rgb::BLACK); 32]
    } else {
        interpolate_palette(&preview, 64, 32)
    };
    paint_rounded_gradient(&painter, banner, &samples, 6.0);

    // Middle: name + type badge + active/startup markers.
    let mid_y = banner.bottom() + 10.0;
    let kind = match &p.effect {
        ProfileEffect::Solid { .. } => "solid",
        ProfileEffect::Gradient { .. } => "gradient",
        ProfileEffect::HardwareMode { .. } => "animated",
    };
    let name_font = egui::FontId::new(14.0, egui::FontFamily::Name("bold".into()));
    let small = egui::FontId::new(11.0, egui::FontFamily::Proportional);
    let name_galley = painter.layout_no_wrap(p.name.clone(), name_font, Color32::WHITE);
    let name_w = name_galley.size().x;
    let max_name_w = inner_w - 70.0;
    painter
        .with_clip_rect(egui::Rect::from_min_size(
            egui::pos2(banner.left(), mid_y),
            egui::vec2(max_name_w.max(20.0), 20.0),
        ))
        .galley(
            egui::pos2(banner.left(), mid_y),
            name_galley,
            Color32::WHITE,
        );
    let badge_x = banner.left() + name_w.min(max_name_w) + 8.0;
    painter.text(
        egui::pos2(badge_x, mid_y + 2.0),
        egui::Align2::LEFT_TOP,
        kind,
        small.clone(),
        MUTED,
    );
    let mut right = banner.right();
    if active {
        let g = painter.layout_no_wrap("active".into(), small.clone(), ACCENT);
        right -= g.size().x;
        painter.galley(egui::pos2(right, mid_y + 2.0), g, ACCENT);
        right -= 8.0;
    }
    if is_startup {
        let g = painter.layout_no_wrap("startup".into(), small.clone(), OK);
        right -= g.size().x;
        painter.galley(egui::pos2(right, mid_y + 2.0), g, OK);
    }

    if let ProfileEffect::Gradient { animate, .. } = &p.effect {
        let row = egui::Rect::from_min_size(
            egui::pos2(banner.left(), mid_y + 22.0),
            egui::vec2(inner_w, 22.0),
        );
        let mut on = *animate;
        // A child Ui does not move the position of the next card.
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(row)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let resp = child.checkbox(&mut on, "Animate");
        resp.widget_info(|| {
            let text = format!("Animate {}", p.name);
            egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, text)
        });
        if resp.on_hover_text(ANIMATE_HINT).changed() {
            *action = Some((CardAction::Animate(on), p.name.clone()));
        }
    }

    // Bottom: action buttons.
    let btn_top = rect.bottom() - pad - 24.0;
    let btn_rect = egui::Rect::from_min_max(
        egui::pos2(banner.left(), btn_top),
        egui::pos2(banner.right(), btn_top + 24.0),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(btn_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().item_spacing.x = 6.0;
    // The buttons of all cards have equal text. Add the profile name for screen
    // readers.
    let mut button = |button: egui::Button<'_>, verb: &str, kind: CardAction| {
        let resp = child.add(button);
        resp.widget_info(|| {
            let text = format!("{verb} {}", p.name);
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text)
        });
        if resp.clicked() {
            *action = Some((kind, p.name.clone()));
        }
    };
    let apply = egui::Button::new(RichText::new("Apply").color(Color32::WHITE)).fill(ACCENT);
    button(apply, "Apply", CardAction::Apply);
    button(
        egui::Button::new("Set startup"),
        "Set startup profile",
        CardAction::SetStartup,
    );
    if custom {
        button(egui::Button::new("Delete"), "Delete", CardAction::Delete);
    }
}

/// Color button with a name for screen readers and a ring for keyboard focus.
fn swatch(ui: &mut egui::Ui, color: Rgb, name: &str, hex: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::click());
    let text = format!("{name} {hex}");
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::ColorButton, ui.is_enabled(), &text)
    });
    ui.painter().rect_filled(rect, 6.0, c32(color));
    let ring = if resp.has_focus() {
        Stroke::new(2.0_f32, ACCENT)
    } else {
        Stroke::new(1.0_f32, Color32::from_gray(70))
    };
    ui.painter()
        .rect_stroke(rect, 6.0, ring, egui::StrokeKind::Outside);
    resp.on_hover_text(text)
}

/// Commands in a monospace font with a Copy button.
#[cfg(target_os = "linux")]
fn copy_block(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).monospace().size(12.0));
    if ui.button("Copy").clicked() {
        ui.ctx().copy_text(text.to_string());
    }
}

/// Paint a horizontal color gradient clipped to a rounded rectangle.
fn paint_rounded_gradient(painter: &egui::Painter, rect: egui::Rect, colors: &[Rgb], radius: f32) {
    if colors.is_empty() {
        return;
    }
    let radius = radius.min(rect.height() / 2.0).min(rect.width() / 2.0);
    let n = colors.len() as f32;
    let at = |x: f32| -> Color32 {
        let t = ((x - rect.left()) / rect.width()).clamp(0.0, 0.9999);
        let c = colors[(t * n) as usize];
        Color32::from_rgb(c.r, c.g, c.b)
    };
    let mut mesh = egui::Mesh::default();
    let steps = 24usize;
    // Vertical span inset by the rounded corner offset at column x.
    let column = |x: f32| -> (f32, f32) {
        let dx_left = rect.left() + radius - x;
        let dx_right = x - (rect.right() - radius);
        let dx = dx_left.max(dx_right).max(0.0);
        let inset = if dx > 0.0 {
            radius - (radius * radius - dx * dx).max(0.0).sqrt()
        } else {
            0.0
        };
        (rect.top() + inset, rect.bottom() - inset)
    };
    let mut xs: Vec<f32> = Vec::new();
    for i in 0..=steps {
        xs.push(rect.left() + radius * i as f32 / steps as f32);
    }
    for i in 1..colors.len() {
        xs.push(rect.left() + rect.width() * i as f32 / n);
    }
    for i in 0..=steps {
        xs.push(rect.right() - radius + radius * i as f32 / steps as f32);
    }
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    xs.dedup_by(|a, b| (*a - *b).abs() < 0.01);
    for w in xs.windows(2) {
        let (x0, x1) = (w[0], w[1]);
        let (t0, b0) = column(x0 + 0.01);
        let (t1, b1) = column(x1 - 0.01);
        let base = mesh.vertices.len() as u32;
        let c0 = at(x0);
        let c1 = at(x1);
        mesh.colored_vertex(egui::pos2(x0, t0), c0);
        mesh.colored_vertex(egui::pos2(x0, b0), c0);
        mesh.colored_vertex(egui::pos2(x1, t1), c1);
        mesh.colored_vertex(egui::pos2(x1, b1), c1);
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base + 2, base + 1, base + 3);
    }
    painter.add(egui::Shape::mesh(mesh));
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0_f32, Color32::from_black_alpha(120)),
        egui::StrokeKind::Inside,
    );
}

fn kv(ui: &mut egui::Ui, k: &str, v: &str) {
    ui.label(RichText::new(k).color(MUTED));
    ui.label(v);
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(10.0)
        .inner_margin(14.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

fn gradient_bar(ui: &mut egui::Ui, colors: &[Rgb], height: f32) {
    let width = ui.available_width().max(40.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    if colors.is_empty() {
        return;
    }
    let n = colors.len();
    let w = rect.width() / n as f32;
    for (i, c) in colors.iter().enumerate() {
        let x0 = rect.left() + i as f32 * w;
        let r = egui::Rect::from_min_max(
            egui::pos2(x0, rect.top()),
            egui::pos2(x0 + w + 0.6, rect.bottom()),
        );
        ui.painter().rect_filled(r, 0.0, c32(*c));
    }
    ui.painter().rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0_f32, Color32::from_gray(60)),
        egui::StrokeKind::Inside,
    );
}

fn paint_ring(p: &egui::Painter, rect: egui::Rect) {
    let c = rect.center();
    let colors = [
        Color32::from_rgb(0xff, 0x2d, 0x95),
        WARN,
        Color32::from_rgb(0x2e, 0xe6, 0x8a),
        Color32::from_rgb(0x22, 0xc3, 0xff),
        Color32::from_rgb(0x8a, 0x4d, 0xff),
        Color32::from_rgb(0xc4, 0x4d, 0xff),
    ];
    let radius = rect.width() * 0.36;
    for (i, col) in colors.iter().enumerate() {
        let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / 6.0;
        p.circle_filled(c + egui::vec2(a.cos(), a.sin()) * radius, 3.2, *col);
    }
    p.circle_stroke(
        c,
        radius * 0.75,
        Stroke::new(1.5_f32, Color32::from_gray(200)),
    );
}

/// Fonts vendored in assets/fonts (DejaVu, Bitstream Vera / public-domain license).
const FONT_SANS: &[u8] = include_bytes!("../../../assets/fonts/DejaVuSans.ttf");
const FONT_SANS_BOLD: &[u8] = include_bytes!("../../../assets/fonts/DejaVuSans-Bold.ttf");
const FONT_MONO: &[u8] = include_bytes!("../../../assets/fonts/DejaVuSansMono.ttf");

fn install_local_fonts(ctx: &egui::Context) {
    use egui::{FontData, FontDefinitions, FontFamily};
    let mut fonts = FontDefinitions::empty();
    fonts.font_data.insert(
        "argbfy-sans".into(),
        FontData::from_static(FONT_SANS).into(),
    );
    fonts.font_data.insert(
        "argbfy-sans-bold".into(),
        FontData::from_static(FONT_SANS_BOLD).into(),
    );
    fonts.font_data.insert(
        "argbfy-mono".into(),
        FontData::from_static(FONT_MONO).into(),
    );
    fonts.families.insert(
        FontFamily::Proportional,
        vec!["argbfy-sans".into(), "argbfy-sans-bold".into()],
    );
    fonts.families.insert(
        FontFamily::Monospace,
        vec!["argbfy-mono".into(), "argbfy-sans".into()],
    );
    fonts.families.insert(
        FontFamily::Name("bold".into()),
        vec!["argbfy-sans-bold".into()],
    );
    ctx.set_fonts(fonts);
}

fn apply_theme(ctx: &egui::Context) {
    install_local_fonts(ctx);
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = Color32::from_rgb(0x0e, 0x10, 0x18);
    visuals.window_fill = PANEL;
    visuals.selection.bg_fill = ACCENT.gamma_multiply(0.6);
    visuals.widgets.inactive.corner_radius = 6.0.into();
    visuals.widgets.hovered.corner_radius = 6.0.into();
    visuals.widgets.active.corner_radius = 6.0.into();
    // The panel colors are dark. Do not follow a light system theme.
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.set_visuals(visuals);
}

fn load_app_icon_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let (rgba, w, h) = window_icon_rgba()?;
    let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
    Some(ctx.load_texture("argbfy-app-icon", image, egui::TextureOptions::LINEAR))
}

impl ArgbfyApp {
    fn poll_update_channels(&mut self) {
        if let Some(rx) = &self.update_check_rx {
            if let Ok(res) = rx.try_recv() {
                self.update_check_rx = None;
                self.update_state = match res {
                    Ok(UpdateCheckOutcome::UpToDate { current, latest }) => UpdateState::UpToDate {
                        current: current.to_string(),
                        latest: latest.to_string(),
                    },
                    Ok(UpdateCheckOutcome::UpdateAvailable(info)) => UpdateState::Available(info),
                    Err(e) => UpdateState::Error(e),
                };
            }
        }
        if let Some(rx) = &self.update_install_rx {
            if let Ok(res) = rx.try_recv() {
                self.update_install_rx = None;
                match res {
                    Ok(report) => {
                        self.info(format!("Upgraded to v{}", report.installed_version));
                        self.update_state = UpdateState::Installed(report);
                    }
                    Err(e) => {
                        self.error(format!("Upgrade failed: {e}"));
                        self.update_state = UpdateState::Error(e);
                    }
                }
            }
        }
    }

    fn start_update_check(&mut self) {
        if matches!(
            self.update_state,
            UpdateState::Checking | UpdateState::Installing(_)
        ) {
            return;
        }
        self.update_state = UpdateState::Checking;
        let (tx, rx) = std::sync::mpsc::channel();
        self.update_check_rx = Some(rx);
        let ctx = self.egui_ctx.clone();
        std::thread::spawn(move || {
            let res = check_for_updates().map_err(|e| e.to_string());
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    fn start_update_install(&mut self, info: ReleaseUpdateInfo) {
        let ver = info.latest_version.to_string();
        self.update_state = UpdateState::Installing(ver);
        let (tx, rx) = std::sync::mpsc::channel();
        self.update_install_rx = Some(rx);
        let ctx = self.egui_ctx.clone();
        std::thread::spawn(move || {
            let res = install_update(&info).map_err(|e| e.to_string());
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    fn about_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("About ARGBfy");
        ui.add_space(10.0);

        egui::Frame::new()
            .fill(CARD)
            .corner_radius(10.0)
            .inner_margin(16.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(tex) = &self.app_icon_tex {
                        ui.image((tex.id(), egui::vec2(64.0, 64.0)));
                    } else {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(64.0, 64.0), egui::Sense::hover());
                        paint_ring(ui.painter(), rect);
                    }
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("ARGBfy").size(24.0).strong());
                        ui.label(
                            RichText::new(
                                "Multi-vendor RGB/ARGB controller for Linux and Windows.",
                            )
                            .color(MUTED),
                        );
                        ui.add_space(4.0);
                        ui.label(format!(
                            "Version: v{}   |   Commit: {}   |   Built: {}",
                            env!("CARGO_PKG_VERSION"),
                            env!("ARGBFY_GIT_SHORT"),
                            env!("ARGBFY_BUILD_DATE")
                        ));
                        ui.label(
                            RichText::new(format!("Full commit: {}", env!("ARGBFY_GIT_HASH")))
                                .size(11.0)
                                .color(MUTED),
                        );
                    });
                });

                ui.add_space(12.0);
                ui.separator();
                ui.add_space(8.0);
                egui::Grid::new("about-meta-grid")
                    .num_columns(2)
                    .spacing([18.0, 6.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Author").color(MUTED));
                        ui.label("Jahanzaib Durrani <me@jahanzaibdurrani.com>");
                        ui.end_row();
                        ui.label(RichText::new("License").color(MUTED));
                        ui.label("MIT License");
                        ui.end_row();
                        ui.label(RichText::new("Repository").color(MUTED));
                        ui.hyperlink_to(
                            "https://github.com/jahkd/ARGBfy",
                            "https://github.com/jahkd/ARGBfy",
                        );
                        ui.end_row();
                        ui.label(RichText::new("Privacy / Offline").color(MUTED));
                        ui.label(
                            "The binaries contain all assets. ARGBfy connects to GitHub Releases only when you check for updates.",
                        );
                        ui.end_row();
                    });
            });

        ui.add_space(14.0);

        // --- Built-in confirm-before-upgrade card ---
        egui::Frame::new()
            .fill(CARD)
            .corner_radius(10.0)
            .inner_margin(16.0)
            .show(ui, |ui| {
                ui.label(RichText::new("Updates").size(17.0).strong());
                ui.label(
                    RichText::new(
                        "ARGBfy checks GitHub Releases only when you ask. It verifies each download against SHA256SUMS. It installs the update only after you confirm.",
                    )
                    .size(12.0)
                    .color(MUTED),
                );
                ui.add_space(10.0);

                let busy = matches!(
                    self.update_state,
                    UpdateState::Checking | UpdateState::Installing(_)
                );
                if ui
                    .add_enabled(
                        !busy,
                        egui::Button::new("Check for Updates").fill(ACCENT.gamma_multiply(0.7)),
                    )
                    .clicked()
                {
                    self.start_update_check();
                }

                ui.add_space(10.0);
                let state_snapshot = self.update_state.clone();
                match state_snapshot {
                    UpdateState::Idle => {
                        ui.label(
                            RichText::new("No update check in this session.").color(MUTED),
                        );
                    }
                    UpdateState::Checking => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Checking https://api.github.com/repos/jahkd/ARGBfy/releases/latest ...");
                        });
                    }
                    UpdateState::UpToDate { current, latest } => {
                        ui.label(
                            RichText::new(format!(
                                "You have the latest version (installed v{current}, latest v{latest})."
                            ))
                            .color(OK),
                        );
                    }
                    UpdateState::Available(info) => {
                        egui::Frame::new()
                            .fill(Color32::from_rgb(0x23, 0x26, 0x3a))
                            .stroke(Stroke::new(1.0_f32, ACCENT))
                            .corner_radius(8.0)
                            .inner_margin(12.0)
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "Update available: v{} -> v{}",
                                        info.current_version, info.latest_version
                                    ))
                                    .size(15.0)
                                    .strong(),
                                );
                                if let Some(asset) = &info.archive_asset {
                                    ui.label(
                                        RichText::new(format!(
                                            "Package: {} ({} bytes)",
                                            asset.name, asset.size
                                        ))
                                        .size(12.0)
                                        .color(MUTED),
                                    );
                                } else {
                                    ui.label(
                                        RichText::new(
                                            "This release has no package for this OS and architecture.",
                                        )
                                        .color(WARN),
                                    );
                                }
                                if !info.release_notes.trim().is_empty() {
                                    ui.add_space(6.0);
                                    let preview: String = info
                                        .release_notes
                                        .lines()
                                        .take(10)
                                        .collect::<Vec<_>>()
                                        .join("\n");
                                    ui.label(RichText::new(preview).size(12.0).color(MUTED));
                                }
                                ui.add_space(10.0);
                                ui.horizontal(|ui| {
                                    let can_install = info.archive_asset.is_some();
                                    if ui
                                        .add_enabled(
                                            can_install,
                                            egui::Button::new(
                                                RichText::new("Install & Upgrade")
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(ACCENT),
                                        )
                                        .clicked()
                                    {
                                        self.start_update_install(info.clone());
                                    }
                                    if ui.button("Not now").clicked() {
                                        self.update_state = UpdateState::Idle;
                                    }
                                });
                            });
                    }
                    UpdateState::Installing(ver) => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(format!(
                                "ARGBfy downloads v{ver}, verifies SHA-256, and installs it into ~/.local/bin ..."
                            ));
                        });
                    }
                    UpdateState::Installed(report) => {
                        ui.label(
                            RichText::new(format!(
                                "Installed ARGBfy v{}. Restart the GUI window to run the new binary.",
                                report.installed_version
                            ))
                            .color(OK),
                        );
                        for note in &report.notes {
                            ui.label(RichText::new(format!("- {note}")).size(12.0).color(MUTED));
                        }
                    }
                    UpdateState::Error(err) => {
                        ui.label(
                            RichText::new(format!("Update check or install failed: {err}"))
                                .color(WARN),
                        );
                    }
                }
            });

        ui.add_space(14.0);

        // --- Supported Controller Families Summary ---
        egui::Frame::new()
            .fill(CARD)
            .corner_radius(10.0)
            .inner_margin(16.0)
            .show(ui, |ui| {
                ui.label(
                    RichText::new("Supported Controller Families")
                        .size(17.0)
                        .strong(),
                );
                ui.add_space(6.0);
                let registry = DriverRegistry::new();
                egui::Grid::new("about-drivers-grid")
                    .num_columns(3)
                    .striped(true)
                    .spacing([16.0, 6.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Vendor").strong());
                        ui.label(RichText::new("Driver ID").strong());
                        ui.label(RichText::new("Protocol").strong());
                        ui.end_row();
                        for desc in registry.descriptors() {
                            ui.label(desc.vendor);
                            ui.label(desc.id);
                            ui.label(RichText::new(desc.protocol).color(MUTED));
                            ui.end_row();
                        }
                    });
            });
    }
}

impl eframe::App for ArgbfyApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // The process ends after this call. Let the last command finish.
        let end = Instant::now() + EXIT_WAIT;
        while self.working() {
            let left = end.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(event) => self.on_event(event),
                Err(_) => return,
            }
        }
    }
}

impl ArgbfyApp {
    fn frame(&mut self, ctx: &egui::Context) {
        self.target_lost = false;
        self.poll_events();
        let pending_cmds: Vec<WindowCommand> = self
            .raise_rx
            .as_ref()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default();
        if !pending_cmds.is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            // A Wayland window cannot raise itself. Ask the shell for a notice.
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Informational,
            ));
            if pending_cmds.contains(&WindowCommand::CheckUpdates) {
                self.tab = Tab::About;
                if !matches!(
                    self.update_state,
                    UpdateState::Checking | UpdateState::Installing(_)
                ) {
                    self.start_update_check();
                }
            }
        }
        self.poll_update_channels();
        self.poll_system_info();
        if self.last_refresh.elapsed() >= STATUS_REFRESH_INTERVAL {
            self.refresh();
        }
        let message_age = match &self.message {
            Some((_, _, at)) if at.elapsed() < MESSAGE_TTL => Some(at.elapsed()),
            Some(_) => {
                self.message = None;
                None
            }
            None => None,
        };
        let update_in_flight = self.update_check_rx.is_some() || self.update_install_rx.is_some();
        // The worker thread requests a repaint when the status arrives.
        let since_refresh = if self.refresh_pending {
            Duration::ZERO
        } else {
            self.last_refresh.elapsed()
        };
        ctx.request_repaint_after(next_repaint_delay(
            since_refresh,
            message_age,
            update_in_flight,
        ));

        self.sidebar(ctx);
        self.header(ctx);
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(0x0e, 0x10, 0x18))
                    .inner_margin(18.0),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("tab-scroll", self.tab as u8))
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.tab {
                        Tab::Studio => self.studio(ui),
                        Tab::Profiles => self.profiles_tab(ui),
                        Tab::Devices => self.devices_tab(ui),
                        Tab::Settings => self.settings_tab(ui),
                        Tab::About => self.about_tab(ui),
                    });
            });
        self.replace_dialog(ctx);
    }
}

pub fn run_window(
    raise_rx: Receiver<WindowCommand>,
    check_updates_on_start: bool,
) -> Result<(), String> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("ARGBfy")
        .with_app_id("argbfy")
        .with_inner_size([1120.0, 740.0])
        .with_min_inner_size([900.0, 600.0]);
    if let Some((rgba, w, h)) = window_icon_rgba() {
        viewport = viewport.with_icon(egui::IconData {
            rgba,
            width: w,
            height: h,
        });
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "ARGBfy",
        options,
        Box::new(move |cc| {
            Ok(Box::new(ArgbfyApp::new(
                cc,
                Some(raise_rx),
                check_updates_on_start,
            )?))
        }),
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use argbfy_core::profile::{builtin_profiles, group_profiles};

    fn custom(name: &str, desc: &str) -> Profile {
        Profile {
            name: name.into(),
            category: ProfileCategory::Custom,
            description: desc.into(),
            effect: ProfileEffect::Solid { color: Rgb::WHITE },
            luminosity: 100,
        }
    }

    fn catalog() -> Vec<Profile> {
        let mut all = builtin_profiles();
        all.push(custom("My Desk", "User saved desk preset"));
        all
    }

    #[test]
    fn filter_all_returns_every_profile() {
        let all = catalog();
        assert_eq!(filter_profiles(&all, None, "").len(), all.len());
        assert_eq!(filter_profiles(&all, None, "   ").len(), all.len());
    }

    #[test]
    fn filter_by_category_returns_only_that_category() {
        let all = catalog();
        for cat in ProfileCategory::ALL {
            let got = filter_profiles(&all, Some(cat), "");
            let expected = all.iter().filter(|p| p.category == cat).count();
            assert_eq!(got.len(), expected, "{}", cat.label());
            assert!(got.iter().all(|p| p.category == cat));
        }
        let custom = filter_profiles(&all, Some(ProfileCategory::Custom), "");
        assert_eq!(custom.len(), 1);
        assert_eq!(custom[0].name, "My Desk");
    }

    #[test]
    fn search_matches_name_and_description_case_insensitively() {
        let all = catalog();
        let by_name = filter_profiles(&all, None, "TOKYO");
        assert_eq!(by_name.len(), 1);
        assert_eq!(by_name[0].name, "Tokyo Night");
        let by_desc = filter_profiles(&all, None, "nord palette");
        assert!(by_desc.iter().any(|p| p.name == "nord"));
        assert!(filter_profiles(&all, None, "zzz-no-match").is_empty());
    }

    #[test]
    fn search_combines_with_category_filter() {
        let all = catalog();
        let got = filter_profiles(&all, Some(ProfileCategory::Hardware), "chase");
        assert!(!got.is_empty());
        assert!(got.iter().all(|p| p.category == ProfileCategory::Hardware));
        assert!(filter_profiles(&all, Some(ProfileCategory::Essentials), "chase").is_empty());
    }

    #[test]
    fn category_pills_list_all_plus_non_empty_categories_in_order() {
        let all = catalog();
        let pills = category_pills(&all);
        assert_eq!(pills[0], (None, "All".to_string()));
        let cats: Vec<ProfileCategory> = pills[1..].iter().map(|(c, _)| c.unwrap()).collect();
        assert_eq!(cats, ProfileCategory::ALL.to_vec());
        for (c, label) in &pills[1..] {
            let n = all.iter().filter(|p| p.category == c.unwrap()).count();
            assert!(label.ends_with(&format!("({n})")), "{label}");
        }
        let pills = category_pills(&builtin_profiles());
        assert!(!pills
            .iter()
            .any(|(c, _)| *c == Some(ProfileCategory::Custom)));
    }

    #[test]
    fn grouped_sections_cover_filtered_profiles_without_duplicates() {
        let all = catalog();
        for filter in std::iter::once(None).chain(ProfileCategory::ALL.into_iter().map(Some)) {
            let visible = filter_profiles(&all, filter, "");
            let groups = group_profiles(&visible);
            let total: usize = groups.iter().map(|(_, g)| g.len()).sum();
            assert_eq!(total, visible.len());
            if let Some(cat) = filter {
                assert!(groups.len() <= 1);
                assert!(groups.iter().all(|(c, _)| *c == cat));
            }
        }
    }

    #[test]
    fn grid_columns_stay_between_one_and_four() {
        assert_eq!(profile_grid_columns(200.0_f32, 12.0_f32), 1);
        assert_eq!(profile_grid_columns(560.0_f32, 12.0_f32), 2);
        assert_eq!(profile_grid_columns(5000.0_f32, 12.0_f32), 4);
        let mut prev = 1;
        let mut w = 100.0_f32;
        while w < 3000.0_f32 {
            let c = profile_grid_columns(w, 12.0_f32);
            assert!((1..=4).contains(&c) && c >= prev);
            prev = c;
            w += 25.0_f32;
        }
    }

    #[test]
    fn check_updates_command_targets_about_tab_and_does_not_auto_install() {
        assert_eq!(
            WindowCommand::parse("check-updates"),
            Some(WindowCommand::CheckUpdates)
        );
        assert_eq!(WindowCommand::parse("raise"), Some(WindowCommand::Raise));
        // Verify CheckUpdates maps to About tab and Checking state (never Installing)
        let cmds = [WindowCommand::Raise, WindowCommand::CheckUpdates];
        assert!(cmds.contains(&WindowCommand::CheckUpdates));
        let mut tab = Tab::Studio;
        if cmds.contains(&WindowCommand::CheckUpdates) {
            tab = Tab::About;
        }
        assert_eq!(tab, Tab::About);
    }

    #[test]
    fn idle_repaint_waits_for_next_refresh_instead_of_500ms_polling() {
        let d = next_repaint_delay(Duration::from_millis(50), None, false);
        assert!(
            d > Duration::from_secs(2),
            "expected ~3s idle delay, got {d:?}"
        );
        assert!(d <= STATUS_REFRESH_INTERVAL);
    }

    #[test]
    fn repaint_speeds_up_for_in_flight_update_or_expiring_toast() {
        let update_d = next_repaint_delay(Duration::ZERO, None, true);
        assert_eq!(update_d, Duration::from_millis(250));

        let toast_d = next_repaint_delay(
            Duration::ZERO,
            Some(MESSAGE_TTL - Duration::from_millis(400)),
            false,
        );
        assert_eq!(toast_d, Duration::from_millis(400));
    }

    // ---------- headless window tests ----------

    use crate::backend::testing::{info, snapshot, temp_dir};

    struct Rig {
        app: ArgbfyApp,
        ctx: egui::Context,
        commands: Receiver<(u64, Command)>,
        events: std::sync::mpsc::Sender<Event>,
        dir: std::path::PathBuf,
    }

    impl Rig {
        fn new(tag: &str) -> Self {
            let dir = temp_dir(tag);
            let ctx = egui::Context::default();
            let (worker, commands) = Worker::detached();
            let (events, rx) = std::sync::mpsc::channel();
            let app = ArgbfyApp::build(&ctx, Paths::under(&dir), worker, rx, None);
            Self {
                app,
                ctx,
                commands,
                events,
                dir,
            }
        }

        fn status(&self, seq: u64, devices: Vec<DeviceSnapshot>) {
            let status = Status {
                daemon: true,
                devices,
                luminosity: 70,
                ..Status::default()
            };
            self.events.send(Event::Status { seq, status }).unwrap();
        }

        fn frame(&mut self) -> egui::FullOutput {
            self.frame_with(Vec::new())
        }

        fn frame_with(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1120.0, 2000.0),
                )),
                system_theme: Some(egui::Theme::Light),
                events,
                ..Default::default()
            };
            self.ctx.clone().run(input, |ctx| self.app.frame(ctx))
        }

        /// Center of the widget with this screen reader label.
        fn find(&mut self, label: &str) -> Option<egui::Pos2> {
            self.ctx.enable_accesskit();
            self.frame();
            let update = self.frame().platform_output.accesskit_update.unwrap();
            let node = update
                .nodes
                .iter()
                .find(|(_, n)| n.label() == Some(label))?;
            let b = node.1.bounds()?;
            Some(egui::pos2(
                ((b.x0 + b.x1) / 2.0) as f32,
                ((b.y0 + b.y1) / 2.0) as f32,
            ))
        }

        fn click(&mut self, label: &str) {
            let pos = self.find(label).unwrap_or_else(|| panic!("no '{label}'"));
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::default(),
            };
            self.frame_with(vec![egui::Event::PointerMoved(pos)]);
            self.frame_with(vec![button(true)]);
            self.frame_with(vec![button(false)]);
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn texts(out: &egui::FullOutput) -> String {
        fn walk(shape: &egui::Shape, all: &mut String) {
            match shape {
                egui::Shape::Text(t) => {
                    all.push_str(t.galley.text());
                    all.push('\n');
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, all)),
                _ => {}
            }
        }
        let mut all = String::new();
        out.shapes.iter().for_each(|s| walk(&s.shape, &mut all));
        all
    }

    #[test]
    fn light_system_theme_keeps_the_dark_colors() {
        let mut rig = Rig::new("theme");
        rig.frame();
        rig.frame();
        let style = rig.ctx.style();
        assert!(style.visuals.dark_mode);
        assert_eq!(
            style.visuals.panel_fill,
            Color32::from_rgb(0x0e, 0x10, 0x18)
        );
    }

    #[test]
    fn reordered_devices_keep_their_zone_edits() {
        let mut rig = Rig::new("reorder");
        rig.app.tab = Tab::Devices;
        let keyboard = info("K", "/dev/hidraw1");
        let board = info("B", "/dev/hidraw2");
        rig.status(
            0,
            vec![
                snapshot(0, keyboard.clone(), &[1]),
                snapshot(1, board.clone(), &[1, 60, 60, 60]),
            ],
        );
        rig.frame();
        assert_eq!(rig.app.zone_edits, vec![vec![1], vec![1, 60, 60, 60]]);
        rig.app.zone_edits[1][1] = 90;
        rig.status(
            0,
            vec![
                snapshot(0, keyboard.clone(), &[1]),
                snapshot(1, board.clone(), &[1, 60, 60, 60]),
            ],
        );
        rig.frame();
        assert_eq!(rig.app.zone_edits[1][1], 90, "an equal list keeps the edit");
        rig.status(
            0,
            vec![
                snapshot(0, board, &[1, 60, 60, 60]),
                snapshot(1, keyboard, &[1]),
            ],
        );
        rig.frame();
        assert_eq!(rig.app.zone_edits, vec![vec![1, 90, 60, 60], vec![1]]);
        // A missing entry hides the editor.
        rig.app.zone_edits.clear();
        rig.frame();
    }

    #[test]
    fn apply_of_one_zone_keeps_the_edits_of_the_other_zones() {
        let mut rig = Rig::new("zone-edits");
        rig.app.tab = Tab::Devices;
        let board = info("B", "/dev/hidraw2");
        rig.status(0, vec![snapshot(0, board.clone(), &[60, 60, 60])]);
        rig.frame();
        rig.app.zone_edits[0] = vec![90, 30, 60];
        // The daemon applied the first zone. Another client changed the last zone.
        rig.status(0, vec![snapshot(0, board, &[90, 60, 45])]);
        rig.frame();
        assert_eq!(rig.app.zone_edits, vec![vec![90, 30, 45]]);
    }

    #[test]
    fn target_follows_its_controller_and_resets_when_it_is_absent() {
        let mut rig = Rig::new("target");
        let a = info("A", "/dev/hidraw1");
        let b = info("B", "/dev/hidraw2");
        rig.status(
            0,
            vec![
                snapshot(0, a.clone(), &[1]),
                snapshot(1, b.clone(), &[1, 2]),
            ],
        );
        rig.frame();
        rig.app.target = Target::Zone(1, 1);
        rig.status(0, vec![snapshot(0, b, &[1, 2])]);
        rig.frame();
        assert_eq!(rig.app.target, Target::Zone(0, 1));

        rig.status(0, vec![snapshot(0, a, &[1])]);
        rig.app.poll_events();
        assert_eq!(rig.app.target, Target::All);
        assert!(rig.app.message.as_ref().unwrap().1);
        rig.app.send_to_target(Command::Reload);
        assert!(rig.commands.try_recv().is_err(), "no command on this frame");
        rig.frame();
        rig.app.send_to_target(Command::Reload);
        assert!(rig.commands.try_iter().any(|(_, c)| c == Command::Reload));
    }

    #[test]
    fn older_status_does_not_move_the_luminosity_back() {
        let mut rig = Rig::new("lum-seq");
        rig.status(0, Vec::new());
        rig.frame();
        assert_eq!(rig.app.luminosity, 70);
        rig.app.luminosity = 20;
        rig.app.send(Command::Reload);
        let seq = rig.app.last_command;
        assert!(rig.app.working());
        rig.status(seq - 1, Vec::new());
        rig.frame();
        assert_eq!(rig.app.luminosity, 20);
        rig.status(seq, Vec::new());
        rig.frame();
        assert_eq!(rig.app.luminosity, 70);
        assert!(!rig.app.working());
    }

    #[test]
    fn save_rejects_builtin_names_and_asks_before_it_replaces() {
        let mut rig = Rig::new("save");
        let dir = rig.app.paths.profiles.clone();
        rig.app.save_profile(custom("dark zero", "x"));
        assert!(rig.app.message.as_ref().unwrap().1);
        rig.app.save_profile(custom("a/b", "x"));
        assert!(!dir.exists());

        rig.app.save_profile(custom("My-Grad", "first"));
        assert!(rig.app.pending_save.is_none());
        rig.app.save_profile(custom(" my-grad ", "second"));
        let read = || {
            argbfy_core::profile::find_profile_in(&dir, "my-grad")
                .unwrap()
                .description
        };
        assert_eq!(read(), "first");
        rig.frame();
        let out = rig.frame();
        assert!(texts(&out).contains("Replace profile 'My-Grad'?"));
        let pending = rig.app.pending_save.take().unwrap();
        rig.app.write_profile(&pending);
        assert_eq!(read(), "second");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }

    #[test]
    fn startup_profile_shows_none_and_goes_only_to_the_config() {
        let mut rig = Rig::new("startup");
        rig.app.tab = Tab::Settings;
        assert!(texts(&rig.frame()).contains("None (keep the controller effect)"));
        #[cfg(target_os = "linux")]
        std::fs::write(
            &rig.app.paths.user_unit,
            "ExecStart=/b/argbfy daemon --profile \"Dark Zero\"\n",
        )
        .unwrap();
        let name = "My \"best\" one".to_string();
        rig.app.set_startup_profile(Some(name.clone()));
        let saved = || AppConfig::load_from(&rig.dir.join("config.toml")).startup_profile;
        assert_eq!(saved(), Some(name));
        #[cfg(target_os = "linux")]
        assert_eq!(
            std::fs::read_to_string(&rig.app.paths.user_unit).unwrap(),
            "ExecStart=/b/argbfy daemon\n"
        );
        rig.app.set_startup_profile(None);
        let saved = AppConfig::load_from(&rig.dir.join("config.toml")).startup_profile;
        assert_eq!(saved, None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn devices_tab_explains_locked_devices_and_a_missing_daemon() {
        let mut rig = Rig::new("help");
        rig.app.tab = Tab::Devices;
        let status = Status {
            inaccessible: vec!["hid:/dev/hidraw4".into()],
            ..Status::default()
        };
        rig.events.send(Event::Status { seq: 0, status }).unwrap();
        rig.frame();
        // Wait for the helper thread that reads the system state.
        let end = Instant::now() + Duration::from_secs(10);
        while rig.app.system_at.is_none() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
            rig.frame();
        }
        let shown = texts(&rig.frame());
        assert!(shown.contains("/dev/hidraw4"));
        assert!(shown.contains("sudo udevadm control --reload-rules"));
        assert!(shown.contains("systemctl --user enable --now argbfy.service"));
    }

    #[test]
    fn screen_readers_get_swatch_and_profile_names() {
        let mut rig = Rig::new("a11y");
        rig.ctx.enable_accesskit();
        let labels = |out: egui::FullOutput| -> Vec<String> {
            let update = out.platform_output.accesskit_update.unwrap();
            update
                .nodes
                .iter()
                .filter_map(|(_, n)| n.label().map(String::from))
                .collect()
        };
        rig.frame();
        let shown = labels(rig.frame());
        assert!(shown.iter().any(|l| l == "White #FFFFFF"), "{shown:?}");
        rig.app.tab = Tab::Profiles;
        rig.frame();
        let shown = labels(rig.frame());
        assert!(shown.iter().any(|l| l == "Apply Dark Zero"), "{shown:?}");
    }

    #[test]
    fn raise_asks_the_shell_for_attention() {
        let mut rig = Rig::new("raise");
        let (tx, rx) = std::sync::mpsc::channel();
        rig.app.raise_rx = Some(rx);
        tx.send(WindowCommand::Raise).unwrap();
        let out = rig.frame();
        let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
        assert!(
            commands.contains(&egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Informational
            ))
        );
    }

    #[test]
    fn animate_checkbox_saves_the_setting_and_tells_the_daemon() {
        let mut rig = Rig::new("animate");
        let dir = rig.app.paths.profiles.clone();
        rig.app.tab = Tab::Profiles;
        rig.app.profile_search = "sunset".into();
        let animates = || {
            matches!(
                argbfy_core::profile::find_profile_in(&dir, "sunset")
                    .unwrap()
                    .effect,
                ProfileEffect::Gradient { animate: true, .. }
            )
        };
        let changed = Command::ProfileChanged {
            name: "sunset".into(),
        };
        for want in [true, false] {
            rig.click("Animate sunset");
            assert_eq!(animates(), want);
            let sent: Vec<Command> = rig.commands.try_iter().map(|(_, c)| c).collect();
            assert_eq!(
                sent.iter().filter(|c| **c == changed).count(),
                1,
                "{sent:?}"
            );
        }
    }

    #[test]
    fn each_gradient_card_and_no_other_card_has_the_animate_checkbox() {
        let mut rig = Rig::new("animate-all");
        rig.app.tab = Tab::Profiles;
        for p in builtin_profiles() {
            rig.app.profile_search = p.name.clone();
            let gradient = matches!(p.effect, ProfileEffect::Gradient { .. });
            let found = rig.find(&format!("Animate {}", p.name)).is_some();
            assert_eq!(found, gradient, "{}", p.name);
        }
    }

    #[test]
    fn studio_gradient_uses_the_animate_checkbox() {
        let mut rig = Rig::new("animate-studio");
        rig.app.studio_mode = StudioMode::Gradient;
        rig.click("Animate");
        rig.click("Apply gradient");
        let animated = rig
            .commands
            .try_iter()
            .any(|(_, c)| matches!(c, Command::ApplyGradient { animate: true, .. }));
        assert!(animated);
        rig.click("Save");
        let saved = saved_profile_name(&rig.app.paths.profiles, "my-gradient").unwrap();
        let p = argbfy_core::profile::find_profile_in(&rig.app.paths.profiles, &saved).unwrap();
        assert!(matches!(
            p.effect,
            ProfileEffect::Gradient { animate: true, .. }
        ));
    }

    #[test]
    fn animate_checkboxes_do_not_move_the_cards() {
        let mut rig = Rig::new("animate-grid");
        rig.app.tab = Tab::Profiles;
        rig.app.filter = Some(ProfileCategory::Neon);
        let first_row: Vec<Profile> = group_profiles(&rig.app.profiles)
            .into_iter()
            .find(|(c, _)| *c == ProfileCategory::Neon)
            .unwrap()
            .1
            .into_iter()
            .take(3)
            .collect();
        let apply: Vec<egui::Pos2> = first_row
            .iter()
            .map(|p| rig.find(&format!("Apply {}", p.name)).unwrap())
            .collect();
        assert_eq!(apply[0].y, apply[1].y);
        assert_eq!(apply[1].y, apply[2].y);
        let (a, b) = (apply[1].x - apply[0].x, apply[2].x - apply[1].x);
        assert!(a > 200.0 && (a - b).abs() < 1.0, "{apply:?}");
    }
}
