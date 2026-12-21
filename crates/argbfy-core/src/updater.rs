//! On-demand GitHub Releases update checker and confirm-before-upgrade installer.
//!
//! Supports Linux (.tar.gz) and Windows (.zip) release archives.
//! Network access happens ONLY when the user explicitly clicks "Check for Updates"
//! in the GUI or runs "argbfy upgrade" on the CLI. ARGBfy never contacts GitHub
//! automatically on startup.

use flate2::read::GzDecoder;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::fmt;
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use tar::Archive;
use thiserror::Error;

pub const DEFAULT_RELEASE_API_URL: &str =
    "https://api.github.com/repos/jahkd/ARGBfy/releases/latest";
pub const REPO_URL: &str = "https://github.com/jahkd/ARGBfy";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Error)]
pub enum UpdateError {
    #[error("no GitHub releases published yet for {REPO_URL}")]
    NoReleasesPublished,
    #[error("network request failed: {0}")]
    Network(String),
    #[error("invalid version string '{0}'")]
    InvalidVersion(String),
    #[error("no compatible release asset found for {os}-{arch}")]
    NoCompatibleAsset { os: String, arch: String },
    #[error("SHA-256 checksum mismatch for {asset}: expected {expected}, got {actual}")]
    ChecksumMismatch {
        asset: String,
        expected: String,
        actual: String,
    },
    #[error("invalid checksum file format")]
    InvalidChecksumFile,
    #[error("unsafe archive entry path '{0}'")]
    UnsafeArchivePath(String),
    #[error("unsupported archive format '{0}'")]
    UnsupportedArchive(String),
    #[error("zip archive error: {0}")]
    Zip(String),
    #[error("release archive did not contain expected binaries (argbfy)")]
    MissingBinaries,
    #[error(
        "ARGBfy runs from an AppImage ({0}). An AppImage cannot replace itself. \
         Download the new .AppImage from {REPO_URL}/releases."
    )]
    AppImageManaged(String),
    #[error(
        "The system package manager owns {0}. Use your package manager to upgrade ARGBfy, \
         or install the new .deb or .rpm from {REPO_URL}/releases."
    )]
    PackageManaged(String),
    #[error(
        "ARGBfy cannot write to the install directory {0}. Run the upgrade with write \
         permission for this directory, or download the release from {REPO_URL}/releases."
    )]
    InstallDirNotWritable(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, UpdateError>;

/// Parsed Semantic Version (major.minor.patch with optional prerelease tag).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: Option<String>,
}

impl SemVer {
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
        if trimmed.is_empty() {
            return Err(UpdateError::InvalidVersion(raw.to_string()));
        }
        let without_build = trimmed.split('+').next().unwrap_or(trimmed);
        let (core, prerelease) = match without_build.split_once('-') {
            Some((c, pre)) if !pre.is_empty() => (c, Some(pre.to_string())),
            Some(_) => return Err(UpdateError::InvalidVersion(raw.to_string())),
            None => (without_build, None),
        };
        let parts: Vec<&str> = core.split('.').collect();
        if parts.len() != 3 {
            return Err(UpdateError::InvalidVersion(raw.to_string()));
        }
        let major = parts[0]
            .parse::<u64>()
            .map_err(|_| UpdateError::InvalidVersion(raw.to_string()))?;
        let minor = parts[1]
            .parse::<u64>()
            .map_err(|_| UpdateError::InvalidVersion(raw.to_string()))?;
        let patch = parts[2]
            .parse::<u64>()
            .map_err(|_| UpdateError::InvalidVersion(raw.to_string()))?;
        Ok(Self {
            major,
            minor,
            patch,
            prerelease,
        })
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.prerelease, &other.prerelease) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => a.cmp(b),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.prerelease {
            Some(pre) => write!(f, "{}.{}.{}-{}", self.major, self.minor, self.patch, pre),
            None => write!(f, "{}.{}.{}", self.major, self.minor, self.patch),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GitHubRelease {
    pub tag_name: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
}

#[derive(Debug, Clone)]
pub struct ReleaseUpdateInfo {
    pub current_version: SemVer,
    pub latest_version: SemVer,
    pub tag_name: String,
    pub release_url: String,
    pub release_notes: String,
    pub archive_asset: Option<ReleaseAsset>,
    pub checksum_asset: Option<ReleaseAsset>,
}

#[derive(Debug, Clone)]
pub enum UpdateCheckOutcome {
    UpToDate { current: SemVer, latest: SemVer },
    UpdateAvailable(ReleaseUpdateInfo),
}

#[derive(Debug, Clone)]
pub struct UpgradeReport {
    pub installed_version: SemVer,
    pub installed_binaries: Vec<PathBuf>,
    pub checksum_verified: bool,
    pub service_restarted: bool,
    pub notes: Vec<String>,
}

/// Map a Rust `std::env::consts::ARCH` value (or a `uname -m` style name) to the
/// architecture token used in release asset names
/// (`argbfy-linux-<arch>.tar.gz`, `argbfy-windows-<arch>.zip`).
///
/// 32-bit ARM hard-float builds ship as `armv7` and 32-bit x86 builds ship as `i686`.
pub fn release_arch_token(arch: &str) -> &str {
    match arch {
        "arm" | "armv7" | "armv7l" | "armv7hl" | "armhf" => "armv7",
        "x86" | "i386" | "i586" | "i686" => "i686",
        "arm64" => "aarch64",
        "amd64" | "x64" => "x86_64",
        other => other,
    }
}

/// Select the best matching archive (.tar.gz on Linux, .zip on Windows) and optional
/// SHA-256 checksum asset for (os, arch).
pub fn select_assets(
    assets: &[ReleaseAsset],
    os: &str,
    arch: &str,
) -> (Option<ReleaseAsset>, Option<ReleaseAsset>) {
    let arch = release_arch_token(arch);
    let target_triple = match (os, arch) {
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
        ("linux", "armv7") => "armv7-unknown-linux-gnueabihf",
        ("windows", "x86_64") => "x86_64-pc-windows-msvc",
        ("windows", "aarch64") => "aarch64-pc-windows-msvc",
        ("windows", "i686") => "i686-pc-windows-msvc",
        _ => "",
    };
    let expected_ext = if os == "windows" { ".zip" } else { ".tar.gz" };
    let short_tag = format!("{os}-{arch}");

    let archive = assets
        .iter()
        .find(|a| {
            let n = a.name.to_ascii_lowercase();
            n.ends_with(expected_ext)
                && (n.contains(&short_tag)
                    || (!target_triple.is_empty() && n.contains(target_triple)))
        })
        .cloned();

    let checksum = if let Some(ref arc) = archive {
        let exact_sha = format!("{}.sha256", arc.name);
        assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(&exact_sha))
            .or_else(|| {
                // Only a combined manifest is a valid fallback. A per-file ".sha256" asset of a
                // different archive would always fail verification.
                assets.iter().find(|a| {
                    let n = a.name.to_ascii_uppercase();
                    n == "SHA256SUMS" || n == "SHA256SUMS.TXT"
                })
            })
            .cloned()
    } else {
        None
    };

    (archive, checksum)
}

/// Parse a SHA256SUMS or single-file .sha256 document and return the expected hex digest for asset_name.
pub fn parse_sha256_for_asset(content: &str, asset_name: &str) -> Result<String> {
    let mut single_hash: Option<String> = None;
    let mut valid_lines = 0usize;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let hash = match parts.next() {
            Some(h) if h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()) => {
                h.to_ascii_lowercase()
            }
            _ => continue,
        };
        valid_lines += 1;
        if let Some(fname) = parts.next() {
            let clean = fname
                .trim_start_matches('*')
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(fname);
            if clean == asset_name {
                return Ok(hash);
            }
        } else {
            single_hash = Some(hash);
        }
    }

    if valid_lines == 1 {
        if let Some(h) = single_hash {
            return Ok(h);
        }
    }
    Err(UpdateError::InvalidChecksumFile)
}

/// Compute lowercase hex SHA-256 of bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Verify bytes against a SHA256SUMS/.sha256 manifest. Fails closed on mismatch.
pub fn verify_sha256(bytes: &[u8], checksum_doc: &str, asset_name: &str) -> Result<()> {
    let expected = parse_sha256_for_asset(checksum_doc, asset_name)?;
    let actual = sha256_hex(bytes);
    if actual != expected {
        return Err(UpdateError::ChecksumMismatch {
            asset: asset_name.to_string(),
            expected,
            actual,
        });
    }
    Ok(())
}

/// Query GitHub Releases for the latest release and compare against CURRENT_VERSION.
pub fn check_for_updates() -> Result<UpdateCheckOutcome> {
    check_for_updates_from(DEFAULT_RELEASE_API_URL, CURRENT_VERSION)
}

pub fn check_for_updates_from(api_url: &str, current_version: &str) -> Result<UpdateCheckOutcome> {
    let current = SemVer::parse(current_version)?;
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(15))
        .build();
    let resp = agent
        .get(api_url)
        .set("User-Agent", &format!("ARGBfy/{current_version}"))
        .set("Accept", "application/vnd.github+json")
        .call();

    let release: GitHubRelease = match resp {
        Ok(r) => r
            .into_json()
            .map_err(|e| UpdateError::Network(format!("invalid release JSON: {e}")))?,
        Err(ureq::Error::Status(404, _)) => return Err(UpdateError::NoReleasesPublished),
        Err(e) => return Err(UpdateError::Network(e.to_string())),
    };

    evaluate_release(
        &current,
        release,
        std::env::consts::OS,
        std::env::consts::ARCH,
    )
}

pub fn evaluate_release(
    current: &SemVer,
    release: GitHubRelease,
    os: &str,
    arch: &str,
) -> Result<UpdateCheckOutcome> {
    let latest = SemVer::parse(&release.tag_name)?;
    if latest <= *current {
        return Ok(UpdateCheckOutcome::UpToDate {
            current: current.clone(),
            latest,
        });
    }
    let (archive_asset, checksum_asset) = select_assets(&release.assets, os, arch);
    Ok(UpdateCheckOutcome::UpdateAvailable(ReleaseUpdateInfo {
        current_version: current.clone(),
        latest_version: latest,
        tag_name: release.tag_name,
        release_url: if release.html_url.is_empty() {
            format!("{REPO_URL}/releases")
        } else {
            release.html_url
        },
        release_notes: release.body,
        archive_asset,
        checksum_asset,
    }))
}

fn download_bytes(url: &str) -> Result<Vec<u8>> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(120))
        .build();
    let resp = agent
        .get(url)
        .set("User-Agent", &format!("ARGBfy/{CURRENT_VERSION}"))
        .call()
        .map_err(|e| UpdateError::Network(e.to_string()))?;
    let mut buf = Vec::new();
    resp.into_reader()
        .take(128 * 1024 * 1024)
        .read_to_end(&mut buf)?;
    Ok(buf)
}

fn ensure_safe_archive_path(path: &Path) -> Result<()> {
    for comp in path.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err(UpdateError::UnsafeArchivePath(path.display().to_string()));
        }
    }
    Ok(())
}

fn is_expected_binary(file_name: &str) -> bool {
    matches!(
        file_name,
        "argbfy" | "argbfy-gui" | "argbfy.exe" | "argbfy-gui.exe"
    )
}

fn write_binary_atomically(dest_dir: &Path, file_name: &str, data: &[u8]) -> Result<PathBuf> {
    let tmp_path = dest_dir.join(format!(".{file_name}.new.{}", std::process::id()));
    let final_path = dest_dir.join(file_name);
    std::fs::write(&tmp_path, data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o755))?;
    }
    // On Windows, renaming over an existing file may fail if the target exists.
    #[cfg(windows)]
    if final_path.exists() {
        let backup = dest_dir.join(format!(".{file_name}.old.{}", std::process::id()));
        let _ = std::fs::remove_file(&backup);
        let _ = std::fs::rename(&final_path, &backup);
    }
    std::fs::rename(&tmp_path, &final_path)?;
    Ok(final_path)
}

/// Safely extract argbfy and argbfy-gui binaries from a .tar.gz archive into dest_dir,
/// atomically replacing existing binaries via temp-file + rename.
pub fn extract_and_install_binaries(tar_gz_bytes: &[u8], dest_dir: &Path) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dest_dir)?;
    let decoder = GzDecoder::new(tar_gz_bytes);
    let mut archive = Archive::new(decoder);
    let mut installed = Vec::new();

    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        ensure_safe_archive_path(&path)?;

        if !entry.header().entry_type().is_file() {
            continue;
        }
        let file_name = match path.file_name().and_then(|n| n.to_str()) {
            Some(n) if is_expected_binary(n) => n.to_string(),
            _ => continue,
        };

        let mut data = Vec::new();
        entry.read_to_end(&mut data)?;
        installed.push(write_binary_atomically(dest_dir, &file_name, &data)?);
    }

    if !installed.iter().any(|p| {
        matches!(
            p.file_name().and_then(|n| n.to_str()),
            Some("argbfy" | "argbfy.exe")
        )
    }) {
        return Err(UpdateError::MissingBinaries);
    }
    Ok(installed)
}

/// Safely extract argbfy.exe and argbfy-gui.exe binaries from a .zip archive into dest_dir.
pub fn extract_and_install_zip_binaries(zip_bytes: &[u8], dest_dir: &Path) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dest_dir)?;
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|e| UpdateError::Zip(e.to_string()))?;
    let mut installed = Vec::new();

    for idx in 0..archive.len() {
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| UpdateError::Zip(e.to_string()))?;
        let raw_name = entry.name().to_string();
        let path = Path::new(&raw_name);
        ensure_safe_archive_path(path)?;

        if entry.is_dir() {
            continue;
        }
        let file_name = match path.file_name().and_then(|n| n.to_str()) {
            Some(n) if is_expected_binary(n) => n.to_string(),
            _ => continue,
        };

        let mut data = Vec::new();
        entry.read_to_end(&mut data)?;
        installed.push(write_binary_atomically(dest_dir, &file_name, &data)?);
    }

    if !installed.iter().any(|p| {
        matches!(
            p.file_name().and_then(|n| n.to_str()),
            Some("argbfy" | "argbfy.exe")
        )
    }) {
        return Err(UpdateError::MissingBinaries);
    }
    Ok(installed)
}

/// Legacy per-user install directory (~/.local/bin on Unix, %LOCALAPPDATA%\ARGBfy\bin on
/// Windows). The upgrader no longer installs here blindly; it replaces the binaries next to
/// the running executable (see [`decide_install_dir`]).
pub fn default_install_dir() -> PathBuf {
    #[cfg(windows)]
    {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("ARGBfy")
            .join("bin")
    }
    #[cfg(not(windows))]
    {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".local")
            .join("bin")
    }
}

/// Directories owned by a system package manager (dpkg/rpm/pacman), Nix, Snap or Flatpak.
/// Overwriting binaries here would desync the package database or is impossible anyway.
const PACKAGE_MANAGED_DIRS: &[&str] = &[
    "/usr/bin",
    "/usr/sbin",
    "/usr/lib",
    "/usr/lib32",
    "/usr/lib64",
    "/usr/libexec",
    "/usr/share",
    "/bin",
    "/sbin",
    "/lib",
    "/lib64",
    "/nix/store",
    "/snap",
    "/var/lib/flatpak",
    "/app",
];

/// True when `dir` lives inside a package-manager-owned directory tree.
pub fn is_package_managed_dir(dir: &Path) -> bool {
    PACKAGE_MANAGED_DIRS
        .iter()
        .any(|root| dir.starts_with(Path::new(root)))
}

/// Strip the " (deleted)" suffix Linux appends to `/proc/self/exe` after the running binary
/// was replaced on disk.
fn strip_deleted_suffix(exe: &Path) -> PathBuf {
    match exe.to_str().and_then(|s| s.strip_suffix(" (deleted)")) {
        Some(stripped) => PathBuf::from(stripped),
        None => exe.to_path_buf(),
    }
}

/// Decide where `argbfy upgrade` should write the new binaries.
///
/// Pure function so the policy is unit-testable:
/// - `exe` is the (symlink-resolved) path of the running executable.
/// - `appimage` is the value of `$APPIMAGE`, set by the AppImage runtime.
/// - `dir_writable` says whether the executable's directory accepts new files.
///
/// The binaries are replaced in place next to the running executable so the version that
/// actually runs (and that the systemd unit / autostart entry points at) gets upgraded.
/// AppImages and package-managed installs are refused with an actionable message instead
/// of silently writing a second copy somewhere that never runs.
pub fn decide_install_dir(
    exe: &Path,
    appimage: Option<&str>,
    dir_writable: bool,
) -> Result<PathBuf> {
    if let Some(image) = appimage.map(str::trim).filter(|s| !s.is_empty()) {
        return Err(UpdateError::AppImageManaged(image.to_string()));
    }
    let exe = strip_deleted_suffix(exe);
    let dir = exe
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .ok_or_else(|| UpdateError::InstallDirNotWritable(exe.display().to_string()))?;
    if is_package_managed_dir(dir) {
        return Err(UpdateError::PackageManaged(exe.display().to_string()));
    }
    if !dir_writable {
        return Err(UpdateError::InstallDirNotWritable(
            dir.display().to_string(),
        ));
    }
    Ok(dir.to_path_buf())
}

fn dir_is_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".argbfy-write-test.{}", std::process::id()));
    match std::fs::File::create(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Resolve the install directory for the running process (see [`decide_install_dir`]).
pub fn current_install_dir() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    // Resolve symlinks (e.g. ~/.local/bin/argbfy -> /opt/argbfy/argbfy) so the real file
    // is replaced. Windows canonicalize adds a \\?\ prefix, which is unnecessary there.
    #[cfg(unix)]
    let exe = std::fs::canonicalize(strip_deleted_suffix(&exe)).unwrap_or(exe);
    let appimage = std::env::var("APPIMAGE").ok();
    let writable = strip_deleted_suffix(&exe)
        .parent()
        .map(dir_is_writable)
        .unwrap_or(false);
    decide_install_dir(&exe, appimage.as_deref(), writable)
}

/// Download, verify (if checksum asset present), atomically replace the binaries next to the
/// running executable, and restart argbfy.service when active on Linux.
pub fn install_update(info: &ReleaseUpdateInfo) -> Result<UpgradeReport> {
    let asset = info
        .archive_asset
        .as_ref()
        .ok_or_else(|| UpdateError::NoCompatibleAsset {
            os: std::env::consts::OS.to_string(),
            arch: release_arch_token(std::env::consts::ARCH).to_string(),
        })?;

    // Decide the destination before downloading anything so AppImage / package-managed
    // installs fail fast with an actionable message.
    let install_dir = current_install_dir()?;

    let archive_bytes = download_bytes(&asset.browser_download_url)?;
    let mut checksum_verified = false;
    let mut notes = Vec::new();

    if let Some(ref sha_asset) = info.checksum_asset {
        let sha_bytes = download_bytes(&sha_asset.browser_download_url)?;
        let sha_doc = String::from_utf8_lossy(&sha_bytes);
        verify_sha256(&archive_bytes, &sha_doc, &asset.name)?;
        checksum_verified = true;
        notes.push(format!("Verified SHA-256 against {}", sha_asset.name));
    } else {
        notes.push("No SHA256SUMS asset attached to release; skipped checksum check".into());
    }

    let lower = asset.name.to_ascii_lowercase();
    let installed_binaries = if lower.ends_with(".tar.gz") {
        extract_and_install_binaries(&archive_bytes, &install_dir)?
    } else if lower.ends_with(".zip") {
        extract_and_install_zip_binaries(&archive_bytes, &install_dir)?
    } else {
        return Err(UpdateError::UnsupportedArchive(asset.name.clone()));
    };
    notes.push(format!("Installed into {}", install_dir.display()));

    let service_restarted = restart_user_service();
    if service_restarted {
        notes.push("Restarted systemd user service argbfy.service".into());
    }

    Ok(UpgradeReport {
        installed_version: info.latest_version.clone(),
        installed_binaries,
        checksum_verified,
        service_restarted,
        notes,
    })
}

#[cfg(unix)]
fn restart_user_service() -> bool {
    use std::process::Command;
    let is_active = Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", "argbfy.service"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !is_active {
        return false;
    }
    Command::new("systemctl")
        .args(["--user", "restart", "argbfy.service"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn restart_user_service() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    #[test]
    fn semver_parsing_and_ordering() {
        let v010 = SemVer::parse("v0.1.0").unwrap();
        let v020 = SemVer::parse("0.2.0").unwrap();
        let v020_rc1 = SemVer::parse("v0.2.0-rc.1").unwrap();
        let v020_beta = SemVer::parse("0.2.0-beta.1").unwrap();
        assert!(v010 < v020_beta);
        assert!(v020_beta < v020_rc1);
        assert!(v020_rc1 < v020);
        assert_eq!(
            SemVer::parse("v1.2.3+build.4").unwrap().to_string(),
            "1.2.3"
        );

        assert!(SemVer::parse("").is_err());
        assert!(SemVer::parse("v1.2").is_err());
        assert!(SemVer::parse("v1.2.x").is_err());
        assert!(SemVer::parse("v1.2.3-").is_err());
    }

    #[test]
    fn evaluates_release_and_selects_linux_and_windows_assets() {
        let release = GitHubRelease {
            tag_name: "v1.0.1".into(),
            name: "ARGBfy v1.0.1".into(),
            body: "Changelog".into(),
            html_url: "https://github.com/jahkd/ARGBfy/releases/tag/v1.0.1".into(),
            assets: vec![
                ReleaseAsset {
                    name: "argbfy-linux-x86_64.tar.gz".into(),
                    browser_download_url: "https://example.invalid/linux-x64.tar.gz".into(),
                    size: 1234,
                },
                ReleaseAsset {
                    name: "argbfy-linux-aarch64.tar.gz".into(),
                    browser_download_url: "https://example.invalid/linux-arm64.tar.gz".into(),
                    size: 1234,
                },
                ReleaseAsset {
                    name: "argbfy-windows-x86_64.zip".into(),
                    browser_download_url: "https://example.invalid/win-x64.zip".into(),
                    size: 2345,
                },
                ReleaseAsset {
                    name: "argbfy-windows-aarch64.zip".into(),
                    browser_download_url: "https://example.invalid/win-arm64.zip".into(),
                    size: 2345,
                },
                ReleaseAsset {
                    name: "SHA256SUMS.txt".into(),
                    browser_download_url: "https://example.invalid/SHA256SUMS.txt".into(),
                    size: 200,
                },
            ],
        };
        let cur = SemVer::parse("1.0.0").unwrap();

        for (os, arch, expected_name) in [
            ("linux", "x86_64", "argbfy-linux-x86_64.tar.gz"),
            ("linux", "aarch64", "argbfy-linux-aarch64.tar.gz"),
            ("windows", "x86_64", "argbfy-windows-x86_64.zip"),
            ("windows", "aarch64", "argbfy-windows-aarch64.zip"),
        ] {
            match evaluate_release(&cur, release.clone(), os, arch).unwrap() {
                UpdateCheckOutcome::UpdateAvailable(info) => {
                    assert_eq!(info.archive_asset.as_ref().unwrap().name, expected_name);
                    assert_eq!(info.checksum_asset.as_ref().unwrap().name, "SHA256SUMS.txt");
                }
                other => panic!("expected update for {os}-{arch}, got {other:?}"),
            }
        }

        let same = SemVer::parse("1.0.1").unwrap();
        assert!(matches!(
            evaluate_release(&same, release, "linux", "x86_64").unwrap(),
            UpdateCheckOutcome::UpToDate { .. }
        ));
    }

    #[test]
    fn maps_std_arch_to_release_asset_tokens() {
        assert_eq!(release_arch_token("x86_64"), "x86_64");
        assert_eq!(release_arch_token("aarch64"), "aarch64");
        assert_eq!(release_arch_token("arm"), "armv7");
        assert_eq!(release_arch_token("armv7l"), "armv7");
        assert_eq!(release_arch_token("x86"), "i686");
        assert_eq!(release_arch_token("i686"), "i686");
        assert_eq!(release_arch_token("riscv64"), "riscv64");
        assert!(!release_arch_token(std::env::consts::ARCH).is_empty());
    }

    #[test]
    fn selects_armv7_and_i686_assets_from_std_arch_names() {
        let names = [
            "argbfy-linux-x86_64.tar.gz",
            "argbfy-linux-aarch64.tar.gz",
            "argbfy-linux-armv7.tar.gz",
            "argbfy-1.2.0-linux-armv7.AppImage",
            "argbfy-windows-x86_64.zip",
            "argbfy-windows-aarch64.zip",
            "argbfy-windows-i686.zip",
            "argbfy-linux-armv7.tar.gz.sha256",
            "SHA256SUMS.txt",
        ];
        let assets: Vec<ReleaseAsset> = names
            .iter()
            .map(|n| ReleaseAsset {
                name: (*n).into(),
                browser_download_url: format!("https://example.invalid/{n}"),
                size: 1,
            })
            .collect();

        let (arc, sum) = select_assets(&assets, "linux", "arm");
        assert_eq!(arc.unwrap().name, "argbfy-linux-armv7.tar.gz");
        assert_eq!(sum.unwrap().name, "argbfy-linux-armv7.tar.gz.sha256");

        let (arc, sum) = select_assets(&assets, "windows", "x86");
        assert_eq!(arc.unwrap().name, "argbfy-windows-i686.zip");
        assert_eq!(sum.unwrap().name, "SHA256SUMS.txt");

        // 64-bit targets must never pick a 32-bit archive.
        let (arc, _) = select_assets(&assets, "linux", "aarch64");
        assert_eq!(arc.unwrap().name, "argbfy-linux-aarch64.tar.gz");
        let (arc, _) = select_assets(&assets, "windows", "x86_64");
        assert_eq!(arc.unwrap().name, "argbfy-windows-x86_64.zip");

        // No Linux i686 build is published: expect no asset, not a wrong one.
        let (arc, sum) = select_assets(&assets, "linux", "x86");
        assert!(arc.is_none() && sum.is_none());
    }

    #[test]
    fn install_dir_replaces_binaries_next_to_running_exe() {
        for (exe, dir) in [
            ("/home/user/.local/bin/argbfy", "/home/user/.local/bin"),
            ("/usr/local/bin/argbfy", "/usr/local/bin"),
            ("/opt/argbfy/argbfy-gui", "/opt/argbfy"),
            // Linux reports a replaced running binary as "<path> (deleted)".
            ("/home/user/bin/argbfy (deleted)", "/home/user/bin"),
        ] {
            assert_eq!(
                decide_install_dir(Path::new(exe), None, true).unwrap(),
                PathBuf::from(dir)
            );
        }
        // An empty $APPIMAGE is not an AppImage.
        assert!(decide_install_dir(Path::new("/opt/argbfy/argbfy"), Some(""), true).is_ok());
    }

    #[test]
    fn install_dir_refuses_package_managed_paths() {
        for exe in [
            "/usr/bin/argbfy",
            "/usr/lib/argbfy/argbfy",
            "/bin/argbfy",
            "/nix/store/abc-argbfy-1.0.0/bin/argbfy",
            "/snap/argbfy/12/bin/argbfy",
        ] {
            // Refused even as root, when the directory is writable.
            assert!(
                matches!(
                    decide_install_dir(Path::new(exe), None, true),
                    Err(UpdateError::PackageManaged(_))
                ),
                "{exe} should be treated as package-managed"
            );
        }
        assert!(!is_package_managed_dir(Path::new("/usr/binx")));
        assert!(!is_package_managed_dir(Path::new("/usr/local/bin")));
    }

    #[test]
    fn install_dir_refuses_appimage_and_unwritable_dirs() {
        let err = decide_install_dir(
            Path::new("/tmp/.mount_argbfyXYZ/usr/bin/argbfy"),
            Some("/home/user/Apps/argbfy-1.1.2-linux-x86_64.AppImage"),
            true,
        )
        .unwrap_err();
        assert!(matches!(err, UpdateError::AppImageManaged(ref p) if p.ends_with(".AppImage")));

        assert!(matches!(
            decide_install_dir(Path::new("/srv/tools/argbfy"), None, false),
            Err(UpdateError::InstallDirNotWritable(_))
        ));
        assert!(matches!(
            decide_install_dir(Path::new("argbfy"), None, true),
            Err(UpdateError::InstallDirNotWritable(_))
        ));
    }

    #[test]
    fn sha256_verification_passes_and_fails_closed() {
        let payload = b"argbfy-release-tarball-payload";
        let good_hash = sha256_hex(payload);
        let manifest = format!("{good_hash}  argbfy-linux-x86_64.tar.gz\n");
        verify_sha256(payload, &manifest, "argbfy-linux-x86_64.tar.gz").unwrap();

        let bad_manifest = format!("{}  argbfy-linux-x86_64.tar.gz\n", "0".repeat(64));
        assert!(matches!(
            verify_sha256(payload, &bad_manifest, "argbfy-linux-x86_64.tar.gz"),
            Err(UpdateError::ChecksumMismatch { .. })
        ));
    }

    #[test]
    fn extracts_linux_tar_and_windows_zip_binaries_safely() {
        // 1. Linux .tar.gz
        let mut tar_buf = Vec::new();
        {
            let enc = GzEncoder::new(&mut tar_buf, Compression::default());
            let mut builder = tar::Builder::new(enc);
            for (name, body) in [
                ("argbfy", b"#!/bin/sh\necho cli\n".as_slice()),
                ("argbfy-gui", b"#!/bin/sh\necho gui\n".as_slice()),
            ] {
                let mut hdr = tar::Header::new_gnu();
                hdr.set_size(body.len() as u64);
                hdr.set_mode(0o755);
                hdr.set_cksum();
                builder.append_data(&mut hdr, name, body).unwrap();
            }
            builder.into_inner().unwrap().finish().unwrap();
        }
        let dir_tar =
            std::env::temp_dir().join(format!("argbfy-updater-tar-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir_tar);
        let installed = extract_and_install_binaries(&tar_buf, &dir_tar).unwrap();
        assert_eq!(installed.len(), 2);
        assert!(dir_tar.join("argbfy").is_file());
        assert!(dir_tar.join("argbfy-gui").is_file());
        let _ = std::fs::remove_dir_all(&dir_tar);

        // 2. Windows .zip
        let mut zip_buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut zip_buf);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("argbfy-windows-x86_64/argbfy.exe", opts)
                .unwrap();
            zw.write_all(b"MZ-cli").unwrap();
            zw.start_file("argbfy-windows-x86_64/argbfy-gui.exe", opts)
                .unwrap();
            zw.write_all(b"MZ-gui").unwrap();
            zw.finish().unwrap();
        }
        let dir_zip =
            std::env::temp_dir().join(format!("argbfy-updater-zip-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir_zip);
        let installed_zip =
            extract_and_install_zip_binaries(&zip_buf.into_inner(), &dir_zip).unwrap();
        assert_eq!(installed_zip.len(), 2);
        assert!(dir_zip.join("argbfy.exe").is_file());
        assert!(dir_zip.join("argbfy-gui.exe").is_file());
        let _ = std::fs::remove_dir_all(&dir_zip);
    }
}
