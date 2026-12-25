use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::backend::{build_cli_command, gemini};
use crate::config::{MuConfig, ProviderSettings};
use crate::model::{ModelSpec, Provider};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CliToolVersions {
    pub pi: Option<String>,
    pub claude: Option<String>,
    pub codex: Option<String>,
    pub gemini: Option<String>,
    pub grok: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderRefreshStatus {
    pub provider: Provider,
    pub source: String,
    pub live_discovered: usize,
    pub total_models: usize,
    pub cli_version: Option<String>,
    pub error: Option<String>,
    pub used_fallback: bool,
}

impl Default for ProviderRefreshStatus {
    fn default() -> Self {
        Self {
            provider: Provider::Anthropic,
            source: "built-in fallback".into(),
            live_discovered: 0,
            total_models: 0,
            cli_version: None,
            error: None,
            used_fallback: true,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CliToolUpdateSupport {
    pub pi: bool,
    pub claude: bool,
    pub codex: bool,
    pub gemini: bool,
    pub grok: bool,
}

impl CliToolUpdateSupport {
    pub fn is_supported(&self, kind: CliToolKind) -> bool {
        match kind {
            CliToolKind::Pi => self.pi,
            CliToolKind::Claude => self.claude,
            CliToolKind::Codex => self.codex,
            CliToolKind::Gemini => self.gemini,
            CliToolKind::Grok => self.grok,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderCatalogState {
    pub models: Vec<ModelSpec>,
    pub last_refreshed: Option<DateTime<Local>>,
    pub statuses: Vec<ProviderRefreshStatus>,
    pub cli_versions: CliToolVersions,
    pub cli_update_supported: CliToolUpdateSupport,
}

impl Default for ProviderCatalogState {
    fn default() -> Self {
        let builtin = ModelSpec::catalog();
        let statuses = Provider::all()
            .into_iter()
            .map(|provider| {
                let count = builtin.iter().filter(|m| m.provider == provider).count();
                ProviderRefreshStatus {
                    provider,
                    source: "built-in fallback".into(),
                    live_discovered: 0,
                    total_models: count,
                    cli_version: None,
                    error: None,
                    used_fallback: true,
                }
            })
            .collect();
        Self {
            models: builtin,
            last_refreshed: None,
            statuses,
            cli_versions: CliToolVersions::default(),
            cli_update_supported: CliToolUpdateSupport::default(),
        }
    }
}

impl ProviderCatalogState {
    pub fn cache_path() -> PathBuf {
        MuConfig::config_dir().join("provider_models_cache.json")
    }

    pub fn load_cached_or_default() -> Self {
        Self::load_from(&Self::cache_path())
    }

    pub fn load_from(path: &Path) -> Self {
        let builtin = ModelSpec::catalog();
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(mut state) = serde_json::from_str::<ProviderCatalogState>(&raw) else {
            return Self::default();
        };
        state.models = merge_catalogs(&[], &state.models, &builtin);
        if state.statuses.is_empty() {
            state.statuses = Self::default().statuses;
        }
        // Until the next look, Grok is as connected as it was last time.
        crate::backend::grok::set_ready(state.statuses.iter().any(|s| s.provider == Provider::XAi && s.live_discovered > 0 && s.error.is_none()));
        state
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::cache_path())
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        crate::storage::atomic_write(path, json)?;
        Ok(())
    }

    pub fn is_stale(&self, interval_mins: u32, now: DateTime<Local>) -> bool {
        if interval_mins == 0 {
            return false;
        }
        match self.last_refreshed {
            None => true,
            Some(ts) => {
                let elapsed_mins = now.signed_duration_since(ts).num_minutes();
                elapsed_mins < 0 || elapsed_mins >= interval_mins as i64
            }
        }
    }

    pub fn last_refreshed_label(&self) -> String {
        match self.last_refreshed {
            None => "Not synced yet (using built-in catalog)".into(),
            Some(ts) => {
                let secs = Local::now().signed_duration_since(ts).num_seconds().max(0);
                if secs < 60 {
                    "Updated just now".into()
                } else if secs < 3600 {
                    format!("Updated {}m ago", secs / 60)
                } else if secs < 86_400 {
                    format!("Updated {}h ago", secs / 3600)
                } else {
                    format!("Updated {}", ts.format("%b %d %H:%M"))
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliToolKind {
    Pi,
    Claude,
    Codex,
    Gemini,
    Grok,
}

impl CliToolKind {
    pub fn label(&self) -> &'static str {
        match self {
            CliToolKind::Pi => "Pi CLI",
            CliToolKind::Claude => "Claude CLI",
            CliToolKind::Codex => "Codex CLI",
            CliToolKind::Gemini => "Antigravity CLI",
            CliToolKind::Grok => "Grok",
        }
    }
}

/// On Windows, prefers a sibling `.cmd` shim over `.ps1` so `build_cli_command` can resolve
/// npm `.cmd` shims directly to `node.exe + script.js` without invoking PowerShell or `cmd.exe`.
fn prefer_cmd_shim_on_windows(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("ps1"))
        {
            let cmd_sibling = path.with_extension("cmd");
            if cmd_sibling.is_file() {
                return cmd_sibling;
            }
        }
    }
    path
}

/// Resolves a configured CLI binary path or bare command name into an executable path.
/// Preserves explicit configured file paths and resolves bare names via PATH (`which`),
/// preferring `.cmd` shims over `.ps1` on Windows.
pub fn resolve_cli_binary(bin: &str) -> Option<PathBuf> {
    let trimmed = bin.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = PathBuf::from(trimmed);
    if candidate.is_file() {
        return Some(prefer_cmd_shim_on_windows(candidate));
    }
    let has_sep = trimmed.contains('/') || trimmed.contains('\\');
    let mut name = trimmed;
    if has_sep {
        #[cfg(windows)]
        if candidate.extension().is_none() {
            for ext in ["cmd", "exe", "ps1"] {
                let with_ext = candidate.with_extension(ext);
                if with_ext.is_file() {
                    return Some(prefer_cmd_shim_on_windows(with_ext));
                }
            }
        }
        // Saved path is gone (e.g. reinstalled under another npm prefix): look the bare name up on PATH.
        name = candidate.file_stem()?.to_str()?;
    }

    #[cfg(windows)]
    {
        if let Ok(found) = which::which(format!("{name}.cmd")) {
            return Some(found);
        }
    }
    which::which(name).ok().map(prefer_cmd_shim_on_windows)
}

/// Resolves `npm` (preferring `npm.cmd` on Windows, and preferring the same directory as
/// `near_bin` so updates target the matching Node/nvm toolchain rather than an unrelated install).
pub fn resolve_npm_binary(near_bin: Option<&Path>) -> Option<PathBuf> {
    if let Some(bin_path) = near_bin {
        if let Some(parent) = bin_path.parent() {
            #[cfg(windows)]
            {
                let sibling_cmd = parent.join("npm.cmd");
                if sibling_cmd.is_file() {
                    return Some(sibling_cmd);
                }
            }
            #[cfg(not(windows))]
            {
                let sibling = parent.join("npm");
                if sibling.is_file() {
                    return Some(sibling);
                }
            }
        }
    }
    resolve_cli_binary("npm")
}

/// Checks whether `pi_bin` is an npm-managed shim for `@earendil-works/pi-coding-agent`
/// (avoiding blind global `npm install -g` against unrelated or non-npm installations).
pub fn is_npm_managed_pi_install(pi_bin: &Path) -> bool {
    let mut candidates = vec![pi_bin.to_path_buf()];
    if pi_bin
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ps1"))
    {
        candidates.push(pi_bin.with_extension("cmd"));
    }
    for path in candidates {
        if let Some((_, script, _)) = crate::backend::resolve_npm_cmd_shim(&path) {
            let low = script.to_string_lossy().to_ascii_lowercase();
            if low.contains("pi-coding-agent") {
                return true;
            }
        }
        if let Ok(content) = fs::read_to_string(&path) {
            let low = content.to_ascii_lowercase();
            if low.contains("node_modules") && low.contains("pi-coding-agent") {
                return true;
            }
        }
    }
    false
}

/// Returns `true` only when a CLI's `--help` output explicitly lists an `update` subcommand
/// inside a `Commands:` / `Available subcommands:` section.
/// Prevents ever passing `"update"` as a positional prompt to CLIs without an `update` subcommand.
pub fn help_lists_update_subcommand(help_output: &str) -> bool {
    let mut in_commands_section = false;
    for line in help_output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let is_indented = line.starts_with(' ') || line.starts_with('\t');
        let low = trimmed.to_ascii_lowercase();

        if !is_indented {
            if low.ends_with("commands:") || low.ends_with("subcommands:") {
                in_commands_section = true;
                continue;
            }
            if low.ends_with(':') {
                in_commands_section = false;
                continue;
            }
        }

        if !in_commands_section || !is_indented {
            continue;
        }

        let mut parts = trimmed.split_whitespace();
        let Some(first) = parts.next() else {
            continue;
        };
        if first.starts_with('-') {
            continue;
        }
        let token_matches_update = |tok: &str| {
            tok.split(['|', ','])
                .any(|part| part.eq_ignore_ascii_case("update"))
        };
        if token_matches_update(first) {
            return true;
        }
        // Handle `pi update [source|self|pi]` style command listings
        if let Some(second) = parts.next() {
            if !second.starts_with('-') && token_matches_update(second) {
                return true;
            }
        }
    }
    false
}

/// Runs `<bin> --help` (read-only, never sending a prompt or mutating state) and returns
/// combined stdout + stderr for subcommand inspection.
async fn run_cmd_help(bin: &Path, timeout_secs: u64) -> Option<String> {
    let bin_str = bin.to_string_lossy().to_string();
    let mut cmd = build_cli_command(&bin_str);
    cmd.arg("--help");
    let output = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output())
        .await
        .ok()?
        .ok()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{stdout}\n{stderr}");
    if combined.trim().is_empty() {
        None
    } else {
        Some(combined)
    }
}

/// Validates and returns `(program, fixed_args)` for an explicit user-triggered CLI tooling update
/// by inspecting the installed CLI's `--help` output first.
/// Uses fixed hardcoded arguments only, resolves `npm.cmd` reliably on Windows, and returns `None`
/// for any CLI that does not advertise a real `update` subcommand (or managed npm install for Pi).
pub async fn resolve_verified_cli_update_invocation(
    kind: CliToolKind,
    cfg: &ProviderSettings,
) -> Option<(String, Vec<&'static str>)> {
    match kind {
        CliToolKind::Pi => {
            let pi_path = resolve_cli_binary(&cfg.pi_bin)?;
            if let Some(help) = run_cmd_help(&pi_path, 8).await {
                if help_lists_update_subcommand(&help) {
                    return Some((pi_path.to_string_lossy().to_string(), vec!["update"]));
                }
            }
            if is_npm_managed_pi_install(&pi_path) {
                let npm_path = resolve_npm_binary(Some(&pi_path))?;
                return Some((
                    npm_path.to_string_lossy().to_string(),
                    vec!["install", "-g", "@earendil-works/pi-coding-agent@latest"],
                ));
            }
            None
        }
        CliToolKind::Claude => {
            let bin_path = resolve_cli_binary(&cfg.claude_bin)?;
            let help = run_cmd_help(&bin_path, 8).await?;
            help_lists_update_subcommand(&help)
                .then(|| (bin_path.to_string_lossy().to_string(), vec!["update"]))
        }
        CliToolKind::Codex => {
            let bin_path = resolve_cli_binary(&cfg.codex_bin)?;
            let help = run_cmd_help(&bin_path, 8).await?;
            help_lists_update_subcommand(&help)
                .then(|| (bin_path.to_string_lossy().to_string(), vec!["update"]))
        }
        CliToolKind::Gemini => {
            let raw = cfg.gemini_bin.trim();
            if raw.is_empty() || !gemini::is_agy_binary(raw) {
                return None;
            }
            let bin_path = resolve_cli_binary(raw)?;
            let help = run_cmd_help(&bin_path, 8).await?;
            help_lists_update_subcommand(&help)
                .then(|| (bin_path.to_string_lossy().to_string(), vec!["update"]))
        }
        CliToolKind::Grok => {
            let bin_path = resolve_cli_binary(&cfg.grok_bin)?;
            let help = run_cmd_help(&bin_path, 8).await?;
            help_lists_update_subcommand(&help)
                .then(|| (bin_path.to_string_lossy().to_string(), vec!["update"]))
        }
    }
}

impl CliToolKind {
    /// Package that provides this CLI (npm; WinGet for Grok), the command it installs, and its display name.
    pub fn npm_package(&self) -> (&'static str, &'static str, &'static str) {
        match self {
            CliToolKind::Pi => ("@earendil-works/pi-coding-agent", "pi", "Pi"),
            CliToolKind::Claude => ("@anthropic-ai/claude-code", "claude", "Claude Code"),
            CliToolKind::Codex => ("@openai/codex", "codex", "Codex"),
            CliToolKind::Gemini => ("@google/gemini-cli", "gemini", "Gemini CLI"),
            CliToolKind::Grok => ("xAI.GrokBuild", "grok", "Grok"),
        }
    }
}

/// Runs `program args` hidden, returning the last non-empty output line on failure.
async fn run_install_step(program: &str, args: &[&str], secs: u64, what: &str) -> Result<String> {
    let mut cmd = build_cli_command(program);
    cmd.args(args);
    let out = tokio::time::timeout(Duration::from_secs(secs), cmd.output())
        .await
        .with_context(|| format!("{what} timed out"))?
        .with_context(|| format!("Couldn't start {what}"))?;
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if out.status.success() {
        Ok(text)
    } else {
        let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
        Err(anyhow::anyhow!("{what} failed: {}", last.chars().take(160).collect::<String>()))
    }
}

/// npm next to a Node.js that may have been installed after mu started (not yet on our PATH).
fn find_npm_after_node_install() -> Option<PathBuf> {
    resolve_npm_binary(None).or_else(|| {
        ["ProgramFiles", "ProgramW6432"]
            .iter()
            .filter_map(std::env::var_os)
            .map(|pf| PathBuf::from(pf).join("nodejs").join("npm.cmd"))
            .find(|p| p.is_file())
    })
}

/// Installs a missing CLI with `npm i -g` (installing Node.js LTS via winget first if npm is
/// missing). User-triggered only. Returns a summary and the installed command's full path, which
/// may not be on mu's own PATH yet.
pub async fn run_user_triggered_cli_install(kind: CliToolKind) -> Result<(String, Option<PathBuf>)> {
    let (package, bin, name) = kind.npm_package();
    if kind == CliToolKind::Grok {
        let winget = resolve_cli_binary("winget").context("Install Grok from https://x.ai/cli, then try again")?;
        run_install_step(
            &winget.to_string_lossy(),
            &["install", "-e", "--id", package, "--silent", "--accept-package-agreements", "--accept-source-agreements"],
            900,
            "Grok install",
        )
        .await?;
        let found = crate::config::DetectedClis::scan().grok.map(PathBuf::from).or_else(|| {
            let links = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Microsoft").join("WinGet").join("Links").join("grok.exe");
            links.is_file().then_some(links)
        });
        return Ok(("Grok installed".into(), found));
    }
    let npm = match find_npm_after_node_install() {
        Some(npm) => npm,
        None => {
            let winget = resolve_cli_binary("winget").context(
                "Node.js is needed first. Install it from https://nodejs.org, then try again",
            )?;
            run_install_step(
                &winget.to_string_lossy(),
                &[
                    "install", "-e", "--id", "OpenJS.NodeJS.LTS", "--silent",
                    "--accept-package-agreements", "--accept-source-agreements",
                ],
                900,
                "Node.js install",
            )
            .await?;
            find_npm_after_node_install()
                .context("Node.js was installed but npm wasn't found. Restart mu and try again")?
        }
    };
    let npm_s = npm.to_string_lossy().to_string();
    run_install_step(&npm_s, &["install", "-g", package], 600, &format!("{name} install"))
        .await?;
    // Global npm commands land in `npm prefix -g` on Windows (in `<prefix>/bin` elsewhere).
    let installed = run_install_step(&npm_s, &["prefix", "-g"], 30, "npm prefix")
        .await
        .ok()
        .and_then(|out| out.lines().map(str::trim).find(|l| !l.is_empty()).map(PathBuf::from))
        .and_then(|prefix| {
            [prefix.join(format!("{bin}.cmd")), prefix.join("bin").join(bin), prefix.join(bin)]
                .into_iter()
                .find(|p| p.is_file())
        })
        .or_else(|| resolve_cli_binary(bin));
    Ok((format!("{name} installed"), installed))
}

/// Whether a tool has a login, asked from the tool itself: no credentials are read and no model runs.
/// `None` when it can't say.
pub async fn signed_in(kind: CliToolKind, cfg: &ProviderSettings) -> Option<bool> {
    async fn says(bin: &str, args: &[&str]) -> Option<(bool, String)> {
        let mut cmd = build_cli_command(bin.trim());
        cmd.args(args).stdin(std::process::Stdio::null()).kill_on_drop(true);
        let out = tokio::time::timeout(Duration::from_secs(15), cmd.output()).await.ok()?.ok()?;
        Some((out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned()))
    }
    match kind {
        CliToolKind::Claude => {
            // An older Claude Code would take `auth status` for a prompt.
            let (_, help) = says(&cfg.claude_bin, &["auth", "--help"]).await?;
            if !help.contains("Show authentication status") {
                return None;
            }
            Some(says(&cfg.claude_bin, &["auth", "status"]).await?.0)
        }
        CliToolKind::Codex => Some(says(&cfg.codex_bin, &["login", "status"]).await?.0),
        CliToolKind::Grok => grok_models(cfg).await.ok().map(|(_, yes)| yes),
        CliToolKind::Pi => Some(!parse_pi_list_models(&says(&cfg.pi_bin, &["--list-models"]).await?.1).is_empty()),
        CliToolKind::Gemini if gemini::is_agy_binary(&cfg.gemini_bin) => {
            let (ok, models) = says(&cfg.gemini_bin, &["models"]).await?;
            Some(ok && !parse_agy_models_output(&models).is_empty())
        }
        CliToolKind::Gemini => None,
    }
}

/// Executes a user-triggered provider CLI upgrade after verifying `--help` support.
/// Never called automatically.
pub async fn run_user_triggered_cli_update(
    kind: CliToolKind,
    cfg: &ProviderSettings,
) -> Result<String> {
    let (program, args) = resolve_verified_cli_update_invocation(kind, cfg)
        .await
        .with_context(|| {
            format!(
                "No supported self-update command verified for {}",
                kind.label()
            )
        })?;

    let mut cmd = build_cli_command(&program);
    cmd.args(&args);

    let output = tokio::time::timeout(Duration::from_secs(120), cmd.output())
        .await
        .with_context(|| format!("{} update timed out after 120s", kind.label()))?
        .with_context(|| format!("Failed to start {} update (`{}`)", kind.label(), program))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let summary_line = stdout
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .or_else(|| stderr.lines().rev().find(|l| !l.trim().is_empty()))
        .unwrap_or("")
        .trim()
        .chars()
        .take(140)
        .collect::<String>();

    if output.status.success() {
        if summary_line.is_empty() {
            Ok(format!("{} updated", kind.label()))
        } else {
            Ok(format!("{}: {}", kind.label(), summary_line))
        }
    } else if summary_line.is_empty() {
        Err(anyhow::anyhow!(
            "{} update exited with status {}",
            kind.label(),
            output.status
        ))
    } else {
        Err(anyhow::anyhow!("{} update failed: {}", kind.label(), summary_line))
    }
}

fn is_dated_snapshot_id(id: &str) -> bool {
    let Some((_, tail)) = id.rsplit_once('-') else {
        return false;
    };
    tail.len() == 8 && tail.chars().all(|c| c.is_ascii_digit())
}

fn undated_base_id(id: &str) -> Option<&str> {
    if is_dated_snapshot_id(id) {
        id.rsplit_once('-').map(|(head, _)| head)
    } else {
        None
    }
}

/// Parses `pi --list-models` tabular stdout into `ModelSpec` entries.
pub fn parse_pi_list_models(output: &str) -> Vec<ModelSpec> {
    let mut raw_rows: Vec<(Provider, String)> = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut cols = trimmed.split_whitespace();
        let Some(prov_col) = cols.next() else {
            continue;
        };
        let Some(model_col) = cols.next() else {
            continue;
        };
        if prov_col.eq_ignore_ascii_case("provider") && model_col.eq_ignore_ascii_case("model") {
            continue;
        }
        let provider = match prov_col.to_ascii_lowercase().as_str() {
            "anthropic" => Provider::Anthropic,
            "openai-codex" | "openai" => Provider::OpenAI,
            p if p == "gemini" || p == "google" || p.starts_with("google-") => Provider::Google,
            _ => continue,
        };
        raw_rows.push((provider, model_col.to_string()));
    }

    let existing_ids: HashSet<(Provider, String)> = raw_rows
        .iter()
        .map(|(p, id)| (*p, id.to_ascii_lowercase()))
        .collect();

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (provider, id) in raw_rows {
        let low = id.to_ascii_lowercase();
        // Skip redundant dated snapshots (e.g. `claude-haiku-4-5-20251001`) when the clean
        // undated alias (`claude-haiku-4-5`) is already present.
        if let Some(base) = undated_base_id(&low) {
            if existing_ids.contains(&(provider, base.to_string())) {
                continue;
            }
        }
        if !seen.insert((provider, low)) {
            continue;
        }
        out.push(ModelSpec {
            display_name: ModelSpec::friendly_name_from_id(&id),
            cli_model_id: id.clone(),
            pi_model_id: id,
            provider,
        });
    }
    out
}

fn push_claude_model_id(raw: &str, seen: &mut HashSet<String>, out: &mut Vec<ModelSpec>) {
    let low = raw.trim().to_ascii_lowercase();
    if !low.starts_with("claude-")
        || !low
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    {
        return;
    }
    let id = undated_base_id(&low).unwrap_or(&low).to_string();
    if !id.starts_with("claude-") || !seen.insert(id.clone()) {
        return;
    }
    out.push(ModelSpec {
        display_name: ModelSpec::friendly_name_from_id(&id),
        cli_model_id: id.clone(),
        pi_model_id: id,
        provider: Provider::Anthropic,
    });
}

/// Parses Claude Code's local `~/.claude.json` cache (zero network/tokens).
pub fn parse_claude_local_cache(json_str: &str) -> Vec<ModelSpec> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(json_str) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    if let Some(obj) = val
        .get("additionalModelCostsCache")
        .and_then(|v| v.as_object())
    {
        for key in obj.keys() {
            push_claude_model_id(key, &mut seen, &mut out);
        }
    }

    if let Some(arr) = val
        .get("additionalModelOptionsCache")
        .and_then(|v| v.as_array())
    {
        for item in arr {
            let id_opt = item
                .as_str()
                .or_else(|| item.get("resolvedModel").and_then(|v| v.as_str()))
                .or_else(|| item.get("value").and_then(|v| v.as_str()))
                .or_else(|| item.get("id").and_then(|v| v.as_str()))
                .or_else(|| item.get("model").and_then(|v| v.as_str()));
            if let Some(raw) = id_opt {
                push_claude_model_id(raw, &mut seen, &mut out);
            }
        }
    }

    if let Some(arr) = val.get("modelAccessCache").and_then(|v| v.as_array()) {
        for item in arr {
            let id_opt = item
                .as_str()
                .or_else(|| item.get("resolvedModel").and_then(|v| v.as_str()))
                .or_else(|| item.get("model").and_then(|v| v.as_str()))
                .or_else(|| item.get("id").and_then(|v| v.as_str()))
                .or_else(|| item.get("value").and_then(|v| v.as_str()));
            if let Some(raw) = id_opt {
                push_claude_model_id(raw, &mut seen, &mut out);
            }
        }
    }

    if let Some(obj) = val.get("clientDataCacheSlots").and_then(|v| v.as_object()) {
        for slot in obj.values() {
            if let Some(model) = slot.get("model").and_then(|v| v.as_str()) {
                push_claude_model_id(model, &mut seen, &mut out);
            }
        }
    }

    out
}

/// Parses a Claude CLI `stream-json` `control_response` line (`response.response.models`).
pub fn parse_claude_init_models(json_str: &str) -> Vec<ModelSpec> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(json_str) else {
        return Vec::new();
    };
    let Some(models) = val
        .get("response")
        .and_then(|r| r.get("response"))
        .and_then(|r| r.get("models"))
        .and_then(|v| v.as_array())
    else {
        return Vec::new();
    };

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for item in models {
        let candidate = item
            .get("resolvedModel")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| item.get("value").and_then(|v| v.as_str()));
        if let Some(raw) = candidate {
            push_claude_model_id(raw, &mut seen, &mut out);
        }
    }
    out
}

/// Parses OpenAI Codex CLI's local `~/.codex/models_cache.json` file (zero network/credentials).
pub fn parse_codex_models_cache(json_str: &str) -> Vec<ModelSpec> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(json_str) else {
        return Vec::new();
    };
    let Some(models) = val.get("models").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for item in models {
        let Some(slug) = item.get("slug").and_then(|v| v.as_str()).map(str::trim) else {
            continue;
        };
        if slug.is_empty() {
            continue;
        }
        let visibility = item
            .get("visibility")
            .and_then(|v| v.as_str())
            .unwrap_or("list");
        if visibility.eq_ignore_ascii_case("hide") {
            continue;
        }
        let low = slug.to_ascii_lowercase();
        if low == "codex-auto-review" || low == "gpt-reserve" {
            continue;
        }
        if !seen.insert(low) {
            continue;
        }
        let display_name = item
            .get("display_name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| normalize_codex_display_name(s, slug))
            .unwrap_or_else(|| ModelSpec::friendly_name_from_id(slug));
        out.push(ModelSpec {
            display_name,
            cli_model_id: slug.to_string(),
            pi_model_id: slug.to_string(),
            provider: Provider::OpenAI,
        });
    }
    out
}

fn normalize_codex_display_name(raw_display: &str, slug: &str) -> String {
    // Convert Codex's hyphenated labels like "GPT-6.2-Sol" -> "GPT-6.2 Sol"
    if slug.to_ascii_lowercase().starts_with("gpt-") {
        ModelSpec::friendly_name_from_id(slug)
    } else {
        raw_display.to_string()
    }
}

/// Normalizes Antigravity tier-suffixed Gemini IDs (e.g. `gemini-4-neon-high` -> `gemini-4-neon`,
/// `gemini-helium-high` -> `gemini-helium`) so Mu's Effort selector maps them cleanly via
/// `resolve_agy_model_id`.
fn normalize_agy_model_id(raw: &str) -> String {
    let trimmed = raw.trim();
    let low = trimmed.to_ascii_lowercase();
    for base in [
        "gemini-4-neon",
        "gemini-4-carbon",
        "gemini-4-hydrogen",
        "gemini-helium",
    ] {
        for suffix in ["-low", "-medium", "-high", "-xhigh", "-max"] {
            if low == format!("{base}{suffix}") {
                return base.to_string();
            }
        }
    }
    trimmed.to_string()
}

/// Parses `agy models` stdout (supports either JSON or plain-text lines containing `gemini-*` IDs).
pub fn parse_agy_models_output(output: &str) -> Vec<ModelSpec> {
    let mut ids: Vec<String> = Vec::new();
    let trimmed = output.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
        let arr = val
            .as_array()
            .or_else(|| val.get("models").and_then(|v| v.as_array()));
        if let Some(items) = arr {
            for item in items {
                let id_opt = item
                    .as_str()
                    .or_else(|| item.get("id").and_then(|v| v.as_str()))
                    .or_else(|| item.get("model").and_then(|v| v.as_str()))
                    .or_else(|| item.get("name").and_then(|v| v.as_str()));
                if let Some(id) = id_opt {
                    let clean = id.trim().trim_start_matches("models/");
                    if clean.to_ascii_lowercase().starts_with("gemini-") {
                        ids.push(clean.to_string());
                    }
                }
            }
        }
    } else {
        for line in trimmed.lines() {
            for token in line.split_whitespace() {
                let clean = token
                    .trim_matches(|c: char| matches!(c, ',' | ';' | '(' | ')' | '[' | ']' | '"' | '\'' | '`'))
                    .trim_start_matches("models/");
                let low = clean.to_ascii_lowercase();
                if low.starts_with("gemini-")
                    && clean
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
                {
                    ids.push(clean.to_string());
                }
            }
        }
    }

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw_id in ids {
        let normalized = normalize_agy_model_id(&raw_id);
        let key = normalized.to_ascii_lowercase();
        if !seen.insert(key) {
            continue;
        }
        out.push(ModelSpec {
            display_name: ModelSpec::friendly_name_from_id(&normalized),
            cli_model_id: normalized.clone(),
            pi_model_id: normalized,
            provider: Provider::Google,
        });
    }
    out
}

/// Merges live-discovered models, previously cached models (used as fallback per provider
/// when live discovery returned nothing), and the built-in curated catalog.
/// Preserves canonical CLI aliases (`opus`, `fable`, `sonnet`, `haiku`) and avoids duplicates.
pub fn merge_catalogs(
    discovered: &[ModelSpec],
    previous_cached: &[ModelSpec],
    builtin: &[ModelSpec],
) -> Vec<ModelSpec> {
    let mut merged: Vec<ModelSpec> = Vec::new();

    let push_unique = |list: &mut Vec<ModelSpec>, spec: &ModelSpec| {
        let already = list.iter().any(|existing| {
            existing.provider == spec.provider
                && (existing.matches_id(&spec.cli_model_id)
                    || (!spec.pi_model_id.is_empty() && existing.matches_id(&spec.pi_model_id)))
        });
        if !already {
            list.push(spec.clone());
        }
    };

    for provider in Provider::all() {
        let live_for_provider: Vec<&ModelSpec> = discovered
            .iter()
            .filter(|m| m.provider == provider)
            .collect();
        let builtin_for_provider: Vec<&ModelSpec> = builtin
            .iter()
            .filter(|m| m.provider == provider)
            .collect();

        // 1. Add featured built-in models first (preserving canonical aliases & ordering)
        for spec in builtin_for_provider.iter().filter(|m| m.is_featured()) {
            push_unique(&mut merged, spec);
        }

        // 2. Add any newly discovered models that are not in built-in (e.g. gpt-6.3-astra)
        for spec in &live_for_provider {
            push_unique(&mut merged, spec);
        }

        // 3. If live discovery returned nothing for this provider, retain any previously cached models
        if live_for_provider.is_empty() {
            for spec in previous_cached.iter().filter(|m| m.provider == provider) {
                push_unique(&mut merged, spec);
            }
        }

        // 4. Add remaining older built-in models so users can always select older supported models
        for spec in builtin_for_provider.iter().filter(|m| !m.is_featured()) {
            push_unique(&mut merged, spec);
        }
    }

    merged
}

async fn run_cmd_stdout(bin: &str, args: &[&str], timeout_secs: u64) -> Result<String, String> {
    let trimmed = bin.trim();
    if trimmed.is_empty() {
        return Err("CLI binary not configured".into());
    }
    let resolved = resolve_cli_binary(trimmed)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| trimmed.to_string());
    let mut cmd = build_cli_command(&resolved);
    cmd.args(args);
    let output = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output())
        .await
        .map_err(|_| format!("Timed out after {timeout_secs}s"))?
        .map_err(|e| format!("Not found or failed to launch: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if output.status.success() {
        Ok(stdout)
    } else {
        let detail = stderr
            .lines()
            .find(|l| !l.trim().is_empty())
            .or_else(|| stdout.lines().find(|l| !l.trim().is_empty()))
            .unwrap_or("command failed")
            .trim()
            .chars()
            .take(140)
            .collect::<String>();
        Err(detail)
    }
}

fn claude_local_cache_path() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(|h| PathBuf::from(h).join(".claude.json"))
}

fn codex_models_cache_path() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(|h| PathBuf::from(h).join(".codex").join("models_cache.json"))
}

/// Probes Claude Code CLI with a fast, hookless, zero-token `stream-json` `initialize`
/// `control_request` and extracts Anthropic models from its `control_response`.
async fn probe_claude_cli_models(bin: &str, timeout_secs: u64) -> Vec<ModelSpec> {
    let trimmed = bin.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let Some(resolved) = resolve_cli_binary(trimmed) else {
        return Vec::new();
    };
    let resolved_str = resolved.to_string_lossy().to_string();
    let mut cmd = build_cli_command(&resolved_str);
    cmd.args([
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--no-session-persistence",
        "--setting-sources",
        "local",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .kill_on_drop(true);

    let Ok(mut child) = cmd.spawn() else {
        return Vec::new();
    };

    let mut found = Vec::new();
    let probe_fut = async {
        let Some(mut stdin) = child.stdin.take() else {
            return;
        };
        let Some(stdout) = child.stdout.take() else {
            return;
        };
        let req = b"{\"type\":\"control_request\",\"request_id\":\"mu-catalog-init\",\"request\":{\"subtype\":\"initialize\"}}\n";
        if stdin.write_all(req).await.is_err() || stdin.flush().await.is_err() {
            return;
        }
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let parsed = parse_claude_init_models(&line);
                    if !parsed.is_empty() {
                        found = parsed;
                        break;
                    }
                    if line.contains("\"control_response\"") {
                        break;
                    }
                }
            }
        }
    };

    let _ = tokio::time::timeout(Duration::from_secs(timeout_secs), probe_fut).await;
    crate::backend::kill_process_tree(&mut child).await;
    found
}

/// Grok's models and whether the user is signed in, which is remembered for the rest of mu.
pub async fn grok_models(cfg: &ProviderSettings) -> Result<(Vec<ModelSpec>, bool), String> {
    let mut cmd = crate::backend::grok::command(cfg);
    cmd.arg("models");
    let out = tokio::time::timeout(Duration::from_secs(15), cmd.output()).await.map_err(|_| "Timed out")?.map_err(|_| "Not installed")?;
    let (models, signed_in) = crate::backend::grok::parse_models(&String::from_utf8_lossy(&out.stdout));
    let signed_in = signed_in && out.status.success() && !models.is_empty();
    crate::backend::grok::set_ready(signed_in);
    Ok((models, signed_in))
}

/// Refreshes available models, detected CLI versions, and verified `--help` update support
/// across configured providers. Uses safe local/CLI discovery (`pi --list-models`,
/// Claude CLI `stream-json` `initialize` + `~/.claude.json`, `~/.codex/models_cache.json`,
/// `agy models`) and falls back cleanly to cached + built-in models.
pub async fn refresh_provider_catalog(
    cfg: &ProviderSettings,
    previous: &ProviderCatalogState,
) -> ProviderCatalogState {
    let pi_bin = cfg.pi_bin.trim().to_string();
    let claude_bin = cfg.claude_bin.trim().to_string();
    let codex_bin = cfg.codex_bin.trim().to_string();
    let gemini_bin = cfg.gemini_bin.trim().to_string();
    let is_agy = gemini::is_agy_binary(&gemini_bin);

    let (
        pi_models_res,
        claude_cli_models,
        agy_models_res,
        pi_ver,
        claude_ver,
        codex_ver,
        gemini_ver,
        pi_upd,
        claude_upd,
        codex_upd,
        gemini_upd,
        grok_models_res,
        grok_ver,
        grok_upd,
    ) = tokio::join!(
        async {
            if pi_bin.is_empty() {
                Err("Pi CLI not configured".into())
            } else {
                run_cmd_stdout(&pi_bin, &["--list-models"], 15).await
            }
        },
        probe_claude_cli_models(&claude_bin, 8),
        async {
            if is_agy {
                run_cmd_stdout(&gemini_bin, &["models"], 12).await
            } else {
                Err("No local model listing command for configured Gemini CLI".into())
            }
        },
        async { run_cmd_stdout(&pi_bin, &["--version"], 8).await.ok() },
        async { run_cmd_stdout(&claude_bin, &["--version"], 8).await.ok() },
        async { run_cmd_stdout(&codex_bin, &["--version"], 8).await.ok() },
        async { run_cmd_stdout(&gemini_bin, &["--version"], 8).await.ok() },
        async {
            resolve_verified_cli_update_invocation(CliToolKind::Pi, cfg)
                .await
                .is_some()
        },
        async {
            resolve_verified_cli_update_invocation(CliToolKind::Claude, cfg)
                .await
                .is_some()
        },
        async {
            resolve_verified_cli_update_invocation(CliToolKind::Codex, cfg)
                .await
                .is_some()
        },
        async {
            resolve_verified_cli_update_invocation(CliToolKind::Gemini, cfg)
                .await
                .is_some()
        },
        grok_models(cfg),
        async { run_cmd_stdout(&cfg.grok_bin, &["--version"], 8).await.ok() },
        async { resolve_verified_cli_update_invocation(CliToolKind::Grok, cfg).await.is_some() },
    );

    let pi_models = match &pi_models_res {
        Ok(out) => parse_pi_list_models(out),
        Err(_) => Vec::new(),
    };
    let pi_err = pi_models_res.err();

    // Read ~/.claude.json after the CLI probe finishes so any freshly updated cache is picked up.
    let claude_cache_models = claude_local_cache_path()
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|raw| parse_claude_local_cache(&raw))
        .unwrap_or_default();

    let codex_cache_models = codex_models_cache_path()
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|raw| parse_codex_models_cache(&raw))
        .unwrap_or_default();

    let agy_models = match &agy_models_res {
        Ok(out) => parse_agy_models_output(out),
        Err(_) => Vec::new(),
    };
    let agy_err = agy_models_res.err();

    let mut discovered: Vec<ModelSpec> = Vec::new();
    // Claude CLI/cache and Codex cache go before Pi models so newest CLI models surface first
    discovered.extend(claude_cli_models.iter().cloned());
    discovered.extend(claude_cache_models.iter().cloned());
    discovered.extend(codex_cache_models.iter().cloned());
    discovered.extend(pi_models.iter().cloned());
    discovered.extend(agy_models.iter().cloned());
    let (grok_live, grok_err) = match grok_models_res {
        Ok((models, signed_in)) => {
            discovered.extend(models.iter().cloned());
            (models.len(), (!signed_in).then(|| "Not connected".to_string()))
        }
        Err(e) => (0, Some(e)),
    };

    let builtin = ModelSpec::catalog();
    let merged = merge_catalogs(&discovered, &previous.models, &builtin);

    let anth_claude_ids: HashSet<String> = claude_cli_models
        .iter()
        .chain(claude_cache_models.iter())
        .map(|m| m.cli_model_id.to_ascii_lowercase())
        .collect();
    let anth_claude = anth_claude_ids.len();
    let anth_pi = pi_models
        .iter()
        .filter(|m| m.provider == Provider::Anthropic)
        .count();
    let anth_live = anth_claude.max(anth_pi);
    let openai_pi = pi_models
        .iter()
        .filter(|m| m.provider == Provider::OpenAI)
        .count();
    let openai_cache = codex_cache_models.len();
    let openai_live = openai_cache.max(openai_pi);
    let google_pi = pi_models
        .iter()
        .filter(|m| m.provider == Provider::Google)
        .count();
    let google_live = agy_models.len() + google_pi;

    let clean_ver = |v: Option<String>| -> Option<String> {
        v.and_then(|s| s.lines().next().map(|l| l.trim().to_string()))
            .filter(|s| !s.is_empty())
    };

    let cli_versions = CliToolVersions {
        pi: clean_ver(pi_ver),
        claude: clean_ver(claude_ver),
        codex: clean_ver(codex_ver),
        gemini: clean_ver(gemini_ver),
        grok: clean_ver(grok_ver),
    };

    let cli_update_supported = CliToolUpdateSupport {
        pi: pi_upd,
        claude: claude_upd,
        codex: codex_upd,
        gemini: gemini_upd,
        grok: grok_upd,
    };

    let statuses = vec![
        ProviderRefreshStatus {
            provider: Provider::Anthropic,
            source: match (anth_claude > 0, anth_pi > 0) {
                (true, true) => "claude cli/cache + pi list".into(),
                (true, false) => "claude cli/cache".into(),
                (false, true) => "pi list + built-in".into(),
                (false, false) => "built-in fallback".into(),
            },
            live_discovered: anth_live,
            total_models: merged.iter().filter(|m| m.provider == Provider::Anthropic).count(),
            cli_version: cli_versions.claude.clone(),
            error: if anth_live == 0 { pi_err.clone() } else { None },
            used_fallback: anth_live == 0,
        },
        ProviderRefreshStatus {
            provider: Provider::OpenAI,
            source: match (openai_cache > 0, openai_pi > 0) {
                (true, true) => "codex cache + pi list".into(),
                (true, false) => "codex local cache".into(),
                (false, true) => "pi list + built-in".into(),
                (false, false) => "built-in fallback".into(),
            },
            live_discovered: openai_live,
            total_models: merged.iter().filter(|m| m.provider == Provider::OpenAI).count(),
            cli_version: cli_versions.codex.clone(),
            error: if openai_live == 0 { pi_err.clone() } else { None },
            used_fallback: openai_live == 0,
        },
        ProviderRefreshStatus {
            provider: Provider::Google,
            source: if !agy_models.is_empty() {
                "agy models + built-in".into()
            } else if google_pi > 0 {
                "pi list + built-in".into()
            } else {
                "built-in fallback".into()
            },
            live_discovered: google_live,
            total_models: merged.iter().filter(|m| m.provider == Provider::Google).count(),
            cli_version: cli_versions.gemini.clone(),
            error: if google_live == 0 { agy_err } else { None },
            used_fallback: google_live == 0,
        },
        ProviderRefreshStatus {
            provider: Provider::XAi,
            source: if grok_live > 0 { "grok models".into() } else { "built-in fallback".into() },
            live_discovered: grok_live,
            total_models: merged.iter().filter(|m| m.provider == Provider::XAi).count(),
            cli_version: cli_versions.grok.clone(),
            error: grok_err,
            used_fallback: grok_live == 0,
        },
    ];

    ProviderCatalogState {
        models: merged,
        last_refreshed: Some(Local::now()),
        statuses,
        cli_versions,
        cli_update_supported,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPickerView {
    pub visible: Vec<ModelSpec>,
    pub total_filtered: usize,
    pub collapsed_count: usize,
    pub can_toggle: bool,
    pub toggle_label: String,
}

/// Computes the visible model list and toggle metadata for a collapsible model picker.
/// - `expanded` directly controls expand/collapse (never overridden by provider filter or active model).
/// - When collapsed, keeps featured models, any newly discovered models from updated providers,
///   and the currently active model visible within `provider_filter`, while tucking older built-in
///   models behind `"All models (N)"`.
/// - Uses clear `"All models (N)"` / `"Show fewer"` labels with exact filtered counts.
pub fn filter_picker_models(
    all_models: &[ModelSpec],
    provider_filter: Option<Provider>,
    active_model_id: &str,
    expanded: bool,
) -> ModelPickerView {
    let filtered: Vec<&ModelSpec> = all_models
        .iter()
        .filter(|m| provider_filter.map_or(true, |fp| m.provider == fp))
        .collect();
    let total_filtered = filtered.len();
    let active_trimmed = active_model_id.trim();

    let is_visible_collapsed = |m: &&ModelSpec| {
        m.is_featured()
            || !m.is_older_builtin()
            || (!active_trimmed.is_empty() && m.matches_id(active_trimmed))
    };

    let collapsed_count = filtered.iter().filter(|m| is_visible_collapsed(m)).count();
    let visible: Vec<ModelSpec> = if expanded {
        filtered.into_iter().cloned().collect()
    } else {
        filtered
            .into_iter()
            .filter(is_visible_collapsed)
            .cloned()
            .collect()
    };

    let can_toggle = total_filtered > collapsed_count || expanded;
    let toggle_label = if expanded {
        "Show fewer".to_string()
    } else {
        format!("All models ({total_filtered})")
    };

    ModelPickerView {
        visible,
        total_filtered,
        collapsed_count,
        can_toggle,
        toggle_label,
    }
}

/// Formats the user-facing refresh status notice, distinguishing local CLI/cache catalog
/// options and built-in fallbacks from confirmed account access.
pub fn format_refresh_status_notice(state: &ProviderCatalogState) -> String {
    let count = state.models.len();
    let total_providers = state.statuses.len().max(1);
    let cli_or_cache_providers = state
        .statuses
        .iter()
        .filter(|s| !s.used_fallback)
        .count();
    let fallback_providers = total_providers.saturating_sub(cli_or_cache_providers);

    if cli_or_cache_providers == 0 {
        format!(
            "Catalog refreshed · {count} built-in/cached options (no CLI list found; account access not verified)"
        )
    } else if fallback_providers > 0 {
        format!(
            "Catalog refreshed · {count} catalog options ({cli_or_cache_providers}/{total_providers} CLI/cache, {fallback_providers} built-in fallback; account access not verified)"
        )
    } else {
        format!(
            "Catalog refreshed · {count} catalog options ({cli_or_cache_providers}/{total_providers} local CLI/cache; account access not verified)"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn stale_saved_cli_path_falls_back_to_path_lookup() {
        let found = resolve_cli_binary(r"C:\mu-gone-prefix\nodejs\cmd.exe")
            .expect("a missing saved path should resolve its bare name on PATH");
        assert!(found.is_file());
        assert_eq!(found.file_stem().and_then(|s| s.to_str()).map(str::to_ascii_lowercase).as_deref(), Some("cmd"));
    }

    #[test]
    fn parses_pi_list_models_and_deduplicates_dated_snapshots() {
        let sample = "\
provider         model                      context  max-out  thinking  images
anthropic        claude-haiku-4-5           200K     64K      yes       yes
anthropic        claude-haiku-4-5-20251001  200K     64K      yes       yes
anthropic        claude-haiku-5-5           1M       128K     yes       yes
anthropic        claude-opus-4-6            1M       128K     yes       yes
openai-codex     gpt-6.2-sol                500K     128K     yes       yes
openai-codex     gpt-6-luna                 272K     128K     yes       yes
google           gemini-4-neon              1M       64K      yes       yes
google-ai-ultra  gemini-4-hydrogen          1M       65.5K    yes       yes
";
        let parsed = parse_pi_list_models(sample);
        assert!(parsed.iter().any(|m| m.cli_model_id == "claude-haiku-4-5" && m.display_name == "Claude Haiku 4.5"));
        assert!(!parsed.iter().any(|m| m.cli_model_id == "claude-haiku-4-5-20251001"));
        assert!(parsed.iter().any(|m| m.cli_model_id == "claude-haiku-5-5" && m.display_name == "Claude Haiku 5.5"));
        assert!(parsed.iter().any(|m| m.cli_model_id == "gpt-6-luna" && m.provider == Provider::OpenAI));
        assert!(parsed.iter().any(|m| m.cli_model_id == "gemini-4-neon" && m.provider == Provider::Google));
        assert!(parsed.iter().any(|m| m.cli_model_id == "gemini-4-hydrogen" && m.provider == Provider::Google));
    }

    #[test]
    fn parses_claude_local_cache_extracting_new_models_and_normalizing_dated_snapshots() {
        let json = r#"{
            "additionalModelCostsCache": {
                "claude-opus-5-6": {"input": 5},
                "claude-haiku-4-5-20251001": {"input": 1},
                "claude-opus-5-6[1m]": {"input": 5},
                "gpt-6.3-astra": {"input": 2}
            },
            "additionalModelOptionsCache": [
                "claude-sonnet-5-6",
                {"resolvedModel": "claude-opus-4-5-20251101", "value": "opus"},
                {"value": "claude-sonnet-5-6[1m]"},
                {"id": "CLAUDE-OPUS-5-6"},
                {"model": "not a model"}
            ],
            "modelAccessCache": [
                "claude-fable-5-3",
                {"resolvedModel": "claude-haiku-4-5-20251001"},
                {"model": "claude-opus-4-6"},
                {"id": "some-other-key"},
                {"value": "claude-sonnet-4-6"}
            ],
            "clientDataCacheSlots": {
                "slotA": {"model": "claude-opus-5-6"},
                "slotB": {"model": "claude-haiku-5-6"},
                "slotC": {"model": "claude-opus-5-6[1m]"},
                "slotD": {"other": "ignored"}
            }
        }"#;
        let parsed = parse_claude_local_cache(json);
        let ids: Vec<&str> = parsed.iter().map(|m| m.cli_model_id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "claude-opus-5-6",
                "claude-haiku-4-5",
                "claude-sonnet-5-6",
                "claude-opus-4-5",
                "claude-fable-5-3",
                "claude-opus-4-6",
                "claude-sonnet-4-6",
                "claude-haiku-5-6",
            ]
        );
        assert!(parsed.iter().all(|m| m.provider == Provider::Anthropic));
        assert!(parsed
            .iter()
            .any(|m| m.cli_model_id == "claude-opus-5-6" && m.display_name == "Claude Opus 5.6"));
        assert!(parsed
            .iter()
            .any(|m| m.cli_model_id == "claude-sonnet-5-6" && m.display_name == "Claude Sonnet 5.6"));
        assert!(!ids.iter().any(|id| id.contains("[1m]")));
        assert!(!ids.iter().any(|id| id.ends_with("20251001") || id.ends_with("20251101")));

        // Malformed JSON returns empty Vec cleanly
        assert!(parse_claude_local_cache("{not valid").is_empty());
    }

    #[test]
    fn parses_claude_init_models_from_control_response() {
        let line = r#"{"type":"control_response","response":{"subtype":"success","request_id":"mu-catalog-init","response":{"models":[{"value":"default","resolvedModel":"claude-opus-5-6"},{"value":"opus","resolvedModel":"claude-opus-5-6"},{"value":"sonnet","resolvedModel":"claude-sonnet-5-6"},{"value":"default"},{"value":"claude-haiku-4-5-20251001"},{"value":"claude-opus-4-5-20251101"},{"value":"claude-sonnet-5-6[1m]"},{"value":"claude-fable-5-4"}]}}}"#;
        let parsed = parse_claude_init_models(line);
        let ids: Vec<&str> = parsed.iter().map(|m| m.cli_model_id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "claude-opus-5-6",
                "claude-sonnet-5-6",
                "claude-haiku-4-5",
                "claude-opus-4-5",
                "claude-fable-5-4",
            ]
        );
        assert!(parsed.iter().all(|m| m.provider == Provider::Anthropic));

        // Merged into catalog, newly discovered models surface in collapsed picker while older ones stay collapsed
        let merged = merge_catalogs(&parsed, &[], &ModelSpec::catalog());
        let collapsed = filter_picker_models(&merged, Some(Provider::Anthropic), "opus", false);
        assert!(collapsed.visible.iter().any(|m| m.cli_model_id == "claude-fable-5-4"));
        // 5.6 is what "opus" and "sonnet" stand for: listed once, under those
        for id in ["claude-opus-5-6", "claude-sonnet-5-6"] {
            assert_eq!(collapsed.visible.iter().filter(|m| m.matches_id(id)).count(), 1, "{id}");
        }
        assert!(!collapsed.visible.iter().any(|m| m.cli_model_id == "claude-haiku-4-5"));
        assert!(!collapsed.visible.iter().any(|m| m.cli_model_id == "claude-opus-4-5"));
        assert_eq!(
            merged
                .iter()
                .filter(|m| m.matches_id("claude-haiku-4-5"))
                .count(),
            1
        );
        assert_eq!(
            merged
                .iter()
                .filter(|m| m.matches_id("claude-opus-4-5"))
                .count(),
            1
        );
    }

    #[test]
    fn parses_codex_models_cache_skipping_hidden_and_internal_entries() {
        let json = r#"{
            "models": [
                {"slug": "gpt-6.3-astra", "display_name": "GPT-6.3-Astra", "visibility": "list"},
                {"slug": "gpt-6.2-sol", "display_name": "GPT-6.2-Sol", "visibility": "list"},
                {"slug": "gpt-reserve", "display_name": "GPT-Reserve", "visibility": "hide"},
                {"slug": "codex-auto-review", "display_name": "Codex Auto Review", "visibility": "list"}
            ]
        }"#;
        let parsed = parse_codex_models_cache(json);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].cli_model_id, "gpt-6.3-astra");
        assert_eq!(parsed[0].display_name, "GPT-6.3 Astra");
        assert_eq!(parsed[1].cli_model_id, "gpt-6.2-sol");
    }

    #[test]
    fn parses_agy_models_and_collapses_tier_suffixes() {
        let text = "\
gemini-4-neon-low
gemini-4-neon-medium
gemini-4-neon-high
gemini-4-carbon-high
gemini-helium-low
gemini-helium-medium
gemini-helium-high
gemini-helium-xhigh
gemini-3.5-flash-lite
";
        let parsed = parse_agy_models_output(text);
        let ids: Vec<&str> = parsed.iter().map(|m| m.cli_model_id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "gemini-4-neon",
                "gemini-4-carbon",
                "gemini-helium",
                "gemini-3.5-flash-lite"
            ]
        );
    }

    #[test]
    fn merge_preserves_builtin_aliases_adds_new_models_and_falls_back_to_cache() {
        let builtin = ModelSpec::catalog();
        let discovered = vec![
            ModelSpec::versioned("Claude Haiku 5.5", "claude-haiku-5-5", Provider::Anthropic),
            ModelSpec::versioned("GPT-6.3 Astra", "gpt-6.3-astra", Provider::OpenAI),
        ];
        let previous_cached = vec![ModelSpec::versioned(
            "Gemini 4 Future",
            "gemini-4-future",
            Provider::Google,
        )];

        let merged = merge_catalogs(&discovered, &previous_cached, &builtin);

        // Built-in alias "haiku" (pi_model_id: claude-haiku-5-5) is preserved without duplicating
        let haiku_5_5_matches: Vec<&ModelSpec> = merged
            .iter()
            .filter(|m| m.matches_id("claude-haiku-5-5"))
            .collect();
        assert_eq!(haiku_5_5_matches.len(), 1);
        assert_eq!(haiku_5_5_matches[0].cli_model_id, "haiku");

        // Newly discovered model is added
        assert!(merged.iter().any(|m| m.cli_model_id == "gpt-6.3-astra"));

        // Google had 0 live-discovered models, so previously cached Google model is kept as fallback
        assert!(merged.iter().any(|m| m.cli_model_id == "gemini-4-future"));
    }

    #[test]
    fn cache_round_trips_and_recovers_from_corrupt_file() {
        let dir = std::env::temp_dir().join(format!("mu-catalog-test-{}", uuid::Uuid::new_v4()));
        let path = dir.join("provider_models_cache.json");

        let mut state = ProviderCatalogState::default();
        state
            .models
            .push(ModelSpec::versioned("GPT-6.3 Astra", "gpt-6.3-astra", Provider::OpenAI));
        state.last_refreshed = Some(Local::now());
        state.save_to(&path).expect("save should succeed");

        let loaded = ProviderCatalogState::load_from(&path);
        assert!(loaded.models.iter().any(|m| m.cli_model_id == "gpt-6.3-astra"));
        assert!(loaded.last_refreshed.is_some());

        // Corrupt file falls back cleanly to built-in catalog
        fs::write(&path, "{not valid json").unwrap();
        let fallback = ProviderCatalogState::load_from(&path);
        assert!(fallback.models.iter().any(|m| m.cli_model_id == "haiku"));
        assert!(fallback.last_refreshed.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn help_parser_requires_real_update_subcommand() {
        let claude_help = "\
Usage: claude [options] [command] [prompt]

Commands:
  auth            Manage authentication
  update|upgrade  Check for updates and install if available
";
        assert!(help_lists_update_subcommand(claude_help));

        let codex_with_update = "\
Usage: codex [OPTIONS] [PROMPT]

Commands:
  exec    Run Codex non-interactively
  update  Update Codex to the latest version

Arguments:
  [PROMPT]
";
        assert!(help_lists_update_subcommand(codex_with_update));

        let codex_without_update = "\
Usage: codex [OPTIONS] [PROMPT]

Commands:
  exec    Run Codex non-interactively
  login   Manage login

Arguments:
  [PROMPT]
          Optional user prompt to start the session (e.g. update README)

Options:
  --update-check  Not a subcommand
";
        assert!(!help_lists_update_subcommand(codex_without_update));

        let agy_help = "\
Usage of agy.exe:
  --model   Model for the current CLI session
Available subcommands:
  models    List available models
  update    Update CLI
";
        assert!(help_lists_update_subcommand(agy_help));

        let pi_help = "\
Commands:
  pi update [source|self|pi]   Update pi, extensions, or model catalogs
";
        assert!(help_lists_update_subcommand(pi_help));
    }

    #[tokio::test]
    async fn verified_cli_update_gates_unsupported_clis_and_resolves_npm_cmd() {
        let dir = std::env::temp_dir().join(format!("mu-cli-upd-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        #[cfg(windows)]
        {
            // 1. Codex without update subcommand -> gated (None)
            let codex_old = dir.join("codex-old.cmd");
            fs::write(
                &codex_old,
                "@echo off\r\necho Commands:\r\necho   exec  Run non-interactively\r\necho Arguments:\r\necho   [PROMPT]\r\n",
            )
            .unwrap();
            let mut cfg = ProviderSettings::default();
            cfg.codex_bin = codex_old.to_string_lossy().to_string();
            assert!(
                resolve_verified_cli_update_invocation(CliToolKind::Codex, &cfg)
                    .await
                    .is_none()
            );

            // 2. Codex with update subcommand -> verified
            let codex_new = dir.join("codex-new.cmd");
            fs::write(
                &codex_new,
                "@echo off\r\necho Commands:\r\necho   update  Update Codex\r\n",
            )
            .unwrap();
            cfg.codex_bin = codex_new.to_string_lossy().to_string();
            let (prog, args) = resolve_verified_cli_update_invocation(CliToolKind::Codex, &cfg)
                .await
                .expect("codex with update subcommand should verify");
            assert_eq!(PathBuf::from(prog), codex_new);
            assert_eq!(args, vec!["update"]);

            // 3. Standard gemini CLI (non-agy) -> gated
            let gemini_cli = dir.join("gemini.cmd");
            fs::write(
                &gemini_cli,
                "@echo off\r\necho Commands:\r\necho   update  Fake\r\n",
            )
            .unwrap();
            cfg.gemini_bin = gemini_cli.to_string_lossy().to_string();
            assert!(
                resolve_verified_cli_update_invocation(CliToolKind::Gemini, &cfg)
                    .await
                    .is_none()
            );

            // 4. agy printing subcommands to stderr -> verified
            let agy_cli = dir.join("agy.cmd");
            fs::write(
                &agy_cli,
                "@echo off\r\necho Available subcommands: 1>&2\r\necho   update  Update CLI 1>&2\r\nexit /b 2\r\n",
            )
            .unwrap();
            cfg.gemini_bin = agy_cli.to_string_lossy().to_string();
            let (agy_prog, agy_args) =
                resolve_verified_cli_update_invocation(CliToolKind::Gemini, &cfg)
                    .await
                    .expect("agy with stderr update subcommand should verify");
            assert_eq!(PathBuf::from(agy_prog), agy_cli);
            assert_eq!(agy_args, vec!["update"]);

            // 5. Empty pi_bin -> gated (never blindly runs global npm install -g)
            cfg.pi_bin = String::new();
            assert!(
                resolve_verified_cli_update_invocation(CliToolKind::Pi, &cfg)
                    .await
                    .is_none()
            );

            // 6. Custom non-npm pi binary without update subcommand -> gated
            let pi_custom = dir.join("pi-custom.cmd");
            fs::write(&pi_custom, "@echo off\r\necho Usage: pi\r\n").unwrap();
            cfg.pi_bin = pi_custom.to_string_lossy().to_string();
            assert!(
                resolve_verified_cli_update_invocation(CliToolKind::Pi, &cfg)
                    .await
                    .is_none()
            );

            // 7. npm-managed pi shim without `pi update` -> resolves sibling npm.cmd
            let npm_dir = dir.join("node-env");
            fs::create_dir_all(&npm_dir).unwrap();
            let npm_cmd = npm_dir.join("npm.cmd");
            fs::write(&npm_cmd, "@echo off\r\necho 11.0.0\r\n").unwrap();
            let pi_npm = npm_dir.join("pi.cmd");
            fs::write(
                &pi_npm,
                "@echo off\r\nrem node_modules\\@earendil-works\\pi-coding-agent\\cli.js\r\necho Usage: pi\r\n",
            )
            .unwrap();
            cfg.pi_bin = pi_npm.to_string_lossy().to_string();
            let (pi_prog, pi_args) = resolve_verified_cli_update_invocation(CliToolKind::Pi, &cfg)
                .await
                .expect("npm-managed pi shim should resolve sibling npm.cmd");
            assert_eq!(PathBuf::from(pi_prog), npm_cmd);
            assert_eq!(
                pi_args,
                vec!["install", "-g", "@earendil-works/pi-coding-agent@latest"]
            );

            // 8. pi with native `pi update` subcommand -> prefers pi update directly
            let pi_self = dir.join("pi-self.cmd");
            fs::write(
                &pi_self,
                "@echo off\r\necho Commands:\r\necho   pi update [self]  Update pi\r\n",
            )
            .unwrap();
            cfg.pi_bin = pi_self.to_string_lossy().to_string();
            let (pi_self_prog, pi_self_args) =
                resolve_verified_cli_update_invocation(CliToolKind::Pi, &cfg)
                    .await
                    .expect("pi with native update should use pi update");
            assert_eq!(PathBuf::from(pi_self_prog), pi_self);
            assert_eq!(pi_self_args, vec!["update"]);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn picker_toggle_always_expands_and_collapses_while_keeping_active_model_visible() {
        let mut catalog = ModelSpec::catalog();
        catalog.push(ModelSpec::versioned(
            "GPT-6.3 Astra",
            "gpt-6.3-astra",
            Provider::OpenAI,
        ));

        // 1. Non-featured older model selected + All providers: collapsed still shows active model,
        //    and toggle can expand & collapse cleanly.
        let collapsed = filter_picker_models(&catalog, None, "claude-haiku-4-5", false);
        assert!(collapsed.can_toggle);
        assert_eq!(
            collapsed.toggle_label,
            format!("All models ({})", catalog.len())
        );
        assert!(collapsed.visible.iter().any(|m| m.matches_id("claude-haiku-4-5")));
        assert!(collapsed.visible.len() < catalog.len());

        let expanded = filter_picker_models(&catalog, None, "claude-haiku-4-5", true);
        assert!(expanded.can_toggle);
        assert_eq!(expanded.toggle_label, "Show fewer");
        assert_eq!(expanded.visible.len(), catalog.len());

        // 2. Provider filtered to OpenAI + newly discovered model selected:
        //    uses filtered OpenAI count (not global count) and expand/collapse both work.
        let openai_total = catalog
            .iter()
            .filter(|m| m.provider == Provider::OpenAI)
            .count();
        let oa_collapsed =
            filter_picker_models(&catalog, Some(Provider::OpenAI), "gpt-6.3-astra", false);
        assert!(oa_collapsed.can_toggle);
        assert_eq!(oa_collapsed.total_filtered, openai_total);
        assert_eq!(
            oa_collapsed.toggle_label,
            format!("All models ({openai_total})")
        );
        assert!(oa_collapsed.visible.iter().any(|m| m.matches_id("gpt-6.3-astra")));
        assert!(oa_collapsed.visible.len() < openai_total);

        let oa_expanded =
            filter_picker_models(&catalog, Some(Provider::OpenAI), "gpt-6.3-astra", true);
        assert_eq!(oa_expanded.visible.len(), openai_total);
        assert_eq!(oa_expanded.toggle_label, "Show fewer");
    }

    #[test]
    fn picker_surfaces_newly_discovered_models_without_expanding() {
        let builtin = ModelSpec::catalog();
        let discovered = vec![
            ModelSpec::versioned("Gemini Helium", "gemini-helium", Provider::Google),
            ModelSpec::versioned("Claude Opus 6", "claude-opus-6", Provider::Anthropic),
            ModelSpec::versioned("GPT-6.4 Sol", "gpt-6.4-sol", Provider::OpenAI),
        ];
        let merged = merge_catalogs(&discovered, &[], &builtin);

        // Even when collapsed and another model is active, every newly discovered model
        // from an updated provider is immediately visible in the primary model list.
        let collapsed = filter_picker_models(&merged, None, "gemini-4-neon", false);
        assert!(collapsed.visible.iter().any(|m| m.cli_model_id == "gemini-helium"));
        assert!(collapsed.visible.iter().any(|m| m.cli_model_id == "claude-opus-6"));
        assert!(collapsed.visible.iter().any(|m| m.cli_model_id == "gpt-6.4-sol"));

        // Older built-in models still remain tucked behind "All models (N)".
        assert!(!collapsed.visible.iter().any(|m| m.cli_model_id == "claude-haiku-4-5"));
        assert!(!collapsed.visible.iter().any(|m| m.cli_model_id == "gemini-2.0-flash"));
        assert!(!collapsed.visible.iter().any(|m| m.cli_model_id == "gpt-5.6-luna"));
        assert!(collapsed.can_toggle);
    }

    #[test]
    fn refresh_status_notice_distinguishes_local_catalog_from_account_access() {
        let fallback_only = ProviderCatalogState::default();
        let msg = format_refresh_status_notice(&fallback_only);
        assert!(msg.contains("built-in/cached options"));
        assert!(msg.contains("account access not verified"));
        assert!(!msg.contains("live)"));

        let mut mixed = ProviderCatalogState::default();
        mixed.statuses[1].used_fallback = false;
        let mixed_msg = format_refresh_status_notice(&mixed);
        assert!(mixed_msg.contains("1/4 CLI/cache"));
        assert!(mixed_msg.contains("3 built-in fallback"));
        assert!(mixed_msg.contains("account access not verified"));
    }

    #[tokio::test]
    async fn refresh_discovery_uses_configured_cli_paths_and_records_update_support() {
        let dir = std::env::temp_dir().join(format!("mu-refresh-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        #[cfg(windows)]
        {
            let pi_cmd = dir.join("pi-custom.cmd");
            fs::write(
                &pi_cmd,
                "@echo off\r\n\
                 if \"%1\"==\"--list-models\" (\r\n\
                   echo provider model context\r\n\
                   echo anthropic claude-custom-7-0 1M\r\n\
                   exit /b 0\r\n\
                 )\r\n\
                 if \"%1\"==\"--version\" (\r\n\
                   echo 0.99.0-test\r\n\
                   exit /b 0\r\n\
                 )\r\n\
                 if \"%1\"==\"--help\" (\r\n\
                   echo Commands:\r\n\
                   echo   pi update [self]  Update pi\r\n\
                   exit /b 0\r\n\
                 )\r\n",
            )
            .unwrap();

            let claude_cmd = dir.join("claude-custom.cmd");
            fs::write(
                &claude_cmd,
                "@echo off\r\n\
                 if \"%1\"==\"--version\" (echo 2.9.9-test & exit /b 0)\r\n\
                 if \"%1\"==\"--help\" (echo Commands: & echo   update^|upgrade  Update & exit /b 0)\r\n",
            )
            .unwrap();

            let codex_cmd = dir.join("codex-custom.cmd");
            fs::write(
                &codex_cmd,
                "@echo off\r\n\
                 if \"%1\"==\"--version\" (echo codex-test 0.1.0 & exit /b 0)\r\n\
                 if \"%1\"==\"--help\" (echo Commands: & echo   exec  Run & exit /b 0)\r\n",
            )
            .unwrap();

            let agy_cmd = dir.join("agy.cmd");
            fs::write(
                &agy_cmd,
                "@echo off\r\n\
                 if \"%1\"==\"models\" (echo gemini-4-neon-high & echo gemini-4-custom-test & exit /b 0)\r\n\
                 if \"%1\"==\"--version\" (echo 1.9.9-test & exit /b 0)\r\n\
                 if \"%1\"==\"--help\" (echo Available subcommands: 1>&2 & echo   update  Update CLI 1>&2 & exit /b 2)\r\n",
            )
            .unwrap();

            let mut cfg = ProviderSettings::default();
            cfg.pi_bin = pi_cmd.to_string_lossy().to_string();
            cfg.claude_bin = claude_cmd.to_string_lossy().to_string();
            cfg.codex_bin = codex_cmd.to_string_lossy().to_string();
            cfg.gemini_bin = agy_cmd.to_string_lossy().to_string();

            let refreshed = refresh_provider_catalog(&cfg, &ProviderCatalogState::default()).await;
            assert!(refreshed
                .models
                .iter()
                .any(|m| m.cli_model_id == "claude-custom-7-0"));
            assert!(refreshed
                .models
                .iter()
                .any(|m| m.cli_model_id == "gemini-4-custom-test"));
            assert_eq!(refreshed.cli_versions.pi.as_deref(), Some("0.99.0-test"));
            assert_eq!(
                refreshed.cli_versions.claude.as_deref(),
                Some("2.9.9-test")
            );
            assert_eq!(
                refreshed.cli_versions.codex.as_deref(),
                Some("codex-test 0.1.0")
            );
            assert_eq!(
                refreshed.cli_versions.gemini.as_deref(),
                Some("1.9.9-test")
            );
            assert!(refreshed.cli_update_supported.pi);
            assert!(refreshed.cli_update_supported.claude);
            assert!(!refreshed.cli_update_supported.codex);
            assert!(refreshed.cli_update_supported.gemini);
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
