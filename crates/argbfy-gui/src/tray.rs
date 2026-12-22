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
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const REFRESH_INTERVAL: Duration = Duration::from_secs(2);

const LUMINOSITY_STEPS: &[(u8, &str)] = &[
    (100, "100%"),
    (75, "75%"),
    (50, "50%"),
    (25, "25%"),
    (10, "10%"),
    (0, "0% (Off)"),
];

/// What the icon and its menu show.
#[derive(Debug, Clone, PartialEq)]
struct View {
    profiles: Vec<Profile>,
    active_profile: Option<String>,
    luminosity: u8,
    devices: usize,
    busy: bool,
}

impl View {
    fn new(status: Status, profiles: Vec<Profile>) -> Self {
        Self {
            profiles,
            active_profile: status.active_profile,
            luminosity: status.luminosity,
            devices: status.devices.len(),
            busy: status.busy,
        }
    }
}

/// Keeps the last view. Each update sends the menu to the desktop shell again,
/// so the tray updates only after a change.
#[derive(Default)]
struct Shown(Option<View>);

impl Shown {
    /// Returns true when the tray must show this view.
    fn replace(&mut self, view: &View) -> bool {
        let changed = self.0.as_ref() != Some(view);
        if changed {
            self.0 = Some(view.clone());
        }
        changed
    }

    /// The user used the menu, so show the next view in all cases.
    fn forget(&mut self) {
        self.0 = None;
    }
}

type SharedWorker = Arc<Mutex<Worker>>;

pub struct ArgbfyTray {
    /// Requests can block for seconds, so the menu never does them itself.
    worker: SharedWorker,
    view: View,
    /// Sequence number of the newest luminosity command.
    luminosity_seq: u64,
}

impl ArgbfyTray {
    fn new(worker: SharedWorker) -> Self {
        let status = Status {
            luminosity: AppConfig::load().default_luminosity.min(100),
            ..Status::default()
        };
        Self {
            worker,
            view: View::new(status, ordered_profiles()),
            luminosity_seq: 0,
        }
    }

    fn send(&self, command: Command) -> u64 {
        send(&self.worker, command)
    }

    fn show(&mut self, seq: u64, mut view: View) {
        // An older status must not undo a step that the user selected later.
        if seq < self.luminosity_seq {
            view.luminosity = self.view.luminosity;
        }
        self.view = view;
    }

    fn apply(&mut self, name: &str) {
        self.send(Command::ApplyProfile {
            name: name.to_string(),
            luminosity: Some(self.view.luminosity),
            curve: AppConfig::load().luminosity_curve,
            target: Target::All,
        });
    }

    fn lights_off(&mut self) {
        self.send(Command::ApplyProfile {
            name: "Dark Zero".into(),
            luminosity: None,
            curve: AppConfig::load().luminosity_curve,
            target: Target::All,
        });
    }

    fn set_luminosity(&mut self, luminosity: u8) {
        self.view.luminosity = luminosity;
        self.luminosity_seq = self.send(Command::SetLuminosity {
            luminosity,
            curve: AppConfig::load().luminosity_curve,
            live: false,
        });
    }
}

fn send(worker: &SharedWorker, command: Command) -> u64 {
    let mut worker = worker.lock().unwrap_or_else(|p| p.into_inner());
    worker.send(command)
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
                self.view.active_profile.as_deref().unwrap_or("No profile"),
                self.view.luminosity
            ),
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        instance::open_or_focus_window();
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let header = format!(
            "{}  |  {}%  |  {} controller{}{}",
            self.view.active_profile.as_deref().unwrap_or("No profile"),
            self.view.luminosity,
            self.view.devices,
            if self.view.devices == 1 { "" } else { "s" },
            if self.view.busy {
                "  |  daemon busy"
            } else {
                ""
            }
        );

        let mut profile_items: Vec<MenuItem<Self>> = Vec::new();
        for (cat_label, entries) in
            tray_profile_groups(&self.view.profiles, self.view.active_profile.as_deref())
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
                    checked: self.view.luminosity == value,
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
                label: format!("Luminosity ({}%)", self.view.luminosity),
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
                    this.send(Command::Reload);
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
    let worker = Worker::spawn(Backend::new, move |e| {
        let _ = tx.send(e);
    })
    .map_err(|e| format!("cannot start the backend thread: {e}"))?;
    let worker = Arc::new(Mutex::new(worker));
    send(&worker, Command::Refresh);
    let handle = ArgbfyTray::new(Arc::clone(&worker))
        .assume_sni_available(true)
        .spawn()
        .map_err(|e| format!("failed to register status icon: {e}"))?;

    // Refresh the state periodically so checkmarks follow changes made by the
    // GUI or CLI. Wait for each status before the next request.
    let mut next_refresh: Option<Instant> = None;
    let mut shown = Shown::default();
    while !handle.is_closed() {
        let wait = next_refresh.map_or(REFRESH_INTERVAL, |t| {
            t.saturating_duration_since(Instant::now())
        });
        match events.recv_timeout(wait) {
            Ok(Event::Status { seq, status }) => {
                let view = View::new(status, ordered_profiles());
                if shown.replace(&view) {
                    handle.update(|t: &mut ArgbfyTray| t.show(seq, view));
                }
                next_refresh = Some(Instant::now() + REFRESH_INTERVAL);
            }
            Ok(Event::Done { result, .. }) => {
                shown.forget();
                match result {
                    Ok(out) => {
                        for w in out.warnings {
                            eprintln!("argbfy-gui: {w}");
                        }
                    }
                    Err(e) => eprintln!("argbfy-gui: {e}"),
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                instance::cleanup_tray_socket();
                return Err("the backend thread stopped".into());
            }
        }
        if next_refresh.is_some_and(|t| Instant::now() >= t) {
            next_refresh = None;
            send(&worker, Command::Refresh);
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

    fn view(luminosity: u8) -> View {
        let status = Status {
            luminosity,
            ..Status::default()
        };
        View::new(status, builtin_profiles())
    }

    #[test]
    fn tray_updates_only_after_a_change_or_a_command() {
        let mut shown = Shown::default();
        assert!(shown.replace(&view(100)));
        assert!(!shown.replace(&view(100)), "nothing changed");
        assert!(shown.replace(&view(50)));
        let mut fewer = view(50);
        fewer.profiles.pop();
        assert!(shown.replace(&fewer), "the user deleted a profile");
        // A command that failed must move the check mark back.
        shown.forget();
        assert!(shown.replace(&fewer));
    }

    fn test_tray() -> (ArgbfyTray, Commands) {
        let (worker, commands) = Worker::detached();
        let tray = ArgbfyTray {
            worker: Arc::new(Mutex::new(worker)),
            view: view(100),
            luminosity_seq: 0,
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
        tray.show(seq - 1, view(100));
        assert_eq!(tray.view.luminosity, 25);
        tray.show(seq, view(100));
        assert_eq!(tray.view.luminosity, 100);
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
