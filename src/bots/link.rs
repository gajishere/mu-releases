//! Messages between mu and the bots process, as window messages. Not the HTTP bridge: agents in a
//! session hold that key, and only the bots may drive other sessions.

use serde_json::Value;

/// `COPYDATASTRUCT::dwData` of these messages.
pub const TAG: usize = 0x6d76;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::config::MuConfig;
    use windows::Win32::Foundation::*;
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{HSTRING, PCWSTR, w};

    pub const BOTS: PCWSTR = w!("mu-bots");
    pub const MU: PCWSTR = w!("mu-background");

    /// Separates this profile from a test copy running on another config folder.
    pub fn window_name() -> HSTRING {
        HSTRING::from(format!("mu:{}", MuConfig::config_dir().display()).to_lowercase())
    }

    pub fn find(class: PCWSTR) -> Option<HWND> {
        // SAFETY: plain lookup with NUL-terminated names.
        unsafe { FindWindowW(class, &window_name()) }.ok().filter(|h| !h.is_invalid())
    }

    fn send(class: PCWSTR, msg: &Value) -> bool {
        let Some(hwnd) = find(class) else { return false };
        let text = msg.to_string();
        let data = COPYDATASTRUCT { dwData: TAG, cbData: text.len() as u32, lpData: text.as_ptr() as *mut _ };
        let mut done = 0;
        // SAFETY: `data` and `text` outlive the synchronous send.
        unsafe { SendMessageTimeoutW(hwnd, WM_COPYDATA, WPARAM(0), LPARAM(&data as *const _ as isize), SMTO_ABORTIFHUNG, 5000, Some(&mut done)) };
        done == 1
    }

    pub fn tell_bots(msg: &Value) -> bool {
        send(BOTS, msg)
    }
    /// Opens a bot's chat. mu is in front when it asks, so it may hand that right on.
    pub fn talk_to(bot: &str) -> bool {
        let Some(hwnd) = find(BOTS) else { return false };
        let mut pid = 0;
        // SAFETY: a window handle and a plain number.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
        }
        tell_bots(&serde_json::json!({"op": "talk", "bot": bot}))
    }
    pub fn tell_mu(msg: &Value) -> bool {
        send(MU, msg)
    }

    /// Reads a message sent by [`tell_bots`] or [`tell_mu`].
    ///
    /// # Safety
    /// `lp` must be the `LPARAM` of a `WM_COPYDATA` message being handled right now.
    pub unsafe fn read(lp: LPARAM) -> Option<Value> {
        // SAFETY: Windows passes a valid COPYDATASTRUCT for the length of the message.
        unsafe {
            let c = &*(lp.0 as *const COPYDATASTRUCT);
            if c.dwData != TAG || c.cbData > 4 << 20 || c.lpData.is_null() {
                return None;
            }
            serde_json::from_slice(std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize)).ok()
        }
    }
}
#[cfg(windows)]
pub use win::*;

#[cfg(not(windows))]
pub fn talk_to(_: &str) -> bool {
    false
}
#[cfg(not(windows))]
pub fn tell_bots(_: &Value) -> bool {
    false
}
