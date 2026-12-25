//! Keeps mu alive without its window: the tray icon, showing the window again when mu is started
//! a second time or a notification is clicked, and mu's identity for Windows notifications.

use std::sync::OnceLock;

/// What the tray, a second launch or a clicked notification asks the running mu to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wake {
    /// Show the window, on this session when one is named.
    Show(Option<String>),
    /// The tray menu's Quit.
    Quit,
    /// Let runs finish their step, restart, and go on.
    Restart,
    /// The installer: let runs finish their step, then quit.
    Finish,
    /// A request from the bots process.
    Bots(serde_json::Value),
}

/// Notifications open mu through this address. It can only ever bring up a session.
const LINK: &str = "mu-app:";
/// Windows remembers the icon an id had at its first notification, even none, for good. "gajishere.mu"
/// was used up that way.
const APP_ID: &str = "gajishere.mu.app";

/// Who a notification comes from. Copies on another config folder never register an icon, so they
/// must not touch the real id.
pub fn toast_id() -> &'static str {
    if std::env::var_os("MU_CONFIG_DIR").is_some() { "gajishere.mu.copy" } else { APP_ID }
}

pub fn session_link(session_id: &str) -> String {
    format!("{LINK}session/{session_id}")
}

/// The session named by a `mu-app:` argument. Anything that is not a plain id is dropped: web pages
/// can open these addresses too.
pub fn wake_from_arg(arg: Option<&str>) -> Wake {
    let id = arg
        .and_then(|a| a.strip_prefix(LINK))
        .and_then(|a| a.trim_matches('/').strip_prefix("session/"))
        .filter(|id| (1..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
    Wake::Show(id.map(str::to_string))
}

/// Brings mu's window up, on this session when one is named.
pub fn request_show(session: Option<String>) {
    if let Some(tx) = WAKE.get() {
        let _ = tx.send(Wake::Show(session));
    }
}

/// Same as Quit in the tray menu.
pub fn request_quit() {
    if let Some(tx) = WAKE.get() {
        let _ = tx.send(Wake::Quit);
    }
}

/// Same as Restart in the tray menu.
pub fn request_restart() {
    if let Some(tx) = WAKE.get() {
        let _ = tx.send(Wake::Restart);
    }
}

static WAKE: OnceLock<tokio::sync::mpsc::UnboundedSender<Wake>> = OnceLock::new();

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::bots::link;
    use crate::config::MuConfig;
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows::Win32::Foundation::*;
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{HSTRING, PCWSTR, w};

    const CLASS: PCWSTR = link::MU;
    const WM_TRAY: u32 = WM_APP + 1;
    const COPY_LINK: usize = 0x6d75;
    /// Its own message kind: an address a web page opens arrives as `COPY_LINK` and can never be this.
    const COPY_FINISH: usize = 0x6d77;
    const OPEN: usize = 1;
    const QUIT: usize = 2;
    const RESTART: usize = 3;
    /// Explorer broadcasts this after a restart; tray icons must be added again.
    static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
    static TRAY_SHOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    fn find() -> Option<HWND> {
        link::find(CLASS)
    }

    fn send(wake: Wake) {
        if let Some(tx) = WAKE.get() {
            let _ = tx.send(wake);
        }
    }

    /// Creates the hidden window that owns the tray icon. Call on the main thread, whose message
    /// loop also serves this window.
    pub fn init() -> tokio::sync::mpsc::UnboundedReceiver<Wake> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let _ = WAKE.set(tx);
        // SAFETY: standard window registration; the strings are static or outlive the calls.
        unsafe {
            TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
            let module = GetModuleHandleW(None).unwrap_or_default();
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: module.into(),
                lpszClassName: CLASS,
                ..Default::default()
            });
            // A normal, never shown window: message-only ones don't hear `TaskbarCreated`.
            let _ = CreateWindowExW(
                WS_EX_TOOLWINDOW, CLASS, &link::window_name(), WS_POPUP, 0, 0, 0, 0, None, None, Some(module.into()), None,
            );
        }
        rx
    }

    fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
        let mut d = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            ..Default::default()
        };
        for (to, from) in d.szTip.iter_mut().zip("mu is running".encode_utf16()) {
            *to = from;
        }
        d
    }

    pub fn show_tray(on: bool) {
        let Some(hwnd) = find() else { return };
        let mut d = icon_data(hwnd);
        TRAY_SHOWN.store(on, Ordering::Relaxed);
        // SAFETY: `d` is fully initialised and the icon belongs to this module.
        unsafe {
            if on {
                let mut small = HICON::default();
                let exe = std::env::current_exe().map(|p| HSTRING::from(p.as_os_str())).unwrap_or_default();
                ExtractIconExW(&exe, 0, None, Some(&mut small), 1);
                d.hIcon = small;
                let _ = Shell_NotifyIconW(NIM_ADD, &d);
                if !small.is_invalid() {
                    let _ = DestroyIcon(small);
                }
            } else {
                let _ = Shell_NotifyIconW(NIM_DELETE, &d);
            }
        }
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_TRAY if lp.0 as u32 == WM_LBUTTONUP => send(Wake::Show(None)),
            WM_TRAY if lp.0 as u32 == WM_RBUTTONUP => {
                // SAFETY: the menu is created, shown and destroyed here on the window's own thread.
                let pick = unsafe {
                    let Ok(menu) = CreatePopupMenu() else { return LRESULT(0) };
                    let _ = AppendMenuW(menu, MF_STRING, OPEN, w!("Open mu"));
                    let _ = AppendMenuW(menu, MF_STRING, RESTART, w!("Restart mu and continue"));
                    let _ = AppendMenuW(menu, MF_STRING, QUIT, w!("Quit mu"));
                    let _ = SetMenuDefaultItem(menu, OPEN as u32, 0);
                    let mut at = POINT::default();
                    let _ = GetCursorPos(&mut at);
                    // Without this the menu stays open when the user clicks elsewhere.
                    let _ = SetForegroundWindow(hwnd);
                    let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, at.x, at.y, None, hwnd, None);
                    let _ = DestroyMenu(menu);
                    pick.0 as usize
                };
                match pick {
                    OPEN => send(Wake::Show(None)),
                    QUIT => send(Wake::Quit),
                    RESTART => send(Wake::Restart),
                    _ => {}
                }
            }
            WM_COPYDATA => {
                // SAFETY: this is a WM_COPYDATA message.
                if let Some(msg) = unsafe { link::read(lp) } {
                    send(Wake::Bots(msg));
                    return LRESULT(1);
                }
                // SAFETY: as below.
                if unsafe { (*(lp.0 as *const COPYDATASTRUCT)).dwData } == COPY_FINISH {
                    send(Wake::Finish);
                    return LRESULT(1);
                }
                // SAFETY: Windows passes a valid COPYDATASTRUCT for the length of this message.
                let text = unsafe {
                    let c = &*(lp.0 as *const COPYDATASTRUCT);
                    if c.dwData != COPY_LINK || c.cbData > 512 || c.lpData.is_null() {
                        return LRESULT(0);
                    }
                    String::from_utf8_lossy(std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize)).into_owned()
                };
                send(wake_from_arg(Some(&text)));
                return LRESULT(1);
            }
            m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
                if TRAY_SHOWN.load(Ordering::Relaxed) {
                    show_tray(true);
                }
            }
            // SAFETY: unchanged message for the default handler.
            _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
        LRESULT(0)
    }

    /// Asks the mu that is already running to show itself. False when there is none to ask.
    pub fn wake_running(arg: Option<&str>) -> bool {
        let Some(hwnd) = find() else { return false };
        let text = arg.unwrap_or_default();
        let data = COPYDATASTRUCT { dwData: COPY_LINK, cbData: text.len() as u32, lpData: text.as_ptr() as *mut _ };
        // SAFETY: `data` and `text` outlive the synchronous send.
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            // This process was just started by the user, so it may hand on the right to come forward.
            let _ = AllowSetForegroundWindow(pid);
            let mut done = 0;
            SendMessageTimeoutW(hwnd, WM_COPYDATA, WPARAM(0), LPARAM(&data as *const _ as isize), SMTO_ABORTIFHUNG, 5000, Some(&mut done));
            done == 1
        }
    }

    /// Asks the running mu to let its runs finish their step and quit.
    pub fn ask_finish() {
        let Some(hwnd) = find() else { return };
        let data = COPYDATASTRUCT { dwData: COPY_FINISH, ..Default::default() };
        // SAFETY: `data` outlives the synchronous send.
        unsafe { SendMessageTimeoutW(hwnd, WM_COPYDATA, WPARAM(0), LPARAM(&data as *const _ as isize), SMTO_ABORTIFHUNG, 5000, None) };
    }

    /// Waits for the mu that started this one to be gone.
    pub fn wait_for_exit(pid: u32) {
        use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
        // SAFETY: the handle is closed right after the wait.
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                WaitForSingleObject(h, 30_000);
                let _ = CloseHandle(h);
            }
        }
    }

    fn hwnd_of(window: &gpui_kit::Window) -> Option<HWND> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)),
            _ => None,
        }
    }

    pub fn hide_window(window: &gpui_kit::Window) {
        if let Some(h) = hwnd_of(window) {
            show_tray(true);
            // SAFETY: a live window of this process.
            unsafe { let _ = ShowWindow(h, SW_HIDE); }
        }
    }

    pub fn show_window(window: &gpui_kit::Window) {
        if let Some(h) = hwnd_of(window) {
            show_tray(false);
            // SAFETY: a live window of this process.
            unsafe {
                let _ = ShowWindow(h, if IsIconic(h).as_bool() { SW_RESTORE } else { SW_SHOW });
                let _ = SetForegroundWindow(h);
            }
        }
    }

    /// "Quit anyway?" while sessions still work. Never call it with an entity borrowed: it runs its
    /// own message loop.
    pub fn confirm_quit(running: usize) -> bool {
        let text = if running == 1 {
            "1 session is still working. Quitting stops it; you can continue it when you open mu again.\n\nQuit mu?".to_string()
        } else {
            format!("{running} sessions are still working. Quitting stops them; you can continue them when you open mu again.\n\nQuit mu?")
        };
        // SAFETY: both strings outlive the call.
        unsafe { MessageBoxW(None, &HSTRING::from(text), w!("mu"), MB_YESNO | MB_ICONWARNING | MB_SETFOREGROUND | MB_DEFBUTTON2) == IDYES }
    }

    /// Gives notifications mu's name and picture, and makes clicking one open mu. Per user, and only
    /// written when something changed (another version, or mu moved).
    pub fn register_identity() {
        use winreg::{RegKey, enums::HKEY_CURRENT_USER};
        // A test copy on another config folder leaves the installed mu's identity alone.
        if std::env::var_os("MU_CONFIG_DIR").is_some() {
            return;
        }
        let icon = MuConfig::config_dir().join("mu-icon.png");
        let png: &[u8] = include_bytes!("../assets/mu-icon.png");
        if std::fs::metadata(&icon).map(|m| m.len()).ok() != Some(png.len() as u64) {
            let _ = std::fs::write(&icon, png);
        }
        let Ok(exe) = std::env::current_exe() else { return };
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let set = |key: &str, name: &str, value: &str| {
            if let Ok((k, _)) = hkcu.create_subkey(key) {
                if k.get_value::<String, _>(name).ok().as_deref() != Some(value) {
                    let _ = k.set_value(name, &value);
                }
            }
        };
        let _ = hkcu.delete_subkey_all(r"Software\Classes\AppUserModelId\gajishere.mu");
        let app = format!(r"Software\Classes\AppUserModelId\{APP_ID}");
        set(&app, "DisplayName", "mu");
        set(&app, "IconUri", &icon.display().to_string());
        set(r"Software\Classes\mu-app", "", "URL:mu");
        set(r"Software\Classes\mu-app", "URL Protocol", "");
        set(r"Software\Classes\mu-app\shell\open\command", "", &format!("\"{}\" \"%1\"", exe.display()));
    }
}

#[cfg(not(windows))]
mod other {
    use super::*;
    pub fn init() -> tokio::sync::mpsc::UnboundedReceiver<Wake> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let _ = WAKE.set(tx);
        rx
    }
    pub fn show_tray(_: bool) {}
    pub fn wake_running(_: Option<&str>) -> bool { false }
    pub fn ask_finish() {}
    pub fn wait_for_exit(_: u32) {}
    pub fn hide_window(_: &gpui_kit::Window) {}
    pub fn show_window(_: &gpui_kit::Window) {}
    pub fn confirm_quit(_: usize) -> bool { true }
    pub fn register_identity() {}
}
#[cfg(not(windows))]
pub use other::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_only_ever_name_a_session() {
        let id = "f462576f-ce54-4400-abf7-09f7d4ffcb24";
        assert_eq!(wake_from_arg(Some(&session_link(id))), Wake::Show(Some(id.into())));
        assert_eq!(wake_from_arg(Some(&format!("mu-app:session/{id}/"))), Wake::Show(Some(id.into())));
        for bad in ["mu-app:session/../x", "mu-app:quit", "mu-app:session/", "C:/x", "mu-app:session/a b", ""] {
            assert_eq!(wake_from_arg(Some(bad)), Wake::Show(None), "{bad}");
        }
        assert_eq!(wake_from_arg(None), Wake::Show(None));
    }
}
