//! Windows notification area icon.
//!
//! The icon belongs to a hidden window. All functions here run on the thread of
//! that window. The worker thread puts its events in a queue and posts a message.

use crate::backend::{Backend, Status, Target};
use crate::instance;
use crate::tray_state::{
    ordered_profiles, tray_profile_groups, View, LUMINOSITY_STEPS, REFRESH_INTERVAL,
};
use crate::win_daemon::run_cli;
use crate::worker::{Command, Event, Worker};
use argbfy_core::config::AppConfig;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_WARNING,
    NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIN_SELECT, NOTIFYICONDATAW,
    NOTIFYICON_VERSION_4,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, DestroyWindow, DispatchMessageW, GetMessageW, GetSystemMetrics, LoadImageW,
    PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow,
    SetTimer, TrackPopupMenu, TranslateMessage, ASFW_ANY, HICON, HMENU, IMAGE_ICON,
    LR_DEFAULTCOLOR, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MSG, SM_CXSMICON,
    SM_CYSMICON, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE, WM_CONTEXTMENU,
    WM_DESTROY, WM_ENDSESSION, WM_NULL, WM_TIMER, WNDCLASSW, WS_OVERLAPPED,
};

const WM_ICON: u32 = WM_APP + 1;
const WM_EVENT: u32 = WM_APP + 2;
/// The user selected the icon with the keyboard (`NINF_KEY` is 1).
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
const ICON_ID: u32 = 1;
const TIMER_ID: usize = 1;
/// Number of the icon in the program file. `build.rs` adds it.
const ICON_RESOURCE: usize = 1;

/// What a menu line does.
#[derive(Debug, Clone, PartialEq)]
enum Action {
    Open,
    Apply(String),
    Luminosity(u8),
    LightsOff,
    Reload,
    TakeDynamicLighting(bool),
    CheckUpdates,
    Quit,
}

#[derive(Debug, PartialEq)]
enum Item {
    Entry {
        label: String,
        checked: bool,
        /// A line without an action is only text.
        action: Option<Action>,
    },
    Submenu(String, Vec<Item>),
    Separator,
}

impl Item {
    fn new(label: &str, action: Action) -> Self {
        Self::checked(label, false, action)
    }

    fn checked(label: &str, checked: bool, action: Action) -> Self {
        Self::Entry {
            label: label.into(),
            checked,
            action: Some(action),
        }
    }
}

/// The same menu as on Linux, and the switch for Dynamic Lighting.
fn menu_items(view: &View, takes_dynamic_lighting: bool) -> Vec<Item> {
    let groups = tray_profile_groups(&view.profiles, view.active_profile.as_deref());
    let profiles = groups
        .into_iter()
        .map(|(category, entries)| {
            let active = entries.iter().any(|(_, checked)| *checked);
            let items = entries
                .into_iter()
                .map(|(name, checked)| Item::checked(&name, checked, Action::Apply(name.clone())))
                .collect();
            let mark = if active { "  *" } else { "" };
            Item::Submenu(format!("{category}{mark}"), items)
        })
        .collect();
    let levels = LUMINOSITY_STEPS
        .iter()
        .map(|&(value, label)| {
            Item::checked(label, view.luminosity == value, Action::Luminosity(value))
        })
        .collect();
    vec![
        Item::new("Open ARGBfy", Action::Open),
        Item::Separator,
        Item::Entry {
            label: view.header(),
            checked: false,
            action: None,
        },
        Item::Submenu("Quick Profiles".into(), profiles),
        Item::Submenu(format!("Luminosity ({}%)", view.luminosity), levels),
        Item::Separator,
        Item::new("Lights Off (Dark Zero)", Action::LightsOff),
        Item::new("Reload Controllers", Action::Reload),
        Item::checked(
            "Override Windows Dynamic Lighting",
            takes_dynamic_lighting,
            Action::TakeDynamicLighting(!takes_dynamic_lighting),
        ),
        Item::new("Check for Updates", Action::CheckUpdates),
        Item::Separator,
        Item::new("Quit", Action::Quit),
    ]
}

/// UTF-16 text with a zero at the end.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Text for a fixed field. Cut it at a character, and keep a zero at the end.
/// The result is a value, because the structure is packed on 32-bit Windows.
fn fixed_text<const N: usize>(text: &str) -> [u16; N] {
    let mut field = [0; N];
    let mut used = 0;
    for c in text.chars() {
        if used + c.len_utf16() >= N {
            break;
        }
        used += c.encode_utf16(&mut field[used..]).len();
    }
    field
}

/// Make a native menu. Entry `n` of `actions` has the command number `n + 1`.
fn native_menu(items: &[Item], actions: &mut Vec<Action>) -> HMENU {
    // SAFETY: each string stays valid during its call, and the menu handles come
    // from CreatePopupMenu. DestroyMenu of the root also destroys the submenus.
    unsafe {
        let menu = CreatePopupMenu();
        for item in items {
            match item {
                Item::Separator => {
                    AppendMenuW(menu, MF_SEPARATOR, 0, null());
                }
                Item::Submenu(label, children) => {
                    let child = native_menu(children, actions);
                    // "&" marks a shortcut key. Write it twice to show it.
                    let label = wide(&label.replace('&', "&&"));
                    AppendMenuW(menu, MF_POPUP, child as usize, label.as_ptr());
                }
                Item::Entry {
                    label,
                    checked,
                    action,
                } => {
                    let mut flags = MF_STRING;
                    if *checked {
                        flags |= MF_CHECKED;
                    }
                    let id = match action {
                        Some(action) => {
                            actions.push(action.clone());
                            actions.len()
                        }
                        None => {
                            flags |= MF_GRAYED;
                            0
                        }
                    };
                    let label = wide(&label.replace('&', "&&"));
                    AppendMenuW(menu, flags, id, label.as_ptr());
                }
            }
        }
        menu
    }
}

enum Message {
    Worker(Event),
    Problem(String),
}

/// Sends messages from other threads to the window.
#[derive(Clone)]
struct Mailbox {
    queue: Arc<Mutex<VecDeque<Message>>>,
    /// The window handle as a number, because a pointer cannot go to a thread.
    window: usize,
}

impl Mailbox {
    fn send(&self, message: Message) {
        self.queue
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push_back(message);
        // SAFETY: PostMessageW accepts a window that no longer exists.
        unsafe { PostMessageW(self.window as HWND, WM_EVENT, 0, 0) };
    }

    fn take(&self) -> VecDeque<Message> {
        std::mem::take(&mut *self.queue.lock().unwrap_or_else(|p| p.into_inner()))
    }
}

struct App {
    window: HWND,
    icon: HICON,
    /// Explorer sends this message when it starts again. Then the icon is absent.
    taskbar_created: u32,
    /// The icon is in the notification area.
    added: bool,
    worker: Worker,
    mailbox: Mailbox,
    view: View,
    /// Text that the icon shows when the pointer is on it.
    tip: String,
    refresh_runs: bool,
    /// Sequence number of the newest luminosity command.
    luminosity_seq: u64,
}

impl App {
    fn notify(&self, command: u32, fill: impl FnOnce(&mut NOTIFYICONDATAW)) -> bool {
        // SAFETY: zero is a valid value for each field of this C structure.
        let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = self.window;
        data.uID = ICON_ID;
        fill(&mut data);
        // SAFETY: `data` is complete and stays valid during the call.
        unsafe { Shell_NotifyIconW(command, &data) != 0 }
    }

    /// Add the icon. At login this fails until Explorer is ready, so the timer
    /// calls it again.
    fn add_icon(&mut self) {
        self.tip = self.tip_text();
        let fill = |d: &mut NOTIFYICONDATAW| {
            d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
            d.uCallbackMessage = WM_ICON;
            d.hIcon = self.icon;
            d.szTip = fixed_text(&self.tip);
        };
        // When Explorer is slow, the first call can add the icon and report an error.
        let added = self.notify(NIM_ADD, fill) || self.notify(NIM_MODIFY, fill);
        self.added = added
            && self.notify(NIM_SETVERSION, |d| {
                d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            });
    }

    /// Explorer can lose the icon, for example after a crash. An empty change then
    /// fails.
    fn icon_exists(&self) -> bool {
        self.added && self.notify(NIM_MODIFY, |_| {})
    }

    fn tip_text(&self) -> String {
        format!("ARGBfy\n{}", self.view.summary())
    }

    fn update_tip(&mut self) {
        let tip = self.tip_text();
        if tip != self.tip {
            self.notify(NIM_MODIFY, |d| {
                d.uFlags = NIF_TIP | NIF_SHOWTIP;
                d.szTip = fixed_text(&tip);
            });
            self.tip = tip;
        }
    }

    fn show(&mut self, seq: u64, status: Status) {
        let mut view = View::new(status, ordered_profiles());
        // An older status must not undo a step that the user selected later.
        if seq < self.luminosity_seq {
            view.luminosity = self.view.luminosity;
        }
        self.view = view;
        self.update_tip();
    }

    /// Show a problem as a Windows notification. The program has no console.
    fn show_problem(&self, text: &str) {
        self.notify(NIM_MODIFY, |d| {
            d.uFlags = NIF_INFO;
            d.dwInfoFlags = NIIF_WARNING;
            d.szInfoTitle = fixed_text("ARGBfy");
            d.szInfo = fixed_text(text);
        });
    }

    fn read_mailbox(&mut self) {
        for message in self.mailbox.take() {
            match message {
                Message::Worker(Event::Status { seq, status }) => {
                    self.refresh_runs = false;
                    self.show(seq, status);
                }
                Message::Worker(Event::Done { result, .. }) => match result {
                    Ok(out) if out.warnings.is_empty() => {}
                    Ok(out) => self.show_problem(&out.warnings.join("\n")),
                    Err(e) => self.show_problem(&e),
                },
                Message::Problem(text) => self.show_problem(&text),
            }
        }
    }

    fn tick(&mut self) {
        if !self.icon_exists() {
            self.add_icon();
        }
        self.read_mailbox();
        if !self.refresh_runs {
            self.refresh_runs = true;
            self.worker.send(Command::Refresh);
        }
    }

    fn apply(&mut self, name: String, luminosity: Option<u8>) {
        self.worker.send(Command::ApplyProfile {
            name,
            luminosity,
            curve: AppConfig::load().luminosity_curve,
            target: Target::All,
        });
    }

    fn run(&mut self, action: Action) {
        match action {
            Action::Open => instance::open_or_focus_window(),
            Action::CheckUpdates => instance::open_check_updates(),
            Action::Apply(name) => self.apply(name, Some(self.view.luminosity)),
            Action::LightsOff => self.apply("Dark Zero".into(), None),
            Action::Luminosity(luminosity) => {
                self.view.luminosity = luminosity;
                self.update_tip();
                self.luminosity_seq = self.worker.send(Command::SetLuminosity {
                    luminosity,
                    curve: AppConfig::load().luminosity_curve,
                    live: false,
                });
            }
            Action::Reload => {
                self.worker.send(Command::Reload);
            }
            Action::TakeDynamicLighting(take) => {
                let mailbox = self.mailbox.clone();
                let action = if take { "take" } else { "release" };
                std::thread::spawn(move || {
                    if let Err(e) = run_cli(&["dynamic-lighting", action]) {
                        mailbox.send(Message::Problem(e));
                    }
                });
            }
            // `window_proc` handles this action.
            Action::Quit => {}
        }
    }
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Use the application data. Windows can call `window_proc` again during a call to
/// Windows. Then the data is in use, and the next timer message does the work.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|app| app.try_borrow_mut().ok()?.as_mut().map(f))
}

/// A monitor to the left of the main monitor has negative coordinates.
fn menu_position(position: WPARAM) -> (i32, i32) {
    let part = |shift: u32| i32::from((position >> shift) as u16 as i16);
    (part(0), part(16))
}

/// Show the menu and run the selected action. The menu has its own message loop,
/// so the application data must not be in use here.
/// `position` has the signed screen coordinates in its two low 16-bit parts.
fn show_menu(window: HWND, position: WPARAM) {
    let takes = AppConfig::load().take_dynamic_lighting;
    let Some(items) = with_app(|app| menu_items(&app.view, takes)) else {
        return;
    };
    let mut actions = Vec::new();
    let menu = native_menu(&items, &mut actions);
    let (x, y) = menu_position(position);
    // SAFETY: the handles are valid.
    let command = unsafe {
        // Without the foreground, the menu stays open when the user clicks elsewhere.
        SetForegroundWindow(window);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let command = TrackPopupMenu(menu, flags, x, y, 0, window, null());
        PostMessageW(window, WM_NULL, 0, 0);
        DestroyMenu(menu);
        command
    };
    let selected = usize::try_from(command)
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|n| actions.into_iter().nth(n));
    match selected {
        // SAFETY: this thread made the window.
        Some(Action::Quit) => unsafe {
            DestroyWindow(window);
        },
        Some(action) => {
            with_app(|app| app.run(action));
        }
        None => {}
    }
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_ICON => {
            match (lparam as u32) & 0xFFFF {
                WM_CONTEXTMENU => show_menu(window, wparam),
                NIN_SELECT | NIN_KEYSELECT => {
                    // The open window can then move to the front.
                    AllowSetForegroundWindow(ASFW_ANY);
                    instance::open_or_focus_window();
                }
                _ => {}
            }
            0
        }
        WM_EVENT => {
            with_app(App::read_mailbox);
            0
        }
        WM_TIMER => {
            with_app(App::tick);
            0
        }
        // Setup and the end of the session stop the tray with these messages.
        WM_CLOSE => {
            DestroyWindow(window);
            0
        }
        WM_ENDSESSION if wparam != 0 => {
            DestroyWindow(window);
            0
        }
        WM_DESTROY => {
            with_app(|app| app.notify(NIM_DELETE, |_| {}));
            PostQuitMessage(0);
            0
        }
        _ => {
            if with_app(|app| app.taskbar_created == message).unwrap_or(false) {
                with_app(App::add_icon);
                return 0;
            }
            DefWindowProcW(window, message, wparam, lparam)
        }
    }
}

/// Without this, the icon and the menu are not sharp on a scaled display. Windows 10
/// before version 1703 does not have the function, so do not link to it.
fn use_display_scale() {
    type SetContext = unsafe extern "system" fn(DPI_AWARENESS_CONTEXT) -> BOOL;
    let library = wide("user32.dll");
    // SAFETY: both names end with a zero, and the type is the documented signature.
    unsafe {
        let module = GetModuleHandleW(library.as_ptr());
        if let Some(f) = GetProcAddress(module, c"SetProcessDpiAwarenessContext".as_ptr().cast()) {
            let set_context =
                std::mem::transmute::<unsafe extern "system" fn() -> isize, SetContext>(f);
            set_context(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
    }
}

/// Show the icon until the user selects Quit. Only one icon runs for each session.
pub fn run_tray() -> Result<(), String> {
    let Some(_instance) = instance::claim_tray() else {
        return Ok(());
    };
    let failed = |what: &str| format!("{what}: {}", std::io::Error::last_os_error());
    let class = wide("ARGBfyTray");
    let title = wide("ARGBfy Tray");
    let taskbar_created = wide("TaskbarCreated");
    // SAFETY: all strings and structures stay valid during the calls. The window is
    // not a message-only window, because such a window gets no "TaskbarCreated".
    let (window, icon, taskbar_created) = unsafe {
        use_display_scale();
        let module = GetModuleHandleW(null());
        let icon = LoadImageW(
            module,
            ICON_RESOURCE as *const u16,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        );
        if icon.is_null() {
            return Err(failed("cannot load the tray icon"));
        }
        let mut definition: WNDCLASSW = std::mem::zeroed();
        definition.lpfnWndProc = Some(window_proc);
        definition.hInstance = module;
        definition.lpszClassName = class.as_ptr();
        if RegisterClassW(&definition) == 0 {
            return Err(failed("cannot register the tray window"));
        }
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            module,
            null(),
        );
        if window.is_null() {
            return Err(failed("cannot make the tray window"));
        }
        (
            window,
            icon,
            RegisterWindowMessageW(taskbar_created.as_ptr()),
        )
    };
    let mailbox = Mailbox {
        queue: Arc::default(),
        window: window as usize,
    };
    let sender = mailbox.clone();
    let worker = Worker::spawn(Backend::new, move |e| sender.send(Message::Worker(e)))
        .map_err(|e| format!("cannot start the backend thread: {e}"))?;
    let status = Status {
        luminosity: AppConfig::load().default_luminosity.min(100),
        ..Status::default()
    };
    let app = App {
        window,
        icon,
        taskbar_created,
        added: false,
        worker,
        mailbox,
        view: View::new(status, ordered_profiles()),
        tip: String::new(),
        refresh_runs: false,
        luminosity_seq: 0,
    };
    APP.with(|slot| *slot.borrow_mut() = Some(app));
    with_app(App::tick);
    // SAFETY: a normal message loop on the thread of the window.
    unsafe {
        SetTimer(window, TIMER_ID, REFRESH_INTERVAL.as_millis() as u32, None);
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use argbfy_core::profile::builtin_profiles;

    fn view(active: Option<&str>) -> View {
        let status = Status {
            luminosity: 50,
            active_profile: active.map(String::from),
            ..Status::default()
        };
        View::new(status, builtin_profiles())
    }

    /// Labels and actions of all lines, also in the submenus.
    fn flat(items: &[Item]) -> Vec<(&str, bool, Option<&Action>)> {
        items
            .iter()
            .flat_map(|item| match item {
                Item::Entry {
                    label,
                    checked,
                    action,
                } => vec![(label.as_str(), *checked, action.as_ref())],
                Item::Submenu(_, children) => flat(children),
                Item::Separator => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn menu_has_all_profiles_and_checks_the_active_state() {
        let items = menu_items(&view(Some("tokyo night")), true);
        let lines = flat(&items);
        let applies = lines
            .iter()
            .filter(|l| matches!(l.2, Some(Action::Apply(_))))
            .count();
        assert_eq!(applies, builtin_profiles().len());
        let checked: Vec<&str> = lines.iter().filter(|l| l.1).map(|l| l.0).collect();
        assert_eq!(
            checked,
            ["Tokyo Night", "50%", "Override Windows Dynamic Lighting"]
        );
        for label in ["Open ARGBfy", "Check for Updates", "Quit"] {
            assert!(lines.iter().any(|l| l.0 == label && l.2.is_some()));
        }
    }

    #[test]
    fn dynamic_lighting_line_changes_the_setting() {
        for takes in [true, false] {
            let items = menu_items(&view(None), takes);
            assert!(items.contains(&Item::checked(
                "Override Windows Dynamic Lighting",
                takes,
                Action::TakeDynamicLighting(!takes),
            )));
        }
    }

    #[test]
    fn native_menu_gives_each_action_one_number() {
        let items = menu_items(&view(None), true);
        let mut actions = Vec::new();
        let menu = native_menu(&items, &mut actions);
        assert!(!menu.is_null());
        // SAFETY: `menu` is a valid handle, and this is its only use.
        unsafe { DestroyMenu(menu) };
        let expected: Vec<Action> = flat(&items)
            .into_iter()
            .filter_map(|l| l.2.cloned())
            .collect();
        assert_eq!(actions, expected);
    }

    #[test]
    fn long_text_is_cut_at_a_character() {
        assert_eq!(fixed_text("abcdef"), [97, 98, 99, 0]);
        // This character needs two units, and only one is free.
        assert_eq!(fixed_text("ab\u{1F600}"), [97, 98, 0, 0]);
        assert_eq!(fixed_text(""), [0; 4]);
    }

    #[test]
    fn menu_position_can_be_negative() {
        assert_eq!(menu_position(0x0438_0780), (1920, 1080));
        assert_eq!(menu_position(0x0010_FFF6), (-10, 16));
    }
}
