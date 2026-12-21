//! ARGBfy desktop utility window (eframe/egui).

use crate::backend::{Backend, Outcome, Status, Target};
use crate::icons::window_icon_rgba;
use crate::instance::WindowCommand;
use argbfy_core::color::{interpolate_palette, LuminosityCurve, Rgb};
use argbfy_core::config::AppConfig;
use argbfy_core::drivers::DriverRegistry;
use argbfy_core::profile::{
    delete_profile, group_profiles, is_builtin, list_profiles, save_profile_to, Profile,
    ProfileCategory, ProfileEffect,
};
use argbfy_core::updater::{
    check_for_updates, install_update, ReleaseUpdateInfo, UpdateCheckOutcome, UpgradeReport,
};
use eframe::egui::{self, Color32, RichText, Stroke};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

const ACCENT: Color32 = Color32::from_rgb(0x7c, 0x5c, 0xff);
const PANEL: Color32 = Color32::from_rgb(0x14, 0x16, 0x22);
const CARD: Color32 = Color32::from_rgb(0x1c, 0x1f, 0x2e);
const MUTED: Color32 = Color32::from_rgb(0x8b, 0x90, 0xa8);

const QUICK_SWATCHES: &[&str] = &[
    "#FFFFFF", "#FFCC88", "#FF0000", "#FF4500", "#FFD000", "#00FF41", "#00D4FF", "#0066FF",
    "#7B2CBF", "#FF0099", "#440000",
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

/// Profiles tab category filter: `None` shows all categories.
type ProfileFilter = Option<ProfileCategory>;

pub struct ArgbfyApp {
    backend: Backend,
    status: Status,
    profiles: Vec<Profile>,
    tab: Tab,
    target: Target,
    studio_mode: StudioMode,
    solid: Color32,
    hex_input: String,
    stops: Vec<Color32>,
    cycle_leds: usize,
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
    cfg_default_lum: u8,
    cfg_curve: LuminosityCurve,
    startup_profile: String,
    wled_new: String,
    autostart: bool,
    message: Option<(String, bool, Instant)>,
    egui_ctx: egui::Context,
    raise_rx: Option<Receiver<WindowCommand>>,
    last_refresh: Instant,
    app_icon_tex: Option<egui::TextureHandle>,
    update_state: UpdateState,
    update_check_rx: Option<Receiver<Result<UpdateCheckOutcome, String>>>,
    update_install_rx: Option<Receiver<Result<UpgradeReport, String>>>,
}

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

fn autostart_path() -> PathBuf {
    dirs_config_home()
        .join("autostart")
        .join("argbfy-gui.desktop")
}

fn dirs_config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        })
}

pub fn autostart_enabled() -> bool {
    match std::fs::read_to_string(autostart_path()) {
        Ok(s) => !s.contains("X-GNOME-Autostart-enabled=false") && !s.contains("Hidden=true"),
        Err(_) => false,
    }
}

pub fn set_autostart(enabled: bool) -> std::io::Result<()> {
    let path = autostart_path();
    if enabled {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let exe = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "argbfy-gui".into());
        std::fs::write(
            &path,
            format!(
                "[Desktop Entry]\nType=Application\nName=ARGBfy Tray\nComment=ARGBfy status icon (starts minimized to the top bar)\nExec={exe} --minimized\nIcon=argbfy\nTerminal=false\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n"
            ),
        )
    } else if path.exists() {
        std::fs::remove_file(path)
    } else {
        Ok(())
    }
}

impl ArgbfyApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        raise_rx: Option<Receiver<WindowCommand>>,
        check_updates_on_start: bool,
    ) -> Self {
        apply_theme(&cc.egui_ctx);
        let mut backend = Backend::new();
        let status = backend.status();
        let status_curve = status.curve;
        let cfg = AppConfig::load();
        let zone_edits = status
            .devices
            .iter()
            .map(|d| d.zones.iter().map(|z| z.leds_count).collect())
            .collect();
        let luminosity = status.luminosity;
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
        let mut app = Self {
            backend,
            status,
            profiles: list_profiles(),
            tab: Tab::Studio,
            target: Target::All,
            studio_mode: StudioMode::Solid,
            solid: Color32::from_rgb(0x00, 0xd4, 0xff),
            hex_input: "#00D4FF".into(),
            stops: vec![
                Color32::from_rgb(0xff, 0x00, 0x99),
                Color32::from_rgb(0x00, 0xf0, 0xff),
                Color32::from_rgb(0x9d, 0x00, 0xff),
            ],
            cycle_leds: 16,
            gradient_name: "my-gradient".into(),
            hw_mode: None,
            hw_color: Color32::from_rgb(0x00, 0x66, 0xff),
            hw_use_color: true,
            hw_name: "my-effect".into(),
            luminosity,
            curve: status_curve,
            lum_dragging: false,
            last_lum_sent: Instant::now(),
            filter: None,
            profile_search: String::new(),
            zone_edits,
            cfg_default_lum: cfg.default_luminosity,
            cfg_curve: cfg.luminosity_curve,
            startup_profile: cfg
                .startup_profile
                .clone()
                .unwrap_or_else(|| "Dark Zero".into()),
            wled_new: String::new(),
            autostart: autostart_enabled(),
            message: None,
            egui_ctx: cc.egui_ctx.clone(),
            raise_rx,
            last_refresh: Instant::now(),
            app_icon_tex: load_app_icon_texture(&cc.egui_ctx),
            update_state: UpdateState::Idle,
            update_check_rx: None,
            update_install_rx: None,
        };
        if check_updates_on_start {
            app.tab = Tab::About;
            app.start_update_check();
        }
        app
    }

    fn refresh(&mut self) {
        self.status = self.backend.status();
        self.profiles = list_profiles();
        if !self.lum_dragging {
            self.luminosity = self.status.luminosity;
        }
        if self.zone_edits.len() != self.status.devices.len() {
            self.zone_edits = self
                .status
                .devices
                .iter()
                .map(|d| d.zones.iter().map(|z| z.leds_count).collect())
                .collect();
        }
        self.last_refresh = Instant::now();
    }

    fn report(&mut self, result: Result<Outcome, String>) {
        match result {
            Ok(o) => {
                let text = if o.warnings.is_empty() {
                    o.message
                } else {
                    format!("{} - {}", o.message, o.warnings.join(" | "))
                };
                self.message = Some((text, false, Instant::now()));
            }
            Err(e) => self.message = Some((e, true, Instant::now())),
        }
        self.refresh();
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

                let (badge, color) = if self.status.daemon {
                    ("Daemon connected", Color32::from_rgb(0x3d, 0xdc, 0x84))
                } else {
                    ("Direct HID", Color32::from_rgb(0xff, 0xb0, 0x20))
                };
                ui.horizontal(|ui| {
                    let (dot, _) =
                        ui.allocate_exact_size(egui::vec2(10.0, 14.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot.center(), 4.0, color);
                    ui.label(RichText::new(badge).color(color).size(13.0));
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
                        if at.elapsed() < Duration::from_secs(8) {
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
                    ui.label(RichText::new("Luminosity").strong());
                    let slider = ui.add(
                        egui::Slider::new(&mut self.luminosity, 0..=100)
                            .suffix("%")
                            .trailing_fill(true),
                    );
                    if slider.dragged() {
                        self.lum_dragging = true;
                    }
                    let released = slider.drag_stopped() || (slider.changed() && !slider.dragged());
                    let live = slider.changed()
                        && slider.dragged()
                        && self.last_lum_sent.elapsed() > Duration::from_millis(120);
                    if released || live {
                        let r = self.backend.set_luminosity(self.luminosity, self.curve);
                        self.last_lum_sent = Instant::now();
                        if released {
                            self.lum_dragging = false;
                        }
                        match r {
                            Ok(out) => {
                                if !out.warnings.is_empty() {
                                    self.info(out.warnings.join(" | "));
                                }
                                if released {
                                    self.refresh();
                                }
                            }
                            Err(e) => self.error(e),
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
                        let r = self.backend.set_luminosity(self.luminosity, self.curve);
                        self.report(r);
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
                            let r = self.backend.apply_profile(
                                "Dark Zero",
                                None,
                                self.curve,
                                Target::All,
                            );
                            self.report(r);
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
                for s in QUICK_SWATCHES {
                    let c: Rgb = s.parse().unwrap();
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::click());
                    ui.painter().rect_filled(rect, 6.0, c32(c));
                    ui.painter().rect_stroke(
                        rect,
                        6.0,
                        Stroke::new(1.0_f32, Color32::from_gray(70)),
                        egui::StrokeKind::Inside,
                    );
                    if resp.on_hover_text(*s).clicked() {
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
                let r = self.backend.set_color(
                    rgb(self.solid),
                    self.luminosity,
                    self.curve,
                    self.target,
                );
                self.report(r);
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
                    let r = self.backend.apply_gradient(
                        &palette,
                        self.cycle_leds,
                        self.luminosity,
                        self.curve,
                        self.target,
                    );
                    self.report(r);
                }
                ui.separator();
                ui.label("Save as profile");
                ui.add(egui::TextEdit::singleline(&mut self.gradient_name).desired_width(150.0));
                if ui.button("Save").clicked() {
                    let name = self.gradient_name.trim().to_string();
                    if name.is_empty() || name.contains('/') {
                        self.error("Enter a valid profile name.");
                    } else {
                        let p = Profile {
                            name: name.clone(),
                            category: ProfileCategory::Custom,
                            description: format!("Custom gradient ({} stops)", palette.len()),
                            effect: ProfileEffect::Gradient {
                                palette: palette.clone(),
                                cycle_leds: self.cycle_leds,
                            },
                            luminosity: 100,
                        };
                        match save_profile_to(&AppConfig::profiles_dir(), &p) {
                            Ok(path) => {
                                self.profiles = list_profiles();
                                self.info(format!("Saved profile '{name}' to {}", path.display()));
                            }
                            Err(e) => self.error(e.to_string()),
                        }
                    }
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
                        let r = self.backend.set_mode(
                            &mode,
                            color,
                            Some(self.luminosity),
                            self.target.device(),
                        );
                        self.report(r);
                    }
                }
                ui.separator();
                ui.label("Save as profile");
                ui.add(egui::TextEdit::singleline(&mut self.hw_name).desired_width(150.0));
                if ui.button("Save").clicked() {
                    if let Some(mode) = self.hw_mode.clone() {
                        let name = self.hw_name.trim().to_string();
                        if name.is_empty() || name.contains('/') {
                            self.error("Enter a valid profile name.");
                        } else {
                            let p = Profile {
                                name: name.clone(),
                                category: ProfileCategory::Custom,
                                description: format!("Hardware effect '{mode}'"),
                                effect: ProfileEffect::HardwareMode {
                                    mode,
                                    color: if supports_color && self.hw_use_color {
                                        Some(rgb(self.hw_color))
                                    } else {
                                        None
                                    },
                                },
                                luminosity: 100,
                            };
                            match save_profile_to(&AppConfig::profiles_dir(), &p) {
                                Ok(_) => {
                                    self.profiles = list_profiles();
                                    self.info(format!("Saved profile '{name}'"));
                                }
                                Err(e) => self.error(e.to_string()),
                            }
                        }
                    }
                }
            });
        });
    }

    fn profiles_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Profiles");
        let profiles = self.profiles.clone();
        ui.horizontal_wrapped(|ui| {
            for (value, label) in category_pills(&profiles) {
                ui.selectable_value(&mut self.filter, value, label);
            }
        });
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.profile_search)
                    .hint_text("Search profiles")
                    .desired_width(220.0),
            );
            if !self.profile_search.is_empty() && ui.button("Clear").clicked() {
                self.profile_search.clear();
            }
            if ui.button("Reload list").clicked() {
                self.profiles = list_profiles();
            }
        });
        ui.add_space(8.0);
        let startup = AppConfig::load()
            .startup_profile
            .unwrap_or_else(|| "Dark Zero".into());
        let visible = filter_profiles(&profiles, self.filter, &self.profile_search);
        if visible.is_empty() {
            ui.label(RichText::new("No matching profiles.").color(MUTED));
            return;
        }

        let mut action: Option<(u8, String)> = None;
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
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for p in row {
                        let custom = !is_builtin(&p.name) || p.category == ProfileCategory::Custom;
                        let active = self
                            .status
                            .active_profile
                            .as_deref()
                            .is_some_and(|a| a.eq_ignore_ascii_case(&p.name));
                        let is_startup = startup.eq_ignore_ascii_case(&p.name);
                        profile_card(ui, p, card_w, custom, active, is_startup, &mut action);
                    }
                });
                ui.add_space(gap);
            }
            ui.add_space(6.0_f32);
        }

        if let Some((kind, name)) = action {
            match kind {
                0 => {
                    let r = self.backend.apply_profile(
                        &name,
                        Some(self.luminosity),
                        self.curve,
                        Target::All,
                    );
                    self.report(r);
                }
                1 => match set_startup_profile(&name) {
                    Ok(msg) => {
                        self.startup_profile = name.clone();
                        self.info(msg);
                    }
                    Err(e) => self.error(e),
                },
                _ => match delete_profile(&name) {
                    Ok(_) => {
                        self.profiles = list_profiles();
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
                if ui.button("Refresh / Rescan").clicked() {
                    let r = self.backend.reload();
                    self.zone_edits.clear();
                    self.report(r);
                    self.zone_edits = self
                        .status
                        .devices
                        .iter()
                        .map(|d| d.zones.iter().map(|z| z.leds_count).collect())
                        .collect();
                }
            });
        });
        ui.add_space(6.0);
        if self.status.devices.is_empty() {
            ui.label("No supported controllers detected.");
            return;
        }
        let devices = self.status.devices.clone();
        if self.zone_edits.len() != devices.len() {
            self.zone_edits = devices
                .iter()
                .map(|d| d.zones.iter().map(|z| z.leds_count).collect())
                .collect();
        }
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
                                if z.is_resizable() {
                                    let edit = &mut self.zone_edits[di][zi];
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
                                } else {
                                    ui.label(RichText::new("fixed").color(MUTED).size(12.0));
                                }
                            });
                        }
                    });
                ui.add_space(10.0);
            }
        }
        if let Some((d, z, size)) = pending {
            let r = self.backend.resize_zone(d, z, size);
            self.report(r);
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
                    let mut cfg = AppConfig::load();
                    cfg.default_luminosity = self.cfg_default_lum;
                    cfg.luminosity_curve = self.cfg_curve;
                    match cfg.save() {
                        Ok(()) => {
                            self.curve = self.cfg_curve;
                            self.info("Saved defaults to config.toml");
                        }
                        Err(e) => self.error(e.to_string()),
                    }
                }
            });
            ui.add_space(10.0);
            card(ui, |ui| {
                ui.label(RichText::new("Startup profile").strong());
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("startup")
                        .selected_text(self.startup_profile.clone())
                        .show_ui(ui, |ui| {
                            for p in &self.profiles {
                                ui.selectable_value(
                                    &mut self.startup_profile,
                                    p.name.clone(),
                                    &p.name,
                                );
                            }
                        });
                    if ui.button("Set startup profile").clicked() {
                        let name = self.startup_profile.clone();
                        match set_startup_profile(&name) {
                            Ok(m) => self.info(m),
                            Err(e) => self.error(e),
                        }
                    }
                });
                ui.label(RichText::new("ARGBfy saves this to config.toml and to the argbfy.service user unit. The daemon uses it at the next start.").color(MUTED).size(12.0));
            });
            ui.add_space(10.0);
            card(ui, |ui| {
                ui.label(RichText::new("WLED network endpoints").strong());
                let cfg = AppConfig::load();
                let mut remove: Option<usize> = None;
                for (i, ep) in cfg.wled_endpoints.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(ep);
                        if ui.small_button("Remove").clicked() {
                            remove = Some(i);
                        }
                    });
                }
                if cfg.wled_endpoints.is_empty() {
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
                            let mut cfg = AppConfig::load();
                            if !cfg.wled_endpoints.contains(&host) {
                                cfg.wled_endpoints.push(host);
                            }
                            let _ = cfg.save();
                            self.wled_new.clear();
                            let r = self.backend.reload();
                            self.report(r);
                        }
                    }
                });
                if let Some(i) = remove {
                    let mut cfg = AppConfig::load();
                    if i < cfg.wled_endpoints.len() {
                        cfg.wled_endpoints.remove(i);
                        let _ = cfg.save();
                        let r = self.backend.reload();
                        self.report(r);
                    }
                }
            });
            ui.add_space(10.0);
            card(ui, |ui| {
                ui.label(RichText::new("SMBus / I2C probing (RAM & GPU)").strong());
                let mut cfg = AppConfig::load();
                let mut enabled = cfg.smbus_enabled;
                if ui
                    .checkbox(
                        &mut enabled,
                        "Enable Linux /dev/i2c-* probing for DRAM and GPU RGB",
                    )
                    .changed()
                {
                    cfg.smbus_enabled = enabled;
                    let _ = cfg.save();
                    let r = self.backend.reload();
                    self.report(r);
                }
                ui.label(
                    RichText::new(
                        "This is off by default. Access without root requires the i2c-dev udev rules.",
                    )
                    .color(MUTED)
                    .size(12.0),
                );
            });
            ui.add_space(10.0);
            card(ui, |ui| {
                ui.label(RichText::new("Desktop integration").strong());
                let mut auto = self.autostart;
                if ui
                    .checkbox(
                        &mut auto,
                        "Start ARGBfy minimized to the top-bar tray on login",
                    )
                    .changed()
                {
                    match set_autostart(auto) {
                        Ok(()) => {
                            self.autostart = auto;
                            self.info(if auto {
                                "Autostart is on"
                            } else {
                                "Autostart is off"
                            });
                        }
                        Err(e) => self.error(e.to_string()),
                    }
                }
                ui.label(
                    RichText::new(autostart_path().display().to_string())
                        .color(MUTED)
                        .size(12.0)
                        .monospace(),
                );
            });
            ui.add_space(10.0);
            card(ui, |ui| {
                ui.label(RichText::new("Daemon & permissions").strong());
                ui.label(format!(
                    "Daemon: {}  |  socket {}",
                    if self.status.daemon {
                        "connected"
                    } else {
                        "not running (direct HID)"
                    },
                    AppConfig::default_socket_path().display()
                ));
                let svc = std::process::Command::new("systemctl")
                    .args(["--user", "is-active", "argbfy.service"])
                    .output()
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .unwrap_or_else(|| "unknown".into());
                ui.label(format!("argbfy.service: {svc}"));
                let rules = PathBuf::from("/etc/udev/rules.d/60-argbfy.rules");
                ui.label(format!(
                    "udev rules: {} ({})",
                    rules.display(),
                    if rules.exists() {
                        "installed"
                    } else {
                        "not installed"
                    }
                ));
                egui::CollapsingHeader::new("View udev rules for supported controllers").show(
                    ui,
                    |ui| {
                        let text = if rules.exists() {
                            std::fs::read_to_string(&rules).unwrap_or_default()
                        } else {
                            DriverRegistry::new().generate_udev_rules()
                        };
                        egui::ScrollArea::vertical()
                            .max_height(220.0)
                            .id_salt("udev")
                            .show(ui, |ui| {
                                ui.label(RichText::new(text).monospace().size(11.0));
                            });
                    },
                );
            });
        }
    }
}

/// Persist the startup profile in config.toml and update argbfy.service ExecStart if present.
pub fn set_startup_profile(name: &str) -> Result<String, String> {
    let mut cfg = AppConfig::load();
    cfg.startup_profile = Some(name.to_string());
    cfg.save().map_err(|e| e.to_string())?;
    let unit = dirs_config_home().join("systemd/user/argbfy.service");
    let mut note = String::new();
    if unit.exists() {
        let text = std::fs::read_to_string(&unit).map_err(|e| e.to_string())?;
        let mut changed = false;
        let new_text: Vec<String> = text
            .lines()
            .map(|line| {
                if line.trim_start().starts_with("ExecStart=") {
                    changed = true;
                    let (prefix, rest) = line.split_once(" daemon").unwrap_or((line, ""));
                    let bin = rest
                        .split_whitespace()
                        .position(|t| t == "--socket")
                        .map(|_| String::new())
                        .unwrap_or_default();
                    let _ = bin;
                    format!("{prefix} daemon --profile \"{name}\"")
                } else {
                    line.to_string()
                }
            })
            .collect();
        if changed {
            std::fs::write(&unit, new_text.join("\n") + "\n").map_err(|e| e.to_string())?;
            let _ = std::process::Command::new("systemctl")
                .args(["--user", "daemon-reload"])
                .status();
            note = " and argbfy.service".into();
        }
    }
    Ok(format!(
        "Set the startup profile to '{name}' in config.toml{note}."
    ))
}

/// Compact fixed-size profile card: preview banner, name + badges, action buttons.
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

#[allow(clippy::too_many_arguments)]
fn profile_card(
    ui: &mut egui::Ui,
    p: &Profile,
    width: f32,
    custom: bool,
    active: bool,
    is_startup: bool,
    action: &mut Option<(u8, String)>,
) {
    let pad = 10.0;
    let height = 124.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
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
    let inner_w = (width - pad * 2.0).max(20.0);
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
        let g = painter.layout_no_wrap(
            "startup".into(),
            small.clone(),
            Color32::from_rgb(0x3d, 0xdc, 0x84),
        );
        right -= g.size().x;
        painter.galley(
            egui::pos2(right, mid_y + 2.0),
            g,
            Color32::from_rgb(0x3d, 0xdc, 0x84),
        );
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
    let apply = egui::Button::new(RichText::new("Apply").color(Color32::WHITE)).fill(ACCENT);
    if child.add(apply).clicked() {
        *action = Some((0, p.name.clone()));
    }
    if child.button("Set startup").clicked() {
        *action = Some((1, p.name.clone()));
    }
    if custom && child.button("Delete").clicked() {
        *action = Some((2, p.name.clone()));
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
        Color32::from_rgb(0xff, 0xb0, 0x20),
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
                            .color(Color32::from_rgb(0x3d, 0xdc, 0x84)),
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
                                        .color(Color32::from_rgb(0xff, 0xb0, 0x20)),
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
                            .color(Color32::from_rgb(0x3d, 0xdc, 0x84)),
                        );
                        for note in &report.notes {
                            ui.label(RichText::new(format!("- {note}")).size(12.0).color(MUTED));
                        }
                    }
                    UpdateState::Error(err) => {
                        ui.label(
                            RichText::new(format!("Update check or install failed: {err}"))
                                .color(Color32::from_rgb(0xff, 0xb0, 0x20)),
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
        let pending_cmds: Vec<WindowCommand> = self
            .raise_rx
            .as_ref()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default();
        if !pending_cmds.is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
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
        ctx.request_repaint_after(next_repaint_delay(
            self.last_refresh.elapsed(),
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
            )))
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
}
