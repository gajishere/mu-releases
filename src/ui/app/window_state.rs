//! Remembers window rect / maximized state, the last viewed session and unsent composer
//! drafts across restarts (`window_state.json` in the config dir).

use std::collections::BTreeMap;
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};

use serde::{Deserialize, Serialize};

use super::*;
use crate::config::MuConfig;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct WindowState {
    #[serde(default)]
    pub bounds: Option<Rect>,
    #[serde(default)]
    pub maximized: bool,
    #[serde(default)]
    pub last_session: Option<String>,
    /// Unsent composer text per session id.
    #[serde(default)]
    pub drafts: BTreeMap<String, String>,
    /// Debounce generation for bounds-change saves (not persisted).
    #[serde(skip)]
    save_gen: usize,
}

impl WindowState {
    pub fn path() -> std::path::PathBuf {
        MuConfig::config_dir().join("window_state.json")
    }

    pub fn load() -> Self {
        Self::from_json(&std::fs::read_to_string(Self::path()).unwrap_or_default())
    }

    fn from_json(s: &str) -> Self {
        serde_json::from_str(s).unwrap_or_default()
    }

    pub fn save(&self) {
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = crate::storage::atomic_write(&Self::path(), json);
        }
    }

    /// Serializes and writes `window_state.json` off the UI thread so session switches and
    /// prompt submissions never stall on synchronous filesystem create/write/rename syscalls.
    pub fn save_async(&self) {
        static LATEST_SEQ: AtomicU64 = AtomicU64::new(0);
        static WRITE_LOCK: Mutex<()> = Mutex::new(());
        let Ok(json) = serde_json::to_vec_pretty(self) else {
            return;
        };
        let seq = LATEST_SEQ.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let path = Self::path();
        let work = move || {
            let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            if LATEST_SEQ.load(Ordering::Acquire) != seq {
                return;
            }
            let _ = crate::storage::atomic_write(&path, json);
        };
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => drop(handle.spawn_blocking(work)),
            Err(_) => {
                let _ = std::thread::Builder::new()
                    .name("mu-win-state".into())
                    .spawn(work);
            }
        }
    }
}

/// A saved rect is reusable when it is a sane size and still overlaps some display enough
/// to grab the title bar (not left on a monitor that is gone).
pub fn rect_usable(r: &Rect, displays: &[Rect]) -> bool {
    if !(r.w.is_finite() && r.h.is_finite() && r.x.is_finite() && r.y.is_finite()) {
        return false;
    }
    if r.w < 400.0 || r.h < 300.0 {
        return false;
    }
    displays.iter().any(|d| {
        let ow = (r.x + r.w).min(d.x + d.w) - r.x.max(d.x);
        let oh = (r.y + r.h).min(d.y + d.h) - r.y.max(d.y);
        ow >= 120.0 && oh >= 60.0
    })
}

fn rect_of(b: gpui_kit::Bounds<gpui_kit::Pixels>) -> Rect {
    Rect {
        x: f32::from(b.origin.x),
        y: f32::from(b.origin.y),
        w: f32::from(b.size.width),
        h: f32::from(b.size.height),
    }
}

/// Window bounds for launch: the saved rect when still on a display, else centered.
pub fn initial_window_bounds(cx: &App) -> gpui_kit::WindowBounds {
    let ws = WindowState::load();
    let displays: Vec<Rect> = cx.displays().iter().map(|d| rect_of(d.bounds())).collect();
    match ws.bounds.filter(|r| rect_usable(r, &displays)) {
        Some(r) => {
            let b = gpui_kit::Bounds::new(
                gpui_kit::point(px(r.x), px(r.y)),
                gpui_kit::size(px(r.w), px(r.h)),
            );
            if ws.maximized {
                gpui_kit::WindowBounds::Maximized(b)
            } else {
                gpui_kit::WindowBounds::Windowed(b)
            }
        }
        None => gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::centered(
            None,
            gpui_kit::size(px(1240.), px(780.)),
            cx,
        )),
    }
}

/// Unsent text per existing session: the live composer for the session that owns it
/// (`live_sid`, empty until the first render loads a draft), the stashed draft for the others.
fn drafts_to_save<'a>(
    session_ids: impl Iterator<Item = &'a str>,
    live_sid: &str,
    live_text: &str,
    stashed: &HashMap<String, ComposerDraft>,
) -> BTreeMap<String, String> {
    session_ids
        .filter_map(|id| {
            let text = if id == live_sid { live_text } else { stashed.get(id)?.text.as_str() };
            (!text.is_empty()).then(|| (id.to_string(), text.to_string()))
        })
        .collect()
}

impl MuApp {
    /// Records the current rect and schedules a debounced save.
    pub(super) fn on_window_bounds(&mut self, window: &Window, cx: &mut Context<Self>) {
        match window.window_bounds() {
            gpui_kit::WindowBounds::Windowed(b) | gpui_kit::WindowBounds::Fullscreen(b) => {
                self.win_state.bounds = Some(rect_of(b));
                self.win_state.maximized = false;
            }
            gpui_kit::WindowBounds::Maximized(b) => {
                self.win_state.bounds = Some(rect_of(b));
                self.win_state.maximized = true;
            }
        }
        self.win_state.save_gen = self.win_state.save_gen.wrapping_add(1);
        let generation = self.win_state.save_gen;
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(Duration::from_millis(700)).await;
            let _ = weak.update(cx, |this, cx| {
                if this.win_state.save_gen == generation {
                    this.save_window_state_async(cx);
                }
            });
        })
        .detach();
    }

    fn snapshot_window_state(&mut self, cx: &Context<Self>) {
        self.win_state.drafts = drafts_to_save(
            self.sessions.iter().map(|s| s.id.as_str()),
            &self.composer_session_id,
            &self.live_draft_text(cx),
            &self.drafts,
        );
        self.win_state.last_session = self.sessions.get(self.active_session_idx).map(|s| s.id.clone());
    }

    /// Writes bounds, last viewed session and composer drafts synchronously (used on quit).
    pub(super) fn save_window_state(&mut self, cx: &Context<Self>) {
        self.snapshot_window_state(cx);
        self.win_state.save();
    }

    /// Writes bounds, last viewed session and composer drafts asynchronously off the UI thread.
    pub(super) fn save_window_state_async(&mut self, cx: &Context<Self>) {
        self.snapshot_window_state(cx);
        self.win_state.save_async();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const D: Rect = Rect { x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 };

    #[test]
    fn off_screen_rect_is_rejected() {
        let ok = Rect { x: 100.0, y: 80.0, w: 1200.0, h: 800.0 };
        assert!(rect_usable(&ok, &[D]));
        let gone = Rect { x: 2500.0, y: 100.0, w: 1200.0, h: 800.0 };
        assert!(!rect_usable(&gone, &[D]));
        assert!(rect_usable(&gone, &[D, Rect { x: 1920.0, y: 0.0, w: 1920.0, h: 1080.0 }]));
        let tiny = Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 };
        assert!(!rect_usable(&tiny, &[D]));
        let nan = Rect { x: f32::NAN, y: 0.0, w: 800.0, h: 600.0 };
        assert!(!rect_usable(&nan, &[D]));
    }

    #[test]
    fn active_draft_survives_restart_and_sent_text_does_not() {
        let draft = |t: &str| ComposerDraft { text: t.into(), ..Default::default() };
        let mut stashed = HashMap::from([("a".to_string(), draft("typed")), ("b".to_string(), draft("other"))]);
        let save = |live_sid: &str, live: &str, stashed: &HashMap<String, ComposerDraft>| {
            drafts_to_save(["a", "b"].into_iter(), live_sid, live, stashed)
        };
        let saved = |v: &[(&str, &str)]| -> BTreeMap<String, String> {
            v.iter().map(|(k, t)| (k.to_string(), t.to_string())).collect()
        };
        // Startup, composer owned by nobody: a save keeps the draft, and the sync loads it.
        assert_eq!(save("", "", &stashed), saved(&[("a", "typed"), ("b", "other")]));
        let plan = plan_draft_sync("", "a", OutgoingDraftKind::Gone, true, false);
        assert!(plan.switch && !plan.stash_outgoing && !plan.carry_live_to_incoming);
        // Loaded into the composer: the live text is what gets saved.
        stashed.remove("a");
        assert_eq!(save("a", "typed more", &stashed), saved(&[("a", "typed more"), ("b", "other")]));
        // Sent: gone from disk, other sessions untouched.
        assert_eq!(save("a", "", &stashed), saved(&[("b", "other")]));
    }

    #[test]
    fn state_round_trips_and_bad_json_defaults() {
        let mut s = WindowState::default();
        s.bounds = Some(Rect { x: 1.0, y: 2.0, w: 800.0, h: 600.0 });
        s.maximized = true;
        s.last_session = Some("abc".into());
        s.drafts.insert("abc".into(), "half-typed".into());
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(WindowState::from_json(&json), s);
        assert_eq!(WindowState::from_json("{not json"), WindowState::default());
    }
}
