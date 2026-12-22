//! systemd user unit for 'argbfy systemd'.

use std::path::{Path, PathBuf};

/// Print the unit for the binary that runs now.
///
/// The unit has no `--profile` argument, so the daemon uses `startup_profile`
/// from config.toml.
pub fn current_unit() -> String {
    let exe = std::env::current_exe().ok();
    let env_path = |name| std::env::var_os(name).map(PathBuf::from);
    unit(&exec_start(
        exe.as_deref(),
        env_path("APPIMAGE").as_deref(),
        env_path("APPDIR").as_deref(),
    ))
}

/// Command line of the daemon.
///
/// An AppImage runs from a temporary mount, so its unit must start the AppImage
/// file. `--cli` tells the AppImage to start `argbfy` and not the GUI. ARGBfy
/// ignores the variables of a different AppImage, for example a terminal.
fn exec_start(exe: Option<&Path>, appimage: Option<&Path>, appdir: Option<&Path>) -> String {
    let inside = match (exe, appdir) {
        (Some(exe), Some(dir)) => exe.starts_with(dir),
        _ => true,
    };
    match (appimage, exe) {
        (Some(image), _) if inside && !image.as_os_str().is_empty() => {
            format!("{} --cli daemon", quote(image))
        }
        (_, Some(exe)) => format!("{} daemon", quote(exe)),
        // systemd replaces %h with the home folder.
        _ => "%h/.local/bin/argbfy daemon".to_string(),
    }
}

/// Quote a path for ExecStart. systemd uses '%' for its specifiers.
fn quote(path: &Path) -> String {
    let escaped = path
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    format!("\"{escaped}\"")
}

fn unit(exec_start: &str) -> String {
    format!(
        "[Unit]\n\
         Description=ARGBfy local RGB/ARGB controller daemon\n\
         After=graphical-session.target\n\
         StartLimitIntervalSec=0\n\n\
         [Service]\n\
         Type=simple\n\
         ExecStart={exec_start}\n\
         Restart=on-failure\n\
         RestartSec=2\n\n\
         [Install]\n\
         WantedBy=default.target\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_does_not_override_the_startup_profile() {
        let text = unit(&exec_start(
            Some(Path::new("/opt/my apps/argbfy")),
            None,
            None,
        ));
        assert!(text.contains("\nExecStart=\"/opt/my apps/argbfy\" daemon\n"));
        assert!(!text.contains("--profile"));
        assert!(text.contains("\nStartLimitIntervalSec=0\n\n[Service]"));
    }

    #[test]
    fn special_characters_in_the_path_are_escaped() {
        assert_eq!(
            exec_start(Some(Path::new("/a%b/\"c\\d/argbfy")), None, None),
            r#""/a%%b/\"c\\d/argbfy" daemon"#
        );
    }

    #[test]
    fn appimage_path_replaces_its_temporary_mount() {
        let mount = Path::new("/tmp/.mount_ARGBfy1");
        let exe = mount.join("usr/bin/argbfy");
        let image = Path::new("/home/u/ARGBfy.AppImage");
        assert_eq!(
            exec_start(Some(&exe), Some(image), Some(mount)),
            "\"/home/u/ARGBfy.AppImage\" --cli daemon"
        );
        // The variables come from a different AppImage.
        assert_eq!(
            exec_start(Some(Path::new("/usr/bin/argbfy")), Some(image), Some(mount)),
            "\"/usr/bin/argbfy\" daemon"
        );
    }
}
