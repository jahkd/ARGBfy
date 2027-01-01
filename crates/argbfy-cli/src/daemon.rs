//! Local daemon that owns the controllers and serves the CLI, GUI and tray.

use crate::animator::{is_network, lock, SharedControllers, SoftwareAnimator};
use crate::lighting::{
    apply_lighting, device_keys, resize_and_persist, ActionList, Controllers, Level, Lighting,
    Replay,
};
use crate::takeover::Takeover;
use argbfy_core::color::LuminosityCurve;
use argbfy_core::config::AppConfig;
use argbfy_core::controller::{DeviceSnapshot, ModeKeeper, RgbController};
use argbfy_core::drivers::DriverRegistry;
use argbfy_core::dynamic_lighting::{DynamicLighting, UsbId};
use argbfy_core::hotplug::{EndpointRetrier, ResourceWatcher, WatchTransports};
use argbfy_core::ipc::{daemon_present_at, request_has_token, DaemonRequest, DaemonResponse};
use argbfy_core::transport::HidApiTransport;
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(not(unix))]
use std::net::{TcpListener, TcpStream as ClientStream};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream as ClientStream};

/// How often the daemon checks for hotplug, permission and resume changes.
const WATCH_INTERVAL: Duration = Duration::from_secs(2);
/// A client that connects but sends nothing must not stop the daemon.
const CLIENT_TIMEOUT: Duration = Duration::from_secs(5);
/// Largest request line the daemon reads (a gradient with many stops is far smaller).
const MAX_REQUEST_BYTES: u64 = 1024 * 1024;

/// State that the client threads read. They answer Ping, List and Status from
/// this copy, so a slow controller does not delay these answers.
#[derive(Default)]
struct StatusView {
    devices: Vec<DeviceSnapshot>,
    active_profile: Option<String>,
    luminosity: u8,
    curve: LuminosityCurve,
    /// Local devices that the watcher cannot open.
    inaccessible: Vec<String>,
}

impl StatusView {
    /// Answer a request that only reads the state.
    fn answer(&self, req: &DaemonRequest) -> Option<DaemonResponse> {
        let version = env!("CARGO_PKG_VERSION").to_string();
        match req {
            DaemonRequest::Ping => Some(DaemonResponse::Pong {
                version,
                devices: self.devices.len(),
            }),
            DaemonRequest::List => Some(DaemonResponse::Devices {
                devices: self.devices.clone(),
            }),
            DaemonRequest::Status => Some(DaemonResponse::State {
                version,
                devices: self.devices.clone(),
                active_profile: self.active_profile.clone(),
                luminosity: self.luminosity,
                curve: self.curve,
                inaccessible: self.inaccessible.clone(),
            }),
            _ => None,
        }
    }
}

/// What the hotplug watcher must do after a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WatchUpdate {
    Keep,
    /// The daemon detected the controllers again.
    Rebaseline,
    /// The detection failed. Scan again at the next poll.
    Invalidate,
}

type DetectFn = Box<dyn FnMut(&AppConfig) -> Result<Controllers, String>>;

/// Lighting state of the daemon. It has no socket, so tests can use it directly.
struct Daemon {
    ctrls: SharedControllers,
    config: AppConfig,
    config_path: PathBuf,
    detect: DetectFn,
    actions: ActionList,
    animator: SoftwareAnimator,
    endpoints: EndpointRetrier,
    active_profile: Option<String>,
    active_luminosity: u8,
    view: Arc<Mutex<StatusView>>,
    mode_keeper: ModeKeeper,
    /// Windows only. `None` on the other systems and in most tests.
    takeover: Option<Takeover>,
    /// An OpenRGB SDK client changed the colors after the last command.
    sdk_colors: Arc<AtomicBool>,
}

fn ok(message: impl Into<String>, warnings: Vec<String>) -> DaemonResponse {
    DaemonResponse::Ok {
        message: message.into(),
        warnings,
    }
}

/// USB IDs of the local controllers in `indices`.
pub fn usb_ids(ctrls: &[Box<dyn RgbController>], indices: &[usize]) -> Vec<UsbId> {
    indices
        .iter()
        .filter_map(|&i| ctrls.get(i))
        .filter(|c| !is_network(c.as_ref()))
        .map(|c| (c.info().vendor_id, c.info().product_id))
        .collect()
}

const ABSENT_DEVICE: &str = "the controller of a lighting action is not connected";

impl Daemon {
    fn new(config: AppConfig, config_path: PathBuf, mut detect: DetectFn) -> Result<Self, String> {
        let ctrls = detect(&config)?;
        let mut daemon = Self {
            active_luminosity: config.default_luminosity.min(100),
            ctrls: Arc::new(Mutex::new(ctrls)),
            config,
            config_path,
            detect,
            actions: ActionList::default(),
            animator: SoftwareAnimator::default(),
            endpoints: EndpointRetrier::new(),
            active_profile: None,
            view: Arc::default(),
            mode_keeper: ModeKeeper::default(),
            takeover: None,
            sdk_colors: Arc::default(),
        };
        daemon.watch_endpoints();
        daemon.reconcile();
        Ok(daemon)
    }

    fn watch_endpoints(&mut self) {
        self.endpoints.watch(&self.config, &lock(&self.ctrls));
    }

    fn level(&self, luminosity: u8) -> Level {
        Level {
            luminosity,
            curve: self.config.luminosity_curve,
        }
    }

    /// Apply the startup profile. The daemon keeps it also after an error, and
    /// applies it when the controllers become available.
    fn startup(&mut self, profile: &str) {
        let lighting = Lighting::Profile(profile.to_string());
        let level = self.level(self.active_luminosity);
        match self.apply(
            lighting.clone(),
            Some(level.luminosity),
            level.curve,
            None,
            None,
        ) {
            DaemonResponse::Ok { message, warnings } => {
                println!("[daemon] {message}");
                for w in warnings {
                    eprintln!("[daemon] warning: {w}");
                }
            }
            DaemonResponse::Error { message } => {
                eprintln!("[daemon] startup profile '{profile}' failed: {message}");
                self.actions.record(None, None, lighting, level);
            }
            _ => {}
        }
        if let Some(t) = &mut self.takeover {
            t.schedule(Instant::now());
        }
        self.reconcile();
    }

    /// Take the controllers from Windows Dynamic Lighting after a command.
    fn claim(&mut self, ctrls: &[Box<dyn RgbController>], indices: &[usize]) -> Vec<String> {
        self.sdk_colors.store(false, Ordering::SeqCst);
        let allowed = self.config.take_dynamic_lighting;
        self.takeover.as_mut().map_or_else(Vec::new, |t| {
            t.claim(&usb_ids(ctrls, indices), allowed, Instant::now())
        })
    }

    /// Check Windows Dynamic Lighting between the commands.
    fn watch_dynamic_lighting(&mut self) {
        let Some(t) = &mut self.takeover else {
            return;
        };
        let ids = {
            let ctrls = lock(&self.ctrls);
            usb_ids(&ctrls, &self.actions.controlled(&ctrls))
        };
        t.watch(&ids, self.config.take_dynamic_lighting, Instant::now());
    }

    /// Send the lighting of the local controllers again when it is time.
    fn reassert_if_due(&mut self) {
        let due = self
            .takeover
            .as_mut()
            .is_some_and(|t| t.take_due(Instant::now()));
        if due {
            self.reassert();
        }
    }

    fn reassert(&mut self) {
        let shared = Arc::clone(&self.ctrls);
        let mut ctrls = lock(&shared);
        let local: Vec<usize> = self
            .actions
            .controlled(&ctrls)
            .into_iter()
            .filter(|&i| !is_network(ctrls[i].as_ref()))
            .collect();
        for &i in &local {
            // The next write reports an error, so ignore it here.
            let _ = ctrls[i].reacquire();
        }
        // The next colors of an OpenRGB SDK client go out with the mode. Do not
        // replace its colors.
        if self.sdk_colors.load(Ordering::SeqCst) {
            return;
        }
        // The next frame of a full animation sends all colors. Do not restart it.
        if self.animator.is_running() && self.actions.animation_plan(&ctrls).complete {
            return;
        }
        drop(ctrls);
        self.animator.stop();
        let mut ctrls = lock(&shared);
        let replay = self.actions.replay(&mut ctrls, |i| local.contains(&i));
        self.note_results(&ctrls, &replay.succeeded, &replay.failed);
        drop(ctrls);
        self.reconcile();
    }

    /// Stop the animation, publish the state, and start the animation that the
    /// action list needs now.
    fn reconcile(&mut self) {
        self.animator.stop();
        self.publish();
        let plan = self.actions.animation_plan(&lock(&self.ctrls));
        self.animator.start(Arc::clone(&self.ctrls), plan.targets);
    }

    /// Copy the state for the clients that read it.
    fn publish(&self) {
        {
            let ctrls = lock(&self.ctrls);
            let mut view = lock(&self.view);
            *view = StatusView {
                devices: ctrls
                    .iter()
                    .enumerate()
                    .map(|(i, c)| c.snapshot(i))
                    .collect(),
                active_profile: self.active_profile.clone(),
                luminosity: self.active_luminosity,
                curve: self.config.luminosity_curve,
                inaccessible: std::mem::take(&mut view.inaccessible),
            };
        }
    }

    /// Remember which controllers answered.
    fn note_results(
        &self,
        ctrls: &[Box<dyn RgbController>],
        succeeded: &[usize],
        failed: &[usize],
    ) {
        let mut backoff = lock(self.animator.backoff());
        for &i in succeeded {
            backoff.succeeded(i);
        }
        for &i in failed.iter().filter(|&&i| is_network(ctrls[i].as_ref())) {
            backoff.failed(i, true, Instant::now());
        }
    }

    /// Another program or the firmware can have changed the mode.
    fn keep_mode(&mut self, ctrls: &mut Controllers, targets: &[usize]) {
        let now = Instant::now();
        for &i in targets {
            self.mode_keeper.before_command(i, ctrls[i].as_mut(), now);
        }
    }

    /// Apply a lighting command and add it to the action list.
    fn apply(
        &mut self,
        lighting: Lighting,
        requested: Option<u8>,
        curve: LuminosityCurve,
        device: Option<usize>,
        zone: Option<usize>,
    ) -> DaemonResponse {
        // Dark Zero turns the LEDs off. It does not change the luminosity setting.
        let dark_zero = matches!(&lighting, Lighting::Profile(p)
            if p.trim().eq_ignore_ascii_case("Dark Zero"));
        let requested = requested.map(|l| l.min(100));
        let luminosity = requested.or((!dark_zero).then_some(self.active_luminosity));
        // Only a color can go to the same zone of all controllers.
        let zone = zone.filter(|_| device.is_some() || matches!(lighting, Lighting::Color(_)));

        let shared = Arc::clone(&self.ctrls);
        let mut ctrls = lock(&shared);
        let targets: Vec<usize> = (0..ctrls.len())
            .filter(|&i| device.is_none_or(|d| d == i))
            .collect();
        self.keep_mode(&mut ctrls, &targets);
        let applied = match apply_lighting(&mut ctrls, &lighting, luminosity, curve, device, zone) {
            Ok(applied) => applied,
            Err(message) => return DaemonResponse::Error { message },
        };
        self.note_results(&ctrls, &applied.succeeded, &applied.failed);
        let key = device.map(|d| device_keys(&ctrls).swap_remove(d));
        self.active_profile = Some(lighting.label());
        if let Some(l) = requested.filter(|_| !dark_zero) {
            self.active_luminosity = l;
        }
        let level = Level {
            luminosity: luminosity.unwrap_or(self.active_luminosity),
            curve,
        };
        self.actions.record(key, zone, lighting, level);
        let mut warnings = applied.warnings;
        warnings.extend(self.claim(&ctrls, &applied.succeeded));
        ok(applied.message, warnings)
    }

    fn set_luminosity(&mut self, luminosity: u8, curve: LuminosityCurve) -> DaemonResponse {
        let luminosity = luminosity.min(100);
        self.config.luminosity_curve = curve;
        if self.actions.is_empty() {
            if let Some(name) = self.config.startup_profile.clone() {
                return self.apply(Lighting::Profile(name), Some(luminosity), curve, None, None);
            }
            // Do not change LEDs that ARGBfy does not control yet.
            self.active_luminosity = luminosity;
            return ok(
                format!("Luminosity {luminosity}% saved. The daemon uses it for the next profile."),
                Vec::new(),
            );
        }

        let before = self.actions.clone();
        self.actions.set_level(Level { luminosity, curve });
        let shared = Arc::clone(&self.ctrls);
        let mut ctrls = lock(&shared);
        // An offline light blocks for some seconds, and a slider sends many
        // requests. Do not try such a light for each request.
        let now = Instant::now();
        let waiting: Vec<usize> = {
            let backoff = lock(self.animator.backoff());
            (0..ctrls.len())
                .filter(|&i| is_network(ctrls[i].as_ref()) && backoff.is_waiting(i, now))
                .collect()
        };
        let targets = self.actions.controlled(&ctrls);
        self.keep_mode(&mut ctrls, &targets);
        let mut replay = self.actions.replay(&mut ctrls, |i| !waiting.contains(&i));
        self.note_results(&ctrls, &replay.succeeded, &replay.failed);
        if replay.targeted > 0 && replay.succeeded.is_empty() {
            self.actions = before;
            return DaemonResponse::Error {
                message: replay.warnings.join("; "),
            };
        }
        for i in waiting {
            replay.warnings.push(format!(
                "{}: no answer. The daemon did not send the new luminosity.",
                ctrls[i].info().name
            ));
        }
        if self.actions.has_absent_device(&ctrls) {
            replay.warnings.push(ABSENT_DEVICE.to_string());
        }
        self.active_luminosity = luminosity;
        replay
            .warnings
            .extend(self.claim(&ctrls, &replay.succeeded));
        ok(
            format!(
                "Luminosity {luminosity}%: changed {} device(s)",
                replay.succeeded.len()
            ),
            replay.warnings,
        )
    }

    /// Send a profile that a client changed on disk to the controllers that show
    /// it. The other controllers keep their lighting.
    fn profile_changed(&mut self, profile: &str) -> DaemonResponse {
        let users = self
            .actions
            .devices_with_profile(&lock(&self.ctrls), profile);
        if users.is_empty() {
            return ok(
                format!("No controller shows profile '{profile}' now. Apply it to see the change."),
                Vec::new(),
            );
        }
        self.animator.stop();
        let replay = {
            let shared = Arc::clone(&self.ctrls);
            let mut ctrls = lock(&shared);
            self.keep_mode(&mut ctrls, &users);
            self.sdk_colors.store(false, Ordering::SeqCst);
            let replay = self.actions.replay(&mut ctrls, |i| users.contains(&i));
            self.note_results(&ctrls, &replay.succeeded, &replay.failed);
            replay
        };
        self.reconcile();
        let warnings = self.useful_warnings(replay.warnings);
        if replay.succeeded.is_empty() {
            return DaemonResponse::Error {
                message: warnings.join("; "),
            };
        }
        ok(
            format!(
                "Sent the changed profile '{profile}' to {} device(s)",
                replay.succeeded.len()
            ),
            warnings,
        )
    }

    /// Build the controller list again and send all lighting again.
    fn redetect(&mut self) -> Result<Replay, String> {
        self.animator.stop();
        let shared = Arc::clone(&self.ctrls);
        let mut ctrls = lock(&shared);
        // Close the old handles before the drivers open the same nodes.
        drop(std::mem::take(&mut *ctrls));
        lock(self.animator.backoff()).clear();
        self.mode_keeper.clear();
        self.sdk_colors.store(false, Ordering::SeqCst);
        *ctrls = (self.detect)(&self.config)?;
        let mut replay = self.actions.replay(&mut ctrls, |_| true);
        self.note_results(&ctrls, &replay.succeeded, &replay.failed);
        if self.actions.has_absent_device(&ctrls) {
            replay.warnings.push(ABSENT_DEVICE.to_string());
        }
        if self.active_profile.is_none() && !replay.succeeded.is_empty() {
            self.active_profile = self.actions.last_label();
        }
        drop(ctrls);
        self.watch_endpoints();
        Ok(replay)
    }

    /// Detect the controllers again after a hotplug, permission or resume event.
    /// Returns false when the detection failed.
    fn rescan(&mut self) -> bool {
        let result = self.redetect();
        self.reconcile();
        match result {
            Ok(replay) => {
                println!(
                    "[daemon] {} controller(s) after rescan. Lighting sent again to {}.",
                    lock(&self.view).devices.len(),
                    replay.succeeded.len()
                );
                for w in self.useful_warnings(replay.warnings) {
                    eprintln!("[daemon] warning: {w}");
                }
                true
            }
            Err(e) => {
                eprintln!("[daemon] rescan failed: {e}");
                false
            }
        }
    }

    /// Add the network controllers that answer now, and send their lighting.
    fn add_connected_endpoints(&mut self) {
        let found = self.endpoints.take_connected();
        if !found.is_empty() {
            self.add_controllers(found);
        }
    }

    fn add_controllers(&mut self, mut found: Controllers) {
        self.animator.stop();
        {
            let mut ctrls = lock(&self.ctrls);
            // Add them at the end, so the current indices do not change.
            let first = ctrls.len();
            ctrls.append(&mut found);
            let replay = self.actions.replay(&mut ctrls, |i| i >= first);
            self.note_results(&ctrls, &replay.succeeded, &replay.failed);
            println!(
                "[daemon] added {} network controller(s)",
                ctrls.len() - first
            );
        }
        self.reconcile();
    }

    /// The software animation applies the luminosity to hardware modes, so the
    /// "cannot be applied" warnings are wrong while it runs.
    fn useful_warnings(&self, mut warnings: Vec<String>) -> Vec<String> {
        if self.animator.is_running() {
            warnings.retain(|w| !w.contains("cannot be applied"));
        }
        warnings
    }

    /// True when a new level needs no restart of the animation, because the
    /// animation drives all LEDs that the action list controls.
    fn can_dim_live(&self, luminosity: u8) -> bool {
        (1..100).contains(&luminosity)
            && self.animator.is_running()
            && self.actions.animation_plan(&lock(&self.ctrls)).complete
    }

    fn handle(&mut self, req: DaemonRequest) -> (DaemonResponse, WatchUpdate) {
        if let Some(resp) = lock(&self.view).answer(&req) {
            return (resp, WatchUpdate::Keep);
        }
        if let DaemonRequest::SetLuminosity { luminosity, curve } = req {
            if self.can_dim_live(luminosity) {
                self.config.luminosity_curve = curve;
                self.active_luminosity = luminosity;
                self.actions.set_level(Level { luminosity, curve });
                self.animator.set_level(luminosity, curve);
                let mut view = lock(&self.view);
                view.luminosity = luminosity;
                view.curve = curve;
                let message = format!("Set luminosity to {luminosity}% (software dimming)");
                return (ok(message, Vec::new()), WatchUpdate::Keep);
            }
        }

        if let DaemonRequest::ProfileChanged { profile } = &req {
            return (self.profile_changed(profile), WatchUpdate::Keep);
        }

        self.animator.stop();
        let mut watch = WatchUpdate::Keep;
        let mut resp = match req {
            DaemonRequest::ApplyProfile {
                profile,
                luminosity,
                curve,
                device,
                zone,
            } => {
                self.config.luminosity_curve = curve;
                self.apply(Lighting::Profile(profile), luminosity, curve, device, zone)
            }
            DaemonRequest::ApplyGradient {
                palette,
                cycle_leds,
                animate,
                luminosity,
                curve,
                device,
                zone,
            } => {
                let lighting = Lighting::Gradient {
                    palette,
                    cycle_leds,
                    animate,
                };
                self.apply(lighting, Some(luminosity), curve, device, zone)
            }
            DaemonRequest::SetColor {
                color,
                luminosity,
                curve,
                device,
                zone,
            } => self.apply(
                Lighting::Color(color),
                Some(luminosity),
                curve,
                device,
                zone,
            ),
            DaemonRequest::SetMode {
                mode,
                color,
                luminosity,
                device,
            } => {
                let curve = self.config.luminosity_curve;
                let lighting = Lighting::Mode { mode, color };
                self.apply(lighting, luminosity, curve, device, None)
            }
            DaemonRequest::SetLuminosity { luminosity, curve } => {
                self.set_luminosity(luminosity, curve)
            }
            DaemonRequest::ReloadDevices => {
                self.config = AppConfig::load_from(&self.config_path);
                match self.redetect() {
                    Ok(mut replay) => {
                        watch = WatchUpdate::Rebaseline;
                        let shared = Arc::clone(&self.ctrls);
                        let ctrls = lock(&shared);
                        let controlled = self.actions.controlled(&ctrls);
                        replay.warnings.extend(self.claim(&ctrls, &controlled));
                        let count = ctrls.len();
                        ok(format!("Reloaded {count} controller(s)"), replay.warnings)
                    }
                    Err(message) => {
                        watch = WatchUpdate::Invalidate;
                        DaemonResponse::Error { message }
                    }
                }
            }
            DaemonRequest::ResizeZone { device, zone, size } => {
                let mut ctrls = lock(&self.ctrls);
                match resize_and_persist(
                    &mut ctrls,
                    &mut self.config,
                    &self.config_path,
                    device,
                    zone,
                    size,
                ) {
                    // The new LEDs keep their old state until they get data.
                    Ok(message) => {
                        let replay = self.actions.replay(&mut ctrls, |i| i == device);
                        ok(message, replay.warnings)
                    }
                    Err(message) => DaemonResponse::Error { message },
                }
            }
            DaemonRequest::Shutdown => return (ok("The daemon stops now.", Vec::new()), watch),
            // The code above handles these requests.
            DaemonRequest::Ping
            | DaemonRequest::List
            | DaemonRequest::Status
            | DaemonRequest::ProfileChanged { .. } => ok("", Vec::new()),
        };
        self.reconcile();
        if let DaemonResponse::Ok { warnings, .. } = &mut resp {
            *warnings = self.useful_warnings(std::mem::take(warnings));
        }
        (resp, watch)
    }
}

/// Permit one daemon for each socket. The operating system releases the lock
/// when the process ends. The file stays, because a daemon that deletes it can
/// let two other daemons run.
#[cfg(unix)]
fn instance_lock(socket_path: &Path) -> Result<std::fs::File, String> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let mut path = socket_path.as_os_str().to_owned();
    path.push(".lock");
    let path = PathBuf::from(path);
    let failed = |e: std::io::Error| format!("cannot lock {}: {e}", path.display());
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&path)
        .map_err(failed)?;
    // SAFETY: `file` owns a valid descriptor during the call.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let e = std::io::Error::last_os_error();
        if e.kind() == std::io::ErrorKind::WouldBlock {
            return Err(already_running(socket_path));
        }
        return Err(failed(e));
    }
    Ok(file)
}

fn already_running(socket_path: &Path) -> String {
    format!(
        "another argbfy daemon is already running on {}",
        socket_path.display()
    )
}

/// Read one request. Answer it here if it only reads the state. If not, send it
/// to the main loop.
fn serve_client(
    mut stream: ClientStream,
    token: Option<&str>,
    view: &Mutex<StatusView>,
    requests: &Sender<(ClientStream, DaemonRequest)>,
) {
    let _ = stream.set_read_timeout(Some(CLIENT_TIMEOUT));
    let _ = stream.set_write_timeout(Some(CLIENT_TIMEOUT));
    let mut line = String::new();
    let read = BufReader::new((&stream).take(MAX_REQUEST_BYTES)).read_line(&mut line);
    if read.is_err() || line.trim().is_empty() {
        return;
    }
    let answer = if token.is_some_and(|t| !request_has_token(&line, t)) {
        Some(DaemonResponse::Error {
            message: "The request does not have the token of the daemon. Use the same user account and the same ARGBfy version as the daemon.".to_string(),
        })
    } else {
        match serde_json::from_str::<DaemonRequest>(&line) {
            Err(e) => Some(DaemonResponse::Error {
                message: format!("invalid request: {e}"),
            }),
            Ok(req) => {
                let answer = lock(view).answer(&req);
                if answer.is_none() {
                    if let Ok(copy) = stream.try_clone() {
                        let _ = requests.send((copy, req));
                    }
                }
                answer
            }
        }
    };
    if let Some(answer) = answer {
        let _ = write_resp(&mut stream, &answer);
    }
}

pub fn run(
    socket_path: &Path,
    config: AppConfig,
    startup_profile: Option<&str>,
) -> Result<(), String> {
    #[cfg(unix)]
    let _instance = instance_lock(socket_path)?;
    // Never take the socket (and the HID handles) from a live daemon. A daemon
    // of an older version does not hold the lock.
    if daemon_present_at(socket_path) {
        return Err(already_running(socket_path));
    }
    #[cfg(unix)]
    let _ = std::fs::remove_file(socket_path);
    // Bind before detection, so a second daemon fails here before it opens any
    // device, and clients can connect while detection runs.
    #[cfg(unix)]
    let listener = UnixListener::bind(socket_path).map_err(|e| e.to_string())?;
    #[cfg(not(unix))]
    let listener =
        TcpListener::bind(("127.0.0.1", argbfy_core::ipc::DEFAULT_TCP_PORT)).map_err(|e| {
            format!(
                "cannot listen on 127.0.0.1:{}: {e}. Another daemon may run.",
                argbfy_core::ipc::DEFAULT_TCP_PORT
            )
        })?;
    #[cfg(unix)]
    let token: Option<String> = None;
    #[cfg(not(unix))]
    let token = {
        let path = argbfy_core::ipc::token_path();
        let token = argbfy_core::ipc::create_token_file(&path)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        Some(token)
    };

    // Install newly added built-in profiles and backfill legacy categories.
    if let Err(e) = argbfy_core::profile::sync_builtin_profiles() {
        eprintln!("warning: could not sync built-in profiles: {e}");
    }
    let mut daemon = Daemon::new(config, AppConfig::config_path(), Box::new(detect_direct))?;
    daemon.takeover = DynamicLighting::system().map(Takeover::new);
    let registry = DriverRegistry::new();
    let probes = WatchTransportsOwned::new();
    let mut watcher = ResourceWatcher::new();
    record_watch_baseline(&mut watcher, probes.as_ref(), &registry, &daemon);
    if daemon.config.openrgb_sdk_server {
        let port = daemon.config.openrgb_sdk_port;
        // A client write stops the software animation, so the animation does not
        // replace the client colors.
        let generation = daemon.animator.generation();
        let sdk_colors = Arc::clone(&daemon.sdk_colors);
        match argbfy_core::openrgb_sdk::spawn_sdk_server_with_hook(
            port,
            Arc::clone(&daemon.ctrls),
            Arc::new(move || {
                generation.fetch_add(1, Ordering::SeqCst);
                sdk_colors.store(true, Ordering::SeqCst);
            }),
        ) {
            Ok(_) => println!("[daemon] OpenRGB SDK server listening on 127.0.0.1:{port}"),
            Err(e) => eprintln!("[daemon] OpenRGB SDK server failed on port {port}: {e}"),
        }
    }
    println!(
        "argbfy daemon starting on {} ({} controller(s) detected)",
        socket_path.display(),
        lock(&daemon.ctrls).len()
    );
    let startup = startup_profile
        .map(str::to_string)
        .or_else(|| daemon.config.startup_profile.clone());
    if let Some(profile) = startup {
        daemon.startup(&profile);
    }

    // Accept on a helper thread so the main loop can also watch for hotplug,
    // late permission grants (logind uaccess after login) and resume.
    let (tx, requests) = channel();
    let view = Arc::clone(&daemon.view);
    std::thread::Builder::new()
        .name("argbfy-ipc-accept".into())
        .spawn(move || {
            for stream in listener.incoming() {
                match stream {
                    Ok(stream) => {
                        // Use one thread for each client, so a client that sends
                        // nothing never delays the others.
                        let (tx, view, token) = (tx.clone(), Arc::clone(&view), token.clone());
                        let _ = std::thread::Builder::new()
                            .name("argbfy-ipc-read".into())
                            .spawn(move || serve_client(stream, token.as_deref(), &view, &tx));
                    }
                    Err(e) => {
                        eprintln!("[daemon] accept error: {e}");
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            }
        })
        .map_err(|e| format!("cannot start IPC accept thread: {e}"))?;

    let mut last_watch = Instant::now();
    loop {
        if last_watch.elapsed() >= WATCH_INTERVAL {
            last_watch = Instant::now();
            let reason = probes
                .as_ref()
                .and_then(|p| watcher.poll(&registry, &p.borrow(), &daemon.config));
            if let Some(reason) = reason {
                println!("[daemon] rescanning controllers: {reason}");
                if daemon.rescan() {
                    record_watch_baseline(&mut watcher, probes.as_ref(), &registry, &daemon);
                } else {
                    watcher.invalidate();
                }
            }
            daemon.add_connected_endpoints();
            daemon.watch_dynamic_lighting();
            if daemon.config.openrgb_sdk_server {
                // An SDK client changes the controllers directly.
                daemon.publish();
            }
        }
        daemon.reassert_if_due();
        let mut wait = WATCH_INTERVAL.saturating_sub(last_watch.elapsed());
        if let Some(due) = daemon.takeover.as_ref().and_then(Takeover::next_due) {
            wait = wait.min(due.saturating_duration_since(Instant::now()));
        }
        let (mut stream, req) = match requests.recv_timeout(wait.max(Duration::from_millis(10))) {
            Ok(request) => request,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let stop = matches!(req, DaemonRequest::Shutdown);
        let (resp, watch) = daemon.handle(req);
        match watch {
            WatchUpdate::Keep => {}
            WatchUpdate::Rebaseline => {
                record_watch_baseline(&mut watcher, probes.as_ref(), &registry, &daemon);
            }
            WatchUpdate::Invalidate => watcher.invalidate(),
        }
        let _ = write_resp(&mut stream, &resp);
        if stop {
            break;
        }
    }

    daemon.animator.stop();
    #[cfg(unix)]
    let _ = std::fs::remove_file(socket_path);
    #[cfg(not(unix))]
    let _ = std::fs::remove_file(argbfy_core::ipc::token_path());
    Ok(())
}

pub fn detect_direct(config: &AppConfig) -> Result<Controllers, String> {
    let transport = HidApiTransport::new().map_err(|e| e.to_string())?;
    Ok(DriverRegistry::new().detect_all(&transport, config))
}

/// Probing transports for the hotplug watcher (separate from controller handles).
struct WatchTransportsOwned {
    hid: HidApiTransport,
    smbus: Box<dyn argbfy_core::transport::SmbusTransport>,
    sysfs: argbfy_core::transport::LinuxSysfsTransport,
}

impl WatchTransportsOwned {
    fn new() -> Option<Self> {
        Some(Self {
            hid: HidApiTransport::new().ok()?,
            smbus: argbfy_core::transport::default_smbus_transport(),
            sysfs: argbfy_core::transport::LinuxSysfsTransport::new(),
        })
    }

    fn borrow(&self) -> WatchTransports<'_> {
        WatchTransports {
            hid: &self.hid,
            smbus: self.smbus.as_ref(),
            sysfs: &self.sysfs,
        }
    }
}

/// Record the watcher baseline for the controllers the daemon now holds and log
/// devices that are present but cannot be opened yet.
fn record_watch_baseline(
    watcher: &mut ResourceWatcher,
    probes: Option<&WatchTransportsOwned>,
    registry: &DriverRegistry,
    daemon: &Daemon,
) {
    let Some(probes) = probes else {
        return;
    };
    let held: HashSet<String> = lock(&daemon.ctrls)
        .iter()
        .map(|c| c.info().location.clone())
        .collect();
    watcher.record_scan(registry, &probes.borrow(), &daemon.config, &held);
    let waiting = watcher.inaccessible();
    lock(&daemon.view).inaccessible.clone_from(&waiting);
    if !waiting.is_empty() {
        eprintln!(
            "[daemon] cannot open yet: {}. The daemon tries again every 2 seconds. If this continues, install the rules from 'argbfy udev --connected'. For i2c, use 'argbfy udev --smbus'.",
            waiting.join(", ")
        );
    }
}

fn write_resp(stream: &mut impl Write, resp: &DaemonResponse) -> std::io::Result<()> {
    let encoded = serde_json::to_string(resp)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    stream.write_all(encoded.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Call, Log, MemoryLighting, MockCtrl};
    use argbfy_core::color::Rgb;

    const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };
    const BLUE: Rgb = Rgb { r: 0, g: 0, b: 255 };
    const LINEAR: LuminosityCurve = LuminosityCurve::Linear;

    /// A daemon whose controllers a test can connect and disconnect.
    struct Bench {
        daemon: Daemon,
        plugged: Arc<Mutex<Vec<MockCtrl>>>,
        dir: PathBuf,
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Bench {
        fn new(name: &str, ctrls: Vec<MockCtrl>) -> Self {
            let dir = std::env::temp_dir().join(format!("argbfy-d-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let plugged = Arc::new(Mutex::new(ctrls));
            let source = Arc::clone(&plugged);
            let detect = move |_: &AppConfig| {
                let list = source.lock().unwrap();
                Ok(list.iter().map(|c| c.clone().build().0).collect())
            };
            let daemon = Daemon::new(
                AppConfig::default(),
                dir.join("config.toml"),
                Box::new(detect),
            );
            Self {
                daemon: daemon.unwrap(),
                plugged,
                dir,
            }
        }

        fn plug(&self, ctrls: Vec<MockCtrl>) {
            *self.plugged.lock().unwrap() = ctrls;
        }

        fn ok(&mut self, req: DaemonRequest) -> (String, Vec<String>) {
            match self.daemon.handle(req).0 {
                DaemonResponse::Ok { message, warnings } => (message, warnings),
                other => panic!("{other:?}"),
            }
        }
    }

    fn color(color: Rgb, device: Option<usize>, zone: Option<usize>) -> DaemonRequest {
        DaemonRequest::SetColor {
            color,
            luminosity: 100,
            curve: LINEAR,
            device,
            zone,
        }
    }

    fn luminosity(luminosity: u8) -> DaemonRequest {
        DaemonRequest::SetLuminosity {
            luminosity,
            curve: LINEAR,
        }
    }

    fn profile(name: &str, device: Option<usize>) -> DaemonRequest {
        DaemonRequest::ApplyProfile {
            profile: name.into(),
            luminosity: None,
            curve: LINEAR,
            device,
            zone: None,
        }
    }

    fn log_of(ctrl: &MockCtrl) -> Log {
        ctrl.clone().build().1
    }

    fn leds(zone: usize, c: Rgb) -> Call {
        Call::Leds(zone, vec![c; 2])
    }

    #[test]
    fn a_new_command_sends_the_mode_again() {
        let (a, b) = (MockCtrl::usb("A"), MockCtrl::usb("B"));
        let (log_a, log_b) = (log_of(&a), log_of(&b));
        let mut t = Bench::new("reacquire", vec![a, b]);
        t.ok(color(RED, None, None));
        t.daemon.mode_keeper.clear();
        t.ok(color(RED, Some(1), None));
        assert_eq!((log_a.reacquired(), log_b.reacquired()), (1, 2));
        t.daemon.mode_keeper.clear();
        t.ok(luminosity(50));
        t.ok(luminosity(40));
        t.ok(luminosity(30));
        // The steps of a slider send the mode one time only.
        assert_eq!((log_a.reacquired(), log_b.reacquired()), (2, 3));
    }

    #[test]
    fn a_command_takes_the_controller_from_dynamic_lighting_and_repeats() {
        let a = MockCtrl::usb("A");
        let log = log_of(&a);
        let mut t = Bench::new("takeover", vec![a]);
        let store = MemoryLighting::new("daemon", 1);
        t.daemon.takeover = Some(Takeover::new(store.lighting()));
        t.daemon.watch_dynamic_lighting();
        assert_eq!(store.value(), Some(1), "no command, so no change");

        let (_, warnings) = t.ok(color(RED, None, None));
        assert!(warnings.is_empty());
        assert_eq!(store.value(), Some(0));
        assert_eq!(log.take(), [leds(0, RED)]);
        t.daemon.reassert_if_due();
        assert_eq!(log.calls(), 0, "too early");
        t.daemon.reassert();
        assert_eq!(log.take(), [leds(0, RED)]);
        assert_eq!(log.reacquired(), 2);
    }

    #[test]
    fn a_repeat_keeps_the_colors_of_an_sdk_client() {
        let a = MockCtrl::usb("A");
        let log = log_of(&a);
        let mut t = Bench::new("repeat-sdk", vec![a]);
        t.ok(color(RED, None, None));
        log.take();
        t.daemon.sdk_colors.store(true, Ordering::SeqCst);
        t.daemon.reassert();
        // The next colors of the client need the mode.
        assert_eq!((log.calls(), log.reacquired()), (0, 2));
        // After a rescan, the LEDs show the lighting of ARGBfy again.
        t.daemon.rescan();
        assert!(!t.daemon.sdk_colors.load(Ordering::SeqCst));
    }

    #[test]
    fn a_command_warns_when_the_user_does_not_permit_the_takeover() {
        let mut t = Bench::new("permit", vec![MockCtrl::usb("A")]);
        let store = MemoryLighting::new("permit", 1);
        t.daemon.takeover = Some(Takeover::new(store.lighting()));
        t.daemon.config.take_dynamic_lighting = false;
        let (_, warnings) = t.ok(color(RED, None, None));
        assert_eq!(warnings, [crate::takeover::WINDOWS_CONTROLS]);
        assert_eq!(store.value(), Some(1));
    }

    #[test]
    fn a_repeat_does_not_restart_a_full_animation() {
        let a = MockCtrl::usb("A");
        let log = log_of(&a);
        let mut t = Bench::new("repeat-anim", vec![a]);
        t.ok(profile("Candle Flicker", None));
        let generation = t.daemon.animator.generation();
        let before = generation.load(Ordering::SeqCst);
        t.daemon.reassert();
        assert_eq!(generation.load(Ordering::SeqCst), before);
        assert_eq!(log.reacquired(), 2);
    }

    #[test]
    fn lighting_goes_back_to_the_controller_that_returns() {
        let (a, b, c) = (MockCtrl::usb("A"), MockCtrl::usb("B"), MockCtrl::usb("C"));
        let (log_b, log_c) = (log_of(&b), log_of(&c));
        let mut t = Bench::new("return", vec![a.clone(), b.clone(), c.clone()]);
        t.ok(color(RED, Some(1), None));
        assert_eq!(log_b.take(), vec![leds(0, RED)]);

        // B disconnects, so C gets index 1. Requests continue.
        t.plug(vec![a.clone(), c.clone()]);
        assert!(t.daemon.rescan());
        t.daemon.handle(DaemonRequest::Ping);
        t.daemon.handle(DaemonRequest::Status);
        let (_, warnings) = t.ok(luminosity(100));
        assert_eq!(warnings, vec![ABSENT_DEVICE.to_string()]);

        t.plug(vec![a, b, c]);
        assert!(t.daemon.rescan());
        assert_eq!(log_b.take(), vec![leds(0, RED)]);
        assert_eq!(log_c.calls(), 0);
    }

    #[test]
    fn each_controller_and_zone_keeps_its_lighting_after_a_rescan() {
        let (a, b) = (MockCtrl::usb("A").zones(2), MockCtrl::usb("B"));
        let (log_a, log_b) = (log_of(&a), log_of(&b));
        let mut t = Bench::new("list", vec![a, b]);
        t.ok(color(BLUE, None, None));
        t.ok(color(RED, Some(0), None));
        t.ok(color(BLUE, Some(0), Some(1)));
        t.ok(DaemonRequest::SetColor {
            color: Rgb::WHITE,
            luminosity: 20,
            curve: LINEAR,
            device: Some(1),
            zone: None,
        });
        log_a.take();
        log_b.take();
        assert!(t.daemon.rescan());
        // The daemon does not send the overridden commands again.
        assert_eq!(
            log_a.take(),
            vec![leds(0, RED), leds(1, RED), leds(1, BLUE)]
        );
        let gray = Rgb::new(51, 51, 51);
        assert_eq!(log_b.take(), vec![leds(0, gray)]);

        // One slider changes all controllers.
        t.ok(luminosity(0));
        assert_eq!(log_a.take().last(), Some(&leds(1, Rgb::BLACK)));
        assert_eq!(log_b.take(), vec![leds(0, Rgb::BLACK)]);

        // A command for all controllers replaces the list.
        t.ok(color(RED, None, None));
        log_a.take();
        log_b.take();
        assert!(t.daemon.rescan());
        assert_eq!(log_a.take(), vec![leds(0, RED), leds(1, RED)]);
        assert_eq!(log_b.take(), vec![leds(0, RED)]);
    }

    #[test]
    fn equal_controllers_without_a_serial_stay_separate() {
        let (a, b) = (MockCtrl::usb(""), MockCtrl::usb(""));
        let (log_a, log_b) = (log_of(&a), log_of(&b));
        let mut t = Bench::new("twins", vec![a, b]);
        t.ok(color(RED, Some(0), None));
        t.ok(color(BLUE, Some(1), None));
        log_a.take();
        log_b.take();
        assert!(t.daemon.rescan());
        assert_eq!(log_a.take(), vec![leds(0, RED)]);
        assert_eq!(log_b.take(), vec![leds(0, BLUE)]);
    }

    #[test]
    fn software_effect_continues_when_a_different_target_changes() {
        let a = MockCtrl::usb("A").zones(2);
        let mut t = Bench::new("anim", vec![a, MockCtrl::usb("B")]);
        t.ok(profile("Candle Flicker", Some(0)));
        t.ok(color(RED, Some(1), None));
        t.ok(color(RED, Some(0), Some(1)));
        assert!(t.daemon.animator.is_running());
        let plan = t.daemon.actions.animation_plan(&lock(&t.daemon.ctrls));
        assert_eq!(plan.targets.len(), 1);
        assert_eq!(plan.targets[0].device, 0);
        assert_eq!(plan.targets[0].zones, vec![0]);
        assert!(!plan.complete, "a restart must dim the solid colors");
        assert!(!t.daemon.can_dim_live(50));

        t.ok(profile("Candle Flicker", None));
        assert!(t.daemon.can_dim_live(50));
        let (message, _) = t.ok(luminosity(50));
        assert!(message.contains("software dimming"), "{message}");
        t.ok(color(RED, None, None));
        assert!(!t.daemon.animator.is_running());
    }

    #[test]
    fn native_effect_uses_the_hardware_unless_it_must_dim() {
        let a = MockCtrl::usb("A").mode("Rainbow");
        let log = log_of(&a);
        let mut t = Bench::new("native", vec![a]);
        let rainbow = |luminosity| DaemonRequest::SetMode {
            mode: "Rainbow".into(),
            color: None,
            luminosity: Some(luminosity),
            device: None,
        };
        t.ok(rainbow(100));
        assert!(!t.daemon.animator.is_running());
        assert_eq!(
            log.take(),
            vec![Call::Mode("Rainbow".into(), None, Some(100))]
        );
        let (_, warnings) = t.ok(rainbow(40));
        assert!(t.daemon.animator.is_running());
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn failed_controller_does_not_stop_the_others() {
        let bad = MockCtrl::network("kasa").failing();
        let good = MockCtrl::usb("B");
        let (log_bad, log_good) = (log_of(&bad), log_of(&good));
        let mut t = Bench::new("fail", vec![bad, good]);
        let (message, warnings) = t.ok(color(RED, None, None));
        assert!(message.ends_with("on 1 device(s)"), "{message}");
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].starts_with("Mock net: "), "{warnings:?}");
        assert_eq!(log_good.take(), vec![leds(0, RED)]);
        assert_eq!(t.daemon.active_profile.as_deref(), Some("Color #FF0000"));

        // The slider does not wait for the offline light again.
        log_bad.take();
        let (_, warnings) = t.ok(luminosity(0));
        assert_eq!(log_bad.calls(), 0);
        assert!(warnings[0].contains("no answer"), "{warnings:?}");
        assert_eq!(log_good.take(), vec![leds(0, Rgb::BLACK)]);

        // One explicit device returns its error, and the list does not change.
        let (resp, _) = t.daemon.handle(color(BLUE, Some(0), None));
        assert!(matches!(resp, DaemonResponse::Error { .. }));
        // The light answers again.
        log_bad.set_failing(false);
        log_bad.take();
        assert!(t.daemon.rescan());
        assert_eq!(log_bad.take(), vec![leds(0, Rgb::BLACK)]);
    }

    #[test]
    fn mode_that_one_controller_does_not_have_is_a_warning() {
        let first = MockCtrl::usb("A");
        let second = MockCtrl::usb("B").mode("Special");
        let mut t = Bench::new("mode", vec![first, second]);
        let special = |device| DaemonRequest::SetMode {
            mode: "Special".into(),
            color: None,
            luminosity: Some(100),
            device,
        };
        let (_, warnings) = t.ok(special(None));
        assert_eq!(warnings.len(), 1);
        let (resp, _) = t.daemon.handle(special(Some(0)));
        assert!(matches!(resp, DaemonResponse::Error { .. }));
    }

    #[test]
    fn luminosity_without_lighting_writes_nothing() {
        let a = MockCtrl::usb("A");
        let log = log_of(&a);
        let mut t = Bench::new("lum", vec![a]);
        let (message, _) = t.ok(luminosity(50));
        assert!(message.contains("saved"), "{message}");
        assert_eq!(log.calls(), 0);
        t.ok(profile("Pure White", None));
        assert_eq!(log.take(), vec![leds(0, Rgb::new(128, 128, 128))]);

        // Dark Zero does not change the luminosity setting.
        t.ok(profile("Dark Zero", None));
        assert_eq!(log.take(), vec![leds(0, Rgb::BLACK)]);
        assert_eq!(t.daemon.active_luminosity, 50);
    }

    #[test]
    fn startup_profile_waits_for_late_controllers() {
        let a = MockCtrl::usb("A");
        let log = log_of(&a);
        let mut t = Bench::new("startup", Vec::new());
        t.daemon.startup("Pure White");
        assert_eq!(t.daemon.active_profile, None);
        t.plug(vec![a]);
        assert!(t.daemon.rescan());
        assert_eq!(log.take(), vec![leds(0, Rgb::WHITE)]);
        assert_eq!(t.daemon.active_profile.as_deref(), Some("Pure White"));
    }

    #[test]
    fn new_leds_get_the_lighting_after_a_resize() {
        let a = MockCtrl::usb("A");
        let log = log_of(&a);
        let mut t = Bench::new("resize", vec![a]);
        t.ok(color(RED, None, None));
        log.take();
        t.ok(DaemonRequest::ResizeZone {
            device: 0,
            zone: 0,
            size: 5,
        });
        assert_eq!(log.take(), vec![Call::Leds(0, vec![RED; 5])]);
        let saved = AppConfig::load_from(&t.daemon.config_path);
        assert_eq!(saved.zone_sizes["0001:0002:A"], vec![5]);
    }

    #[test]
    fn late_network_controller_gets_its_lighting() {
        let a = MockCtrl::usb("A");
        let (light, log) = MockCtrl::network("wled-http").build();
        let log_a = log_of(&a);
        let mut t = Bench::new("late", vec![a]);
        t.ok(color(RED, None, None));
        log_a.take();
        t.daemon.add_controllers(vec![light]);
        assert_eq!(log.take(), vec![leds(0, RED)]);
        assert_eq!(log_a.calls(), 0, "no change for the other controllers");
        assert_eq!(lock(&t.daemon.view).devices.len(), 2);
    }

    #[cfg(unix)]
    fn exchange(token: Option<&str>, line: &str) -> (Option<DaemonResponse>, usize) {
        let (client, server) = ClientStream::pair().unwrap();
        (&client).write_all(line.as_bytes()).unwrap();
        (&client).write_all(b"\n").unwrap();
        let (tx, rx) = channel();
        // No main loop runs, so only the client thread can answer.
        serve_client(server, token, &Mutex::new(StatusView::default()), &tx);
        let forwarded = rx.try_iter().count();
        let mut answer = String::new();
        BufReader::new(&client).read_line(&mut answer).unwrap();
        (serde_json::from_str(&answer).ok(), forwarded)
    }

    #[cfg(unix)]
    #[test]
    fn ping_is_answered_without_the_main_loop() {
        let (resp, forwarded) = exchange(None, r#"{"op":"ping"}"#);
        assert!(matches!(resp, Some(DaemonResponse::Pong { .. })));
        assert_eq!(forwarded, 0);
        let (resp, forwarded) = exchange(None, r#"{"op":"reload_devices"}"#);
        assert!(resp.is_none());
        assert_eq!(forwarded, 1);
    }

    #[cfg(unix)]
    #[test]
    fn request_without_the_token_is_refused() {
        for line in [
            r#"{"op":"shutdown"}"#,
            r#"{"op":"shutdown","token":"wrong"}"#,
            r#"{"op":"status"}"#,
        ] {
            let (resp, forwarded) = exchange(Some("secret"), line);
            assert!(matches!(resp, Some(DaemonResponse::Error { .. })), "{line}");
            assert_eq!(forwarded, 0, "{line}");
        }
        let (_, forwarded) = exchange(Some("secret"), r#"{"op":"shutdown","token":"secret"}"#);
        assert_eq!(forwarded, 1);
    }

    #[cfg(unix)]
    #[test]
    fn only_one_daemon_holds_the_instance_lock() {
        let socket = std::env::temp_dir().join(format!("argbfy-lock-{}.sock", std::process::id()));
        let first = instance_lock(&socket).unwrap();
        let err = instance_lock(&socket).unwrap_err();
        assert!(err.contains("already running"), "{err}");
        drop(first);
        assert!(instance_lock(&socket).is_ok());
        let _ = std::fs::remove_file(socket.with_extension("sock.lock"));
    }

    #[test]
    fn zone_that_does_not_exist_is_an_error_and_not_a_panic() {
        let mut t = Bench::new("zone", vec![MockCtrl::usb("A").mode("Rainbow")]);
        let response = t.daemon.handle(DaemonRequest::ApplyProfile {
            profile: "motherboard-default".into(),
            luminosity: None,
            curve: LINEAR,
            device: Some(0),
            zone: Some(9),
        });
        assert!(matches!(response.0, DaemonResponse::Error { .. }));
    }

    #[test]
    fn publish_shows_a_change_from_an_sdk_client() {
        let mut t = Bench::new("sdk", vec![MockCtrl::usb("A")]);
        let size = t.daemon.ctrls.lock().unwrap()[0].zones()[0].leds_count;
        t.daemon.ctrls.lock().unwrap()[0]
            .resize_zone(0, size + 5)
            .unwrap();
        t.daemon.publish();
        assert_eq!(
            t.daemon.view.lock().unwrap().devices[0].zones[0].leds_count,
            size + 5
        );
        t.ok(color(RED, None, None));
    }

    fn gradient(animate: bool, luminosity: u8, zone: Option<usize>) -> DaemonRequest {
        DaemonRequest::ApplyGradient {
            palette: vec![RED, BLUE],
            cycle_leds: 12,
            animate,
            luminosity,
            curve: LINEAR,
            device: Some(0),
            zone,
        }
    }

    #[test]
    fn animated_gradient_moves_and_a_still_gradient_does_not() {
        let a = MockCtrl::usb("A");
        let log = log_of(&a);
        let mut t = Bench::new("grad", vec![a]);
        t.ok(gradient(false, 100, None));
        assert!(!t.daemon.animator.is_running());
        t.ok(gradient(true, 0, None));
        assert!(!t.daemon.animator.is_running(), "0% is off");
        log.take();

        t.ok(gradient(true, 100, None));
        assert!(t.daemon.animator.is_running());
        let end = Instant::now() + Duration::from_secs(10);
        while log.calls() < 4 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut frames = log.take();
        assert!(frames.len() >= 4, "{frames:?}");
        // The animation starts with no jump. The first frame can be some
        // milliseconds late.
        let (Call::Leds(0, still), Call::Leds(0, first)) = (&frames[0], &frames[1]) else {
            panic!("{frames:?}");
        };
        for (a, b) in still.iter().zip(first) {
            assert!(a.r.abs_diff(b.r) <= 40, "{still:?} {first:?}");
        }
        frames.dedup();
        assert!(frames.len() >= 3, "{frames:?}");

        // The slider dims the running animation, and does not restart it.
        let (message, _) = t.ok(luminosity(50));
        assert!(message.contains("software dimming"), "{message}");
        t.ok(gradient(false, 100, None));
        assert!(!t.daemon.animator.is_running());
    }

    #[test]
    fn animated_gradient_on_one_zone_keeps_the_other_zone() {
        let mut t = Bench::new("grad-zone", vec![MockCtrl::usb("A").zones(2)]);
        t.ok(color(RED, None, None));
        t.ok(gradient(true, 100, Some(1)));
        let plan = t.daemon.actions.animation_plan(&lock(&t.daemon.ctrls));
        assert_eq!(plan.targets.len(), 1);
        assert_eq!(plan.targets[0].zones, vec![1]);
        assert!(!plan.complete);
    }

    #[test]
    fn changed_profile_goes_only_to_the_controllers_that_show_it() {
        let (a, b) = (MockCtrl::usb("A"), MockCtrl::usb("B"));
        let (log_a, log_b) = (log_of(&a), log_of(&b));
        let mut t = Bench::new("changed", vec![a, b]);
        t.ok(color(RED, Some(1), None));
        t.ok(profile("Pure White", Some(0)));
        log_a.take();
        log_b.take();
        let changed = |name: &str| DaemonRequest::ProfileChanged {
            profile: name.into(),
        };
        t.ok(changed("pure white"));
        assert_eq!(log_a.take(), vec![leds(0, Rgb::WHITE)]);
        assert_eq!(log_b.calls(), 0);
        assert_eq!(t.daemon.active_profile.as_deref(), Some("Pure White"));

        t.ok(changed("sunset"));
        assert_eq!(log_a.calls() + log_b.calls(), 0, "no controller shows it");
    }

    #[test]
    fn changed_profile_that_is_not_in_use_keeps_the_animation() {
        let mut t = Bench::new("changed-anim", vec![MockCtrl::usb("A")]);
        t.ok(profile("Candle Flicker", None));
        let before = t
            .daemon
            .animator
            .generation()
            .load(std::sync::atomic::Ordering::SeqCst);
        t.ok(DaemonRequest::ProfileChanged {
            profile: "sunset".into(),
        });
        let after = t
            .daemon
            .animator
            .generation()
            .load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(before, after);
    }
}
