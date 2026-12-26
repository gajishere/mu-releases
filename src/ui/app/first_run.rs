//! First-run setup card, real app-update check, config-folder helpers and engine/bypass confirms.

use std::path::Path;

use super::*;
use crate::config::HarnessEngine;

const RELEASE_API: &str = "https://api.github.com/repos/gajishere/mu/releases/latest";
/// Where release files may come from: the repo's name now, and `mu` once it is renamed.
const DOWNLOADS: [&str; 2] = ["https://github.com/gajishere/mu-releases/releases/download/", "https://github.com/gajishere/mu/releases/download/"];
const ONE_DAY_SECS: u64 = 24 * 60 * 60;

// ---------- pure helpers (unit tested) ----------

/// Parses "v1.2.3", "1.2" or "1.2.3-beta.1" into (major, minor, patch); pre-release suffix ignored.
pub(super) fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next()?;
    let mut it = core.split('.');
    let major = it.next()?.parse().ok()?;
    let minor = it.next().map_or(Some(0), |v| v.parse().ok())?;
    let patch = it.next().map_or(Some(0), |v| v.parse().ok())?;
    Some((major, minor, patch))
}

/// True when `latest` is strictly newer than `current`. Unparseable input is never "newer".
pub(super) fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

/// Extracts `(tag_name without leading v, html_url)` from a GitHub "latest release" response.
pub(super) fn parse_release(json: &str) -> Option<(String, String)> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let tag = v.get("tag_name")?.as_str()?.trim_start_matches(['v', 'V']).to_string();
    let url = v
        .get("html_url")
        .and_then(|u| u.as_str())
        .unwrap_or("https://github.com/gajishere/mu/releases/latest")
        .to_string();
    Some((tag, url))
}

/// The Android app's download link in a "latest release" response. Builds without the release
/// signing key can't update an installed copy, so they are never offered.
pub(super) fn parse_phone_app(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    v.get("assets")?.as_array()?.iter().find_map(|a| {
        let name = a.get("name")?.as_str()?;
        let url = a.get("browser_download_url")?.as_str()?;
        (name.starts_with("mu-mobile-")
            && name.ends_with(".apk")
            && !name.contains("UNSIGNED")
            && DOWNLOADS.iter().any(|d| url.starts_with(d)))
        .then(|| url.to_string())
    })
}

/// The phone app's download, looked up when Settings → Remote Control is on screen.
#[derive(Clone, Default, PartialEq)]
pub(super) enum PhoneApp {
    #[default]
    Unchecked,
    Checking,
    Ready { url: String, qr_size: usize, qr_cells: Vec<bool> },
    NotPublished,
    Failed,
}

pub(super) fn startup_check_due(now_secs: u64, last_secs: Option<u64>) -> bool {
    last_secs.is_none_or(|l| now_secs.saturating_sub(l) >= ONE_DAY_SECS)
}

/// (display name, install command, detected) for every supported CLI.
pub(super) fn cli_rows(d: &DetectedClis) -> [(&'static str, &'static str, bool); 5] {
    [
        ("Pi", "mu's default engine: GPT, Gemini and more in one CLI", d.pi.is_some()),
        ("Claude Code", "Claude models with your Claude subscription", d.claude.is_some()),
        ("Codex", "OpenAI GPT models with your ChatGPT plan", d.codex.is_some()),
        ("Gemini", "Google Gemini models", d.gemini.is_some()),
        ("Grok", "xAI models and X search with SuperGrok or X Premium+", d.grok.is_some()),
    ]
}

pub(super) fn cli_detected(d: &DetectedClis, kind: CliToolKind) -> bool {
    CLI_KINDS.iter().position(|k| *k == kind).is_some_and(|i| cli_rows(d)[i].2)
}

pub(super) fn no_cli_detected(d: &DetectedClis) -> bool {
    cli_rows(d).iter().all(|r| !r.2)
}

/// Name of the CLI the selected engine needs, when it is missing but some other CLI was found.
pub(super) fn engine_cli_missing(d: &DetectedClis, engine: HarnessEngine) -> Option<&'static str> {
    if no_cli_detected(d) {
        return None; // the setup wizard covers this case
    }
    match engine {
        HarnessEngine::PiTokenEfficient => d.pi.is_none().then_some("Pi"),
        HarnessEngine::NativeClis => (d.claude.is_none() && d.codex.is_none() && d.gemini.is_none())
            .then_some("Claude Code, Codex or Gemini"),
    }
}

enum AppUpdate {
    Available { version: String, url: String },
    UpToDate,
    Failed,
}

/// Fetches the latest GitHub release with the system `curl` (no HTTP crate is a dependency).
/// Sends nothing but a generic User-Agent.
async fn fetch_latest_release() -> Option<String> {
    let out = crate::backend::build_cli_command("curl")
        .args(["-sS", "-L", "-m", "10", "-A", "mu-desktop", "-H", "Accept: application/vnd.github+json", RELEASE_API])
        .output()
        .await;
    let out = out.ok().filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

async fn check_app_release() -> AppUpdate {
    match fetch_latest_release().await.as_deref().and_then(parse_release) {
        Some((tag, url)) if is_newer(&tag, env!("CARGO_PKG_VERSION")) => {
            AppUpdate::Available { version: tag, url }
        }
        Some(_) => AppUpdate::UpToDate,
        None => AppUpdate::Failed,
    }
}

fn update_stamp_path() -> std::path::PathBuf {
    MuConfig::config_dir().join("last_update_check")
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub(super) fn open_path_in_explorer(path: &Path) -> bool {
    std::process::Command::new("explorer").arg(path).spawn().is_ok()
}

/// A scannable QR code: black on white in every theme.
pub(super) fn qr_tile(size: usize, cells: &[bool]) -> Option<gpui_kit::Div> {
    if size == 0 || cells.len() != size * size {
        return None;
    }
    let m = px((168.0 / size as f32).clamp(2.0, 5.0));
    Some(div().p(px(10.)).rounded(crate::ui::palette::corner(8.)).bg(rgb(0xffffff)).flex_shrink_0().flex().flex_col().children(
        cells.chunks(size).map(|row| {
            div()
                .flex()
                .children(row.iter().map(|dark| div().w(m).h(m).bg(if *dark { rgb(0x000000) } else { rgb(0xffffff) })))
        }),
    ))
}

// ---------- app methods ----------

impl MuApp {
    /// Message + optional release URL for the "Check App" button (also reports Pi).
    pub(super) async fn app_update_message(pi_bin: String) -> (String, Option<String>) {
        let local_pi = build_cli_command(&pi_bin)
            .arg("--version")
            .output()
            .await
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        let latest_pi = build_cli_command("npm")
            .args(["view", "@earendil-works/pi-coding-agent", "version"])
            .output()
            .await
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        let (app_part, url) = match check_app_release().await {
            AppUpdate::Available { version, url } => (format!("μ {version} available"), Some(url)),
            AppUpdate::UpToDate => (format!("μ {} · up to date", env!("CARGO_PKG_VERSION")), None),
            AppUpdate::Failed => ("Couldn't check for updates".to_string(), None),
        };
        let pi_part = if !local_pi.is_empty() && !latest_pi.is_empty() && !local_pi.contains(&latest_pi) {
            Some(format!("Pi update available: {local_pi} → {latest_pi}"))
        } else if !local_pi.is_empty() {
            Some(format!("Pi {local_pi}"))
        } else {
            None
        };
        let msg = match pi_part {
            Some(p) => format!("{app_part} · {p}"),
            None => app_part,
        };
        (msg, url)
    }

    /// Settings → Safety: turns the phone connection on or off, and opens its page when it goes on.
    pub(super) fn toggle_phone_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_remote_server(cx);
        if self.config.remote.enabled {
            self.settings_tab = SettingsTab::Remote;
            self.settings_search_input.update(cx, |i, cx| i.set_value("", window, cx));
        }
    }

    pub(super) fn check_phone_app(&mut self, cx: &mut Context<Self>) {
        if self.phone_app == PhoneApp::Checking {
            return;
        }
        self.phone_app = PhoneApp::Checking;
        cx.notify();
        let rt = self.runtime.clone();
        cx.spawn(async move |weak, cx| {
            let json = rt.spawn(fetch_latest_release()).await.ok().flatten();
            let found = match json {
                Some(j) if parse_release(&j).is_some() => match parse_phone_app(&j) {
                    Some(url) => {
                        let (qr_size, qr_cells) = crate::remote::qr_matrix(&url).unwrap_or_default();
                        PhoneApp::Ready { url, qr_size, qr_cells }
                    }
                    None => PhoneApp::NotPublished,
                },
                _ => PhoneApp::Failed,
            };
            let _ = weak.update(cx, |this, cx| {
                this.phone_app = found;
                cx.notify();
            });
        })
        .detach();
    }

    /// Step 1 on the Remote Control page: get the Android app onto the phone.
    pub(super) fn render_phone_app_card(&self, interactive: bool, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let (line, button) = match &self.phone_app {
            PhoneApp::Unchecked | PhoneApp::Checking => ("Looking for the latest version\u{2026}", None),
            PhoneApp::Ready { .. } => (
                "Scan this with your phone's camera, download the app and open the file. Android asks once before it installs an app from your browser.",
                Some("Copy link"),
            ),
            PhoneApp::NotPublished => ("The Android app isn't available to download yet. It will show up here once it is.", Some("Check again")),
            PhoneApp::Failed => ("Couldn't reach GitHub to look for the app. Check your connection.", Some("Check again")),
        };
        div()
            .p_3()
            .rounded(crate::ui::palette::corner(8.))
            .bg(p.bg_0)
            .border_1()
            .border_color(p.line)
            .flex()
            .items_start()
            .gap_4()
            .when_some(
                match &self.phone_app {
                    PhoneApp::Ready { qr_size, qr_cells, .. } => qr_tile(*qr_size, qr_cells),
                    _ => None,
                },
                |d, qr| d.child(qr),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_2()
                    .child(div().text_size(crate::ui::theme::ts(12.)).font_medium().text_color(p.ink_1).child("1. Get the app"))
                    .child(div().text_size(crate::ui::theme::ts(11.)).text_color(p.ink_3).child(line))
                    .when_some(button, |d, label| {
                        d.child(
                            crate::ui::a11y::a11y_button(div().id("phone-app-action"), p.signal, label, interactive)
                                .px(px(10.))
                                .py(px(4.5))
                                .rounded(crate::ui::palette::corner(6.))
                                .bg(p.bg_2)
                                .border_1()
                                .border_color(p.line_strong)
                                .text_size(crate::ui::theme::ts(11.))
                                .text_color(p.ink_2)
                                .cursor_pointer()
                                .hover(|s| s.opacity(0.9))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !crate::ui::a11y::settings_controls_interactive(this.settings_open) {
                                        return;
                                    }
                                    cx.stop_propagation();
                                    if let PhoneApp::Ready { url, .. } = &this.phone_app {
                                        cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                                        this.status_notice = Some("Copied the app's download link".into());
                                        cx.notify();
                                    } else {
                                        this.check_phone_app(cx);
                                    }
                                }))
                                .child(label),
                        )
                    }),
            )
            .into_any_element()
    }

    /// Silent, at most once a day: only surfaces a note when a newer release exists.
    pub(super) fn maybe_startup_update_check(&mut self, cx: &mut Context<Self>) {
        let stamp = update_stamp_path();
        let last = std::fs::read_to_string(&stamp).ok().and_then(|s| s.trim().parse::<u64>().ok());
        if !startup_check_due(now_secs(), last) {
            return;
        }
        let rt = self.runtime.clone();
        cx.spawn(async move |weak, cx| {
            let res = rt.spawn(check_app_release()).await.unwrap_or(AppUpdate::Failed);
            if matches!(res, AppUpdate::Failed) {
                return;
            }
            let _ = std::fs::write(&stamp, now_secs().to_string());
            if let AppUpdate::Available { version, url } = res {
                let _ = weak.update(cx, |this, cx| {
                    this.app_update_note = Some(format!("μ {version} available"));
                    this.app_update_url = Some(url);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn open_config_folder(&mut self, cx: &mut Context<Self>) {
        let dir = MuConfig::config_dir();
        let _ = std::fs::create_dir_all(&dir);
        self.status_notice = Some(if open_path_in_explorer(&dir) {
            "Opened config folder".into()
        } else {
            format!("Couldn't open {}", dir.display())
        });
        cx.notify();
    }

    pub(super) fn crash_log_path() -> std::path::PathBuf {
        MuConfig::config_dir().join("crash.log")
    }

    pub(super) fn open_crash_log(&mut self, cx: &mut Context<Self>) {
        let log = Self::crash_log_path();
        self.status_notice = Some(if !log.is_file() {
            "No crash log yet".into()
        } else if std::process::Command::new("explorer")
            .arg(format!("/select,{}", log.display()))
            .spawn()
            .is_ok()
        {
            "Opened crash log location".into()
        } else {
            format!("Couldn't open {}", log.display())
        });
        cx.notify();
    }

    /// Opens this project's list of ignored files that worktrees get, writing a first one if needed.
    pub(super) fn edit_worktree_include(&mut self, cx: &mut Context<Self>) {
        let sess = self.active_session();
        let made = if sess.has_folder() {
            git::write_worktree_include(Path::new(&sess.working_dir)).map_err(|_| "This session's folder is not in a git repository")
        } else {
            Err("Open a session with a project first")
        };
        self.status_notice = Some(match made {
            Ok((file, existed)) => {
                let _ = std::process::Command::new("notepad").arg(&file).spawn();
                let name = git::WORKTREE_INCLUDE;
                if existed { format!("Opened {name}") } else { format!("Made {name}: new worktrees get the files it lists") }
            }
            Err(why) => why.to_string(),
        });
        cx.notify();
    }

    pub(super) fn open_in_vscode(&mut self, cx: &mut Context<Self>) {
        let dir = self.current_shell_cwd();
        let notice = match which::which("code") {
            Ok(code) => {
                let mut cmd = std::process::Command::new("cmd");
                cmd.arg("/C").arg(code).arg(&dir);
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
                }
                match cmd.spawn() {
                    Ok(_) => format!("Opened {} in VS Code", dir.display()),
                    Err(e) => format!("Couldn't launch VS Code: {e}"),
                }
            }
            Err(_) => {
                open_path_in_explorer(&dir);
                format!("VS Code (`code`) not found on PATH; opened {} in Explorer instead", dir.display())
            }
        };
        self.status_notice = Some(notice);
        cx.notify();
    }

    /// Two-click engine switch (it evicts every backend session); refused mid-run.
    pub(super) fn request_engine_switch(&mut self, cx: &mut Context<Self>) {
        if !self.active_runs.is_empty() {
            self.status_notice = Some("Can't switch engine while a run is active".into());
            cx.notify();
            return;
        }
        if confirm_step(&mut self.confirm_misc, "engine", std::time::Instant::now(), CONFIRM_MIN_GAP) {
            self.config.providers.engine = self.config.providers.engine.toggle();
            let _ = self.save_config();
            self.evict_all_backend_sessions();
            let engine = self.config.providers.engine;
            self.detected_clis = DetectedClis::scan(); // pick up a CLI installed since launch
            self.status_notice = Some(match engine_cli_missing(&self.detected_clis, engine) {
                Some(missing) => {
                    self.provider_updater_open = true;
                    format!("Engine: {} · {missing} isn't installed. Click Install under Providers (bottom left)", engine_name(engine))
                }
                None => format!("Engine: {}", engine_name(engine)),
            });
        } else {
            self.status_notice = Some("Switching engine resets all agent sessions. Click again to confirm".into());
            Self::schedule_confirm_repaint(cx);
        }
        cx.notify();
    }

    /// Lean or full Claude, for every chat. Claude's process is started again for it, so not mid-run.
    pub(super) fn toggle_lean_claude(&mut self, cx: &mut Context<Self>) {
        self.status_notice = Some(if self.active_runs.is_empty() {
            let lean = !self.config.providers.claude_lean_mode;
            self.config.providers.claude_lean_mode = lean;
            let _ = self.save_config();
            self.evict_all_backend_sessions();
            if lean { "Claude: Lean. Fewer tokens, coding tools only" } else { "Claude: Full. Your own skills, helpers and MCP servers too" }.into()
        } else {
            "Can't switch Claude's mode while a run is active".into()
        });
        cx.notify();
    }

    pub(super) fn engine_switch_armed(&self) -> bool {
        self.confirm_misc
            .as_ref()
            .is_some_and(|(k, t)| *k == "engine" && t.elapsed() < CONFIRM_MAX_AGE)
    }

    /// Palette entry: turning bypass ON needs a second invocation within a few seconds.
    pub(super) fn toggle_bypass_from_palette(&mut self, cx: &mut Context<Self>) {
        if self.config.safety.bypass_permissions
            || confirm_step(&mut self.confirm_misc, "bypass", std::time::Instant::now(), CONFIRM_MIN_GAP)
        {
            self.toggle_bypass_permissions(cx);
        } else {
            self.status_notice = Some(
                "Bypass auto-approves every tool call. Run \"Toggle Bypass Permissions\" again to confirm".into(),
            );
            Self::schedule_confirm_repaint(cx);
            cx.notify();
        }
    }
}

/// Same order as `cli_rows`.
pub(super) const CLI_KINDS: [CliToolKind; 5] =
    [CliToolKind::Pi, CliToolKind::Claude, CliToolKind::Codex, CliToolKind::Gemini, CliToolKind::Grok];

impl MuApp {
    pub(super) fn trigger_cli_tool_install(&mut self, kind: CliToolKind, cx: &mut Context<Self>) {
        self.trigger_cli_tools_install(vec![kind], cx);
    }

    /// Installs missing CLIs one after another (Node.js first if needed), pointing the config at
    /// each as it lands. One that fails does not hold up the others, unless Node.js is what failed.
    /// Turns Computer Use on or off (Settings and the Live View drawer). Turning it on downloads
    /// the driver first when it is missing; if that fails it stays off and says why.
    pub(super) fn toggle_computer_use(&mut self, cx: &mut Context<Self>) {
        self.config.safety.computer_use_enabled = !self.config.safety.computer_use_enabled;
        let _ = self.save_config();
        cx.notify();
        self.fetch_computer_driver(false, cx);
    }

    /// Downloads the driver when Computer Use is on and this mu version's driver is missing: when it
    /// is switched on, and at startup (`update`) after a mu update that brings a newer driver.
    pub(super) fn fetch_computer_driver(&mut self, update: bool, cx: &mut Context<Self>) {
        use crate::backend::computer_use;
        static DOWNLOADING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !self.config.safety.computer_use_enabled
            || computer_use::driver_installed()
            || DOWNLOADING.swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        self.status_notice = Some(format!(
            "Downloading the computer-use driver (Cua Driver, {} MB)…",
            computer_use::DRIVER_DOWNLOAD_MB
        ));
        let rt = self.runtime.clone();
        cx.spawn(async move |weak, cx| {
            let res = rt
                .spawn_blocking(computer_use::install_driver)
                .await
                .unwrap_or_else(|e| Err(anyhow::anyhow!("the download task failed: {e}")));
            DOWNLOADING.store(false, std::sync::atomic::Ordering::SeqCst);
            let _ = weak.update(cx, |this, cx| {
                this.status_notice = Some(match res {
                    Ok(_) => "Computer use is ready. Agents ask you before they first see or control each app.".to_string(),
                    // Stays on: the next start of mu tries again.
                    Err(e) if update => format!("The computer-use driver could not be updated: {e}."),
                    Err(e) => {
                        this.config.safety.computer_use_enabled = false;
                        let _ = this.save_config();
                        format!("Computer use stayed off: {e}.")
                    }
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn trigger_cli_tools_install(&mut self, kinds: Vec<CliToolKind>, cx: &mut Context<Self>) {
        if self.provider_cli_updating.is_some() || kinds.is_empty() {
            return;
        }
        self.cli_install_queue = kinds.clone();
        let rt = self.runtime.clone();
        let total = kinds.len();
        cx.spawn(async move |weak, cx| {
            for (i, kind) in kinds.into_iter().enumerate() {
                let name = kind.npm_package().2;
                let started = weak.update(cx, |this, cx| {
                    this.provider_cli_updating = Some(kind);
                    this.note_setup_install(kind, None);
                    this.cli_install_queue.retain(|k| *k != kind);
                    let step = if total > 1 { format!(" ({} of {total})", i + 1) } else { String::new() };
                    let node_note = if crate::provider_catalog::resolve_npm_binary(None).is_none() {
                        " Installing Node.js first; Windows may ask for permission"
                    } else {
                        ""
                    };
                    this.status_notice = Some(format!("Installing {name}{step}…{node_note}"));
                    cx.notify();
                });
                if started.is_err() {
                    return;
                }
                let res = rt
                    .spawn(crate::provider_catalog::run_user_triggered_cli_install(kind))
                    .await
                    .unwrap_or_else(|e| Err(anyhow::anyhow!("Install task failed: {e}")));
                let Ok(ok) = weak.update(cx, |this, cx| this.finish_cli_install(kind, res, cx)) else {
                    return;
                };
                // Without Node.js the others would only ask for it again.
                if !ok && crate::provider_catalog::resolve_npm_binary(None).is_none() {
                    break;
                }
            }
            let _ = weak.update(cx, |this, cx| {
                this.cli_install_queue.clear();
                cx.notify();
            });
        })
        .detach();
    }

    fn finish_cli_install(
        &mut self,
        kind: CliToolKind,
        res: anyhow::Result<(String, Option<std::path::PathBuf>)>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.provider_cli_updating = None;
        let ok = match res {
            Ok((msg, path)) => {
                self.detected_clis = DetectedClis::scan();
                if let Some(path) = path.map(|p| p.to_string_lossy().to_string()) {
                    let (slot, bin) = match kind {
                        CliToolKind::Pi => (&mut self.detected_clis.pi, &mut self.config.providers.pi_bin),
                        CliToolKind::Claude => (&mut self.detected_clis.claude, &mut self.config.providers.claude_bin),
                        CliToolKind::Codex => (&mut self.detected_clis.codex, &mut self.config.providers.codex_bin),
                        CliToolKind::Gemini => (&mut self.detected_clis.gemini, &mut self.config.providers.gemini_bin),
                        CliToolKind::Grok => (&mut self.detected_clis.grok, &mut self.config.providers.grok_bin),
                    };
                    slot.get_or_insert_with(|| path.clone());
                    *bin = path;
                    let _ = self.save_config();
                    self.evict_all_backend_sessions();
                }
                self.provider_cli_update_note = Some(msg.clone());
                self.status_notice = Some(format!("{msg}. Click Sign in to log in."));
                self.refresh_provider_models(false, cx);
                true
            }
            Err(err) => {
                self.note_setup_install(kind, Some(err.to_string()));
                self.provider_cli_update_note = Some(err.to_string());
                self.status_notice = Some(err.to_string());
                false
            }
        };
        cx.notify();
        ok
    }

    /// Closes setup and makes the engine and lead model match what was actually installed, so
    /// the first message doesn't hit a missing CLI.
    pub(super) fn finish_first_run(&mut self, cx: &mut Context<Self>) {
        let pending = std::mem::take(&mut self.config.setup_pending);
        let d = self.detected_clis.clone();
        let mut notes = Vec::new();
        if self.config.providers.engine == HarnessEngine::PiTokenEfficient && d.pi.is_none() {
            self.config.providers.engine = HarnessEngine::NativeClis;
            notes.push("Engine: Native, since Pi isn't installed".to_string());
        }
        // Under Pi any provider works; under Native each provider needs its own CLI.
        if self.config.providers.engine == HarnessEngine::NativeClis {
            let usable = |p: Provider| match p {
                Provider::Anthropic => d.claude.is_some(),
                Provider::OpenAI => d.codex.is_some(),
                Provider::Google => d.gemini.is_some(),
                Provider::XAi => d.grok.is_some(),
            };
            let lead_ok = self
                .default_new_session_nodes()
                .first()
                .is_some_and(|n| usable(n.model.provider));
            if !lead_ok {
                if let Some(m) = self.provider_catalog.models.iter().find(|m| usable(m.provider)).cloned() {
                    self.config.orchestration.default_lead_model_id = m.cli_model_id.clone();
                    notes.push(format!("Lead model: {}", m.display_name));
                }
            }
        }
        if pending || !notes.is_empty() {
            let _ = self.save_config();
        }
        if !notes.is_empty() {
            self.evict_all_backend_sessions();
            // The untouched draft session still carries the old chain; give it the new default.
            if self.active_session().entries.is_empty() {
                let nodes = self.default_new_session_nodes();
                self.active_session_mut().nodes = nodes;
            }
            self.status_notice = Some(notes.join(" · "));
        }
        cx.notify();
    }

    /// Opens the CLI in its own terminal window so the user can finish its login flow.
    pub(super) fn open_cli_sign_in(&mut self, kind: CliToolKind, cx: &mut Context<Self>) {
        let p = &self.config.providers;
        let bin = match kind {
            CliToolKind::Pi => &p.pi_bin,
            CliToolKind::Claude => &p.claude_bin,
            CliToolKind::Codex => &p.codex_bin,
            CliToolKind::Gemini => &p.gemini_bin,
            CliToolKind::Grok => &p.grok_bin,
        };
        let Some(path) = crate::provider_catalog::resolve_cli_binary(bin) else {
            self.status_notice = Some(format!("{} wasn't found", kind.npm_package().2));
            cx.notify();
            return;
        };
        // Codex and Grok have a dedicated login command; the others ask on first launch (Pi: type /login).
        let args = if matches!(kind, CliToolKind::Codex | CliToolKind::Grok) { "login" } else { "" };
        #[cfg(windows)]
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", "powershell", "-NoExit", "-Command", "& $env:MU_CLI $env:MU_CLI_ARGS"])
            .env("MU_CLI", &path)
            .env("MU_CLI_ARGS", args)
            .spawn();
        self.status_notice = Some(match kind {
            CliToolKind::Pi => "Pi opened in a terminal. Type /login there to sign in".into(),
            _ => format!("{} opened in a terminal. Follow its sign-in steps", kind.npm_package().2),
        });
        if kind == CliToolKind::Grok {
            self.wait_for_grok(cx);
        }
        cx.notify();
    }

    /// Installs Grok, or opens its sign-in in the browser.
    pub(super) fn connect_grok(&mut self, cx: &mut Context<Self>) {
        if self.detected_clis.grok.is_none() {
            self.trigger_cli_tool_install(CliToolKind::Grok, cx);
        } else if !crate::backend::grok::ready() {
            self.open_cli_sign_in(CliToolKind::Grok, cx);
        }
    }

    /// Notices by itself when the sign-in in the other window is done.
    fn wait_for_grok(&mut self, cx: &mut Context<Self>) {
        let (rt, cfg) = (self.runtime.clone(), self.config.providers.clone());
        cx.spawn(async move |weak, cx| {
            for _ in 0..60 {
                cx.background_executor().timer(std::time::Duration::from_secs(5)).await;
                let cfg = cfg.clone();
                let look = rt.spawn(async move { crate::provider_catalog::grok_models(&cfg).await }).await;
                if !matches!(look, Ok(Ok((_, true)))) {
                    if weak.upgrade().is_none() {
                        return;
                    }
                    continue;
                }
                let _ = weak.update(cx, |this, cx| {
                    this.refresh_provider_models(false, cx);
                    this.status_notice = Some("Grok is connected. Pick a Grok model for any agent or bot, or ask any agent to search X".into());
                    cx.notify();
                });
                return;
            }
        })
        .detach();
    }
}

pub(super) fn engine_name(e: HarnessEngine) -> &'static str {
    match e {
        HarnessEngine::PiTokenEfficient => "Pi",
        HarnessEngine::NativeClis => "Native",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(pi: bool, claude: bool, codex: bool, gemini: bool) -> DetectedClis {
        let s = |b: bool| b.then(|| "x".to_string());
        DetectedClis { pi: s(pi), claude: s(claude), codex: s(codex), gemini: s(gemini), grok: None }
    }

    #[test]
    fn version_compare() {
        assert!(is_newer("v0.2.0", "0.1.0"));
        assert!(is_newer("0.1.1", "0.1.0"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(is_newer("0.10.0", "0.9.0"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("v0.0.9", "0.1.0"));
        assert!(!is_newer("garbage", "0.1.0"));
        assert!(is_newer("0.2", "0.1.9"));
        assert_eq!(parse_version("v1.2.3-beta.1"), Some((1, 2, 3)));
    }

    #[test]
    fn phone_app_link_needs_a_signed_build_from_the_release_page() {
        let rel = |name: &str, host: &str| {
            format!(r#"{{"tag_name":"v1","assets":[{{"name":"mu-setup-1-x64.exe","browser_download_url":"x"}},{{"name":"{name}","browser_download_url":"{host}/v1/{name}"}}]}}"#)
        };
        let ours = "https://github.com/gajishere/mu-releases/releases/download";
        assert_eq!(parse_phone_app(&rel("mu-mobile-0.3.0-b9.apk", ours)), Some(format!("{ours}/v1/mu-mobile-0.3.0-b9.apk")));
        assert_eq!(parse_phone_app(&rel("mu-mobile-0.3.0-b9-UNSIGNED-debugkey.apk", ours)), None);
        assert_eq!(parse_phone_app(&rel("mu-mobile-0.3.0-b9.apk", "https://example.com")), None);
        assert_eq!(parse_phone_app(r#"{"tag_name":"v1","assets":[]}"#), None);
        let renamed = "https://github.com/gajishere/mu/releases/download";
        assert!(parse_phone_app(&rel("mu-mobile-0.3.0-b9.apk", renamed)).is_some());
        assert_eq!(parse_phone_app(&rel("mu-mobile-0.3.0-b9.apk", "https://github.com/gajishere/mu-evil/releases/download")), None);
        assert!(crate::remote::qr_matrix(&format!("{ours}/v1/mu-mobile-0.3.0-b9.apk")).is_some());
    }

    #[test]
    fn release_json_and_daily_gate() {
        let (t, u) = parse_release(r#"{"tag_name":"v0.3.1","html_url":"https://x/r"}"#).unwrap();
        assert_eq!((t.as_str(), u.as_str()), ("0.3.1", "https://x/r"));
        assert!(parse_release("{\"message\":\"Not Found\"}").is_none());
        assert!(startup_check_due(1000, None));
        assert!(!startup_check_due(1000, Some(900)));
        assert!(startup_check_due(ONE_DAY_SECS + 900, Some(900)));
    }

    #[test]
    fn missing_cli_decision() {
        assert!(no_cli_detected(&d(false, false, false, false)));
        assert!(!no_cli_detected(&d(false, true, false, false)));
        let e = HarnessEngine::PiTokenEfficient;
        assert_eq!(engine_cli_missing(&d(false, false, false, false), e), None);
        assert_eq!(engine_cli_missing(&d(false, true, false, false), e), Some("Pi"));
        assert_eq!(engine_cli_missing(&d(true, false, false, false), e), None);
        let n = HarnessEngine::NativeClis;
        assert!(engine_cli_missing(&d(true, false, false, false), n).is_some());
        assert_eq!(engine_cli_missing(&d(true, false, true, false), n), None);
    }
}
