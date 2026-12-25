//! Computer use through Cua Driver (MIT, github.com/trycua/cua). Agents drive Windows apps in
//! the background through the driver's accessibility and window-message paths, so the user's
//! pointer, keyboard and focus stay theirs.
//!
//! Every agent gets the driver as an MCP server, but never directly: each stage runs
//! `assets/mu-cua-mcp.mjs`, a small MCP server of Mu's own that hides the driver's risky tools,
//! asks Mu (through the gate below) before an agent may see and control an app, and adds a
//! window recorder for animation checks. The gate decides with Mu's policy and shows approval
//! cards, so Claude, Codex, Gemini and Pi share one approval path whatever their own rules are.
//!
//! Pooled agent processes (warm Pi and agy leads) outlive a turn, so the gate is one Mu-wide
//! endpoint and each agent process carries a token; each turn binds its token to that turn's
//! cards and cancel signal, and a call between turns is refused.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Context, Result, bail};
use serde_json::json;

use super::claude_hook::{self, HookStage, Shared};
use super::{AgentEvent, StageInvocation};
use crate::config::MuConfig;
use crate::model::AgentRoleKind;

pub const DRIVER_VERSION: &str = "0.85.0";
const DRIVER_FOLDER: &str = "cua-driver-rs-0.85.0-windows-x86_64";
const DRIVER_URL: &str = "https://github.com/trycua/cua/releases/download/cua-driver-rs-v0.85.0/cua-driver-rs-0.85.0-windows-x86_64.zip";
/// SHA-256 of the release zip above, checked before anything in it runs.
const DRIVER_SHA256: &str = "1e351a02c6166c6199ecbf11faf32b44e99482b0cd6d9c1e9f76d5edd39a13bc";
pub const DRIVER_DOWNLOAD_MB: u32 = 33;
const PROXY_SRC: &str = include_str!("../../assets/mu-cua-mcp.mjs");
/// MCP server name agents see the tools under (`mcp__computer__click` in Claude).
pub const MCP_NAME: &str = "computer";

pub fn driver_exe() -> PathBuf {
    MuConfig::config_dir().join("cua-driver").join(DRIVER_VERSION).join("cua-driver.exe")
}

pub fn driver_installed() -> bool {
    driver_exe().is_file()
}

#[cfg(windows)]
fn hidden(program: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new(program);
    c.creation_flags(0x0800_0000);
    c
}
#[cfg(not(windows))]
fn hidden(program: &str) -> std::process::Command {
    std::process::Command::new(program)
}

fn run(cmd: &mut std::process::Command, what: &str) -> Result<String> {
    let out = cmd.output().with_context(|| format!("could not start {what}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no details");
        bail!("{what} failed: {}", line.trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// The SHA-256 line of `certutil -hashfile <file> SHA256` output, lowercased without spaces.
fn parse_certutil_sha256(out: &str) -> Option<String> {
    out.lines()
        .map(|l| l.trim().replace(' ', "").to_ascii_lowercase())
        .find(|l| l.len() == 64 && l.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Downloads the pinned driver release, checks its SHA-256 and unpacks it into Mu's config
/// folder. Blocking: run it off the UI thread. Nothing from the zip runs before the check.
pub fn install_driver() -> Result<PathBuf> {
    let root = MuConfig::config_dir().join("cua-driver");
    let staging = root.join(format!(".download-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&staging)?;
    let result = (|| {
        let zip = staging.join("driver.zip");
        run(
            hidden("curl.exe").args(["-sS", "-L", "--fail", "-m", "900", "-A", "mu-desktop", "-o"]).arg(&zip).arg(DRIVER_URL),
            "the download",
        )?;
        let hash = run(hidden("certutil").args(["-hashfile"]).arg(&zip).arg("SHA256"), "the checksum")?;
        if parse_certutil_sha256(&hash).as_deref() != Some(DRIVER_SHA256) {
            bail!("the download did not match the expected checksum, so it was deleted");
        }
        run(hidden("tar.exe").arg("-xf").arg(&zip).arg("-C").arg(&staging), "unpacking")?;
        let unpacked = staging.join(DRIVER_FOLDER);
        if !unpacked.join("cua-driver.exe").is_file() {
            bail!("the download did not contain cua-driver.exe");
        }
        let dest = root.join(DRIVER_VERSION);
        let _ = std::fs::remove_dir_all(&dest);
        std::fs::rename(&unpacked, &dest)?;
        // Drivers of earlier mu versions. One still in use stays for next time.
        for old in std::fs::read_dir(&root)?.flatten().filter(|d| d.path() != dest && d.path() != staging) {
            let _ = std::fs::remove_dir_all(old.path());
        }
        Ok(dest.join("cua-driver.exe"))
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// Writes the gate script into Mu's config folder (agents cannot write there) and returns it.
pub fn ensure_proxy_script() -> Result<PathBuf> {
    let dir = MuConfig::config_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("mu-cua-mcp.mjs");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(PROXY_SRC) {
        std::fs::write(&path, PROXY_SRC)?;
    }
    Ok(path)
}

type Bindings = Arc<Mutex<HashMap<String, Arc<Shared>>>>;

struct Gate {
    url: String,
    bindings: Bindings,
}

static GATE: OnceLock<std::result::Result<Gate, String>> = OnceLock::new();

/// The Mu-wide gate endpoint, started on first use. Call from inside the tokio runtime.
fn gate() -> Result<&'static Gate> {
    let g = GATE.get_or_init(|| {
        let std_listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        std_listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let port = std_listener.local_addr().map_err(|e| e.to_string())?.port();
        let listener = tokio::net::TcpListener::from_std(std_listener).map_err(|e| e.to_string())?;
        let bindings: Bindings = Arc::default();
        let b = bindings.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else { continue };
                let b = b.clone();
                tokio::spawn(async move {
                    let known = |t: &str| b.lock().map(|m| m.contains_key(t)).unwrap_or(false);
                    let Some((token, body)) = claude_hook::read_request_with(&mut stream, known).await else {
                        // An unknown token is an agent process between turns (or a stray caller).
                        claude_hook::write_reply(&mut stream, None).await;
                        return;
                    };
                    let shared = b.lock().ok().and_then(|m| m.get(&token).cloned());
                    let reply = match shared {
                        Some(s) => claude_hook::decide(&s, &body).await,
                        None => claude_hook::hook_output(Some(false), "Mu is not running this agent right now."),
                    };
                    claude_hook::write_reply(&mut stream, Some(reply)).await;
                });
            }
        });
        Ok(Gate { url: format!("http://127.0.0.1:{port}/gate"), bindings })
    });
    g.as_ref().map_err(|e| anyhow::anyhow!("computer-use gate: {e}"))
}

/// A token bound to one turn's approval context; unbinds when the turn ends (dropped).
pub struct StageGate {
    token: String,
    shared: Arc<Shared>,
    bindings: Bindings,
}

impl StageGate {
    pub fn waiting(&self) -> Arc<AtomicUsize> {
        self.shared.waiting.clone()
    }
}

impl Drop for StageGate {
    fn drop(&mut self) {
        if let Ok(mut m) = self.bindings.lock()
            && m.get(&self.token).is_some_and(|s| Arc::ptr_eq(s, &self.shared))
        {
            m.remove(&self.token);
        }
    }
}

fn bind(token: &str, stage: HookStage, waiting: Option<Arc<AtomicUsize>>) -> Result<StageGate> {
    let g = gate()?;
    let shared = Arc::new(match waiting {
        Some(w) => Shared::with_waiting(stage, w),
        None => Shared::new(stage),
    });
    g.bindings.lock().map_err(|_| anyhow::anyhow!("gate lock"))?.insert(token.to_string(), shared.clone());
    Ok(StageGate { token: token.to_string(), shared, bindings: g.bindings.clone() })
}

/// A token for an agent process that outlives one turn: the same `scope` gives the same token
/// for the whole Mu run (so each turn can bind it again), and nothing outside Mu can derive it.
pub fn pooled_token(scope: &str) -> String {
    static KEY: OnceLock<[u8; 32]> = OnceLock::new();
    let key = KEY.get_or_init(|| {
        let mut k = [0u8; 32];
        k[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        k[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        k
    });
    blake3::keyed_hash(key, scope.as_bytes()).to_hex().to_string()
}

/// One stage's computer-use MCP server: how to start it, plus the binding that keeps its
/// approvals live for this turn (drop it when the turn ends).
pub struct StageComputerUse {
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub gate: StageGate,
}

impl StageComputerUse {
    /// `{"command","args","env"}` as Claude's and Codex's MCP configs take it.
    pub fn server_json(&self) -> serde_json::Value {
        let env: serde_json::Map<String, serde_json::Value> =
            self.env.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
        json!({"command": self.command, "args": self.args, "env": env})
    }
}

/// Returns `true` once per session while the driver is missing, resetting once it is installed.
fn should_notify_missing_driver(session_id: &str, installed: bool) -> bool {
    static NOTIFIED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let mut seen = NOTIFIED
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if installed {
        seen.remove(session_id);
        false
    } else {
        seen.insert(session_id.to_string())
    }
}

/// Sets up computer use for one stage when it is on in Settings, or `None` (after telling the
/// user why, when something is missing). `token`: `None` for a process that lives one turn,
/// `Some(pooled_token(..))` for a pooled one. `waiting`: an existing idle-hold counter to share.
pub fn for_stage(
    inv: &StageInvocation<'_>,
    token: Option<String>,
    waiting: Option<Arc<AtomicUsize>>,
) -> Option<StageComputerUse> {
    if !inv.config.safety.computer_use_enabled {
        return None;
    }
    let notice = |text: String| {
        let _ = inv.tx.send(AgentEvent::SystemNotice { session_id: inv.session_id.to_string(), text, is_error: false });
    };
    let installed = driver_installed();
    if should_notify_missing_driver(inv.session_id, installed) {
        notice("Computer use is on, but its driver isn't downloaded yet. Turn Computer Use off and on in Settings → Safety to download it.".into());
    }
    if !installed {
        return None;
    }
    let setup = (|| -> Result<StageComputerUse> {
        let node = which::which("node").context("Node.js was not found")?;
        let script = ensure_proxy_script()?;
        let token = token.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let label = if inv.node.kind == AgentRoleKind::Lead { "Lead".to_string() } else { inv.node.role.clone() };
        let url = gate()?.url.clone();
        let binding = bind(
            &token,
            HookStage {
                session_id: inv.session_id.to_string(),
                node_id: inv.node.id.clone(),
                origin: if inv.node.kind == AgentRoleKind::Lead { String::new() } else { inv.node.role.clone() },
                working_dir: inv.working_dir.to_path_buf(),
                policy: super::pi::PiPolicyCtx::from_config(inv.config, inv.node.sandbox),
                inbox: inv.approval_rx.clone(),
                tx: inv.tx.clone(),
                cancel: inv.cancel_rx.clone(),
                pre_turn_gate: inv.pre_turn_gate.clone(),
            },
            waiting,
        )?;
        Ok(StageComputerUse {
            command: node.to_string_lossy().to_string(),
            args: vec![script.to_string_lossy().to_string()],
            env: vec![
                ("MU_CUA_DRIVER".into(), driver_exe().to_string_lossy().to_string()),
                ("MU_CUA_GATE_URL".into(), url),
                ("MU_CUA_TOKEN".into(), token),
                ("MU_CUA_LABEL".into(), label),
                ("MU_CUA_HOST_PID".into(), std::process::id().to_string()),
            ],
            gate: binding,
        })
    })();
    match setup {
        Ok(s) => Some(s),
        Err(e) => {
            notice(format!("Computer use is off for this stage ({e})."));
            None
        }
    }
}

/// Added to an agent's instructions when it has computer use.
pub const AGENT_NOTE: &str = "You can see and control Windows apps through the `computer` tools (Cua Driver). They work in the background: the user's own mouse and keyboard are never used. Read a window with get_window_state before acting on it, and prefer element_token actions over x/y pixels. The first time you touch an app, Mu asks the user to approve it. To check an animation, keep the window un-minimized and use record_window, which returns a strip of frames and how evenly they arrived.";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SandboxMode;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::{mpsc, watch};

    #[test]
    fn certutil_output_parses() {
        let out = "SHA256 hash of driver.zip:\r\n1e 35 1a 02 c6 16 6c 61 99 ec bf 11 fa f3 2b 44 e9 94 82 b0 cd 6d 9c 1e 9f 76 d5 ed d3 9a 13 bc\r\nCertUtil: -hashfile command completed successfully.\r\n";
        assert_eq!(parse_certutil_sha256(out).as_deref(), Some(DRIVER_SHA256));
        let modern = "SHA256 hash of x:\n1e351a02c6166c6199ecbf11faf32b44e99482b0cd6d9c1e9f76d5edd39a13bc\nCertUtil: done\n";
        assert_eq!(parse_certutil_sha256(modern).as_deref(), Some(DRIVER_SHA256));
        assert_eq!(parse_certutil_sha256("CertUtil: error"), None);
    }

    /// Downloads the real release into MU_CONFIG_DIR. Run by hand: `cargo test --bin mu -- --ignored installs_the_driver`.
    #[test]
    #[ignore]
    fn installs_the_driver() {
        let exe = install_driver().unwrap();
        assert!(exe.is_file() && driver_installed(), "{}", exe.display());
    }

    #[test]
    fn pooled_tokens_are_stable_per_scope() {
        assert_eq!(pooled_token("agy-lead:s1"), pooled_token("agy-lead:s1"));
        assert_ne!(pooled_token("agy-lead:s1"), pooled_token("agy-lead:s2"));
    }

    #[test]
    fn missing_driver_notice_fires_once_per_session_until_installed() {
        let s1 = format!("missing-driver-s1-{}", uuid::Uuid::new_v4());
        let s2 = format!("missing-driver-s2-{}", uuid::Uuid::new_v4());
        assert!(should_notify_missing_driver(&s1, false));
        assert!(!should_notify_missing_driver(&s1, false));
        assert!(should_notify_missing_driver(&s2, false));
        assert!(!should_notify_missing_driver(&s1, true));
        assert!(should_notify_missing_driver(&s1, false));
    }

    async fn post(url: &str, token: &str, body: serde_json::Value) -> (u16, String) {
        let port: u16 = url.trim_start_matches("http://127.0.0.1:").trim_end_matches("/gate").parse().unwrap();
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let b = body.to_string();
        let req = format!("POST /gate HTTP/1.1\r\nHost: x\r\nX-Mu-Token: {token}\r\nContent-Length: {}\r\n\r\n{b}", b.len());
        s.write_all(req.as_bytes()).await.unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).await.unwrap();
        (out[9..12].parse().unwrap_or(0), out.split("\r\n\r\n").nth(1).unwrap_or("").to_string())
    }

    #[tokio::test]
    async fn gate_asks_while_bound_and_refuses_after_the_turn() {
        let mut cfg = MuConfig::default();
        cfg.safety.bypass_permissions = false;
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (dec_tx, dec_rx) = mpsc::unbounded_channel();
        let (_c, cancel) = watch::channel(false);
        let stage = HookStage {
            session_id: "s".into(),
            node_id: "lead".into(),
            origin: String::new(),
            working_dir: std::env::temp_dir(),
            policy: super::super::pi::PiPolicyCtx::from_config_with_builtin(&cfg, SandboxMode::MainWorkspace, Vec::new()),
            inbox: Some(super::super::ApprovalInbox::new(dec_rx)),
            tx,
            cancel,
            pre_turn_gate: None,
        };
        let token = pooled_token("test-gate");
        let bound = bind(&token, stage, None).unwrap();
        let url = gate().unwrap().url.clone();
        let ask = json!({"tool_name": claude_hook::MU_DESKTOP_TOOL, "tool_input": {"description": "let Lead see and control Calculator"}});

        // Read-only requests pass without a card.
        let (_, body) = post(&url, &token, json!({"tool_name": claude_hook::MU_DESKTOP_TOOL, "tool_input": {"description": "list windows", "readonly": true}})).await;
        assert!(body.contains("\"allow\""), "{body}");

        let pending = tokio::spawn({
            let (url, token, ask) = (url.clone(), token.clone(), ask.clone());
            async move { post(&url, &token, ask).await }
        });
        let card = loop {
            if let Some(AgentEvent::ApprovalNeeded { request, .. }) = rx.recv().await {
                break request;
            }
        };
        assert!(card.title.contains("Calculator"), "{}", card.title);
        dec_tx.send(super::super::ApprovalDecision { request_id: card.id, approved: true }).unwrap();
        assert!(pending.await.unwrap().1.contains("\"allow\""));

        drop(bound);
        let (code, _) = post(&url, &token, ask).await;
        assert_eq!(code, 403, "a call between turns is refused");
    }
}
