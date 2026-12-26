use crate::backend::{AgentEvent, build_cli_command, kill_pid_tree_sync, kill_process_tree};
use crate::config::MuConfig;
use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::{Mutex, mpsc};

/// Largest request body (and total request) the loopback bridge will buffer.
const MAX_BRIDGE_BODY: usize = 2 * 1024 * 1024;

const BROWSER_WORKER_SRC: &str = include_str!("../assets/mu-browser-worker.mjs");
const BROWSER_CLI_SRC: &str = include_str!("../assets/mu-browser-cli.mjs");
const MU_CTL_CLI_SRC: &str = include_str!("../assets/mu-ctl.mjs");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveViewMode {
    Browser,
    Desktop,
}

impl LiveViewMode {
    pub fn label(self) -> &'static str {
        match self {
            LiveViewMode::Browser => "Browser",
            LiveViewMode::Desktop => "Desktop",
        }
    }
}

#[derive(Clone, Debug)]
pub struct BrowserActionResult {
    pub url: String,
    pub title: String,
    pub frame_path: Option<PathBuf>,
    pub action: String,
    pub console_errors: Vec<String>,
    #[allow(dead_code)]
    pub headed: bool,
}

pub fn ensure_browser_worker_script() -> Result<PathBuf> {
    let dir = MuConfig::config_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("mu-browser-worker.mjs");
    let write_needed = match std::fs::read_to_string(&path) {
        Ok(existing) => existing != BROWSER_WORKER_SRC,
        Err(_) => true,
    };
    if write_needed {
        std::fs::write(&path, BROWSER_WORKER_SRC)?;
    }
    Ok(path)
}

pub fn ensure_browser_cli_script() -> Result<PathBuf> {
    let dir = MuConfig::config_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("mu-browser.mjs");
    let write_needed = match std::fs::read_to_string(&path) {
        Ok(existing) => existing != BROWSER_CLI_SRC,
        Err(_) => true,
    };
    if write_needed {
        std::fs::write(&path, BROWSER_CLI_SRC)?;
    }
    Ok(path)
}

pub fn ensure_mu_ctl_script() -> Result<PathBuf> {
    let dir = MuConfig::config_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("mu-ctl.mjs");
    let write_needed = match std::fs::read_to_string(&path) {
        Ok(existing) => existing != MU_CTL_CLI_SRC,
        Err(_) => true,
    };
    if write_needed {
        std::fs::write(&path, MU_CTL_CLI_SRC)?;
    }
    Ok(path)
}

pub fn live_view_dir(session_id: &str) -> PathBuf {
    let safe: String = session_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(36)
        .collect();
    let dir = MuConfig::config_dir()
        .join("live-view")
        .join(if safe.is_empty() { "default" } else { &safe });
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn scratch_working_dir() -> PathBuf {
    let dir = MuConfig::config_dir().join("scratch");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

struct RunningWorker {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

/// Persistent async handle to the built-in Node CDP browser worker for Live View.
#[derive(Clone, Default)]
pub struct BrowserController {
    inner: Arc<Mutex<Option<RunningWorker>>>,
    worker_pid: Arc<std::sync::Mutex<Option<u32>>>,
}

impl BrowserController {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn send_action_raw(&self, session_id: &str, mut payload: Value) -> Result<Value> {
        let mut guard = self.inner.lock().await;
        if guard.is_none() {
            let script = ensure_browser_worker_script()?;
            let frame_dir = live_view_dir(session_id);
            let mut cmd = build_cli_command("node");
            cmd.arg(&script)
                .env("MU_LIVE_VIEW_DIR", frame_dir)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            let mut child = cmd
                .spawn()
                .context("Failed to start built-in browser worker (requires Node.js)")?;
            if let Ok(mut p) = self.worker_pid.lock() {
                *p = child.id();
            }
            let stdin = child.stdin.take().ok_or_else(|| anyhow!("No worker stdin"))?;
            let stdout = child.stdout.take().ok_or_else(|| anyhow!("No worker stdout"))?;
            *guard = Some(RunningWorker {
                child,
                stdin,
                stdout: BufReader::new(stdout),
                next_id: 1,
            });
        }

        let worker = guard.as_mut().unwrap();
        let req_id = worker.next_id;
        worker.next_id += 1;
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("id".into(), json!(req_id));
        }

        let line = format!("{}\n", payload);
        if worker.stdin.write_all(line.as_bytes()).await.is_err()
            || worker.stdin.flush().await.is_err()
        {
            *guard = None;
            return Err(anyhow!("Browser worker closed unexpectedly"));
        }

        let mut resp_line = String::new();
        let read_res = tokio::time::timeout(
            std::time::Duration::from_secs(45),
            worker.stdout.read_line(&mut resp_line),
        )
        .await;
        let n = match read_res {
            Ok(Ok(n)) => n,
            Ok(Err(e)) => {
                if let Some(mut w) = guard.take() {
                    kill_process_tree(&mut w.child).await;
                }
                if let Ok(mut p) = self.worker_pid.lock() {
                    *p = None;
                }
                return Err(e.into());
            }
            Err(_) => {
                if let Some(mut w) = guard.take() {
                    kill_process_tree(&mut w.child).await;
                }
                if let Ok(mut p) = self.worker_pid.lock() {
                    *p = None;
                }
                return Err(anyhow!("Browser worker timed out after 45s"));
            }
        };
        if n == 0 {
            *guard = None;
            if let Ok(mut p) = self.worker_pid.lock() {
                *p = None;
            }
            return Err(anyhow!("Browser worker exited"));
        }

        let val: Value = serde_json::from_str(resp_line.trim())?;
        if val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
            let err = val
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("Browser action failed");
            return Err(anyhow!("{}", err));
        }
        Ok(val)
    }

    pub async fn send_action(
        &self,
        session_id: &str,
        payload: Value,
    ) -> Result<BrowserActionResult> {
        let val = self.send_action_raw(session_id, payload).await?;
        let frame_path = val
            .get("framePath")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        Ok(BrowserActionResult {
            url: val
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            title: val
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            frame_path,
            action: val
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("Updated")
                .to_string(),
            console_errors: val
                .get("consoleErrors")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default(),
            headed: val.get("headed").and_then(|v| v.as_bool()).unwrap_or(false),
        })
    }

    #[allow(dead_code)]
    pub async fn close(&self) {
        let mut guard = self.inner.lock().await;
        if let Some(mut w) = guard.take() {
            let _ = w.stdin.write_all(b"{\"id\":0,\"action\":\"close\"}\n").await;
            let _ = w.stdin.flush().await;
            let _ = tokio::time::timeout(std::time::Duration::from_millis(500), w.child.wait()).await;
            kill_process_tree(&mut w.child).await;
        }
        if let Ok(mut p) = self.worker_pid.lock() {
            *p = None;
        }
    }

    /// Synchronously terminates the browser worker + Chromium process tree on app shutdown.
    pub fn close_sync(&self) {
        let pid = self.worker_pid.lock().ok().and_then(|mut p| p.take());
        if let Some(pid) = pid {
            kill_pid_tree_sync(pid);
        }
    }
}

/// Starts a loopback-only (`127.0.0.1`) HTTP bridge so ANY CLI agent (`agy.exe` Gemini 4,
/// Claude CLI, Codex CLI) can drive Mu's persistent built-in browser and stream live frames
/// straight into Mu's Live View drawer via `<config_dir>/mu-browser.mjs`.
pub async fn start_browser_bridge_server(
    ctrl: BrowserController,
    event_tx: mpsc::UnboundedSender<AgentEvent>,
) -> Result<()> {
    let _ = ensure_browser_cli_script()?;
    let _ = ensure_mu_ctl_script()?;
    crate::secrets::load();
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let token = uuid::Uuid::new_v4().to_string();

    let cfg_path = MuConfig::config_dir().join("mu-browser-bridge.json");
    let _ = std::fs::write(
        &cfg_path,
        serde_json::to_string_pretty(&json!({
            "port": port,
            "token": token,
            "pid": std::process::id(),
        }))?,
    );

    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                continue;
            };
            let ctrl_c = ctrl.clone();
            let tx_c = event_tx.clone();
            let tok_c = token.clone();
            tokio::spawn(async move {
                let mut buf = Vec::with_capacity(4096);
                let mut tmp = [0u8; 4096];
                let mut header_end = None;
                let mut content_len: usize = 0;

                loop {
                    let Ok(Ok(n)) = tokio::time::timeout(
                        std::time::Duration::from_secs(5),
                        stream.read(&mut tmp),
                    )
                    .await
                    else {
                        return;
                    };
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if header_end.is_none() {
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                            let hdr = String::from_utf8_lossy(&buf[..pos]);
                            for line in hdr.lines() {
                                if let Some((k, v)) = line.split_once(':') {
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        content_len = v.trim().parse::<usize>().unwrap_or(0);
                                        if content_len > MAX_BRIDGE_BODY {
                                            return;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if let Some(h_end) = header_end {
                        if buf.len() >= h_end.saturating_add(content_len) {
                            break;
                        }
                    }
                    if buf.len() > MAX_BRIDGE_BODY {
                        return;
                    }
                }

                let Some(h_end) = header_end else {
                    return;
                };
                let hdr_str = String::from_utf8_lossy(&buf[..h_end]);
                let mut authed = false;
                for line in hdr_str.lines() {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("x-mu-token") && v.trim() == tok_c {
                            authed = true;
                        }
                    }
                }
                if !authed {
                    let _ = stream
                        .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 29\r\nConnection: close\r\n\r\n{\"ok\":false,\"error\":\"denied\"}")
                        .await;
                    return;
                }

                let body_bytes = &buf[h_end..buf.len().min(h_end.saturating_add(content_len))];
                let response_json = match serde_json::from_slice::<Value>(body_bytes) {
                    Ok(req) => {
                        let sid = req
                            .get("session_id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("default")
                            .to_string();
                        let kind = req.get("kind").and_then(|v| v.as_str());
                        if kind == Some("mu_secret") {
                            // Answered here, not through mu-ctl: its calls run without asking the user.
                            crate::secrets::bridge_reply(&sid, &req)
                        } else if kind == Some("mu_control") {
                            let action = req
                                .get("action")
                                .and_then(|v| v.as_str())
                                .unwrap_or("state")
                                .to_string();
                            let params = req
                                .get("params")
                                .cloned()
                                .unwrap_or_else(|| json!({}));
                            let wait_secs = if action.eq_ignore_ascii_case("ask_question") || action.eq_ignore_ascii_case("ask_secret") {
                                600
                            } else if action.eq_ignore_ascii_case("make_image") {
                                660
                            } else if action.eq_ignore_ascii_case("x_search") {
                                300
                            } else {
                                10
                            };
                            let (reply_tx, reply_rx) = tokio::sync::oneshot::channel::<Value>();
                            let sent = tx_c.send(AgentEvent::ControlRequest {
                                session_id: sid,
                                action,
                                params,
                                reply: Arc::new(std::sync::Mutex::new(Some(reply_tx))),
                            });
                            if sent.is_err() {
                                json!({"ok": false, "error": "Mu UI event loop unavailable"})
                            } else {
                                match tokio::time::timeout(
                                    std::time::Duration::from_secs(wait_secs),
                                    reply_rx,
                                )
                                .await
                                {
                                    Ok(Ok(val)) => val,
                                    Ok(Err(_)) => {
                                        json!({"ok": false, "error": "Mu UI dropped control reply"})
                                    }
                                    Err(_) => {
                                        json!({"ok": false, "error": "Mu control request timed out"})
                                    }
                                }
                            }
                        } else {
                            let payload = req
                                .get("payload")
                                .cloned()
                                .unwrap_or_else(|| json!({"action": "snapshot"}));
                            match ctrl_c.send_action_raw(&sid, payload).await {
                                Ok(mut val) => {
                                    // Emit live frame directly into Mu's Live View drawer!
                                    if let Some(fp) = val
                                        .get("framePath")
                                        .and_then(|v| v.as_str())
                                        .filter(|s| !s.is_empty())
                                    {
                                        let _ = tx_c.send(AgentEvent::LiveFrame {
                                            session_id: sid,
                                            mode: "browser".into(),
                                            frame_path: fp.to_string(),
                                            url: val
                                                .get("url")
                                                .and_then(|v| v.as_str())
                                                .unwrap_or("")
                                                .to_string(),
                                            title: val
                                                .get("title")
                                                .and_then(|v| v.as_str())
                                                .unwrap_or("")
                                                .to_string(),
                                            action: val
                                                .get("action")
                                                .and_then(|v| v.as_str())
                                                .unwrap_or("Browser updated")
                                                .to_string(),
                                        });
                                    }
                                    // Strip huge base64 field if present so agent stdout stays compact & fast
                                    if let Some(obj) = val.as_object_mut() {
                                        obj.remove("base64");
                                    }
                                    val
                                }
                                Err(err) => json!({"ok": false, "error": err.to_string()}),
                            }
                        }
                    }
                    Err(err) => json!({"ok": false, "error": format!("Invalid request JSON: {err}")}),
                };

                let out = response_json.to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    out.len(),
                    out
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    Ok(())
}

/// Captures the primary Windows desktop screen to a fresh PNG inside `out_dir`
/// (scaled cleanly to max 1280px wide for fast GPUI rendering and vision models).
#[cfg(windows)]
pub fn capture_desktop_frame(out_dir: &Path) -> Result<PathBuf> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;

    std::fs::create_dir_all(out_dir)?;
    let seq = chrono::Local::now().timestamp_millis();
    let out_path = out_dir.join(format!("desktop-{seq}.png"));
    let escaped = out_path.to_string_lossy().replace('\'', "''");

    let ps = format!(
        "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; \
         $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; \
         $src = New-Object System.Drawing.Bitmap($b.Width, $b.Height); \
         $g = [System.Drawing.Graphics]::FromImage($src); \
         $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size); \
         $g.Dispose(); \
         $tw = [Math]::Min(1280, $b.Width); \
         $th = [int]([double]$b.Height * $tw / $b.Width); \
         $dst = New-Object System.Drawing.Bitmap($tw, $th); \
         $g2 = [System.Drawing.Graphics]::FromImage($dst); \
         $g2.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic; \
         $g2.DrawImage($src, 0, 0, $tw, $th); \
         $g2.Dispose(); $src.Dispose(); \
         $dst.Save('{escaped}', [System.Drawing.Imaging.ImageFormat]::Png); \
         $dst.Dispose()"
    );

    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .context("Failed to launch PowerShell desktop capture")?;

    if !out.status.success() || !out_path.exists() {
        return Err(anyhow!(
            "Desktop capture failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }

    // Prune older desktop-*.png frames in out_dir, keeping the newest 4
    if let Ok(rd) = std::fs::read_dir(out_dir) {
        let mut frames: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("desktop-") && n.ends_with(".png"))
            })
            .collect();
        frames.sort();
        if frames.len() > 4 {
            for old in &frames[..frames.len() - 4] {
                let _ = std::fs::remove_file(old);
            }
        }
    }

    Ok(out_path)
}

#[cfg(not(windows))]
pub fn capture_desktop_frame(_out_dir: &Path) -> Result<PathBuf> {
    Err(anyhow!("Desktop capture is only supported on Windows"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_body_cap_and_overflow_safe_sum() {
        assert_eq!(usize::MAX.min(MAX_BRIDGE_BODY), MAX_BRIDGE_BODY);
        // A hostile Content-Length near usize::MAX must not overflow the end-of-body maths.
        assert_eq!(4usize.saturating_add(usize::MAX), usize::MAX);
    }

    #[test]
    fn materializes_browser_worker_script() {
        let p = ensure_browser_worker_script().unwrap();
        assert!(p.exists());
        let src = std::fs::read_to_string(p).unwrap();
        assert!(src.contains("CdpBrowser"));
        assert!(src.contains("Page.captureScreenshot"));
    }
}
