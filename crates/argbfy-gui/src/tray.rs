//! Ubuntu GNOME top-bar status icon (StatusNotifierItem via ksni).

use crate::backend::{Backend, Target};
use crate::icons::tray_pixmaps;
use crate::instance;
use argbfy_core::config::AppConfig;
use argbfy_core::profile::{list_profiles, Profile};
use ksni::menu::{CheckmarkItem, StandardItem, SubMenu};
use ksni::{MenuItem, Tray};

const LUMINOSITY_STEPS: &[(u8, &str)] = &[
    (100, "100%"),
    (75, "75%"),
    (50, "50%"),
    (25, "25%"),
    (10, "10%"),
    (0, "0% (Off)"),
];

pub struct ArgbfyTray {
    backend: Backend,
    profiles: Vec<Profile>,
    active_profile: Option<String>,
    luminosity: u8,
    daemon: bool,
    devices: usize,
}

impl ArgbfyTray {
    pub fn new() -> Self {
        let mut tray = Self {
            backend: Backend::new(),
            profiles: Vec::new(),
            active_profile: None,
            luminosity: 100,
            daemon: false,
            devices: 0,
        };
        tray.refresh();
        tray
    }

    fn refresh(&mut self) {
        let st = self.backend.status();
        self.daemon = st.daemon;
        self.devices = st.devices.len();
        self.active_profile = st.active_profile;
        self.luminosity = st.luminosity;
        self.profiles = ordered_profiles();
    }

    fn apply(&mut self, name: &str) {
        let curve = AppConfig::load().luminosity_curve;
        let lum = self.luminosity;
        if let Err(e) = self
            .backend
            .apply_profile(name, Some(lum), curve, Target::All)
        {
            eprintln!("argbfy-gui: {e}");
        }
        self.active_profile = Some(name.to_string());
    }

    fn set_luminosity(&mut self, lum: u8) {
        let curve = AppConfig::load().luminosity_curve;
        if let Err(e) = self.backend.set_luminosity(lum, curve) {
            eprintln!("argbfy-gui: {e}");
        }
        self.luminosity = lum;
    }
}

/// Profiles ordered with Dark Zero and motherboard-default first.
pub fn ordered_profiles() -> Vec<Profile> {
    let mut all = list_profiles();
    all.sort_by_key(|p| match p.name.as_str() {
        "Dark Zero" => (0, String::new()),
        "motherboard-default" => (1, String::new()),
        _ => (2, p.name.to_lowercase()),
    });
    all
}

impl Tray for ArgbfyTray {
    fn id(&self) -> String {
        "argbfy".into()
    }

    fn title(&self) -> String {
        "ARGBfy".into()
    }

    fn icon_name(&self) -> String {
        "argbfy-symbolic".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        tray_pixmaps()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            icon_name: "argbfy-symbolic".into(),
            icon_pixmap: Vec::new(),
            title: "ARGBfy".into(),
            description: format!(
                "{} | {}%",
                self.active_profile.as_deref().unwrap_or("No profile"),
                self.luminosity
            ),
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        instance::open_or_focus_window();
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let header = format!(
            "{}  |  {}%  |  {} controller{}",
            self.active_profile.as_deref().unwrap_or("No profile"),
            self.luminosity,
            self.devices,
            if self.devices == 1 { "" } else { "s" }
        );

        let mut profile_items: Vec<MenuItem<Self>> = Vec::new();
        for p in &self.profiles {
            let name = p.name.clone();
            let checked = self
                .active_profile
                .as_deref()
                .is_some_and(|a| a.eq_ignore_ascii_case(&name));
            profile_items.push(
                CheckmarkItem {
                    label: name.replace('_', "__"),
                    checked,
                    activate: Box::new(move |this: &mut Self| this.apply(&name)),
                    ..Default::default()
                }
                .into(),
            );
        }

        let lum_items: Vec<MenuItem<Self>> = LUMINOSITY_STEPS
            .iter()
            .map(|&(value, label)| {
                CheckmarkItem {
                    label: label.into(),
                    checked: self.luminosity == value,
                    activate: Box::new(move |this: &mut Self| this.set_luminosity(value)),
                    ..Default::default()
                }
                .into()
            })
            .collect();

        vec![
            StandardItem {
                label: "Open ARGBfy".into(),
                icon_name: "argbfy".into(),
                activate: Box::new(|_: &mut Self| instance::open_or_focus_window()),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: header,
                enabled: false,
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: "Quick Profiles".into(),
                submenu: profile_items,
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: format!("Luminosity ({}%)", self.luminosity),
                submenu: lum_items,
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Lights Off (Dark Zero)".into(),
                activate: Box::new(|this: &mut Self| {
                    let curve = AppConfig::load().luminosity_curve;
                    if let Err(e) =
                        this.backend
                            .apply_profile("Dark Zero", None, curve, Target::All)
                    {
                        eprintln!("argbfy-gui: {e}");
                    }
                    this.active_profile = Some("Dark Zero".into());
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Reload Controllers".into(),
                icon_name: "view-refresh".into(),
                activate: Box::new(|this: &mut Self| {
                    if let Err(e) = this.backend.reload() {
                        eprintln!("argbfy-gui: {e}");
                    }
                    this.refresh();
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|_: &mut Self| {
                    instance::cleanup_tray_socket();
                    std::process::exit(0);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Run the lightweight tray loop (no GPU/window resources).
pub fn run_tray() -> Result<(), String> {
    use ksni::blocking::TrayMethods;
    let Some(listener) = instance::claim_tray() else {
        return Ok(());
    };
    instance::serve_tray(listener);
    let tray = ArgbfyTray::new();
    let handle = tray
        .assume_sni_available(true)
        .spawn()
        .map_err(|e| format!("failed to register status icon: {e}"))?;

    // Periodically refresh state so checkmarks follow changes made by the GUI or CLI.
    loop {
        std::thread::sleep(std::time::Duration::from_secs(2));
        if handle.is_closed() {
            break;
        }
        handle.update(|t: &mut ArgbfyTray| t.refresh());
    }
    instance::cleanup_tray_socket();
    Ok(())
}
