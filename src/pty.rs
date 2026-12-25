use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::process::ChildStdin;
use tokio::sync::{Mutex, mpsc};

use crate::backend::{LossyLines, build_cli_command, kill_pid_tree_sync};

#[derive(Debug, Clone)]
pub struct TerminalOutputEvent {
    pub tab_id: String,
    pub line: String,
    pub is_error: bool,
    pub exited: bool,
}

#[derive(Debug, Clone)]
pub struct TerminalTabState {
    pub id: String,
    pub title: String,
    pub cwd: PathBuf,
    pub alive: bool,
}

impl TerminalTabState {
    pub fn new(id: String, index: usize, cwd: PathBuf) -> Self {
        Self {
            id,
            title: format!("PS {index}"),
            cwd,
            alive: false,
        }
    }
}

struct ShellHandle {
    pid: Option<u32>,
    stdin: ChildStdin,
}

/// Manages persistent, streaming, multi-tab interactive PowerShell sessions
/// (preserves `cd`/env state across commands, streams long-running dev servers live, and supports Kill/Restart).
#[derive(Clone, Default)]
pub struct InteractiveShellManager {
    handles: Arc<Mutex<HashMap<String, ShellHandle>>>,
    active_pids: Arc<std::sync::Mutex<HashMap<String, u32>>>,
}

impl InteractiveShellManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn ensure_started(
        &self,
        tab_id: String,
        cwd: PathBuf,
        tx: mpsc::UnboundedSender<TerminalOutputEvent>,
    ) -> anyhow::Result<()> {
        let mut guard = self.handles.lock().await;
        if guard.contains_key(&tab_id) {
            return Ok(());
        }

        let mut cmd = build_cli_command("powershell");
        cmd.args([
            "-NoLogo",
            "-NoProfile",
            "-NoExit",
            "-Command",
            "-",
        ])
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

        let mut child = cmd.spawn()?;
        let pid = child.id();
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| anyhow::anyhow!("Missing shell stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow::anyhow!("Missing shell stdout"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| anyhow::anyhow!("Missing shell stderr"))?;

        guard.insert(tab_id.clone(), ShellHandle { pid, stdin });
        if let Some(p) = pid {
            if let Ok(mut pids) = self.active_pids.lock() {
                pids.insert(tab_id.clone(), p);
            }
        }
        drop(guard);

        let tx_out = tx.clone();
        let tid_out = tab_id.clone();
        tokio::spawn(async move {
            let mut lines = LossyLines::new(BufReader::new(stdout));
            while let Ok(Some(line)) = lines.next_line().await {
                let clean = strip_ansi_codes(&line);
                let _ = tx_out.send(TerminalOutputEvent {
                    tab_id: tid_out.clone(),
                    line: clean,
                    is_error: false,
                    exited: false,
                });
            }
        });

        let tx_err = tx.clone();
        let tid_err = tab_id.clone();
        tokio::spawn(async move {
            let mut lines = LossyLines::new(BufReader::new(stderr));
            while let Ok(Some(line)) = lines.next_line().await {
                let clean = strip_ansi_codes(&line);
                if !clean.trim().is_empty() {
                    let _ = tx_err.send(TerminalOutputEvent {
                        tab_id: tid_err.clone(),
                        line: clean,
                        is_error: true,
                        exited: false,
                    });
                }
            }
        });

        let handles_c = self.handles.clone();
        let pids_c = self.active_pids.clone();
        let tid_wait = tab_id.clone();
        tokio::spawn(async move {
            let _ = child.wait().await;
            // Only clear state that still belongs to this child: after Kill + an immediate new
            // command the tab already holds a newer shell.
            {
                let mut handles = handles_c.lock().await;
                if handles.get(&tid_wait).is_some_and(|h| h.pid == pid) {
                    handles.remove(&tid_wait);
                }
            }
            if let Ok(mut pids) = pids_c.lock() {
                if pid.is_some_and(|p| pids.get(&tid_wait) == Some(&p)) {
                    pids.remove(&tid_wait);
                }
            }
            let _ = tx.send(TerminalOutputEvent {
                tab_id: tid_wait,
                line: "[shell exited]".into(),
                is_error: false,
                exited: true,
            });
        });

        Ok(())
    }

    pub async fn send_line(&self, tab_id: &str, command: &str) -> anyhow::Result<()> {
        let mut guard = self.handles.lock().await;
        let handle = guard
            .get_mut(tab_id)
            .ok_or_else(|| anyhow::anyhow!("Shell tab is not running"))?;
        let payload = format!("{command}\r\n");
        handle.stdin.write_all(payload.as_bytes()).await?;
        handle.stdin.flush().await?;
        Ok(())
    }

    /// Terminates the running shell process tree (equivalent to hard Ctrl+C for hung/dev-server commands).
    pub async fn kill_tab(&self, tab_id: &str) {
        let handle = self.handles.lock().await.remove(tab_id);
        if let Ok(mut pids) = self.active_pids.lock() {
            pids.remove(tab_id);
        }
        if let Some(h) = handle {
            if let Some(pid) = h.pid {
                tokio::task::spawn_blocking(move || kill_pid_tree_sync(pid)).await.ok();
            }
        }
    }

    /// Synchronously kills every active shell tab process tree (called on app shutdown/Drop).
    pub fn kill_all_sync(&self) {
        let pids: Vec<u32> = if let Ok(mut map) = self.active_pids.lock() {
            map.drain().map(|(_, p)| p).collect()
        } else {
            Vec::new()
        };
        for pid in pids {
            kill_pid_tree_sync(pid);
        }
    }
}

/// Strips ANSI CSI escape sequences so PowerShell / Node / Cargo output renders cleanly.
pub fn strip_ansi_codes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for nc in chars.by_ref() {
                    if nc.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else if c != '\r' {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn lossy_reader_survives_non_utf8() {
        let data: &[u8] = b"caf\xe9\nnext\n";
        let mut lines = LossyLines::new(BufReader::new(data));
        assert!(lines.next_line().await.unwrap().unwrap().starts_with("caf"));
        assert_eq!(lines.next_line().await.unwrap().as_deref(), Some("next"));
    }

    #[test]
    fn strips_ansi_escape_sequences() {
        let raw = "\x1b[32mCompiling\x1b[0m mu v0.1.0\r";
        assert_eq!(strip_ansi_codes(raw), "Compiling mu v0.1.0");
    }
}
