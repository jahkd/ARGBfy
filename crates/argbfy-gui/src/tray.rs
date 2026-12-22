//! Ubuntu GNOME top-bar status icon (StatusNotifierItem via ksni).

use crate::backend::{Backend, Status, Target};
use crate::icons::tray_pixmaps;
use crate::instance;
use crate::worker::{Command, Event, Worker};
use argbfy_core::config::AppConfig;
use argbfy_core::profile::{group_profiles, list_profiles, Profile};
use ksni::menu::{CheckmarkItem, StandardItem, SubMenu};
use ksni::{MenuItem, Tray};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

const REFRESH_INTERVAL: Duration = Duration::from_secs(2);
const POLL_INTERVAL: Duration = Duration::from_millis(500);

const LUMINOSITY_STEPS: &[(u8, &str)] = &[
    (100, "100%"),
    (75, "75%"),
    (50, "50%"),
    (25, "25%"),
    (10, "10%"),
    (0, "0% (Off)"),
];

pub struct ArgbfyTray {
    /// Requests can block for seconds, so the menu never does them itself.
    worker: Worker,
    profiles: Vec<Profile>,
    active_profile: Option<String>,
    luminosity: u8,
    /// Sequence number of the newest luminosity command.
    luminosity_seq: u64,
    devices: usize,
    busy: bool,
}

impl ArgbfyTray {
    fn new(worker: Worker) -> Self {
        Self {
            worker,
            profiles: ordered_profiles(),
            active_profile: None,
            luminosity: AppConfig::load().default_luminosity.min(100),
            luminosity_seq: 0,
            devices: 0,
            busy: false,
        }
    }

    fn show_status(&mut self, seq: u64, st: Status) {
        self.busy = st.busy;
        self.devices = st.devices.len();
        self.active_profile = st.active_profile;
        // An older status must not undo a step that the user selected later.
        if seq >= self.luminosity_seq {
            self.luminosity = st.luminosity;
        }
        self.profiles = ordered_profiles();
    }

    fn apply(&mut self, name: &str) {
        self.worker.send(Command::ApplyProfile {
            name: name.to_string(),
            luminosity: Some(self.luminosity),
            curve: AppConfig::load().luminosity_curve,
            target: Target::All,
        });
    }

    fn lights_off(&mut self) {
        self.worker.send(Command::ApplyProfile {
            name: "Dark Zero".into(),
            luminosity: None,
            curve: AppConfig::load().luminosity_curve,
            target: Target::All,
        });
    }

    fn set_luminosity(&mut self, luminosity: u8) {
        self.luminosity = luminosity;
        self.luminosity_seq = self.worker.send(Command::SetLuminosity {
            luminosity,
            curve: AppConfig::load().luminosity_curve,
            live: false,
        });
    }
}

/// Profiles ordered by category, then by name.
pub fn ordered_profiles() -> Vec<Profile> {
    list_profiles()
}

/// Tray "Quick Profiles" layout: one submenu per non-empty category, in
/// display order, listing (profile name, is_active) entries sorted by name.
pub fn tray_profile_groups(
    profiles: &[Profile],
    active: Option<&str>,
) -> Vec<(String, Vec<(String, bool)>)> {
    group_profiles(profiles)
        .into_iter()
        .map(|(cat, items)| {
            let entries = items
                .into_iter()
                .map(|p| {
                    let checked = active.is_some_and(|a| a.eq_ignore_ascii_case(&p.name));
                    (p.name, checked)
                })
                .collect();
            (cat.label().to_string(), entries)
        })
        .collect()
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
            "{}  |  {}%  |  {} controller{}{}",
            self.active_profile.as_deref().unwrap_or("No profile"),
            self.luminosity,
            self.devices,
            if self.devices == 1 { "" } else { "s" },
            if self.busy { "  |  daemon busy" } else { "" }
        );

        let mut profile_items: Vec<MenuItem<Self>> = Vec::new();
        for (cat_label, entries) in
            tray_profile_groups(&self.profiles, self.active_profile.as_deref())
        {
            let mut group: Vec<MenuItem<Self>> = Vec::new();
            let mut group_active = false;
            for (name, checked) in entries {
                group_active |= checked;
                group.push(
                    CheckmarkItem {
                        label: name.replace('_', "__"),
                        checked,
                        activate: Box::new(move |this: &mut Self| this.apply(&name)),
                        ..Default::default()
                    }
                    .into(),
                );
            }
            let label = if group_active {
                format!("{cat_label}  *")
            } else {
                cat_label
            };
            profile_items.push(
                SubMenu {
                    label,
                    submenu: group,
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
                activate: Box::new(|this: &mut Self| this.lights_off()),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Reload Controllers".into(),
                icon_name: "view-refresh".into(),
                activate: Box::new(|this: &mut Self| {
                    this.worker.send(Command::Reload);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Check for Updates".into(),
                icon_name: "system-software-update".into(),
                activate: Box::new(|_: &mut Self| instance::open_check_updates()),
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
    let (tx, events) = std::sync::mpsc::channel();
    let mut worker = Worker::spawn(Backend::new, move |e| {
        let _ = tx.send(e);
    })
    .map_err(|e| format!("cannot start the backend thread: {e}"))?;
    worker.send(Command::Refresh);
    let handle = ArgbfyTray::new(worker)
        .assume_sni_available(true)
        .spawn()
        .map_err(|e| format!("failed to register status icon: {e}"))?;

    // Refresh the state periodically so checkmarks follow changes made by the
    // GUI or CLI. Wait for each status before the next request.
    let mut next_refresh = None;
    while !handle.is_closed() {
        match events.recv_timeout(POLL_INTERVAL) {
            Ok(Event::Status { seq, status }) => {
                handle.update(|t: &mut ArgbfyTray| t.show_status(seq, status));
                next_refresh = Some(Instant::now() + REFRESH_INTERVAL);
            }
            Ok(Event::Done { result, .. }) => match result {
                Ok(out) => {
                    for w in out.warnings {
                        eprintln!("argbfy-gui: {w}");
                    }
                }
                Err(e) => eprintln!("argbfy-gui: {e}"),
            },
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                instance::cleanup_tray_socket();
                return Err("the backend thread stopped".into());
            }
        }
        if next_refresh.is_some_and(|t| Instant::now() >= t) {
            next_refresh = None;
            handle.update(|t: &mut ArgbfyTray| {
                t.worker.send(Command::Refresh);
            });
        }
    }
    instance::cleanup_tray_socket();
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use argbfy_core::profile::builtin_profiles;

    type Commands = std::sync::mpsc::Receiver<(u64, Command)>;

    fn test_tray() -> (ArgbfyTray, Commands) {
        let (worker, commands) = Worker::detached();
        let tray = ArgbfyTray {
            worker,
            profiles: builtin_profiles(),
            active_profile: None,
            luminosity: 100,
            luminosity_seq: 0,
            devices: 0,
            busy: false,
        };
        (tray, commands)
    }

    #[test]
    fn tray_actions_queue_commands_and_ignore_an_older_luminosity() {
        let (mut tray, commands) = test_tray();
        tray.set_luminosity(25);
        let (seq, command) = commands.try_recv().unwrap();
        assert!(matches!(
            command,
            Command::SetLuminosity {
                luminosity: 25,
                live: false,
                ..
            }
        ));
        let old = Status {
            luminosity: 100,
            ..Status::default()
        };
        tray.show_status(seq - 1, old.clone());
        assert_eq!(tray.luminosity, 25);
        tray.show_status(seq, old);
        assert_eq!(tray.luminosity, 100);
    }

    #[test]
    fn tray_groups_one_submenu_per_category_in_display_order() {
        let all = builtin_profiles();
        let groups = tray_profile_groups(&all, None);
        let labels: Vec<&str> = groups.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "Essentials",
                "Solids & Accents",
                "Ambient & Workspace",
                "Neon & Synth",
                "Nature & Sky",
                "Hardware Effects",
            ]
        );
        let total: usize = groups.iter().map(|(_, e)| e.len()).sum();
        assert_eq!(total, all.len());
        assert!(groups.iter().all(|(_, e)| !e.is_empty()));
    }

    #[test]
    fn tray_groups_check_only_the_active_profile_case_insensitively() {
        let all = builtin_profiles();
        let groups = tray_profile_groups(&all, Some("TOKYO NIGHT"));
        let checked: Vec<&String> = groups
            .iter()
            .flat_map(|(_, e)| e.iter())
            .filter(|(_, c)| *c)
            .map(|(n, _)| n)
            .collect();
        assert_eq!(checked, vec!["Tokyo Night"]);
        let none = tray_profile_groups(&all, None);
        assert!(none.iter().flat_map(|(_, e)| e.iter()).all(|(_, c)| !c));
    }

    #[test]
    fn tray_groups_include_custom_profiles_last() {
        let mut all = builtin_profiles();
        let mut mine = all[0].clone();
        mine.name = "My Desk".into();
        mine.category = argbfy_core::profile::ProfileCategory::Custom;
        all.push(mine);
        let groups = tray_profile_groups(&all, None);
        let (label, entries) = groups.last().unwrap();
        assert_eq!(label, "Custom");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, "My Desk");
    }

    #[test]
    fn tray_menu_includes_check_for_updates_item() {
        let (tray, _commands) = test_tray();
        let items = tray.menu();
        let has_check_updates = items.iter().any(|item| match item {
            MenuItem::Standard(std_item) => std_item.label == "Check for Updates",
            _ => false,
        });
        assert!(has_check_updates, "expected Check for Updates in tray menu");
    }
}
