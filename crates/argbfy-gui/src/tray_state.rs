//! What the tray icon shows. The Linux tray and the Windows tray use this code.

use crate::backend::Status;
use argbfy_core::profile::{group_profiles, list_profiles, Profile};
use std::time::Duration;

pub const REFRESH_INTERVAL: Duration = Duration::from_secs(2);

pub const LUMINOSITY_STEPS: &[(u8, &str)] = &[
    (100, "100%"),
    (75, "75%"),
    (50, "50%"),
    (25, "25%"),
    (10, "10%"),
    (0, "0% (Off)"),
];

/// What the icon and its menu show.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub profiles: Vec<Profile>,
    pub active_profile: Option<String>,
    pub luminosity: u8,
    pub devices: usize,
    pub busy: bool,
}

impl View {
    pub fn new(status: Status, profiles: Vec<Profile>) -> Self {
        Self {
            profiles,
            active_profile: status.active_profile,
            luminosity: status.luminosity,
            devices: status.devices.len(),
            busy: status.busy,
        }
    }

    /// First line of the menu.
    pub fn header(&self) -> String {
        format!(
            "{}  |  {}%  |  {} controller{}{}",
            self.active_profile.as_deref().unwrap_or("No profile"),
            self.luminosity,
            self.devices,
            if self.devices == 1 { "" } else { "s" },
            if self.busy { "  |  daemon busy" } else { "" }
        )
    }

    /// Text that the icon shows when the pointer is on it.
    pub fn summary(&self) -> String {
        format!(
            "{} | {}%",
            self.active_profile.as_deref().unwrap_or("No profile"),
            self.luminosity
        )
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
