//! Desktop integration: autostart, systemd user unit, udev rules and paths.

use argbfy_core::config::AppConfig;
use argbfy_core::updater::strip_deleted_suffix;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Commands that install the udev rules (see README, "Set Up on Linux").
#[cfg(target_os = "linux")]
pub const UDEV_COMMANDS: &str = "argbfy udev | sudo tee /etc/udev/rules.d/60-argbfy.rules >/dev/null\nsudo udevadm control --reload-rules\nsudo udevadm trigger";

#[cfg(target_os = "linux")]
const ENABLE_SERVICE: &str = "systemctl --user enable --now argbfy.service";

#[cfg(target_os = "linux")]
const INSTALL_SERVICE: &str = "mkdir -p ~/.config/systemd/user\nargbfy systemd > ~/.config/systemd/user/argbfy.service\nsystemctl --user daemon-reload";

/// Folders that udev reads, highest priority first.
#[cfg(target_os = "linux")]
const UDEV_DIRS: [&str; 4] = [
    "/etc/udev/rules.d",
    "/run/udev/rules.d",
    "/usr/lib/udev/rules.d",
    "/lib/udev/rules.d",
];

#[cfg(target_os = "linux")]
const UNIT_DIRS: [&str; 4] = [
    "/etc/systemd/user",
    "/usr/local/lib/systemd/user",
    "/usr/lib/systemd/user",
    "/lib/systemd/user",
];

/// Files that the window reads and writes. Tests use a temporary folder.
#[derive(Debug, Clone)]
pub struct Paths {
    pub config: PathBuf,
    pub profiles: PathBuf,
    /// Unit in the home folder of the user. A package installs a different one.
    #[cfg(target_os = "linux")]
    pub user_unit: PathBuf,
    #[cfg(target_os = "linux")]
    pub autostart: PathBuf,
    /// False in tests: do not run systemctl or reg.exe.
    pub live: bool,
}

impl Paths {
    pub fn user() -> Self {
        #[cfg(target_os = "linux")]
        let home = config_home();
        Self {
            config: AppConfig::config_path(),
            profiles: AppConfig::profiles_dir(),
            #[cfg(target_os = "linux")]
            user_unit: home.join("systemd/user/argbfy.service"),
            #[cfg(target_os = "linux")]
            autostart: home.join("autostart/argbfy-gui.desktop"),
            live: true,
        }
    }

    #[cfg(test)]
    pub fn under(dir: &Path) -> Self {
        Self {
            config: dir.join("config.toml"),
            profiles: dir.join("profiles"),
            #[cfg(target_os = "linux")]
            user_unit: dir.join("argbfy.service"),
            #[cfg(target_os = "linux")]
            autostart: dir.join("autostart/argbfy-gui.desktop"),
            live: false,
        }
    }
}

#[cfg(target_os = "linux")]
fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        })
}

/// State of the computer that the Settings and Devices tabs show. A helper
/// thread reads it, because systemctl can block.
#[derive(Debug, Clone, Default)]
pub struct SystemInfo {
    pub config: AppConfig,
    pub autostart: bool,
    #[cfg(target_os = "linux")]
    pub linux: LinuxInfo,
}

#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Default)]
pub struct LinuxInfo {
    pub service: String,
    pub unit_installed: bool,
    /// First udev rules file that exists.
    pub rules: Option<PathBuf>,
    /// The file in /etc differs from the rules of this version.
    pub rules_outdated: bool,
    pub rules_text: String,
}

impl SystemInfo {
    pub fn read(paths: &Paths) -> Self {
        Self {
            config: AppConfig::load_from(&paths.config),
            autostart: autostart_enabled(paths),
            #[cfg(target_os = "linux")]
            linux: LinuxInfo::read(paths),
        }
    }
}

#[cfg(target_os = "linux")]
impl LinuxInfo {
    fn read(paths: &Paths) -> Self {
        let service = if paths.live {
            std::process::Command::new("systemctl")
                .args(["--user", "is-active", "argbfy.service"])
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty())
        } else {
            None
        };
        let generated = argbfy_core::drivers::DriverRegistry::new().generate_udev_rules();
        let rules = first_existing(&UDEV_DIRS.map(PathBuf::from), "60-argbfy.rules");
        let installed = rules.as_ref().and_then(|p| std::fs::read_to_string(p).ok());
        let rules_outdated = rules.as_ref().is_some_and(|p| p.starts_with("/etc"))
            && installed
                .as_ref()
                .is_some_and(|t| t.trim() != generated.trim());
        Self {
            service: service.unwrap_or_else(|| "unknown".into()),
            unit_installed: paths.user_unit.exists()
                || first_existing(&UNIT_DIRS.map(PathBuf::from), "argbfy.service").is_some(),
            rules,
            rules_outdated,
            rules_text: installed.unwrap_or(generated),
        }
    }

    /// Commands that start the daemon now and at each login.
    pub fn service_commands(&self) -> String {
        if self.unit_installed {
            ENABLE_SERVICE.to_string()
        } else {
            format!("{INSTALL_SERVICE}\n{ENABLE_SERVICE}")
        }
    }
}

#[cfg(target_os = "linux")]
fn first_existing(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    dirs.iter().map(|d| d.join(name)).find(|p| p.exists())
}

/// Path that starts this program again, also after an upgrade or from a new
/// login. An AppImage must start from the image, because its mount is temporary.
pub fn gui_exe_path() -> std::io::Result<PathBuf> {
    Ok(resolve_exe(
        &std::env::current_exe()?,
        std::env::var_os("APPIMAGE").as_deref(),
        std::env::var_os("APPDIR").as_deref(),
    ))
}

fn resolve_exe(exe: &Path, appimage: Option<&OsStr>, appdir: Option<&OsStr>) -> PathBuf {
    let set = |v: Option<&OsStr>| v.filter(|s| !s.is_empty()).map(PathBuf::from);
    if let Some(image) = set(appimage) {
        // A program that another AppImage started inherits its variables.
        let inside = set(appdir).is_none_or(|dir| {
            exe.starts_with(&dir)
                || std::fs::canonicalize(&dir).is_ok_and(|real| exe.starts_with(real))
        });
        if inside {
            return image;
        }
    }
    strip_deleted_suffix(exe)
}

/// Quote one Exec argument by the Desktop Entry Specification. The quoting rule
/// and the string escape rule both apply, so each backslash is written twice.
#[cfg(target_os = "linux")]
fn quote_exec_arg(arg: &str) -> String {
    let mut out = String::from("\"");
    for c in arg.chars() {
        match c {
            '\\' => out.push_str("\\\\\\\\"),
            '"' | '`' | '$' => {
                out.push_str("\\\\");
                out.push(c);
            }
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(target_os = "linux")]
fn autostart_entry(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=ARGBfy Tray\nComment=ARGBfy status icon (starts minimized to the top bar)\nExec={} --minimized\nIcon=argbfy\nTerminal=false\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n",
        quote_exec_arg(&exe.display().to_string())
    )
}

#[cfg(target_os = "linux")]
pub fn autostart_enabled(paths: &Paths) -> bool {
    match std::fs::read_to_string(&paths.autostart) {
        Ok(s) => !s.contains("X-GNOME-Autostart-enabled=false") && !s.contains("Hidden=true"),
        Err(_) => false,
    }
}

#[cfg(target_os = "linux")]
pub fn set_autostart(paths: &Paths, enabled: bool) -> std::io::Result<()> {
    let path = &paths.autostart;
    if enabled {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, autostart_entry(&gui_exe_path()?))
    } else if path.exists() {
        std::fs::remove_file(path)
    } else {
        Ok(())
    }
}

/// Windows startup entry. The installer writes the same value.
#[cfg(any(not(target_os = "linux"), test))]
mod run_key {
    use std::path::Path;

    pub const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE: &str = "ARGBfy";

    pub fn query_args() -> Vec<String> {
        ["query", KEY, "/v", VALUE].map(String::from).to_vec()
    }

    pub fn set_args(exe: &Path) -> Vec<String> {
        let data = format!("\"{}\" --minimized", exe.display());
        ["add", KEY, "/v", VALUE, "/t", "REG_SZ", "/d", &data, "/f"]
            .map(String::from)
            .to_vec()
    }

    pub fn delete_args() -> Vec<String> {
        ["delete", KEY, "/v", VALUE, "/f"]
            .map(String::from)
            .to_vec()
    }
}

/// Run reg.exe from the system folder without a console window.
#[cfg(not(target_os = "linux"))]
fn reg(args: &[String]) -> std::io::Result<bool> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut cmd = std::process::Command::new(PathBuf::from(root).join(r"System32\reg.exe"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    Ok(cmd.args(args).output()?.status.success())
}

#[cfg(not(target_os = "linux"))]
pub fn autostart_enabled(paths: &Paths) -> bool {
    paths.live && reg(&run_key::query_args()).unwrap_or(false)
}

#[cfg(not(target_os = "linux"))]
pub fn set_autostart(_paths: &Paths, enabled: bool) -> std::io::Result<()> {
    let ok = if enabled {
        reg(&run_key::set_args(&gui_exe_path()?))?
    } else {
        reg(&run_key::delete_args())? || !reg(&run_key::query_args())?
    };
    if ok {
        Ok(())
    } else {
        Err(std::io::Error::other(
            "Windows did not change the startup entry.",
        ))
    }
}

/// Remove `--profile` from ExecStart in the user unit, so that the daemon uses
/// `startup_profile` from config.toml. Returns true when the unit changed.
#[cfg(target_os = "linux")]
pub fn unpin_unit_profile(paths: &Paths) -> std::io::Result<bool> {
    if !paths.user_unit.exists() {
        return Ok(false);
    }
    let text = std::fs::read_to_string(&paths.user_unit)?;
    let new_text: String = text
        .split_inclusive('\n')
        .map(|line| {
            if line.trim_start().starts_with("ExecStart=") {
                strip_profile_args(line)
            } else {
                line.to_string()
            }
        })
        .collect();
    if new_text == text {
        return Ok(false);
    }
    std::fs::write(&paths.user_unit, new_text)?;
    if paths.live {
        std::thread::spawn(|| {
            let ok = std::process::Command::new("systemctl")
                .args(["--user", "daemon-reload"])
                .status()
                .is_ok_and(|s| s.success());
            if !ok {
                eprintln!("argbfy-gui: systemctl --user daemon-reload failed");
            }
        });
    }
    Ok(true)
}

/// Byte ranges of the arguments in a unit command line. Quotes stay in the
/// argument. An unbalanced quote continues to the end of the line.
#[cfg(target_os = "linux")]
fn arg_spans(line: &str) -> Vec<std::ops::Range<usize>> {
    let mut spans = Vec::new();
    let mut start = None;
    let mut quote = None;
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        if quote.is_none() && !escaped && c.is_whitespace() {
            if let Some(s) = start.take() {
                spans.push(s..i);
            }
            continue;
        }
        start.get_or_insert(i);
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && (c == '"' || c == '\'') {
            quote = Some(c);
        }
    }
    if let Some(s) = start {
        spans.push(s..line.trim_end().len());
    }
    spans
}

#[cfg(target_os = "linux")]
fn strip_profile_args(line: &str) -> String {
    let spans = arg_spans(line);
    let mut out = String::new();
    let mut copied = 0;
    let mut in_daemon = false;
    let mut i = 0;
    while i < spans.len() {
        let arg = &line[spans[i].clone()];
        let mut last = None;
        if arg == "daemon" {
            in_daemon = true;
        } else if in_daemon && (arg == "--profile" || arg == "-p") {
            let has_value = spans.get(i + 1).is_some_and(|s| &line[s.clone()] != "\\");
            last = Some(i + usize::from(has_value));
        } else if in_daemon
            && (arg.starts_with("--profile=") || (arg.starts_with("-p") && !arg.starts_with("--")))
        {
            last = Some(i);
        }
        if let Some(last) = last {
            out.push_str(line[copied..spans[i].start].trim_end());
            copied = spans[last].end;
            i = last;
        }
        i += 1;
    }
    out.push_str(&line[copied..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exe_path_uses_the_appimage_only_from_inside_its_mount() {
        let os = |s: &'static str| Some(OsStr::new(s));
        let exe = Path::new("/tmp/.mount_ab/usr/bin/argbfy-gui");
        let image = PathBuf::from("/home/u/My Apps/argbfy.AppImage");
        let set = os("/home/u/My Apps/argbfy.AppImage");
        assert_eq!(resolve_exe(exe, set, os("/tmp/.mount_ab")), image);
        assert_eq!(resolve_exe(exe, set, None), image);
        let installed = Path::new("/usr/bin/argbfy-gui");
        assert_eq!(resolve_exe(installed, set, os("/tmp/.mount_ab")), installed);
        assert_eq!(resolve_exe(installed, os(""), None), installed);
    }

    #[test]
    fn run_key_uses_the_installer_value() {
        assert_eq!(
            run_key::set_args(Path::new(r"C:\My Apps\argbfy-gui.exe")),
            [
                "add",
                run_key::KEY,
                "/v",
                "ARGBfy",
                "/t",
                "REG_SZ",
                "/d",
                r#""C:\My Apps\argbfy-gui.exe" --minimized"#,
                "/f"
            ]
        );
        assert_eq!(run_key::query_args()[..2], ["query", run_key::KEY]);
        assert_eq!(run_key::delete_args().last().unwrap(), "/f");
    }

    #[cfg(target_os = "linux")]
    mod linux {
        use super::super::*;
        use crate::backend::testing::temp_dir;

        #[test]
        fn exe_path_drops_the_deleted_suffix() {
            assert_eq!(
                resolve_exe(Path::new("/usr/bin/argbfy-gui (deleted)"), None, None),
                Path::new("/usr/bin/argbfy-gui")
            );
        }

        #[test]
        fn autostart_exec_is_quoted_and_escaped() {
            let exec = |p: &str| {
                autostart_entry(Path::new(p))
                    .lines()
                    .find_map(|l| l.strip_prefix("Exec=").map(String::from))
                    .unwrap()
            };
            assert_eq!(
                exec("/home/u/My Apps/argbfy-gui"),
                r#""/home/u/My Apps/argbfy-gui" --minimized"#
            );
            assert_eq!(exec("/a%b"), r#""/a%%b" --minimized"#);
            assert_eq!(exec("/a$b"), r#""/a\\$b" --minimized"#);
            assert_eq!(exec("/a\"b"), r#""/a\\"b" --minimized"#);
            assert_eq!(exec(r"/a\b"), r#""/a\\\\b" --minimized"#);
        }

        #[test]
        fn autostart_round_trip() {
            let dir = temp_dir("autostart");
            let paths = Paths::under(&dir);
            assert!(!autostart_enabled(&paths));
            set_autostart(&paths, true).unwrap();
            assert!(autostart_enabled(&paths));
            set_autostart(&paths, false).unwrap();
            assert!(!autostart_enabled(&paths));
            let _ = std::fs::remove_dir_all(dir);
        }

        #[test]
        fn udev_rules_use_the_first_folder_that_has_the_file() {
            let dir = temp_dir("udev");
            let dirs = [dir.join("etc"), dir.join("run"), dir.join("usr")];
            assert_eq!(first_existing(&dirs, "60-argbfy.rules"), None);
            for d in &dirs[1..] {
                std::fs::create_dir_all(d).unwrap();
                std::fs::write(d.join("60-argbfy.rules"), "x").unwrap();
            }
            assert_eq!(
                first_existing(&dirs, "60-argbfy.rules"),
                Some(dirs[1].join("60-argbfy.rules"))
            );
            let _ = std::fs::remove_dir_all(dir);
        }

        #[test]
        fn unit_loses_only_the_profile_argument() {
            let cases = [
                (
                    "ExecStart=\"/opt/My Apps/argbfy\" --socket /tmp/a.sock daemon --profile \"Dark Zero\" --verbose\n",
                    "ExecStart=\"/opt/My Apps/argbfy\" --socket /tmp/a.sock daemon --verbose\n",
                ),
                (
                    "ExecStart=/usr/bin/argbfy daemon --profile=\"Tokyo Night\"\n",
                    "ExecStart=/usr/bin/argbfy daemon\n",
                ),
                (
                    "ExecStart=/usr/bin/argbfy daemon -p nord\n",
                    "ExecStart=/usr/bin/argbfy daemon\n",
                ),
                // An older GUI wrote this for a name with a double quote.
                (
                    "ExecStart=/usr/bin/argbfy daemon --profile \"my \"best\" one\"",
                    "ExecStart=/usr/bin/argbfy daemon",
                ),
                (
                    "ExecStart=/usr/bin/argbfy daemon --profile \"a\"b\"\n",
                    "ExecStart=/usr/bin/argbfy daemon\n",
                ),
                (
                    "ExecStart=/usr/bin/argbfy daemon\n",
                    "ExecStart=/usr/bin/argbfy daemon\n",
                ),
            ];
            for (line, expected) in cases {
                assert_eq!(strip_profile_args(line), expected);
            }
        }

        #[test]
        fn unpin_keeps_the_other_lines() {
            let dir = temp_dir("unit");
            let paths = Paths::under(&dir);
            assert!(!unpin_unit_profile(&paths).unwrap());
            let unit = "[Unit]\nDescription=x --profile y\n\n[Service]\nExecStart=/b/argbfy daemon --profile \"Dark Zero\"\nRestart=on-failure\n";
            std::fs::write(&paths.user_unit, unit).unwrap();
            assert!(unpin_unit_profile(&paths).unwrap());
            assert_eq!(
                std::fs::read_to_string(&paths.user_unit).unwrap(),
                unit.replace(" --profile \"Dark Zero\"", "")
            );
            assert!(!unpin_unit_profile(&paths).unwrap());
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
