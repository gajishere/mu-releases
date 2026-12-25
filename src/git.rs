use anyhow::{Context, Result};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use crate::model::{DiffLine, DiffLineKind, FileDiff};

fn git_cmd() -> Command {
    let mut cmd = Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    // Tests can fence repository discovery per thread (see `tests::CeilingGuard`) without touching the
    // process-wide environment, which other parallel tests share.
    #[cfg(test)]
    {
        if let Some(ceiling) = TEST_CEILING.with(|c| c.borrow().clone()) {
            cmd.env("GIT_CEILING_DIRECTORIES", ceiling);
        }
    }
    cmd
}

/// `git_cmd()` for strictly read-only queries: `GIT_OPTIONAL_LOCKS=0` stops git from opportunistically
/// refreshing (and therefore locking) `.git/index`, so these never contend with an agent's own git
/// commands or a concurrent snapshot.
fn git_cmd_ro() -> Command {
    let mut cmd = git_cmd();
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    cmd
}

#[cfg(test)]
thread_local! {
    static TEST_CEILING: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

fn git_literal_cmd() -> Command {
    let mut cmd = git_cmd();
    cmd.arg("--literal-pathspecs");
    cmd
}

/// Resolves the top-level repository root for `dir` (`git rev-parse --show-toplevel`).
pub fn resolve_repo_root(dir: &Path) -> Result<PathBuf> {
    let out = git_cmd_ro()
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(dir)
        .output()
        .context("Failed to execute git rev-parse --show-toplevel")?;
    if !out.status.success() {
        anyhow::bail!(
            "git rev-parse --show-toplevel failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let root = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if root.is_empty() {
        anyhow::bail!("git rev-parse --show-toplevel returned empty path");
    }
    Ok(PathBuf::from(root))
}

fn has_head_commit(repo_root: &Path) -> bool {
    git_cmd_ro()
        .args(["rev-parse", "--verify", "--quiet", "HEAD"])
        .current_dir(repo_root)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn validate_rel_action_path(rel_path: &str) -> Result<()> {
    if rel_path.is_empty() || rel_path.contains('\0') {
        anyhow::bail!("Invalid empty or NUL file path");
    }
    let p = Path::new(rel_path);
    if p.is_absolute()
        || p.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        anyhow::bail!("Refusing non-relative path: {rel_path}");
    }
    Ok(())
}

/// Explicit git status for a changed file in the working tree / index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitFileStatus {
    Added,
    Modified,
    Deleted,
    Renamed { old_path: String },
    Untracked,
    Other(String),
}

pub const TYPE_CHANGE_REASON: &str = "type change: use git directly";
pub const PAIRING_MISMATCH_REASON: &str = "Cannot verify this file against git; use git directly";

impl GitFileStatus {
    pub fn badge_label(&self) -> &'static str {
        match self {
            Self::Added => "A",
            Self::Modified => "M",
            Self::Deleted => "D",
            Self::Renamed { .. } => "R",
            Self::Untracked => "?",
            Self::Other(_) => "!",
        }
    }

    pub fn is_unmerged(&self) -> bool {
        matches!(self, Self::Other(reason) if reason == "unmerged conflict")
    }

    pub fn is_pairing_mismatch(&self) -> bool {
        matches!(self, Self::Other(reason) if reason == PAIRING_MISMATCH_REASON)
    }

    pub fn stage_disabled_reason(&self) -> Option<String> {
        match self {
            Self::Other(reason) if reason == "unmerged conflict" => {
                Some("Cannot stage unmerged conflict; resolve conflicts first".into())
            }
            Self::Other(reason) if reason == TYPE_CHANGE_REASON => {
                Some(TYPE_CHANGE_REASON.into())
            }
            Self::Other(reason) if reason == PAIRING_MISMATCH_REASON => {
                Some(PAIRING_MISMATCH_REASON.into())
            }
            Self::Other(reason) => Some(format!("Cannot safely stage ({reason})")),
            _ => None,
        }
    }

    pub fn discard_disabled_reason(&self) -> Option<String> {
        match self {
            Self::Added | Self::Modified | Self::Deleted | Self::Untracked => None,
            Self::Renamed { old_path } if !old_path.is_empty() => None,
            Self::Renamed { .. } => Some("Cannot discard rename without original path".into()),
            Self::Other(reason) if reason == TYPE_CHANGE_REASON => {
                Some(TYPE_CHANGE_REASON.into())
            }
            Self::Other(reason) if reason == PAIRING_MISMATCH_REASON => {
                Some(PAIRING_MISMATCH_REASON.into())
            }
            Self::Other(reason) => Some(format!("Cannot safely discard ({reason})")),
        }
    }
}

/// Per-file metadata obtained from NUL-delimited git output, kept separate from display headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffFileMeta {
    /// Exact repo-root-relative path from `-z` git output used for Stage/Discard.
    pub action_path: Option<String>,
    /// Human-readable label shown in the UI (never passed to git mutations).
    pub display_label: String,
    pub status: GitFileStatus,
}

impl DiffFileMeta {
    pub fn stage_disabled_reason(&self) -> Option<String> {
        if let Some(reason) = self.status.stage_disabled_reason() {
            return Some(reason);
        }
        if self.action_path.is_none() {
            return Some("Cannot stage without verified git path".into());
        }
        None
    }

    pub fn discard_disabled_reason(&self) -> Option<String> {
        if let Some(reason) = self.status.discard_disabled_reason() {
            return Some(reason);
        }
        if self.action_path.is_none() {
            return Some("Cannot discard without verified git path".into());
        }
        None
    }
}

/// Full working-tree diff snapshot with resolved repo root and NUL-derived per-file metadata.
#[derive(Debug, Clone, Default)]
pub struct WorkingTreeSnapshot {
    pub raw: String,
    pub repo_root: Option<PathBuf>,
    pub diffs: Vec<FileDiff>,
    pub metas: Vec<DiffFileMeta>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NameStatusEntry {
    status: GitFileStatus,
    path: String,
    old_path: Option<String>,
    is_type_change: bool,
    is_copy: bool,
}

fn parse_name_status_z(raw: &[u8]) -> Vec<NameStatusEntry> {
    let mut parts = raw.split(|&b| b == 0);
    let mut out = Vec::new();
    while let Some(code_bytes) = parts.next() {
        if code_bytes.is_empty() {
            continue;
        }
        let code = String::from_utf8_lossy(code_bytes);
        let first = code.chars().next().unwrap_or('?');
        match first {
            'R' => {
                let Some(old_b) = parts.next() else { break };
                let Some(new_b) = parts.next() else { break };
                let old_path = String::from_utf8_lossy(old_b).into_owned();
                out.push(NameStatusEntry {
                    status: GitFileStatus::Renamed {
                        old_path: old_path.clone(),
                    },
                    path: String::from_utf8_lossy(new_b).into_owned(),
                    old_path: Some(old_path),
                    is_type_change: false,
                    is_copy: false,
                });
            }
            'C' => {
                let Some(old_b) = parts.next() else { break };
                let Some(new_b) = parts.next() else { break };
                out.push(NameStatusEntry {
                    status: GitFileStatus::Other("copied file".into()),
                    path: String::from_utf8_lossy(new_b).into_owned(),
                    old_path: Some(String::from_utf8_lossy(old_b).into_owned()),
                    is_type_change: false,
                    is_copy: true,
                });
            }
            _ => {
                let Some(path_b) = parts.next() else { break };
                let path = String::from_utf8_lossy(path_b).into_owned();
                let is_type_change = first == 'T';
                let status = match first {
                    'A' => GitFileStatus::Added,
                    'M' => GitFileStatus::Modified,
                    'D' => GitFileStatus::Deleted,
                    'T' => GitFileStatus::Other(TYPE_CHANGE_REASON.into()),
                    'U' => GitFileStatus::Other("unmerged conflict".into()),
                    _ => GitFileStatus::Other(format!("status {code}")),
                };
                out.push(NameStatusEntry {
                    status,
                    path,
                    old_path: None,
                    is_type_change,
                    is_copy: false,
                });
            }
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PorcelainEntry {
    index_status: char,
    worktree_status: char,
    path: String,
    orig_path: Option<String>,
}

fn parse_porcelain_v1_z(raw: &[u8]) -> Vec<PorcelainEntry> {
    let mut parts = raw.split(|&b| b == 0);
    let mut out = Vec::new();
    while let Some(rec) = parts.next() {
        if rec.len() < 4 || rec[2] != b' ' {
            continue;
        }
        let index_status = rec[0] as char;
        let worktree_status = rec[1] as char;
        let path = String::from_utf8_lossy(&rec[3..]).into_owned();
        let has_orig = matches!(index_status, 'R' | 'C') || matches!(worktree_status, 'R' | 'C');
        let orig_path = if has_orig {
            parts
                .next()
                .map(|b| String::from_utf8_lossy(b).into_owned())
        } else {
            None
        };
        out.push(PorcelainEntry {
            index_status,
            worktree_status,
            path,
            orig_path,
        });
    }
    out
}

fn is_porcelain_unmerged(entry: &PorcelainEntry) -> bool {
    entry.index_status == 'U'
        || entry.worktree_status == 'U'
        || (entry.index_status == 'A' && entry.worktree_status == 'A')
        || (entry.index_status == 'D' && entry.worktree_status == 'D')
}

fn ensure_restore_path_vacant(
    repo_root: &Path,
    rel_path: &str,
    porcelain_entries: &[PorcelainEntry],
) -> Result<()> {
    let has_untracked = porcelain_entries
        .iter()
        .any(|e| e.path == rel_path && e.index_status == '?' && e.worktree_status == '?');
    if has_untracked || std::fs::symlink_metadata(repo_root.join(rel_path)).is_ok() {
        anyhow::bail!("A file already exists at {rel_path}; discard would overwrite it");
    }
    Ok(())
}

fn build_porcelain_cmd(repo_root: &Path, paths: &[&str], untracked_mode: &str) -> Command {
    let mut cmd = git_literal_cmd();
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .current_dir(repo_root)
        .args(["status", "--porcelain=v1", "-z", untracked_mode]);
    if !paths.is_empty() {
        cmd.arg("--");
        for p in paths {
            cmd.arg(p);
        }
    }
    cmd
}

fn query_porcelain_status_with_untracked(
    repo_root: &Path,
    paths: &[&str],
    untracked_mode: &str,
) -> Result<Vec<PorcelainEntry>> {
    let out = build_porcelain_cmd(repo_root, paths, untracked_mode)
        .output()
        .context("Failed to run git status")?;
    if !out.status.success() {
        anyhow::bail!(
            "git status failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(parse_porcelain_v1_z(&out.stdout))
}

fn query_porcelain_status(repo_root: &Path, paths: &[&str]) -> Result<Vec<PorcelainEntry>> {
    query_porcelain_status_with_untracked(repo_root, paths, "--untracked-files=all")
}

fn path_exists_in_head(repo_root: &Path, action_path: &str) -> Result<bool> {
    let out = git_literal_cmd()
        .current_dir(repo_root)
        .args(["ls-tree", "--name-only", "-z", "HEAD", "--", action_path])
        .output()
        .context("Failed to run git ls-tree")?;
    if !out.status.success() {
        anyhow::bail!(
            "git ls-tree failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out
        .stdout
        .split(|&b| b == 0)
        .any(|entry| !entry.is_empty() && String::from_utf8_lossy(entry) == action_path))
}

pub fn is_git_repo(dir: &Path) -> bool {
    git_cmd()
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(dir)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn current_branch(dir: &Path) -> String {
    let out = git_cmd()
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(dir)
        .output();

    match out {
        Ok(o) if o.status.success() => {
            let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if s.is_empty() {
                "detached".into()
            } else {
                s
            }
        }
        _ => "workspace".into(),
    }
}

fn unquote_git_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'"' || bytes[bytes.len() - 1] != b'"' {
        return raw.to_string();
    }
    let inner = &bytes[1..bytes.len() - 1];
    let mut out = Vec::with_capacity(inner.len());
    let mut i = 0;
    while i < inner.len() {
        if inner[i] == b'\\' && i + 1 < inner.len() {
            i += 1;
            match inner[i] {
                b'\\' => out.push(b'\\'),
                b'"' => out.push(b'"'),
                b't' => out.push(b'\t'),
                b'n' => out.push(b'\n'),
                b'r' => out.push(b'\r'),
                b'a' => out.push(0x07),
                b'b' => out.push(0x08),
                b'f' => out.push(0x0c),
                b'v' => out.push(0x0b),
                b'0'..=b'7' if i + 2 < inner.len()
                    && (b'0'..=b'7').contains(&inner[i + 1])
                    && (b'0'..=b'7').contains(&inner[i + 2]) =>
                {
                    let val = ((inner[i] - b'0') as u16) * 64
                        + ((inner[i + 1] - b'0') as u16) * 8
                        + ((inner[i + 2] - b'0') as u16);
                    out.push(val as u8);
                    i += 2;
                }
                other => out.push(other),
            }
        } else {
            out.push(inner[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_quoted_prefix(s: &str) -> Option<(String, &str)> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'"') {
        return None;
    }
    let mut i = 1;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
        } else if b == b'\\' {
            escaped = true;
        } else if b == b'"' {
            return Some((unquote_git_path(&s[..=i]), &s[i + 1..]));
        }
        i += 1;
    }
    None
}

fn parse_diff_header_path(raw: &str, expected_prefix: &str) -> Option<String> {
    let s = raw.trim_end_matches('\r');
    if s == "/dev/null" {
        return None;
    }
    let cleaned = if s.starts_with('"') {
        unquote_git_path(s)
    } else {
        // Git appends a trailing tab to unquoted `---`/`+++` paths containing spaces.
        s.strip_suffix('\t').unwrap_or(s).to_string()
    };
    Some(
        cleaned
            .strip_prefix(expected_prefix)
            .unwrap_or(&cleaned)
            .to_string(),
    )
}

#[derive(Debug, Clone, Default)]
struct DiffHeaderPaths {
    diff_git_rest: String,
    from_path: Option<String>,
    to_path: Option<String>,
    rename_from: Option<String>,
    rename_to: Option<String>,
    copy_from: Option<String>,
    copy_to: Option<String>,
}

fn diff_git_line_matches(rest: &str, old_path: Option<&str>, new_path: &str) -> bool {
    let rest = rest.trim_end_matches('\r');
    let expected_a = old_path.unwrap_or(new_path);
    let expected_b = new_path;

    if let Some((a_raw, after_a)) = parse_quoted_prefix(rest) {
        let Some(b_part) = after_a.strip_prefix(' ') else {
            return false;
        };
        let b_raw = unquote_git_path(b_part);
        return a_raw.strip_prefix("a/") == Some(expected_a)
            && b_raw.strip_prefix("b/") == Some(expected_b);
    }

    let prefix = format!("a/{expected_a} ");
    let Some(b_part) = rest.strip_prefix(&prefix) else {
        return false;
    };
    let b_raw = unquote_git_path(b_part);
    b_raw.strip_prefix("b/") == Some(expected_b)
}

fn header_matches_entry(header: &DiffHeaderPaths, entry: &NameStatusEntry) -> bool {
    let new_path = entry.path.as_str();
    let old_path = entry.old_path.as_deref();

    match (&entry.status, entry.is_copy) {
        (GitFileStatus::Renamed { old_path: old }, false) => {
            if header.rename_from.as_deref() != Some(old.as_str())
                || header.rename_to.as_deref() != Some(new_path)
                || header.copy_from.is_some()
                || header.copy_to.is_some()
            {
                return false;
            }
            if let Some(from) = header.from_path.as_deref()
                && from != old.as_str()
            {
                return false;
            }
            if let Some(to) = header.to_path.as_deref()
                && to != new_path
            {
                return false;
            }
            diff_git_line_matches(&header.diff_git_rest, Some(old.as_str()), new_path)
        }
        (_, true) => {
            let Some(old) = old_path else {
                return false;
            };
            if header.copy_from.as_deref() != Some(old)
                || header.copy_to.as_deref() != Some(new_path)
                || header.rename_from.is_some()
                || header.rename_to.is_some()
            {
                return false;
            }
            if let Some(from) = header.from_path.as_deref()
                && from != old
            {
                return false;
            }
            if let Some(to) = header.to_path.as_deref()
                && to != new_path
            {
                return false;
            }
            diff_git_line_matches(&header.diff_git_rest, Some(old), new_path)
        }
        _ => {
            if header.rename_from.is_some()
                || header.rename_to.is_some()
                || header.copy_from.is_some()
                || header.copy_to.is_some()
            {
                return false;
            }
            if let Some(from) = header.from_path.as_deref()
                && from != new_path
            {
                return false;
            }
            if let Some(to) = header.to_path.as_deref()
                && to != new_path
            {
                return false;
            }
            diff_git_line_matches(&header.diff_git_rest, None, new_path)
        }
    }
}

fn pair_diffs_with_metadata(
    raw: &str,
    ns_entries: &[NameStatusEntry],
    unmerged_paths: &std::collections::HashSet<String>,
) -> (Vec<FileDiff>, Vec<DiffFileMeta>) {
    let (parsed_diffs, headers) = parse_unified_diff_with_headers(raw);
    // Unmerged (`U`) entries emit `* Unmerged path` rather than a `diff --git` section.
    let non_unmerged: Vec<&NameStatusEntry> = ns_entries
        .iter()
        .filter(|e| !e.status.is_unmerged())
        .collect();

    let mut section_matches: Vec<Vec<usize>> = vec![Vec::new(); parsed_diffs.len()];
    let mut entry_matches: Vec<Vec<usize>> = vec![Vec::new(); non_unmerged.len()];
    for (s, hdr) in headers.iter().enumerate() {
        for (m, entry) in non_unmerged.iter().enumerate() {
            if header_matches_entry(hdr, entry) {
                section_matches[s].push(m);
                entry_matches[m].push(s);
            }
        }
    }

    let mut matched_entry_for_section: Vec<Option<usize>> = vec![None; parsed_diffs.len()];
    let mut merged_second_section: Vec<bool> = vec![false; parsed_diffs.len()];
    let mut entry_is_paired: Vec<bool> = vec![false; non_unmerged.len()];

    for (m, entry) in non_unmerged.iter().enumerate() {
        match entry_matches[m].as_slice() {
            [s] if section_matches[*s].as_slice() == [m] => {
                matched_entry_for_section[*s] = Some(m);
                entry_is_paired[m] = true;
            }
            // Git emits two consecutive diff sections (delete old type + add new type) for `T`.
            [s1, s2]
                if entry.is_type_change
                    && *s2 == *s1 + 1
                    && section_matches[*s1].as_slice() == [m]
                    && section_matches[*s2].as_slice() == [m]
                    && parsed_diffs[*s1].path == parsed_diffs[*s2].path =>
            {
                matched_entry_for_section[*s1] = Some(m);
                merged_second_section[*s2] = true;
                entry_is_paired[m] = true;
            }
            _ => {}
        }
    }

    let mut sections: Vec<Option<FileDiff>> = parsed_diffs.into_iter().map(Some).collect();
    let mut out_diffs = Vec::with_capacity(sections.len());
    let mut out_metas = Vec::with_capacity(sections.len());

    for s in 0..sections.len() {
        if merged_second_section[s] {
            continue;
        }
        let Some(mut diff) = sections[s].take() else {
            continue;
        };
        if let Some(m) = matched_entry_for_section[s] {
            if s + 1 < sections.len()
                && merged_second_section[s + 1]
                && let Some(sec2) = sections[s + 1].take()
            {
                diff.added += sec2.added;
                diff.removed += sec2.removed;
                diff.lines.extend(sec2.lines);
            }
            let entry = non_unmerged[m];
            let status = if unmerged_paths.contains(&entry.path) {
                GitFileStatus::Other("unmerged conflict".into())
            } else {
                entry.status.clone()
            };
            let action_path = if entry.is_type_change
                || entry.is_copy
                || (matches!(status, GitFileStatus::Other(_)) && !status.is_unmerged())
            {
                None
            } else {
                Some(entry.path.clone())
            };
            // Never overwrite `diff.path` from metadata.
            let display_label = match &status {
                GitFileStatus::Renamed { old_path } => format!("{old_path} → {}", diff.path),
                _ => diff.path.clone(),
            };
            out_diffs.push(diff);
            out_metas.push(DiffFileMeta {
                action_path,
                display_label,
                status,
            });
        } else {
            let display_label = diff.path.clone();
            out_diffs.push(diff);
            out_metas.push(DiffFileMeta {
                action_path: None,
                display_label,
                status: GitFileStatus::Other(PAIRING_MISMATCH_REASON.into()),
            });
        }
    }

    for (m, entry) in non_unmerged.iter().enumerate() {
        if entry_is_paired[m] {
            continue;
        }
        let display_label = match &entry.status {
            GitFileStatus::Renamed { old_path } => format!("{old_path} → {}", entry.path),
            _ => entry.path.clone(),
        };
        out_diffs.push(FileDiff {
            path: entry.path.clone(),
            added: 0,
            removed: 0,
            lines: Vec::new(),
        });
        out_metas.push(DiffFileMeta {
            action_path: None,
            display_label,
            status: GitFileStatus::Other(PAIRING_MISMATCH_REASON.into()),
        });
    }

    (out_diffs, out_metas)
}

const DIFF_CONFIG_ARGS: &[&str] = &[
    "-c",
    "core.quotepath=false",
    "-c",
    "diff.noprefix=false",
    "-c",
    "diff.mnemonicPrefix=false",
    "-c",
    "diff.srcPrefix=a/",
    "-c",
    "diff.dstPrefix=b/",
    "-c",
    "diff.relative=false",
];

fn build_diff_cmd(dir: &Path, diff_args: &[&str]) -> Command {
    let mut cmd = git_cmd_ro();
    cmd.args(DIFF_CONFIG_ARGS).args(diff_args).current_dir(dir);
    cmd
}

fn build_ns_cmd(dir: &Path, ns_args: &[&str]) -> Command {
    let mut cmd = git_cmd_ro();
    cmd.args(["-c", "diff.relative=false"])
        .args(ns_args)
        .current_dir(dir);
    cmd
}

fn run_raw_diff(dir: &Path, diff_args: &[&str]) -> Option<String> {
    let out = build_diff_cmd(dir, diff_args)
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn run_diff_pair(repo_root: &Path, diff_args: &[&str], ns_args: &[&str]) -> Option<(String, Vec<NameStatusEntry>)> {
    // Build both commands on the calling thread so `#[cfg(test)] TEST_CEILING` is inherited.
    let mut diff_cmd = build_diff_cmd(repo_root, diff_args);
    let mut ns_cmd = build_ns_cmd(repo_root, ns_args);
    let (diff_out, ns_out) = std::thread::scope(|s| {
        let t_ns = s.spawn(move || ns_cmd.output().ok());
        let diff_out = diff_cmd.output().ok();
        (diff_out, t_ns.join().ok().flatten())
    });
    let diff_out = diff_out.filter(|o| o.status.success())?;
    let ns_out = ns_out.filter(|o| o.status.success())?;
    let raw = String::from_utf8_lossy(&diff_out.stdout).into_owned();
    let entries = parse_name_status_z(&ns_out.stdout);
    Some((raw, entries))
}

/// Raw unified working-tree diff (`git diff HEAD`, with unborn-HEAD fallback to `git diff` /
/// `git diff --cached`) inside an already-resolved repository root, without `--name-status`,
/// unmerged porcelain queries, or `FileDiff` parsing.
pub fn raw_working_tree_diff_in_root(repo_root: &Path, known_has_head: Option<bool>) -> String {
    let unborn_fallback = || {
        let raw = run_raw_diff(
            repo_root,
            &["diff", "--no-color", "--no-ext-diff", "--unified=3"],
        )
        .unwrap_or_default();
        if raw.is_empty() {
            run_raw_diff(
                repo_root,
                &["diff", "--cached", "--no-color", "--no-ext-diff", "--unified=3"],
            )
            .unwrap_or_default()
        } else {
            raw
        }
    };

    match known_has_head {
        Some(false) => unborn_fallback(),
        Some(true) => run_raw_diff(
            repo_root,
            &["diff", "HEAD", "--no-color", "--no-ext-diff", "--unified=3"],
        )
        .unwrap_or_default(),
        None => {
            if let Some(raw) = run_raw_diff(
                repo_root,
                &["diff", "HEAD", "--no-color", "--no-ext-diff", "--unified=3"],
            ) {
                raw
            } else if !has_head_commit(repo_root) {
                unborn_fallback()
            } else {
                String::new()
            }
        }
    }
}

/// Everything that differs from the snapshot `commit`, new files included.
pub fn changes_since(dir: &Path, commit: &str) -> Result<Vec<FileDiff>> {
    let top = resolve_repo_root(dir)?;
    // A snapshot of now, so files git doesn't know yet are compared as well.
    let now = snapshot_worktree(dir)?;
    let raw = run_raw_diff(&top, &["diff", commit, &now, "--no-color", "--no-ext-diff", "--unified=3"])
        .context("git could not compare with the state before that turn")?;
    Ok(parse_unified_diff(&raw))
}

/// Raw unified working-tree diff for callers that only need the diff text (skips `--name-status`,
/// unmerged status probing, and `FileDiff` parsing).
pub fn working_tree_raw_diff(dir: &Path) -> String {
    let Ok(repo_root) = resolve_repo_root(dir) else {
        return String::new();
    };
    raw_working_tree_diff_in_root(&repo_root, None)
}

pub fn working_tree_snapshot(dir: &Path) -> WorkingTreeSnapshot {
    if !dir.is_dir() {
        return WorkingTreeSnapshot::default();
    }

    // All four read-only git queries (`GIT_OPTIONAL_LOCKS=0`, `-c diff.relative=false`, and
    // `--porcelain=v1` which always emits repo-root-relative paths) are independent, so run them
    // concurrently in one round-trip. Commands are constructed on the calling thread so
    // `#[cfg(test)] TEST_CEILING` applies to every spawned process.
    let mut root_cmd = git_cmd_ro();
    root_cmd
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(dir);
    let mut diff_cmd = build_diff_cmd(
        dir,
        &["diff", "HEAD", "--no-color", "--no-ext-diff", "--unified=3"],
    );
    let mut ns_cmd = build_ns_cmd(dir, &["diff", "HEAD", "--name-status", "-z"]);
    let mut unmerged_cmd = build_porcelain_cmd(dir, &[], "--untracked-files=no");

    let (root_out, diff_out, ns_out, unmerged_out) = std::thread::scope(|s| {
        let t_root = s.spawn(move || root_cmd.output().ok());
        let t_diff = s.spawn(move || diff_cmd.output().ok());
        let t_ns = s.spawn(move || ns_cmd.output().ok());
        let unmerged_out = unmerged_cmd.output().ok();
        (
            t_root.join().ok().flatten(),
            t_diff.join().ok().flatten(),
            t_ns.join().ok().flatten(),
            unmerged_out,
        )
    });

    let Some(root_out) = root_out.filter(|o| o.status.success()) else {
        return WorkingTreeSnapshot::default();
    };
    let root_str = String::from_utf8_lossy(&root_out.stdout).trim().to_string();
    if root_str.is_empty() {
        return WorkingTreeSnapshot::default();
    }
    let repo_root = PathBuf::from(root_str);

    // Prefer `git diff HEAD` so both staged and unstaged changes appear; fall back to `git diff`
    // (or `git diff --cached` when only staged new files exist) only for repos without an initial commit.
    let pair = match (
        diff_out.filter(|o| o.status.success()),
        ns_out.filter(|o| o.status.success()),
    ) {
        (Some(d), Some(n)) => Some((
            String::from_utf8_lossy(&d.stdout).into_owned(),
            parse_name_status_z(&n.stdout),
        )),
        _ if !has_head_commit(&repo_root) => run_diff_pair(
            &repo_root,
            &["diff", "--no-color", "--no-ext-diff", "--unified=3"],
            &["diff", "--name-status", "-z"],
        )
        .and_then(|(raw, ns)| {
            if raw.is_empty() && ns.is_empty() {
                run_diff_pair(
                    &repo_root,
                    &["diff", "--cached", "--no-color", "--no-ext-diff", "--unified=3"],
                    &["diff", "--cached", "--name-status", "-z"],
                )
            } else {
                Some((raw, ns))
            }
        }),
        _ => None,
    };

    let Some((raw, ns_entries)) = pair else {
        return WorkingTreeSnapshot {
            raw: String::new(),
            repo_root: Some(repo_root),
            diffs: Vec::new(),
            metas: Vec::new(),
        };
    };

    // `git diff HEAD` reports conflicted files as `M`; use the concurrent porcelain query
    // (falling back to a fresh query in `repo_root` if needed) to detect unmerged paths.
    let unmerged_entries = match unmerged_out.filter(|o| o.status.success()) {
        Some(o) => parse_porcelain_v1_z(&o.stdout),
        None => query_porcelain_status_with_untracked(&repo_root, &[], "--untracked-files=no")
            .unwrap_or_default(),
    };
    let unmerged_paths: std::collections::HashSet<String> = unmerged_entries
        .into_iter()
        .filter(is_porcelain_unmerged)
        .map(|e| e.path)
        .collect();

    let (diffs, metas) = pair_diffs_with_metadata(&raw, &ns_entries, &unmerged_paths);

    WorkingTreeSnapshot {
        raw,
        repo_root: Some(repo_root),
        diffs,
        metas,
    }
}

pub fn working_tree_diff(dir: &Path) -> (String, Vec<FileDiff>) {
    let snap = working_tree_snapshot(dir);
    (snap.raw, snap.diffs)
}

/// Creates an isolated detached git worktree in the OS temp dir for a parallel worker.
pub fn create_worker_worktree(repo_dir: &Path, label: &str) -> Result<PathBuf> {
    let slug: String = label
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let short_id = &uuid::Uuid::new_v4().to_string()[..8];
    let wt_path = std::env::temp_dir().join(format!("mu-wt-{slug}-{short_id}"));

    let out = git_cmd()
        .args(["worktree", "add", "--detach"])
        .arg(&wt_path)
        .arg("HEAD")
        .current_dir(repo_dir)
        .output()
        .context("Failed to execute git worktree add")?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("git worktree add failed: {}", stderr.trim());
    }
    bring_ignored_files(repo_dir, &wt_path);

    Ok(wt_path)
}

/// The project's list of ignored files a worktree needs (`.env.local`, `node_modules`), written
/// like a `.gitignore`. Other tools read the same file.
pub const WORKTREE_INCLUDE: &str = ".worktreeinclude";

/// Brings the files named in `.worktreeinclude` into a fresh worktree. Only what git ignores
/// there comes along: anything else would look like the worker's own work. A file that can't be
/// brought is left out, as all of them were before.
fn bring_ignored_files(repo_dir: &Path, wt: &Path) {
    let Ok(top) = git_toplevel(repo_dir) else { return };
    if !top.join(WORKTREE_INCLUDE).is_file() {
        return;
    }
    let exclude = format!("--exclude-from={WORKTREE_INCLUDE}");
    let Ok(listed) = git_checked(&top, &["ls-files", "--others", "--ignored", "--directory", "-z", &exclude]) else {
        return;
    };
    // Asked in the worktree, whose `.gitignore` can differ from an edited one here.
    let Ok(mut child) = git_cmd()
        .args(["check-ignore", "-z", "--stdin"])
        .current_dir(wt)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return;
    };
    let stdin = child.stdin.take();
    let feeder = std::thread::spawn(move || {
        if let Some(mut pipe) = stdin {
            let _ = pipe.write_all(&listed.stdout);
        }
    });
    let ignored = child.wait_with_output();
    let _ = feeder.join();
    let Ok(ignored) = ignored else { return };
    for rel in String::from_utf8_lossy(&ignored.stdout).split('\0') {
        let rel = rel.trim_end_matches('/');
        if validate_rel_path(rel).is_ok() {
            bring(&top.join(rel), &wt.join(rel), false);
        }
    }
}

/// Copies a file or folder. Packages are linked instead of copied: thousands of files appear in
/// seconds and take no space, and package managers replace files rather than write into them.
/// Links to other folders are left out, so nothing in a worktree leads back to the project.
fn bring(from: &Path, to: &Path, link: bool) {
    let Ok(meta) = std::fs::symlink_metadata(from) else { return };
    if meta.is_file() {
        if let Some(parent) = to.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if to.exists() || (link && std::fs::hard_link(from, to).is_ok()) {
            return;
        }
        let _ = std::fs::copy(from, to);
    } else if meta.is_dir() {
        let name = from.file_name().unwrap_or_default().to_string_lossy();
        // `.cache`, `.prisma`, `.bin` and the like are written into while working.
        let link = (link || name == "node_modules") && (name == "node_modules" || !name.starts_with('.'));
        let Ok(entries) = std::fs::read_dir(from) else { return };
        let _ = std::fs::create_dir_all(to);
        let names: Vec<_> = entries.flatten().map(|e| e.file_name()).filter(|n| n != ".cache").collect();
        if name == "node_modules" {
            std::thread::scope(|s| {
                for part in names.chunks(names.len().div_ceil(8).max(1)) {
                    s.spawn(move || part.iter().for_each(|n| bring(&from.join(n), &to.join(n), link)));
                }
            });
        } else {
            names.iter().for_each(|n| bring(&from.join(n), &to.join(n), link));
        }
    }
}

/// Writes a first `.worktreeinclude` with what this project ignores and apps usually need.
/// Returns the file, and whether it was there already.
pub fn write_worktree_include(repo_dir: &Path) -> Result<(PathBuf, bool)> {
    let top = git_toplevel(repo_dir)?;
    let file = top.join(WORKTREE_INCLUDE);
    if file.exists() {
        return Ok((file, true));
    }
    let text = "# Ignored files that workers get in their own copy of this project (a worktree).\n\
        # Written like a .gitignore. Remove what they shouldn't have.\n\
        # Files with keys: a worker can then use whatever those keys open.\n\
        .env\n.env.local\n.env.development.local\n\
        # Linked, not copied, so they take no extra space.\n\
        node_modules\n";
    std::fs::write(&file, text).with_context(|| format!("Could not write {}", file.display()))?;
    Ok((file, false))
}

/// Removes an isolated worker worktree. Refuses anything that is not a `mu-wt-*` folder so a bad path
/// can never reach `remove_dir_all`.
pub fn prune_worker_worktree(repo_dir: &Path, wt_path: &Path) {
    let is_mu_worktree = wt_path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("mu-wt-"));
    if !is_mu_worktree {
        return;
    }
    let _ = git_cmd()
        .args(["worktree", "remove", "--force"])
        .arg(wt_path)
        .current_dir(repo_dir)
        .output();
    let _ = std::fs::remove_dir_all(wt_path);
}

/// The commit a work tree is on.
pub fn head_commit(dir: &Path) -> Option<String> {
    head_sha(dir)
}

/// Everything in a worker's folder as one commit, saved or not, without touching the folder.
pub fn worker_state(wt: &Path) -> Result<String> {
    let clean = git_line(wt, &["status", "--porcelain", "--untracked-files=all"])?.is_empty();
    match head_sha(wt) {
        Some(head) if clean => Ok(head),
        _ => snapshot_worktree(wt),
    }
}

/// Brings the work of earlier tasks (name, commit) into a fresh worker folder. A conflict is an
/// error that names the task and the files, and nothing of that merge stays.
pub fn merge_into_worktree(wt: &Path, work: &[(String, String)]) -> Result<()> {
    for (task, commit) in work {
        let out = git_cmd()
            .args(["-c", "commit.gpgsign=false", "merge", "--ff", "--no-edit", "--no-verify", commit])
            .env("GIT_AUTHOR_NAME", SNAPSHOT_AUTHOR)
            .env("GIT_AUTHOR_EMAIL", "mu@localhost")
            .env("GIT_COMMITTER_NAME", SNAPSHOT_AUTHOR)
            .env("GIT_COMMITTER_EMAIL", "mu@localhost")
            .current_dir(wt)
            .output()
            .context("Failed to run git merge")?;
        if out.status.success() {
            continue;
        }
        let files = git_line(wt, &["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
        let _ = git_checked(wt, &["merge", "--abort"]);
        if files.is_empty() {
            anyhow::bail!("the changes of `{task}` could not be merged: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        let files: Vec<String> = files.lines().map(str::to_string).collect();
        anyhow::bail!("the changes of `{task}` conflict with the project or another task's changes in: {}", cap_list(&files));
    }
    Ok(())
}

/// What a worker changed since `base`, commits and unsaved edits together: the diff and the files.
pub fn worker_changes_since(wt: &Path, base: &str) -> Result<(String, Vec<String>)> {
    let now = worker_state(wt)?;
    let diff = git_checked(wt, &["diff", "--no-color", "--no-ext-diff", base, &now])?;
    let files = git_checked(wt, &["diff", "--name-only", "--no-renames", "-z", base, &now])?;
    Ok((
        String::from_utf8_lossy(&diff.stdout).to_string(),
        String::from_utf8_lossy(&files.stdout).split('\0').filter(|f| !f.is_empty()).map(str::to_string).collect(),
    ))
}

/// Folders git ignores as a whole, relative to `wt` (`target`, `node_modules`).
pub fn ignored_folders(wt: &Path) -> Vec<String> {
    let Ok(out) = git_checked(wt, &["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"]) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter_map(|f| f.strip_suffix('/'))
        .filter(|f| validate_rel_path(f).is_ok())
        .map(str::to_string)
        .collect()
}

/// True when a work tree has no changes, no new files and no commits outside every branch.
pub fn nothing_unsaved(dir: &Path) -> bool {
    git_line(dir, &["status", "--porcelain", "--untracked-files=all"]).is_ok_and(|s| s.is_empty())
        && git_line(dir, &["rev-list", "--count", "HEAD", "--not", "--branches", "--remotes", "--tags"]).is_ok_and(|n| n == "0")
}

/// The project folder a linked work tree belongs to.
pub fn main_folder(worktree: &Path) -> Option<PathBuf> {
    let common = git_line(worktree, &["rev-parse", "--path-format=absolute", "--git-common-dir"]).ok()?;
    PathBuf::from(common).parent().map(Path::to_path_buf)
}

/// Takes work trees whose folder is gone off the project's list.
pub fn forget_missing_worktrees(repo_dir: &Path) {
    let _ = git_checked(repo_dir, &["worktree", "prune"]);
}

// ---------------------------------------------------------------------------------------------
// Small checked-git helpers
// ---------------------------------------------------------------------------------------------

/// Runs git in `dir` and returns the raw output, failing (with stderr) on a non-zero exit status.
fn git_checked(dir: &Path, args: &[&str]) -> Result<std::process::Output> {
    let out = git_cmd()
        .args(args)
        .current_dir(dir)
        .output()
        .with_context(|| format!("Failed to run git {}", args.first().copied().unwrap_or("")))?;
    if !out.status.success() {
        anyhow::bail!(
            "git {} failed: {}",
            args.first().copied().unwrap_or(""),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out)
}

/// Runs git and returns stdout as text with trailing line breaks removed.
fn git_line(dir: &Path, args: &[&str]) -> Result<String> {
    let out = git_checked(dir, args)?;
    Ok(String::from_utf8_lossy(&out.stdout)
        .trim_end_matches(['\r', '\n'])
        .to_string())
}

fn git_toplevel(dir: &Path) -> Result<PathBuf> {
    let top = git_line(dir, &["rev-parse", "--show-toplevel"])?;
    if top.is_empty() {
        anyhow::bail!("Not inside a git work tree");
    }
    Ok(PathBuf::from(top))
}

/// Full sha of HEAD, or `None` when HEAD is unborn / unreadable.
fn head_sha(dir: &Path) -> Option<String> {
    let out = git_cmd()
        .args(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
        .current_dir(dir)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Work-tree root, git dir and HEAD commit of the repository containing `dir`, from ONE git spawn:
/// `git rev-parse --show-toplevel --absolute-git-dir --verify --quiet HEAD^{commit}`.
///
/// Observed behaviour (git 2.54, Windows; pinned by tests): stdout is one value per line in argument
/// order. Normal repo, subdirectory (any characters) and linked worktree: 3 lines, exit 0. Unborn or
/// unresolvable HEAD: the first 2 lines only, exit 1 (`--quiet` keeps stderr empty). Not a work tree
/// (non-repo, or inside `.git`): no stdout, exit 128. So fewer than two lines means "not a work tree"
/// (`Ok(None)`), and the sha is only taken from a third line on a successful exit. `Err` = git could not
/// be launched.
/// Repository worktree root, absolute `.git` directory, and `HEAD^{commit}` (if born), resolved
/// from a single read-only `git rev-parse`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoRoots {
    pub top: PathBuf,
    pub git_dir: PathBuf,
    pub head: Option<String>,
}

/// Resolves [`RepoRoots`] for `dir` in a single read-only `git rev-parse` spawn.
/// Returns `Ok(None)` when `dir` is not inside a git work tree.
pub fn inspect_repo_roots(dir: &Path) -> Result<Option<RepoRoots>> {
    git_roots(dir).map(|opt| opt.map(|(top, git_dir, head)| RepoRoots { top, git_dir, head }))
}

fn git_roots(dir: &Path) -> Result<Option<(PathBuf, PathBuf, Option<String>)>> {
    let out = git_cmd_ro()
        .args([
            "rev-parse",
            "--show-toplevel",
            "--absolute-git-dir",
            "--verify",
            "--quiet",
            "HEAD^{commit}",
        ])
        .current_dir(dir)
        .output()
        .context("Failed to run git rev-parse")?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines();
    let (Some(top), Some(git_dir)) = (lines.next(), lines.next()) else {
        return Ok(None);
    };
    if top.is_empty() || git_dir.is_empty() {
        return Ok(None);
    }
    let head = if out.status.success() {
        lines.next().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
    } else {
        None
    };
    Ok(Some((PathBuf::from(top), PathBuf::from(git_dir), head)))
}

/// Runs git with `input` piped to stdin (used for `update-ref --stdin`).
fn git_with_stdin(dir: &Path, args: &[&str], input: &[u8]) -> Result<()> {
    git_with_stdin_index(dir, args, input, None)
}

/// Like [`git_with_stdin`], optionally pointing git at a private index via `GIT_INDEX_FILE`.
fn git_with_stdin_index(dir: &Path, args: &[&str], input: &[u8], index: Option<&Path>) -> Result<()> {
    use std::io::Write;
    let mut cmd = git_cmd();
    if let Some(idx) = index {
        cmd.env("GIT_INDEX_FILE", idx);
    }
    let mut child = cmd
        .args(args)
        .current_dir(dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .context("Failed to launch git")?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input)?;
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        anyhow::bail!(
            "git {} failed: {}",
            args.first().copied().unwrap_or(""),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

/// Rejects empty, absolute or parent-escaping relative paths. Returns the cleaned component list.
fn validate_rel_path(rel: &str) -> Result<()> {
    use std::path::Component;
    if rel.trim().is_empty() || rel.contains('\0') {
        anyhow::bail!("Invalid path");
    }
    let p = Path::new(rel);
    if p.is_absolute() || rel.starts_with('/') || rel.starts_with('\\') {
        anyhow::bail!("Refusing absolute path: {rel}");
    }
    for c in p.components() {
        match c {
            Component::Normal(_) | Component::CurDir => {}
            _ => anyhow::bail!("Refusing path outside the repository: {rel}"),
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Snapshots (checkpoints, pre-revert, pre-apply)
// ---------------------------------------------------------------------------------------------

const SNAPSHOT_MESSAGE: &str = "mu checkpoint";
const SNAPSHOT_AUTHOR: &str = "mu";

/// Builds a commit holding the full working tree (tracked + untracked, honouring .gitignore) using a
/// private temporary index, so the real `.git/index`, HEAD, the stash stack and the branches are never
/// touched. Returns the new commit sha. The caller is responsible for pinning it with a ref.
fn snapshot_worktree(dir: &Path) -> Result<String> {
    let Some((top, git_dir, head)) = git_roots(dir)? else {
        anyhow::bail!("Not inside a git work tree");
    };
    snapshot_worktree_in(&top, &git_dir, head.as_deref())
}

fn cleanup_temp_index(tmp_index: &Path) {
    let _ = std::fs::remove_file(tmp_index);
    let mut lock = tmp_index.as_os_str().to_os_string();
    lock.push(".lock");
    let _ = std::fs::remove_file(PathBuf::from(lock));
}

/// [`snapshot_worktree`] for a caller that already knows the repository roots and HEAD (see [`git_roots`]).
fn snapshot_worktree_in(top: &Path, git_dir: &Path, head: Option<&str>) -> Result<String> {
    let tmp_index = git_dir.join(format!("mu-snap-{}.index", uuid::Uuid::new_v4()));
    let result = snapshot_with_index(top, git_dir, head, &tmp_index);
    cleanup_temp_index(&tmp_index);
    result
}

/// Fast structural scan of a Git v2/v3 index file checking whether ANY entry has `assume-unchanged`
/// (`CE_VALID`, bit 0x8000 in `flags`) or `skip-worktree` (`CE_SKIP_WORKTREE`, bit 0x4000 in v3
/// `ext_flags`). Returns `false` ONLY when every entry and extension section validates cleanly and
/// no flagged entries exist; returns `true` on any uncertainty (v4, unborn HEAD, mandatory
/// lowercase extensions such as split-index `link` or sparse-directory `sdir`, parse anomaly, or
/// any flagged entry) so the caller falls back to `clear_worktree_flags` (`git ls-files -v -z`).
fn index_needs_flag_clear(bytes: &[u8], head: Option<&str>) -> bool {
    let hash_len: usize = match head.map(str::len) {
        Some(40) => 20,
        Some(64) => 32,
        _ => return true,
    };
    if bytes.len() < 12 + hash_len || &bytes[..4] != b"DIRC" {
        return true;
    }
    let version = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let num_entries = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    if !matches!(version, 2 | 3) {
        return true;
    }
    let end_limit = bytes.len() - hash_len;
    let fixed = 40 + hash_len + 2;
    let mut pos = 12usize;

    for _ in 0..num_entries {
        if pos.checked_add(fixed).is_none_or(|e| e > end_limit) {
            return true;
        }
        let flags_off = pos + 40 + hash_len;
        let flags = u16::from_be_bytes([bytes[flags_off], bytes[flags_off + 1]]);
        // Bit 15 (0x8000): CE_VALID / assume-unchanged.
        if (flags & 0x8000) != 0 {
            return true;
        }
        let mut entry_head = fixed;
        // Bit 14 (0x4000): CE_EXTENDED (only valid in v3+; carries 2-byte extended flags).
        if (flags & 0x4000) != 0 {
            if version < 3 {
                return true;
            }
            if pos.checked_add(fixed + 2).is_none_or(|e| e > end_limit) {
                return true;
            }
            let ext_flags = u16::from_be_bytes([bytes[pos + fixed], bytes[pos + fixed + 1]]);
            // Bit 14 (0x4000) of extended flags: CE_SKIP_WORKTREE.
            if (ext_flags & 0x4000) != 0 {
                return true;
            }
            entry_head += 2;
        }
        let name_len = (flags & 0x0FFF) as usize;
        let name_start = pos + entry_head;
        let nul_pos = if name_len < 0x0FFF {
            match name_start.checked_add(name_len) {
                Some(p) if p < end_limit && bytes[p] == 0 => p,
                _ => return true,
            }
        } else {
            match bytes[name_start..end_limit].iter().position(|&b| b == 0) {
                Some(rel) => name_start + rel,
                None => return true,
            }
        };
        let raw_len = (nul_pos - pos) + 1;
        let padded_len = (raw_len + 7) & !7;
        let next_pos = match pos.checked_add(padded_len) {
            Some(n) if n <= end_limit => n,
            _ => return true,
        };
        if bytes[nul_pos..next_pos].iter().any(|&b| b != 0) {
            return true;
        }
        pos = next_pos;
    }

    while pos < end_limit {
        let Some(hdr_end) = pos.checked_add(8) else {
            return true;
        };
        if hdr_end > end_limit {
            return true;
        }
        let sig = &bytes[pos..pos + 4];
        // Per gitformat-index, extensions with a lowercase signature (mandatory, e.g. split-index
        // `link` and sparse-directory `sdir`) may reference external or collapsed entries with
        // flags; conservatively fall back unless all 4 signature bytes are ASCII uppercase.
        if !sig.iter().all(|b| b.is_ascii_uppercase()) {
            return true;
        }
        let ext_size = u32::from_be_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        pos = match hdr_end.checked_add(ext_size) {
            Some(n) if n <= end_limit => n,
            _ => return true,
        };
    }

    pos != end_limit
}

/// `git add -A` skips index entries flagged assume-unchanged or skip-worktree, so a snapshot built from a
/// copy of the real index would record the stale index blob instead of the file on disk. In the PRIVATE
/// index `idx` only, clears both flags for every flagged path that exists on disk. Flagged paths that are
/// absent (sparse checkout) keep their flags so they are not recorded as deletions.
/// `ls-files -v` tags: `S` = skip-worktree; lowercase (`h`, `s`, ...) = assume-unchanged.
fn clear_worktree_flags(top: &Path, idx: &Path) -> Result<()> {
    let out = git_cmd()
        .args(["ls-files", "-v", "-z"])
        .env("GIT_INDEX_FILE", idx)
        .current_dir(top)
        .output()
        .context("Failed to run git ls-files")?;
    if !out.status.success() {
        anyhow::bail!(
            "git ls-files failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let mut stdin: Vec<u8> = Vec::new();
    for entry in out.stdout.split(|b| *b == 0) {
        if entry.len() < 3 || entry[1] != b' ' {
            continue;
        }
        let tag = entry[0];
        if tag != b'S' && !tag.is_ascii_lowercase() {
            continue;
        }
        let path = &entry[2..];
        // A path that is not valid UTF-8 cannot be checked; clearing the flag is the data-safe choice.
        let on_disk = std::str::from_utf8(path)
            .map(|p| std::fs::symlink_metadata(top.join(p)).is_ok())
            .unwrap_or(true);
        if on_disk {
            stdin.extend_from_slice(path);
            stdin.push(0);
        }
    }
    if stdin.is_empty() {
        return Ok(());
    }
    // One flag per invocation: update-index only applies the first of these options to each path.
    for flag in ["--no-assume-unchanged", "--no-skip-worktree"] {
        git_with_stdin_index(top, &["update-index", flag, "-z", "--stdin"], &stdin, Some(idx))
            .context(
                "Could not include locally flagged (assume-unchanged / skip-worktree) files in the snapshot",
            )?;
    }
    Ok(())
}

/// Phase 1 of snapshotting: seeds private temp index `idx` from `.git/index` (or `HEAD`), clears
/// any assume-unchanged / skip-worktree flags when present, and runs `git add -A` into `idx`.
/// Once this returns `Ok(())`, every pre-turn working-tree blob is immutably stored in `.git/objects`
/// and referenced by `idx`, so later working-tree edits cannot affect Phase 2.
fn stage_snapshot_with_index(
    top: &Path,
    git_dir: &Path,
    head: Option<&str>,
    idx: &Path,
) -> Result<()> {
    let real_index = git_dir.join("index");
    // Seeding from the real index keeps git's stat cache, so `add -A` only re-hashes changed files.
    // Read once so we can both seed `idx` and inspect entry flags in memory (avoiding a full
    // `git ls-files -v -z` subprocess when no assume-unchanged / skip-worktree flags are set).
    let seeded_bytes: Option<Vec<u8>> = if real_index.is_file() {
        match std::fs::read(&real_index) {
            Ok(bytes) => {
                if std::fs::write(idx, &bytes).is_ok() {
                    Some(bytes)
                } else {
                    cleanup_temp_index(idx);
                    None
                }
            }
            Err(_) => None,
        }
    } else {
        None
    };

    if seeded_bytes.is_none() && head.is_some() {
        let out = git_cmd()
            .args(["read-tree", "HEAD"])
            .env("GIT_INDEX_FILE", idx)
            .current_dir(top)
            .output()
            .context("Failed to run git read-tree")?;
        if !out.status.success() {
            anyhow::bail!(
                "git read-tree failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
    }

    if let Some(bytes) = seeded_bytes.as_deref() {
        if index_needs_flag_clear(bytes, head) {
            clear_worktree_flags(top, idx)?;
        }
    }

    let add = git_cmd()
        .args(["add", "-A", "--ignore-errors"])
        .env("GIT_INDEX_FILE", idx)
        .current_dir(top)
        .output()
        .context("Failed to run git add")?;
    if !add.status.success() {
        anyhow::bail!(
            "snapshot incomplete, a file could not be read: {}",
            String::from_utf8_lossy(&add.stderr).trim()
        );
    }
    Ok(())
}

/// Phase 2 of snapshotting: writes the tree object from private temp index `idx`, cleans up `idx`,
/// and creates the snapshot commit object. Never reads the working tree.
fn finish_snapshot_with_index(top: &Path, head: Option<&str>, idx: &Path) -> Result<String> {
    let tree_out = git_cmd()
        .arg("write-tree")
        .env("GIT_INDEX_FILE", idx)
        .current_dir(top)
        .output()
        .context("Failed to run git write-tree")?;
    cleanup_temp_index(idx);
    if !tree_out.status.success() {
        anyhow::bail!(
            "git write-tree failed: {}",
            String::from_utf8_lossy(&tree_out.stderr).trim()
        );
    }
    let tree = String::from_utf8_lossy(&tree_out.stdout).trim().to_string();
    if tree.is_empty() {
        anyhow::bail!("git write-tree returned no tree");
    }

    let mut commit = git_cmd();
    commit
        .args(["-c", "commit.gpgsign=false", "commit-tree", &tree])
        .env("GIT_AUTHOR_NAME", SNAPSHOT_AUTHOR)
        .env("GIT_AUTHOR_EMAIL", "mu@localhost")
        .env("GIT_COMMITTER_NAME", SNAPSHOT_AUTHOR)
        .env("GIT_COMMITTER_EMAIL", "mu@localhost")
        .current_dir(top);
    if let Some(h) = head {
        commit.args(["-p", h]);
    }
    commit.args(["-m", SNAPSHOT_MESSAGE]);
    let out = commit.output().context("Failed to run git commit-tree")?;
    if !out.status.success() {
        anyhow::bail!(
            "git commit-tree failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if sha.is_empty() {
        anyhow::bail!("git commit-tree returned no commit");
    }
    Ok(sha)
}

fn snapshot_with_index(top: &Path, git_dir: &Path, head: Option<&str>, idx: &Path) -> Result<String> {
    stage_snapshot_with_index(top, git_dir, head, idx)?;
    finish_snapshot_with_index(top, head, idx)
}

/// Keeps a snapshot reachable (otherwise `git gc` would eventually drop it): `refs/mu/<kind>/<sha>`.
fn pin_snapshot(dir: &Path, kind: &str, sha: &str) -> Result<String> {
    let name = format!("refs/mu/{kind}/{sha}");
    git_checked(dir, &["update-ref", &name, sha])?;
    Ok(name)
}

/// Best-effort retention: keep only the newest `keep` refs under `refs/mu/<kind>`.
fn prune_snapshot_refs(dir: &Path, kind: &str, keep: usize) {
    let prefix = format!("refs/mu/{kind}");
    let Ok(out) = git_checked(
        dir,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname)",
            &prefix,
        ],
    ) else {
        return;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut script = String::new();
    for name in text.lines().map(str::trim).filter(|l| !l.is_empty()).skip(keep) {
        script.push_str("delete ");
        script.push_str(name);
        script.push('\n');
    }
    if !script.is_empty() {
        let _ = git_with_stdin(dir, &["update-ref", "--stdin"], script.as_bytes());
    }
}

/// Repositories (by toplevel) with an automatic checkpoint currently being built in this process.
static SNAPSHOTS_IN_FLIGHT: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// RAII marker for [`SNAPSHOTS_IN_FLIGHT`]; released on drop (including panics / early returns).
struct SnapshotGuard(PathBuf);

impl SnapshotGuard {
    fn acquire(top: PathBuf) -> Result<Self> {
        let mut set = SNAPSHOTS_IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner());
        if set.contains(&top) {
            anyhow::bail!("previous snapshot of this repository is still running");
        }
        set.push(top.clone());
        Ok(Self(top))
    }
}

impl Drop for SnapshotGuard {
    fn drop(&mut self) {
        SNAPSHOTS_IN_FLIGHT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|p| p != &self.0);
    }
}

/// A pre-turn checkpoint whose working-tree contents are already safely captured in `.git/objects`
/// and a private temp index (`tmp_index`). Calling [`StagedCheckpoint::finalize`] runs `write-tree`,
/// `commit-tree`, `update-ref`, and background ref pruning without reading the working tree, so it
/// can overlap with agent startup after the pre-turn barrier.
pub struct StagedCheckpoint {
    top: PathBuf,
    head: Option<String>,
    tmp_index: PathBuf,
    _in_flight: SnapshotGuard,
}

impl Drop for StagedCheckpoint {
    fn drop(&mut self) {
        cleanup_temp_index(&self.tmp_index);
    }
}

impl StagedCheckpoint {
    /// Finishes the checkpoint (`write-tree` -> `commit-tree` -> `update-ref`) and pins it under
    /// `refs/mu/checkpoints/<sha>`. Safe to call concurrently while an agent edits the worktree.
    pub fn finalize(self) -> Result<String> {
        let sha = finish_snapshot_with_index(&self.top, self.head.as_deref(), &self.tmp_index)?;
        pin_snapshot(&self.top, "checkpoints", &sha)?;
        prune_snapshot_refs_in_background(&self.top);
        Ok(sha)
    }
}

/// Phase-1 checkpoint capture using pre-resolved [`RepoRoots`]. Acquires the per-repository
/// in-flight guard and stages the full working tree into a private temp index.
pub fn stage_checkpoint_in_roots(roots: RepoRoots) -> Result<StagedCheckpoint> {
    // The caller may time out and walk away while this blocking snapshot keeps running; refuse to stack
    // a second one on the same repository. (Restore / apply snapshots are user-initiated and rare, so
    // they deliberately skip this guard instead of waiting on it.)
    let in_flight = SnapshotGuard::acquire(roots.top.clone())?;
    let tmp_index = roots
        .git_dir
        .join(format!("mu-snap-{}.index", uuid::Uuid::new_v4()));
    if let Err(e) =
        stage_snapshot_with_index(&roots.top, &roots.git_dir, roots.head.as_deref(), &tmp_index)
    {
        cleanup_temp_index(&tmp_index);
        return Err(e);
    }
    Ok(StagedCheckpoint {
        top: roots.top,
        head: roots.head,
        tmp_index,
        _in_flight: in_flight,
    })
}

/// Captures the full working tree (including untracked files) as a pinned snapshot commit.
/// `Ok(None)` = `dir` is not a git work tree; `Ok(Some(sha))` = snapshot pinned at `refs/mu/checkpoints/<sha>`;
/// `Err` = a snapshot could not be built (no checkpoint is better than a partial one).
pub fn create_checkpoint(dir: &Path) -> Result<Option<String>> {
    // One `rev-parse` answers "is this a work tree?", its root, its git dir and HEAD (one git spawn
    // instead of four sequential ones). A git that cannot be launched counts as "not a work tree".
    let roots = match inspect_repo_roots(dir) {
        Ok(Some(roots)) => roots,
        _ => return Ok(None),
    };
    let staged = stage_checkpoint_in_roots(roots)?;
    staged.finalize().map(Some)
}

/// Retention pruning is best-effort bookkeeping that nothing waits on, so it runs off the critical
/// path (the agent must not wait for it). It still always runs; if no thread can be spawned it runs inline.
fn prune_snapshot_refs_in_background(dir: &Path) {
    fn prune_all(dir: &Path) {
        prune_snapshot_refs(dir, "checkpoints", 200);
        prune_snapshot_refs(dir, "pre-revert", 50);
    }
    let owned = dir.to_path_buf();
    let bg = owned.clone();
    if std::thread::Builder::new()
        .name("mu-prune-refs".into())
        .spawn(move || prune_all(&bg))
        .is_err()
    {
        prune_all(&owned);
    }
}

/// Outcome of [`restore_checkpoint`].
#[derive(Debug, Clone)]
pub struct RestoreReport {
    /// Full sha of the snapshot of the state that existed right before the revert (pinned under `refs/mu/pre-revert/`).
    pub pre_revert: String,
    /// HEAD differs from the checkpoint's parent: HEAD and the index were deliberately left untouched.
    pub head_moved: bool,
    /// Files created after the checkpoint that were removed.
    pub removed_files: usize,
    /// Checkpoint predates untracked-file capture (`git stash create` / HEAD hash): only tracked files were restored.
    pub legacy: bool,
}

/// Deletes files (relative to `dir`) that were added since the checkpoint. Only regular files and symlinks.
fn remove_added_files(dir: &Path, rels: &[String]) -> Result<usize> {
    let mut removed = 0usize;
    for rel in rels {
        validate_rel_path(rel)?;
        let full = dir.join(rel);
        match std::fs::symlink_metadata(&full) {
            Ok(meta) if meta.is_file() => {
                std::fs::remove_file(&full)
                    .with_context(|| format!("Could not remove {rel}"))?;
                removed += 1;
            }
            Ok(meta) if meta.file_type().is_symlink() => {
                if std::fs::remove_file(&full).is_err() {
                    std::fs::remove_dir(&full)
                        .with_context(|| format!("Could not remove symlink {rel}"))?;
                }
                removed += 1;
            }
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| format!("Could not inspect {rel}")),
        }
        // Tidy now-empty parent folders, never `dir` itself.
        let mut parent = full.parent().map(Path::to_path_buf);
        while let Some(p) = parent {
            if p == dir || !p.starts_with(dir) {
                break;
            }
            if std::fs::remove_dir(&p).is_err() {
                break;
            }
            parent = p.parent().map(Path::to_path_buf);
        }
    }
    Ok(removed)
}

/// Restores the working tree under `dir` to a checkpoint. The current state is snapshotted first
/// (`refs/mu/pre-revert/<sha>`) so a revert is itself undoable. HEAD and the index are never modified.
pub fn restore_checkpoint(dir: &Path, commit_ref: &str) -> Result<RestoreReport> {
    // Never let a hand-edited sessions.json inject git options. Stored refs are always full object ids
    // (SHA-1: 40, SHA-256: 64); an abbreviation could be shadowed by a branch or tag of the same name.
    if !matches!(commit_ref.len(), 40 | 64)
        || !commit_ref
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        anyhow::bail!("Invalid checkpoint reference");
    }

    // A bad `dir` / non-repo is a different failure from a garbage-collected checkpoint.
    git_toplevel(dir).context("Could not read the git repository to restore from")?;
    let found = git_cmd()
        .args(["cat-file", "-e", &format!("{commit_ref}^{{commit}}")])
        .current_dir(dir)
        .output()
        .context("Failed to run git cat-file")?;
    if !found.status.success() {
        anyhow::bail!("This checkpoint is no longer available in the repository");
    }
    let ckpt = commit_ref.to_string();

    let meta = git_line(dir, &["show", "-s", "--format=%an%n%s", &ckpt])?;
    let mut meta_lines = meta.lines();
    let author = meta_lines.next().unwrap_or("");
    let subject = meta_lines.next().unwrap_or("");
    let legacy = !(author == SNAPSHOT_AUTHOR && subject == SNAPSHOT_MESSAGE);

    // Nothing has changed yet: a failure here aborts the revert cleanly.
    let pre = snapshot_worktree(dir)
        .context("Could not save the current state before reverting; nothing was changed")?;
    pin_snapshot(dir, "pre-revert", &pre)
        .context("Could not pin the pre-revert snapshot; nothing was changed")?;

    let short = &pre[..pre.len().min(12)];
    let recover_hint = format!(
        "Your state before the revert is saved as {short}; recover with: git restore --source={pre} --worktree -- ."
    );

    let step = (|| -> Result<(usize, bool)> {
        let mut removed_files = 0usize;
        if !legacy {
            let out = git_checked(
                dir,
                &[
                    "diff-tree",
                    "-r",
                    "-z",
                    "--name-only",
                    "--diff-filter=A",
                    "--no-renames",
                    "--relative",
                    &ckpt,
                    &pre,
                ],
            )?;
            let added: Vec<String> = String::from_utf8_lossy(&out.stdout)
                .split('\0')
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            // Delete BEFORE restoring: avoids file/directory conflicts with restored paths.
            removed_files = remove_added_files(dir, &added)?;
        }

        // `git restore -- .` errors out ("pathspec did not match") when the checkpoint holds nothing under
        // `dir` (e.g. every file was created after the checkpoint): the deletion pass above already did
        // all the work, so skip the restore in that case.
        let has_files = !git_checked(dir, &["ls-tree", "-r", "--name-only", &ckpt, "--", "."])?
            .stdout
            .is_empty();
        if has_files {
            let restore = git_cmd()
                .args(["restore", "--source", &ckpt, "--overlay", "--worktree", "--", "."])
                .current_dir(dir)
                .output()
                .context("Failed to run git restore")?;
            if !restore.status.success() {
                let err = String::from_utf8_lossy(&restore.stderr);
                if err.contains("not a git command") {
                    anyhow::bail!("git >= 2.23 is required to restore checkpoints");
                }
                anyhow::bail!("git restore failed: {}", err.trim());
            }
        }

        let head_moved = if legacy {
            false
        } else {
            let head = head_sha(dir);
            let parent = git_cmd()
                .args(["rev-parse", "--verify", "--quiet", &format!("{ckpt}^")])
                .current_dir(dir)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
            head != parent
        };
        Ok((removed_files, head_moved))
    })();

    match step {
        Ok((removed_files, head_moved)) => Ok(RestoreReport {
            pre_revert: pre,
            head_moved,
            removed_files,
            legacy,
        }),
        Err(e) => Err(anyhow::anyhow!("{e:#}. {recover_hint}")),
    }
}

/// Stages all working-tree changes and creates a git commit.
pub fn commit_all(dir: &Path, message: &str) -> Result<String> {
    let add = git_cmd()
        .args(["add", "-A"])
        .current_dir(dir)
        .output()
        .context("Failed to execute git add")?;
    if !add.status.success() {
        anyhow::bail!("git add failed: {}", String::from_utf8_lossy(&add.stderr).trim());
    }
    let out = git_cmd()
        .args(["commit", "-m", message])
        .current_dir(dir)
        .output()
        .context("Failed to execute git commit")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let msg = if !err.trim().is_empty() { err.trim() } else { stdout.trim() };
        anyhow::bail!("{msg}");
    }
    let first = String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .unwrap_or("Committed")
        .to_string();
    Ok(first)
}

/// Pushes the active branch to origin (setting upstream if needed).
pub fn push_current_branch(dir: &Path) -> Result<String> {
    let out = git_cmd()
        .args(["push", "-u", "origin", "HEAD"])
        .current_dir(dir)
        .output()
        .context("Failed to execute git push")?;
    if !out.status.success() {
        anyhow::bail!("git push failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok("Pushed to origin".into())
}

/// Opens a GitHub pull request using the `gh` CLI.
pub fn create_pull_request(dir: &Path, title: &str) -> Result<String> {
    let mut cmd = Command::new("gh");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut args = vec!["pr".to_string(), "create".to_string(), "--fill".to_string()];
    if !title.trim().is_empty() {
        args.extend(["--title".to_string(), title.trim().to_string()]);
    }
    let out = cmd
        .args(&args)
        .current_dir(dir)
        .output()
        .context("GitHub CLI (`gh`) not found on PATH")?;
    if !out.status.success() {
        anyhow::bail!("gh pr create failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(if url.is_empty() { "Pull request created".into() } else { url })
}

/// Lists what would be lost if the worktree folder were deleted: dirty / untracked files (as paths) and,
/// as the pseudo-entry `(commits not on any branch)`, commits that exist only in the worktree's HEAD.
/// Any git failure is an `Err` (unknown state must be treated as "keep the worktree").
pub fn worktree_unmerged_work(_repo_dir: &Path, wt: &Path) -> Result<Vec<String>> {
    if !wt.is_dir() {
        anyhow::bail!("Worktree folder is not accessible");
    }
    let mut status_cmd = git_cmd_ro();
    status_cmd
        .args(["status", "--porcelain", "-z", "--untracked-files=all"])
        .current_dir(wt);
    let mut ahead_cmd = git_cmd_ro();
    ahead_cmd
        .args(["rev-list", "-n1", "HEAD", "--not", "--branches", "--remotes", "--tags"])
        .current_dir(wt);
    let (status_res, ahead_res) = std::thread::scope(|s| {
        let t_ahead = s.spawn(move || ahead_cmd.output());
        let status_res = status_cmd.output();
        (status_res, t_ahead.join().expect("rev-list thread panicked"))
    });
    let status = status_res.context("Failed to run git status")?;
    if !status.status.success() {
        anyhow::bail!(
            "git status failed: {}",
            String::from_utf8_lossy(&status.stderr).trim()
        );
    }
    let ahead = ahead_res.context("Failed to run git rev-list")?;
    if !ahead.status.success() {
        anyhow::bail!(
            "git rev-list failed: {}",
            String::from_utf8_lossy(&ahead.stderr).trim()
        );
    }
    let mut files: Vec<String> = Vec::new();
    let text = String::from_utf8_lossy(&status.stdout).to_string();
    let mut parts = text.split('\0').filter(|s| !s.is_empty());
    while let Some(entry) = parts.next() {
        if entry.len() < 4 {
            continue;
        }
        let xy = &entry.as_bytes()[..2];
        files.push(entry[3..].to_string());
        // Renames / copies are followed by the original path as a separate NUL-terminated field.
        if matches!(xy[0], b'R' | b'C') || matches!(xy[1], b'R' | b'C') {
            let _ = parts.next();
        }
    }
    if !String::from_utf8_lossy(&ahead.stdout).trim().is_empty() {
        files.push("(commits not on any branch)".to_string());
    }
    Ok(files)
}

struct TempFileGuard(PathBuf);
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Applies tracked diff + untracked files from an isolated worker git worktree back into `repo_dir`.
/// Refuses (writing nothing) if an untracked file would overwrite a different file in the main workspace.
/// A snapshot of the main workspace is pinned at `refs/mu/pre-apply/<sha>` before anything is written,
/// and the main index is left untouched unless a 3-way merge fallback was required.
pub fn apply_worktree_to_main(repo_dir: &Path, worktree_path: &Path) -> Result<String> {
    if !worktree_path.is_dir() {
        anyhow::bail!("Worktree folder no longer exists");
    }
    let main_top = git_toplevel(repo_dir)?;
    let wt_top = git_toplevel(worktree_path)?;

    // 1. Untracked files in the worktree, and conflicts with the main workspace (checked BEFORE writing anything).
    let untracked_out = git_checked(
        &wt_top,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    )?;
    let mut to_copy: Vec<String> = Vec::new();
    let mut identical = 0usize;
    let mut conflicts: Vec<String> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    for rel in String::from_utf8_lossy(&untracked_out.stdout)
        .split('\0')
        .filter(|s| !s.is_empty())
    {
        validate_rel_path(rel)?;
        let src = wt_top.join(rel);
        let Ok(src_meta) = std::fs::symlink_metadata(&src) else {
            skipped.push(rel.to_string());
            continue;
        };
        if !src_meta.is_file() {
            // Symlinks, nested repositories (listed as `dir/`) and anything unusual are not copied.
            skipped.push(rel.to_string());
            continue;
        }
        let dst = main_top.join(rel);
        match std::fs::symlink_metadata(&dst) {
            Ok(dst_meta) => {
                let same = dst_meta.is_file()
                    && matches!((std::fs::read(&src), std::fs::read(&dst)), (Ok(a), Ok(b)) if a == b);
                if same {
                    identical += 1;
                } else {
                    conflicts.push(rel.to_string());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => to_copy.push(rel.to_string()),
            Err(_) => conflicts.push(rel.to_string()),
        }
    }
    if !conflicts.is_empty() {
        anyhow::bail!(
            "Apply refused, nothing was written. These files already exist in the main workspace with different content: {}",
            conflicts.join(", ")
        );
    }

    // 2. Tracked changes, relative to the point the worktree forked from (captures commits made inside it).
    let main_head = head_sha(&main_top);
    let base = main_head
        .as_deref()
        .and_then(|mh| git_line(&wt_top, &["merge-base", "HEAD", mh]).ok())
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| "HEAD".to_string());
    let patch = git_checked(&wt_top, &["diff", &base, "--binary", "--no-color"])?.stdout;

    if patch.is_empty() && to_copy.is_empty() {
        let mut msg = "No changes found in worktree".to_string();
        if !skipped.is_empty() {
            msg.push_str(&skipped_note(&skipped));
        }
        return Ok(msg);
    }

    // Files the patch will create (a plain `git apply` writes them without touching the index).
    let created_by_patch: Vec<String> = if patch.is_empty() {
        Vec::new()
    } else {
        String::from_utf8_lossy(
            &git_checked(
                &wt_top,
                &["diff", &base, "--name-only", "-z", "--diff-filter=A", "--no-renames"],
            )?
            .stdout,
        )
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
    };

    // 3. Pre-apply snapshot of the main workspace (nothing has been changed yet; failure aborts).
    let pre = snapshot_worktree(&main_top)
        .context("Could not save the main workspace before applying; nothing was changed")?;
    pin_snapshot(&main_top, "pre-apply", &pre)
        .context("Could not pin the pre-apply snapshot; nothing was changed")?;
    let pre_short = pre[..pre.len().min(12)].to_string();
    // New files that exist (or may exist) after this apply; `git restore` never removes them.
    let mut new_files: Vec<String> = created_by_patch.clone();
    new_files.extend(to_copy.iter().cloned());
    let undo_hint = |used_3way: bool, maybe_partial: bool| -> String {
        let mut s = format!(
            "previous state saved as {pre_short}. To undo, run from the repository root: git restore --source={pre} --worktree -- ."
        );
        if !new_files.is_empty() {
            s.push_str(&format!(
                " That does NOT delete files this apply {} ({}); delete them by hand: {}",
                if maybe_partial { "may have created" } else { "created" },
                new_files.len(),
                cap_list(&new_files)
            ));
            s.push('.');
        }
        if used_3way {
            s.push_str(
                " The 3-way merge path may have staged changes or left conflict markers, so the index may be modified (the snapshot does not include the index); check `git status` and `git diff --cached`.",
            );
        }
        s
    };

    // 4. Apply the tracked patch: plain apply first (index untouched), 3-way only if that cannot apply cleanly.
    let mut patched_files = 0usize;
    let mut used_3way = false;
    if !patch.is_empty() {
        patched_files = String::from_utf8_lossy(&patch)
            .lines()
            .filter(|l| l.starts_with("diff --git "))
            .count();
        let patch_path = std::env::temp_dir().join(format!("mu-apply-{}.patch", uuid::Uuid::new_v4()));
        std::fs::write(&patch_path, &patch).context("Could not write temporary patch file")?;
        let _guard = TempFileGuard(patch_path.clone());
        let patch_arg = patch_path.to_string_lossy().to_string();

        let check = git_cmd()
            .args(["apply", "--check", "--whitespace=nowarn", &patch_arg])
            .current_dir(&main_top)
            .output()
            .context("Failed to run git apply --check")?;
        let mut apply_args = vec!["apply", "--whitespace=nowarn"];
        if !check.status.success() {
            apply_args.push("--3way");
            used_3way = true;
        }
        apply_args.push(&patch_arg);
        let res = git_cmd()
            .args(&apply_args)
            .current_dir(&main_top)
            .output()
            .context("Failed to run git apply")?;
        if !res.status.success() {
            anyhow::bail!(
                "git apply failed: {}. Untracked files were not copied; {}{}",
                String::from_utf8_lossy(&res.stderr).trim(),
                undo_hint(used_3way, true),
                skipped_note(&skipped)
            );
        }
    }

    // 5. Copy untracked files, propagating errors and naming what was and wasn't copied.
    let mut copied: Vec<String> = Vec::new();
    for (i, rel) in to_copy.iter().enumerate() {
        let src = wt_top.join(rel);
        let dst = main_top.join(rel);
        let step = (|| -> std::io::Result<()> {
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&src, &dst).map(|_| ())
        })();
        if let Err(e) = step {
            anyhow::bail!(
                "Copying {rel} failed: {e}. Copied {} file(s): [{}]. Not copied: [{}]. Tracked changes were already applied; {}{}",
                copied.len(),
                cap_list(&copied),
                cap_list(&to_copy[i..]),
                undo_hint(used_3way, true),
                skipped_note(&skipped)
            );
        }
        copied.push(rel.clone());
    }

    let mut msg = format!(
        "Applied worktree edits to main workspace ({patched_files} tracked file(s) patched, {} new file(s) copied",
        copied.len()
    );
    if identical > 0 {
        msg.push_str(&format!(", {identical} identical file(s) skipped"));
    }
    msg.push(')');
    if !copied.is_empty() {
        msg.push_str(&format!("; copied: {}", cap_list(&copied)));
    }
    if used_3way {
        msg.push_str("; merged with 3-way (changes may be staged and conflict markers may remain)");
    }
    msg.push_str(&format!("; {}", undo_hint(used_3way, false)));
    msg.push_str(&skipped_note(&skipped));
    Ok(msg)
}

/// Joins at most 20 items, then `+N more`.
fn cap_list(items: &[String]) -> String {
    const CAP: usize = 20;
    let mut s = items.iter().take(CAP).cloned().collect::<Vec<_>>().join(", ");
    if items.len() > CAP {
        s.push_str(&format!(", +{} more", items.len() - CAP));
    }
    s
}

/// Message tail naming worktree-only paths that were not copied (empty when there are none).
fn skipped_note(skipped: &[String]) -> String {
    if skipped.is_empty() {
        return String::new();
    }
    format!(
        " NOT copied ({}): {} (symlinks, nested repositories or unreadable files); they exist only in the worktree, so copy them by hand before it is pruned.",
        skipped.len(),
        cap_list(skipped)
    )
}

/// Stages a single repo-root-relative file using literal pathspecs from the repo top-level.
pub fn stage_file(dir: &Path, rel_path: &str) -> Result<String> {
    validate_rel_action_path(rel_path)?;
    let repo_root = resolve_repo_root(dir)?;
    let entries = query_porcelain_status(&repo_root, &[rel_path])?;
    if entries
        .iter()
        .any(|e| e.path == rel_path && is_porcelain_unmerged(e))
    {
        anyhow::bail!("Cannot stage unmerged conflict; resolve conflicts first");
    }
    let out = git_literal_cmd()
        .current_dir(&repo_root)
        .args(["add", "--", rel_path])
        .output()
        .context("Failed to run git add")?;
    if !out.status.success() {
        anyhow::bail!(
            "git add failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(format!("Staged {rel_path}"))
}

/// Lists all modified, staged, and untracked relative file paths inside an already-resolved
/// `repo_root` without spawning an extra `git rev-parse --show-toplevel`.
pub fn list_porcelain_changes_in_root(repo_root: &Path) -> Vec<String> {
    query_porcelain_status(repo_root, &[])
        .map(|entries| entries.into_iter().map(|e| e.path).collect())
        .unwrap_or_default()
}

/// Lists all modified, staged, and untracked relative file paths in a git repo via `git status --porcelain=v1 -z`.
pub fn list_porcelain_changes(dir: &Path) -> Vec<String> {
    let Ok(repo_root) = resolve_repo_root(dir) else {
        return Vec::new();
    };
    list_porcelain_changes_in_root(&repo_root)
}

/// Result of a successful discard, including the backup file path when a regular file
/// existed at the discarded path before git modified or removed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscardResult {
    pub message: String,
    pub backup_blob_id: Option<String>,
}

/// If the index has a staged version of `action_path` that differs from both `HEAD` and the current
/// worktree bytes, pin that staged blob under `refs/mu/discarded/<sha>` so `git checkout HEAD`
/// cannot silently destroy staged edits.
fn backup_staged_if_differs(repo_root: &Path, action_path: &str) -> Result<Option<String>> {
    let staged = git_literal_cmd()
        .args(["ls-files", "-s", "-z", "--", action_path])
        .current_dir(repo_root)
        .output()
        .context("Failed to run git ls-files -s")?;
    if !staged.status.success() {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&staged.stdout);
    let staged_sha = text.split('\0').find_map(|e| {
        let (meta, _) = e.split_once('\t')?;
        let mut f = meta.split_whitespace();
        let (_mode, sha, stage) = (f.next()?, f.next()?, f.next()?);
        (stage == "0").then(|| sha.to_string())
    });
    let Some(sha) = staged_sha else {
        return Ok(None);
    };
    let head_blob = git_cmd_ro()
        .args(["rev-parse", "--verify", "--quiet", &format!("HEAD:{action_path}")])
        .current_dir(repo_root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    if head_blob.as_deref() == Some(sha.as_str()) {
        return Ok(None);
    }
    // Check if the staged blob is already identical to the worktree file we backed up.
    let full = repo_root.join(action_path);
    if std::fs::symlink_metadata(&full).is_ok_and(|m| m.is_file()) {
        let full_arg = full.to_string_lossy().to_string();
        if let Ok(wt_sha) = git_line(repo_root, &["hash-object", "--no-filters", "--", &full_arg]) {
            if wt_sha == sha {
                return Ok(None);
            }
        }
    }
    pin_snapshot(repo_root, "discarded", &sha)
        .context("Could not pin the staged version of the file; nothing was discarded")?;
    Ok(Some(sha))
}

fn backup_worktree_file(repo_root: &Path, action_path: &str) -> Result<Option<String>> {
    let full = repo_root.join(action_path);
    let is_regular = match std::fs::symlink_metadata(&full) {
        Ok(meta) => meta.is_file(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        Err(err) => {
            return Err(err)
                .with_context(|| format!("Cannot inspect {action_path} before discard"));
        }
    };
    if !is_regular {
        return Ok(None);
    }
    // A plain byte copy inside the git dir: `git hash-object` would apply EOL/LFS filters,
    // and restoring a blob needs a shell redirect that mangles bytes in PowerShell.
    let out = git_literal_cmd()
        .current_dir(repo_root)
        .args(["rev-parse", "--absolute-git-dir"])
        .output()
        .with_context(|| format!("Refusing discard; backup failed for {action_path}"))?;
    let git_dir = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || git_dir.is_empty() {
        anyhow::bail!("Refusing discard; backup failed for {action_path}: cannot find git dir");
    }
    let dir = PathBuf::from(git_dir).join("mu-discard-backups");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let safe: String = action_path
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
        .collect();
    // Keep the tail: a long path would exceed the 255-char file name limit.
    let dest = dir.join(format!("{stamp}-{}", &safe[safe.len().saturating_sub(100)..]));
    std::fs::create_dir_all(&dir)
        .and_then(|_| std::fs::copy(&full, &dest))
        .with_context(|| format!("Refusing discard; backup failed for {action_path}"))?;
    Ok(Some(dest.to_string_lossy().into_owned()))
}

fn format_discard_message(
    action_path: &str,
    fallback: String,
    backup_blob_id: Option<&str>,
) -> String {
    match backup_blob_id {
        Some(backup) => format!("Discarded {action_path}. Backup: {backup}"),
        None => fallback,
    }
}

/// Discards working tree/index edits for a single repo-root-relative file, checking live git status first.
/// Never removes a file from disk unless a succeeding git status query positively confirms it is untracked
/// (or it is an explicitly verified staged addition / rename destination not present in HEAD).
#[allow(dead_code)]
pub fn discard_file_changes(dir: &Path, rel_path: &str) -> Result<DiscardResult> {
    discard_file_changes_with_status(dir, rel_path, None)
}

/// Status-aware discard that resolves the repo top-level, uses literal pathspecs, verifies live
/// porcelain status via `-z`, backs up any existing regular file (and any differing staged blob)
/// before mutating, and handles Modified, Deleted, Added, Renamed (both paths), and Untracked explicitly.
pub fn discard_file_changes_with_status(
    dir: &Path,
    action_path: &str,
    expected_status: Option<&GitFileStatus>,
) -> Result<DiscardResult> {
    validate_rel_action_path(action_path)?;
    if let Some(status) = expected_status {
        if let Some(reason) = status.discard_disabled_reason() {
            anyhow::bail!("{reason}");
        }
        if let GitFileStatus::Renamed { old_path } = status {
            validate_rel_action_path(old_path)?;
        }
    }

    let repo_root = resolve_repo_root(dir)?;

    // Always query live porcelain status first; on any git error (e.g. corrupt/locked index),
    // leave the working tree untouched and return the error.
    let entries = match expected_status {
        Some(GitFileStatus::Renamed { old_path }) => {
            query_porcelain_status(&repo_root, &[old_path.as_str(), action_path])?
        }
        None => query_porcelain_status(&repo_root, &[])?,
        Some(_) => query_porcelain_status(&repo_root, &[action_path])?,
    };

    let matching: Vec<&PorcelainEntry> =
        entries.iter().filter(|e| e.path == action_path).collect();
    if matching.is_empty() {
        anyhow::bail!("No pending git changes for {action_path}");
    }
    if matching.len() > 1 {
        if matching
            .iter()
            .any(|e| e.index_status == '?' && e.worktree_status == '?')
        {
            anyhow::bail!("A file already exists at {action_path}; discard would overwrite it");
        }
        anyhow::bail!(
            "Multiple git status entries for {action_path}; refresh before discarding"
        );
    }
    let entry = matching[0];

    if is_porcelain_unmerged(entry) {
        anyhow::bail!("Cannot safely discard unmerged file {action_path}");
    }

    match (entry.index_status, entry.worktree_status) {
        ('?', '?') => {
            if expected_status.is_some_and(|s| *s != GitFileStatus::Untracked) {
                anyhow::bail!("File status changed to untracked; refresh before discarding");
            }
            let full = repo_root.join(action_path);
            let meta = std::fs::symlink_metadata(&full)
                .with_context(|| format!("Cannot inspect untracked path {action_path}"))?;
            if meta.is_dir() {
                anyhow::bail!("Refusing to remove untracked directory {action_path}");
            }
            let backup_blob_id = backup_worktree_file(&repo_root, action_path)?;
            std::fs::remove_file(&full)
                .with_context(|| format!("Failed to remove untracked file {action_path}"))?;
            let message = format_discard_message(
                action_path,
                format!("Removed untracked file {action_path}"),
                backup_blob_id.as_deref(),
            );
            Ok(DiscardResult {
                message,
                backup_blob_id,
            })
        }
        ('R', y) => {
            let Some(orig_path) = entry.orig_path.as_deref() else {
                anyhow::bail!("Cannot discard rename without original path");
            };
            validate_rel_action_path(orig_path)?;
            if let Some(exp) = expected_status {
                match exp {
                    GitFileStatus::Renamed { old_path } if old_path == orig_path => {}
                    GitFileStatus::Renamed { .. } => {
                        anyhow::bail!("Rename source changed; refresh before discarding");
                    }
                    _ => {
                        anyhow::bail!("File status changed; refresh before discarding");
                    }
                }
            }
            if !has_head_commit(&repo_root) {
                anyhow::bail!("Cannot discard rename without HEAD commit");
            }

            if cfg!(windows) && orig_path.eq_ignore_ascii_case(action_path) {
                if y == 'D' {
                    ensure_restore_path_vacant(&repo_root, action_path, &entries)?;
                }
                let backup_blob_id = backup_worktree_file(&repo_root, action_path)?;
                let mv = git_literal_cmd()
                    .current_dir(&repo_root)
                    .args(["mv", "-f", "--", action_path, orig_path])
                    .output()
                    .context("Failed to run git mv")?;
                if !mv.status.success() {
                    anyhow::bail!(
                        "Discard rename failed: {}",
                        String::from_utf8_lossy(&mv.stderr).trim()
                    );
                }
                let co = git_literal_cmd()
                    .current_dir(&repo_root)
                    .args(["checkout", "HEAD", "--", orig_path])
                    .output()
                    .context("Failed to run git checkout")?;
                if !co.status.success() {
                    anyhow::bail!(
                        "Discard rename restore failed: {}",
                        String::from_utf8_lossy(&co.stderr).trim()
                    );
                }
                let message = format_discard_message(
                    action_path,
                    format!("Discarded rename {orig_path} → {action_path}"),
                    backup_blob_id.as_deref(),
                );
                return Ok(DiscardResult {
                    message,
                    backup_blob_id,
                });
            }

            // Run every non-destructive check before mutating either path.
            ensure_restore_path_vacant(&repo_root, orig_path, &entries)?;
            let dst_in_head = path_exists_in_head(&repo_root, action_path)?;
            if dst_in_head && y == 'D' {
                ensure_restore_path_vacant(&repo_root, action_path, &entries)?;
            }
            let backup_blob_id = backup_worktree_file(&repo_root, action_path)?;

            // Restore the original path first so a failure never deletes the destination prematurely.
            let restore_old = git_literal_cmd()
                .current_dir(&repo_root)
                .args(["checkout", "HEAD", "--", orig_path])
                .output()
                .context("Failed to restore renamed original path")?;
            if !restore_old.status.success() {
                anyhow::bail!(
                    "Discard rename failed: {}",
                    String::from_utf8_lossy(&restore_old.stderr).trim()
                );
            }

            let cleanup_dst = if dst_in_head {
                git_literal_cmd()
                    .current_dir(&repo_root)
                    .args(["checkout", "HEAD", "--", action_path])
                    .output()
                    .context("Failed to restore rename destination from HEAD")?
            } else if y == 'D' {
                git_literal_cmd()
                    .current_dir(&repo_root)
                    .args(["rm", "--cached", "--", action_path])
                    .output()
                    .context("Failed to unstage deleted rename destination")?
            } else {
                git_literal_cmd()
                    .current_dir(&repo_root)
                    .args(["rm", "-f", "--", action_path])
                    .output()
                    .context("Failed to remove rename destination")?
            };
            if !cleanup_dst.status.success() {
                anyhow::bail!(
                    "Discard rename cleanup failed: {}",
                    String::from_utf8_lossy(&cleanup_dst.stderr).trim()
                );
            }
            let message = format_discard_message(
                action_path,
                format!("Discarded rename {orig_path} → {action_path}"),
                backup_blob_id.as_deref(),
            );
            Ok(DiscardResult {
                message,
                backup_blob_id,
            })
        }
        ('A', y) => {
            if let Some(exp) = expected_status
                && !matches!(exp, GitFileStatus::Added)
            {
                anyhow::bail!("File status changed; refresh before discarding");
            }
            if repo_root.join(action_path).is_dir() {
                anyhow::bail!("Refusing to discard staged directory {action_path}");
            }
            let backup_blob_id = backup_worktree_file(&repo_root, action_path)?;
            let out = if y == 'D' {
                git_literal_cmd()
                    .current_dir(&repo_root)
                    .args(["rm", "--cached", "--", action_path])
                    .output()
                    .context("Failed to run git rm --cached")?
            } else {
                git_literal_cmd()
                    .current_dir(&repo_root)
                    .args(["rm", "-f", "--", action_path])
                    .output()
                    .context("Failed to run git rm")?
            };
            if !out.status.success() {
                anyhow::bail!(
                    "Discard added file failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                );
            }
            let message = format_discard_message(
                action_path,
                format!("Removed staged new file {action_path}"),
                backup_blob_id.as_deref(),
            );
            Ok(DiscardResult {
                message,
                backup_blob_id,
            })
        }
        (x, y)
            if matches!(x, 'M' | 'D' | ' ')
                && matches!(y, 'M' | 'D' | ' ')
                && (x != ' ' || y != ' ') =>
        {
            if !has_head_commit(&repo_root) {
                anyhow::bail!("Cannot discard tracked changes without HEAD commit");
            }
            if x == 'D' || y == 'D' || matches!(expected_status, Some(GitFileStatus::Deleted)) {
                ensure_restore_path_vacant(&repo_root, action_path, &entries)?;
            }
            let backup_blob_id = backup_worktree_file(&repo_root, action_path)?;
            let staged_sha = backup_staged_if_differs(&repo_root, action_path)?;
            let out = git_literal_cmd()
                .current_dir(&repo_root)
                .args(["checkout", "HEAD", "--", action_path])
                .output()
                .context("Failed to run git checkout")?;
            if !out.status.success() {
                anyhow::bail!(
                    "Discard failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                );
            }
            let mut message = format_discard_message(
                action_path,
                format!("Discarded edits in {action_path}"),
                backup_blob_id.as_deref(),
            );
            if let Some(sha) = staged_sha {
                message.push_str(&format!(
                    " The staged version (different from the file on disk and from HEAD) was also saved; to recover it from the repository root run: cmd /c \"git cat-file -p {sha} > \\\"{action_path}\\\"\""
                ));
            }
            Ok(DiscardResult {
                message,
                backup_blob_id,
            })
        }
        (x, y) => {
            anyhow::bail!("Cannot safely discard {action_path} with git status '{x}{y}'");
        }
    }
}

/// Lists local git branches (current branch first).
pub fn list_branches(dir: &Path) -> Vec<String> {
    let out = git_cmd()
        .current_dir(dir)
        .args(["branch", "--format=%(refname:short)"])
        .output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

/// Switches to an existing branch or creates a new branch (`git checkout [-b] <name>`).
pub fn checkout_branch(dir: &Path, name: &str, create_new: bool) -> Result<String> {
    let clean = name.trim();
    if clean.is_empty() {
        anyhow::bail!("Branch name cannot be empty");
    }
    if clean.starts_with('-') {
        anyhow::bail!("Branch name cannot start with '-'");
    }
    let mut cmd = git_cmd();
    cmd.current_dir(dir);
    if create_new {
        cmd.args(["checkout", "-b", clean]);
    } else {
        cmd.args(["checkout", clean]);
    }
    let out = cmd.output().context("Failed to run git checkout")?;
    if !out.status.success() {
        anyhow::bail!(
            "Branch switch failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(format!("Switched to branch {clean}"))
}

pub const MAX_WORKSPACE_FILES: usize = 50_000;
const WORKSPACE_FILES_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Parses `git ls-files -z` (NUL-delimited) output into normalized relative paths,
/// deduplicated and capped at `limit`.
#[allow(dead_code)]
pub fn parse_git_ls_files_z(raw: &[u8], limit: usize) -> Vec<String> {
    if limit == 0 || raw.is_empty() {
        return Vec::new();
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for entry in raw.split(|&b| b == 0) {
        if entry.is_empty() {
            continue;
        }
        let s = String::from_utf8_lossy(entry).replace('\\', "/");
        if s.is_empty() {
            continue;
        }
        if seen.insert(s.clone()) {
            out.push(s);
            if out.len() >= limit {
                break;
            }
        }
    }
    out.sort();
    out
}

/// Parses one NUL-delimited record from `git ls-files -z --stage --cached --others --exclude-standard`.
/// - Staged/cached entries have the form `<mode> <oid> <stage>\t<path>`; gitlink submodules
///   have mode `160000` and are skipped without filesystem metadata calls.
/// - Untracked (`--others`) entries are plain `<path>`; untracked nested repos end with `/`
///   and are also skipped.
fn parse_git_ls_files_entry(entry: &[u8]) -> Option<String> {
    if entry.is_empty() {
        return None;
    }
    let path_bytes = if let Some(tab_pos) = entry.iter().position(|&b| b == b'\t') {
        let meta = &entry[..tab_pos];
        let mut parts = meta.split(|&b| b == b' ');
        let mode = parts.next();
        let oid = parts.next();
        let stage = parts.next();
        let is_stage_meta = matches!(
            (mode, oid, stage, parts.next()),
            (Some(m), Some(o), Some(s), None)
                if m.len() == 6
                    && m.iter().all(|b| b.is_ascii_digit())
                    && !o.is_empty()
                    && o.iter().all(|b| b.is_ascii_hexdigit())
                    && s.len() == 1
                    && matches!(s[0], b'0'..=b'3')
        );
        if is_stage_meta {
            if mode == Some(b"160000") {
                return None;
            }
            &entry[tab_pos + 1..]
        } else {
            entry
        }
    } else {
        entry
    };

    if path_bytes.is_empty() {
        return None;
    }
    let s = String::from_utf8_lossy(path_bytes).replace('\\', "/");
    if s.is_empty() || s.ends_with('/') {
        return None;
    }
    Some(s)
}

fn read_git_ls_files_z_incremental(
    mut reader: impl std::io::BufRead,
    limit: usize,
    stop: &std::sync::atomic::AtomicBool,
    collected: &std::sync::Mutex<Vec<String>>,
) -> bool {
    use std::sync::atomic::Ordering;

    if limit == 0 {
        return false;
    }

    let mut seen = std::collections::HashSet::new();
    let mut buf = Vec::with_capacity(256);
    let mut batch = Vec::with_capacity(64);
    let mut hit_limit = false;

    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        buf.clear();
        let n = match reader.read_until(0, &mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };
        if buf.ends_with(&[0]) {
            buf.truncate(n - 1);
        }
        let Some(s) = parse_git_ls_files_entry(&buf) else {
            continue;
        };
        if seen.insert(s.clone()) {
            batch.push(s);
            if batch.len() >= 64 {
                if let Ok(mut guard) = collected.lock() {
                    guard.append(&mut batch);
                }
            }
            if seen.len() >= limit {
                hit_limit = true;
                break;
            }
        }
    }

    if !batch.is_empty() {
        if let Ok(mut guard) = collected.lock() {
            guard.append(&mut batch);
        }
    }
    hit_limit
}

/// Ensures a spawned `git` child is always killed and reaped on every exit path.
struct ChildKillOnDrop(Option<std::process::Child>);

impl ChildKillOnDrop {
    fn kill_and_wait(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildKillOnDrop {
    fn drop(&mut self) {
        self.kill_and_wait();
    }
}

fn list_workspace_files_git(
    dir: &Path,
    limit: usize,
    timeout: std::time::Duration,
) -> Option<Vec<String>> {
    use std::process::Stdio;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    };

    let child = git_cmd()
        .args([
            "ls-files",
            "-z",
            "--stage",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .current_dir(dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut child_guard = ChildKillOnDrop(Some(child));
    let stdout = child_guard.0.as_mut()?.stdout.take()?;

    let stop = Arc::new(AtomicBool::new(false));
    let collected = Arc::new(Mutex::new(Vec::<String>::new()));
    let (done_tx, done_rx) = mpsc::channel::<bool>();

    let stop_reader = Arc::clone(&stop);
    let collected_reader = Arc::clone(&collected);
    let reader_handle = std::thread::spawn(move || {
        let hit_limit = read_git_ls_files_z_incremental(
            std::io::BufReader::new(stdout),
            limit,
            &stop_reader,
            &collected_reader,
        );
        let _ = done_tx.send(hit_limit);
    });

    let deadline = std::time::Instant::now() + timeout;
    let (timed_out, hit_limit) = match done_rx.recv_timeout(timeout) {
        Ok(hit_limit) => (false, hit_limit),
        Err(_) => (true, false),
    };

    if timed_out || hit_limit {
        stop.store(true, Ordering::Relaxed);
        child_guard.kill_and_wait();
        let _ = reader_handle.join();
        let mut out = collected
            .lock()
            .map(|mut g| std::mem::take(&mut *g))
            .unwrap_or_default();
        out.sort();
        return Some(out);
    }

    let _ = reader_handle.join();
    // Reader hit EOF; wait for git exit status within any remaining timeout budget.
    let status = loop {
        let wait_res = child_guard
            .0
            .as_mut()
            .map(std::process::Child::try_wait)
            .unwrap_or(Ok(None));
        match wait_res {
            Ok(Some(st)) => {
                // Child already exited and was reaped; disarm the drop guard.
                let _ = child_guard.0.take();
                break Some(st);
            }
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    child_guard.kill_and_wait();
                    break None;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(_) => {
                child_guard.kill_and_wait();
                break None;
            }
        }
    };

    let mut out = collected
        .lock()
        .map(|mut g| std::mem::take(&mut *g))
        .unwrap_or_default();
    match status {
        Some(st) if st.success() => {
            out.sort();
            Some(out)
        }
        None if !out.is_empty() => {
            out.sort();
            Some(out)
        }
        _ => None,
    }
}

/// Relative workspace file listing (up to 50,000 files) for `@file` autocomplete and the Files drawer.
/// Streams `git ls-files -z --stage --cached --others --exclude-standard` incrementally with a
/// 5-second timeout (killing git and returning partial results if exceeded), skips submodule
/// gitlinks (mode `160000`) and nested untracked repos without per-path stat calls, and falls back
/// to a bounded filesystem walk when git fails or the folder is not a repository.
pub fn list_workspace_files(dir: &Path) -> Vec<String> {
    if let Some(files) = list_workspace_files_git(dir, MAX_WORKSPACE_FILES, WORKSPACE_FILES_TIMEOUT)
    {
        return files;
    }

    list_workspace_files_walk(dir, MAX_WORKSPACE_FILES)
}

fn list_workspace_files_walk(dir: &Path, limit: usize) -> Vec<String> {
    const IGNORE: &[&str] = &[
        ".git",
        "target",
        "node_modules",
        ".next",
        "dist",
        "build",
        ".venv",
        "__pycache__",
        ".idea",
    ];
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    while let Some((cur, depth)) = stack.pop() {
        if depth > 5 || out.len() >= limit {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&cur) else {
            continue;
        };
        for entry in rd.flatten() {
            if out.len() >= limit {
                break;
            }
            let path = entry.path();
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if IGNORE.iter().any(|ig| name_str.eq_ignore_ascii_case(ig)) {
                continue;
            }
            if path.is_dir() {
                stack.push((path, depth + 1));
            } else if let Ok(rel) = path.strip_prefix(dir) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    out
}

#[allow(dead_code)]
pub fn parse_unified_diff(raw: &str) -> Vec<FileDiff> {
    parse_unified_diff_with_headers(raw).0
}

fn parse_diff_git_fallback_path(rest: &str) -> String {
    let rest = rest.trim_end_matches('\r');
    if let Some((_, after_a)) = parse_quoted_prefix(rest)
        && let Some(b_part) = after_a.strip_prefix(' ')
    {
        let b_raw = unquote_git_path(b_part);
        return b_raw.strip_prefix("b/").unwrap_or(&b_raw).to_string();
    }
    if let Some(body) = rest.strip_prefix("a/")
        && body.len() >= 3
        && (body.len() - 3).is_multiple_of(2)
    {
        let half = (body.len() - 3) / 2;
        if body.is_char_boundary(half)
            && body.is_char_boundary(half + 3)
            && &body[half..half + 3] == " b/"
            && &body[..half] == &body[half + 3..]
        {
            return body[..half].to_string();
        }
    }
    if let Some((_, rhs)) = rest.rsplit_once(" b/") {
        rhs.trim().trim_matches('"').to_string()
    } else if let Some((_, rhs)) = rest.rsplit_once(" \"b/") {
        unquote_git_path(&format!("\"{}", rhs.trim()))
            .trim_start_matches("b/")
            .to_string()
    } else {
        rest.split_whitespace()
            .nth(1)
            .unwrap_or("unknown")
            .trim_matches('"')
            .trim_start_matches("b/")
            .to_string()
    }
}

fn parse_unified_diff_with_headers(raw: &str) -> (Vec<FileDiff>, Vec<DiffHeaderPaths>) {
    let mut files: Vec<FileDiff> = Vec::new();
    let mut headers: Vec<DiffHeaderPaths> = Vec::new();
    let mut current: Option<(FileDiff, DiffHeaderPaths)> = None;
    let mut in_hunk = false;
    let mut pending_index_line: Option<String> = None;

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some((prev_file, prev_hdr)) = current.take() {
                files.push(prev_file);
                headers.push(prev_hdr);
            }
            in_hunk = false;
            pending_index_line = None;
            // Display-only fallback label (action paths come strictly from NUL-delimited `-z` output).
            let path = parse_diff_git_fallback_path(rest);
            current = Some((
                FileDiff {
                    path,
                    added: 0,
                    removed: 0,
                    lines: Vec::new(),
                },
                DiffHeaderPaths {
                    diff_git_rest: rest.to_string(),
                    ..Default::default()
                },
            ));
            continue;
        }

        let Some((file, hdr)) = current.as_mut() else {
            continue;
        };

        if !in_hunk {
            if line.starts_with("index ") {
                // Keep for binary files so revision object ids remain part of the diff hash.
                pending_index_line = Some(line.to_string());
                continue;
            }
            if let Some(rest) = line.strip_prefix("rename from ") {
                hdr.rename_from = Some(unquote_git_path(rest.trim_end_matches('\r')));
                file.lines.push(DiffLine {
                    kind: DiffLineKind::Context,
                    text: line.to_string(),
                });
                continue;
            }
            if let Some(rest) = line.strip_prefix("rename to ") {
                let to = unquote_git_path(rest.trim_end_matches('\r'));
                file.path = to.clone();
                hdr.rename_to = Some(to);
                file.lines.push(DiffLine {
                    kind: DiffLineKind::Context,
                    text: line.to_string(),
                });
                continue;
            }
            if let Some(rest) = line.strip_prefix("copy from ") {
                hdr.copy_from = Some(unquote_git_path(rest.trim_end_matches('\r')));
                file.lines.push(DiffLine {
                    kind: DiffLineKind::Context,
                    text: line.to_string(),
                });
                continue;
            }
            if let Some(rest) = line.strip_prefix("copy to ") {
                let to = unquote_git_path(rest.trim_end_matches('\r'));
                file.path = to.clone();
                hdr.copy_to = Some(to);
                file.lines.push(DiffLine {
                    kind: DiffLineKind::Context,
                    text: line.to_string(),
                });
                continue;
            }
            if let Some(rest) = line.strip_prefix("--- ") {
                hdr.from_path = parse_diff_header_path(rest, "a/");
                if hdr.to_path.is_none()
                    && hdr.rename_to.is_none()
                    && hdr.copy_to.is_none()
                    && let Some(ref p) = hdr.from_path
                {
                    file.path = p.clone();
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("+++ ") {
                hdr.to_path = parse_diff_header_path(rest, "b/");
                if let Some(ref p) = hdr.to_path {
                    file.path = p.clone();
                }
                continue;
            }
            if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
                if let Some(idx_line) = pending_index_line.take() {
                    file.lines.push(DiffLine {
                        kind: DiffLineKind::Context,
                        text: idx_line,
                    });
                }
                file.lines.push(DiffLine {
                    kind: DiffLineKind::Context,
                    text: line.to_string(),
                });
                continue;
            }
        }

        if line.starts_with("@@") {
            in_hunk = true;
            pending_index_line = None;
            file.lines.push(DiffLine {
                kind: DiffLineKind::Header,
                text: line.to_string(),
            });
        } else if line.starts_with('+') {
            file.added += 1;
            file.lines.push(DiffLine {
                kind: DiffLineKind::Added,
                text: line.to_string(),
            });
        } else if line.starts_with('-') {
            file.removed += 1;
            file.lines.push(DiffLine {
                kind: DiffLineKind::Removed,
                text: line.to_string(),
            });
        } else {
            file.lines.push(DiffLine {
                kind: DiffLineKind::Context,
                text: line.to_string(),
            });
        }
    }

    if let Some((prev_file, prev_hdr)) = current {
        files.push(prev_file);
        headers.push(prev_hdr);
    }

    (files, headers)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HunkLineKind {
    Context,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HunkLine {
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub kind: HunkLineKind,
    pub text: Arc<str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
    pub header: Arc<str>,
    pub lines: Vec<HunkLine>,
}

fn parse_hunk_header(header: &str) -> Option<(u32, u32)> {
    let stripped = header.strip_prefix("@@ -")?;
    let range_part = stripped.split(" @@").next()?;
    let (old_part, new_part) = range_part.split_once(" +")?;
    let parse_start = |part: &str| -> Option<u32> {
        let start_str = part.split_once(',').map_or(part, |(s, _)| s);
        start_str.trim().parse::<u32>().ok()
    };
    Some((parse_start(old_part)?, parse_start(new_part)?))
}

/// Returns `true` if the `FileDiff` represents a binary file diff.
pub fn is_binary_file_diff(file: &FileDiff) -> bool {
    file.lines.iter().any(|l| {
        l.kind == DiffLineKind::Context
            && (l.text.starts_with("Binary files ") || l.text.starts_with("GIT binary patch"))
    })
}

/// Extracts the `<old>..<new>` object-id span from a binary `FileDiff`'s preserved `index ` line.
pub fn binary_index_ids(file: &FileDiff) -> Option<&str> {
    if !is_binary_file_diff(file) {
        return None;
    }
    for line in &file.lines {
        if line.kind == DiffLineKind::Header {
            break;
        }
        if let Some(rest) = line.text.strip_prefix("index ") {
            return rest.split_whitespace().next();
        }
    }
    None
}

/// Counts hunks in a `FileDiff` without allocating `DiffHunk` or `HunkLine` buffers.
pub fn count_file_diff_hunks(file: &FileDiff) -> usize {
    file.lines
        .iter()
        .filter(|l| l.kind == DiffLineKind::Header && parse_hunk_header(&l.text).is_some())
        .count()
}

/// Gives each raw diff line its place in the old and new file; `None` for lines that hold no code.
pub fn number_diff_lines(lines: &[DiffLine]) -> impl Iterator<Item = Option<HunkLine>> + '_ {
    // The next old and new line number; none before the first hunk (mode, rename, binary notice).
    let mut at: Option<(u32, u32)> = None;
    lines.iter().map(move |line| {
        let (kind, mark) = match line.kind {
            DiffLineKind::Header => {
                at = parse_hunk_header(&line.text);
                return None;
            }
            DiffLineKind::Context if line.text.starts_with("\\ No newline at end of file") => return None,
            DiffLineKind::Context => (HunkLineKind::Context, ' '),
            DiffLineKind::Removed => (HunkLineKind::Removed, '-'),
            DiffLineKind::Added => (HunkLineKind::Added, '+'),
        };
        let (old, new) = at.as_mut()?;
        let take = |n: &mut u32| {
            let here = *n;
            *n = n.saturating_add(1);
            here
        };
        Some(HunkLine {
            old_line: (kind != HunkLineKind::Added).then(|| take(old)),
            new_line: (kind != HunkLineKind::Removed).then(|| take(new)),
            kind,
            text: Arc::from(line.text.strip_prefix(mark).unwrap_or(&line.text)),
        })
    })
}

/// Turns a `FileDiff`'s flat unified diff lines into structured hunks with
/// old and new line numbers, sharing line text via `Arc<str>`.
pub fn parse_file_diff_hunks(file: &FileDiff) -> Vec<DiffHunk> {
    let mut hunks: Vec<DiffHunk> = Vec::new();
    for (raw, line) in file.lines.iter().zip(number_diff_lines(&file.lines)) {
        if let Some(line) = line {
            hunks.last_mut().expect("numbered lines follow a hunk header").lines.push(line);
        } else if raw.kind == DiffLineKind::Header && parse_hunk_header(&raw.text).is_some() {
            hunks.push(DiffHunk { header: Arc::from(raw.text.as_str()), lines: Vec::new() });
        }
    }
    hunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_unified_git_diff_counts() {
        let sample = "\
diff --git a/src/main.rs b/src/main.rs
index 1111111..2222222 100644
--- a/src/main.rs
+++ b/src/main.rs
@@ -1,3 +1,4 @@
 fn main() {
-    println!(\"old\");
+    println!(\"new\");
+    println!(\"extra\");
 }
";
        let files = parse_unified_diff(sample);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "src/main.rs");
        assert_eq!(files[0].added, 2);
        assert_eq!(files[0].removed, 1);
    }

    #[test]
    fn lists_workspace_files_and_skips_ignored_dirs() {
        let base = std::env::temp_dir().join(format!("mu-git-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(base.join("src")).unwrap();
        std::fs::create_dir_all(base.join("node_modules/pkg")).unwrap();
        std::fs::write(base.join("src/app.rs"), "fn main() {}").unwrap();
        std::fs::write(base.join("node_modules/pkg/index.js"), "").unwrap();

        let files = list_workspace_files(&base);
        let _ = std::fs::remove_dir_all(&base);

        assert_eq!(files, vec!["src/app.rs".to_string()]);
    }

    // ---- Real-repo tests -------------------------------------------------------------------

    fn git_available() -> bool {
        git_cmd()
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    /// Temp repo (and any extra temp dirs) removed on drop.
    struct TempRepo {
        base: PathBuf,
        root: PathBuf,
        extra: Vec<PathBuf>,
    }

    impl Drop for TempRepo {
        fn drop(&mut self) {
            for wt in &self.extra {
                let _ = git_cmd()
                    .args(["worktree", "remove", "--force"])
                    .arg(wt)
                    .current_dir(&self.root)
                    .output();
                let _ = std::fs::remove_dir_all(wt);
            }
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    fn run(dir: &Path, args: &[&str]) -> String {
        let out = git_cmd().args(args).current_dir(dir).output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).to_string()
    }

    /// New repo in `<tmp>/<uuid>/repo with space/` with a local identity and autocrlf off. `commit` adds
    /// `a.txt` (+ `.gitignore` ignoring `*.log`) as the first commit.
    fn new_repo(commit: bool) -> Option<TempRepo> {
        if !git_available() {
            eprintln!("git not available; skipping");
            return None;
        }
        let base = std::env::temp_dir().join(format!("mu-git-{}", uuid::Uuid::new_v4()));
        let root = base.join("repo with space");
        std::fs::create_dir_all(&root).unwrap();
        run(&root, &["init", "-q"]);
        run(&root, &["config", "user.name", "Test"]);
        run(&root, &["config", "user.email", "test@example.com"]);
        run(&root, &["config", "core.autocrlf", "false"]);
        run(&root, &["config", "commit.gpgsign", "false"]);
        if commit {
            std::fs::write(root.join(".gitignore"), "*.log\n").unwrap();
            std::fs::write(root.join("a.txt"), "one\n").unwrap();
            run(&root, &["add", "-A"]);
            run(&root, &["commit", "-q", "-m", "init"]);
        }
        Some(TempRepo {
            base,
            root,
            extra: Vec::new(),
        })
    }

    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    fn index_state(root: &Path) -> (String, String) {
        (
            run(root, &["ls-files", "-s"]),
            run(root, &["diff", "--cached"]),
        )
    }

    #[test]
    fn checkpoint_captures_untracked_and_restore_undoes_new_work() {
        let Some(repo) = new_repo(true) else { return };
        let root = &repo.root;
        std::fs::write(root.join("a.txt"), "dirty at checkpoint\n").unwrap();
        std::fs::write(root.join("u.txt"), "untracked original\n").unwrap();
        std::fs::write(root.join("ignored.log"), "ignored\n").unwrap();
        std::fs::create_dir_all(root.join("dir")).unwrap();
        std::fs::write(root.join("dir/keep.txt"), "keep\n").unwrap();
        run(root, &["add", "dir/keep.txt"]); // staged file: index must survive untouched

        let before = index_state(root);
        let ckpt = create_checkpoint(root).unwrap().expect("checkpoint");
        assert_eq!(index_state(root), before, "create_checkpoint touched the index");
        run(root, &["rev-parse", &format!("refs/mu/checkpoints/{ckpt}")]);
        assert_eq!(run(root, &["show", &format!("{ckpt}:u.txt")]), "untracked original\n");
        assert!(run(root, &["ls-tree", "-r", "--name-only", &ckpt]).lines().all(|l| l != "ignored.log"));

        // Work after the checkpoint.
        std::fs::write(root.join("a.txt"), "edited after checkpoint\n").unwrap();
        std::fs::write(root.join("u.txt"), "edited untracked\n").unwrap();
        std::fs::create_dir_all(root.join("newdir/sub")).unwrap();
        std::fs::write(root.join("newdir/sub/new.txt"), "created later\n").unwrap();
        std::fs::write(root.join("new.txt"), "created later\n").unwrap();
        std::fs::write(root.join("ignored.log"), "ignored changed\n").unwrap();

        let before_restore = index_state(root);
        let report = restore_checkpoint(root, &ckpt).unwrap();
        assert_eq!(index_state(root), before_restore, "restore touched the index");

        assert!(!report.legacy);
        assert!(!report.head_moved);
        assert_eq!(report.removed_files, 2);
        assert_eq!(read(&root.join("a.txt")), "dirty at checkpoint\n");
        assert_eq!(read(&root.join("u.txt")), "untracked original\n");
        assert_eq!(read(&root.join("dir/keep.txt")), "keep\n");
        assert!(!root.join("new.txt").exists());
        assert!(!root.join("newdir").exists(), "empty parent dirs should be tidied");
        assert_eq!(read(&root.join("ignored.log")), "ignored changed\n");

        // The pre-revert snapshot preserved the user's later edits.
        run(root, &["rev-parse", &format!("refs/mu/pre-revert/{}", report.pre_revert)]);
        assert_eq!(
            run(root, &["show", &format!("{}:a.txt", report.pre_revert)]),
            "edited after checkpoint\n"
        );
        assert_eq!(
            run(root, &["show", &format!("{}:newdir/sub/new.txt", report.pre_revert)]),
            "created later\n"
        );
    }

    #[test]
    fn a_turn_shows_only_what_changed_since_its_snapshot() {
        let Some(repo) = new_repo(true) else { return };
        let root = &repo.root;
        std::fs::write(root.join("a.txt"), "mine, before the turn\n").unwrap();
        std::fs::write(root.join("before.txt"), "also mine\n").unwrap();
        let before = create_checkpoint(root).unwrap().unwrap();
        assert!(changes_since(root, &before).unwrap().is_empty());
        std::fs::write(root.join("new.txt"), "from the turn\n").unwrap();
        std::fs::write(root.join("before.txt"), "edited by the turn\n").unwrap();
        let paths: Vec<String> = changes_since(root, &before).unwrap().into_iter().map(|d| d.path).collect();
        assert_eq!(paths, ["before.txt", "new.txt"]);
        assert!(changes_since(root, "0000000000000000000000000000000000000000").is_err());
    }

    #[test]
    fn checkpoint_works_in_unborn_repo() {
        let Some(repo) = new_repo(false) else { return };
        let root = &repo.root;
        std::fs::write(root.join("x.txt"), "x1\n").unwrap();
        let ckpt = create_checkpoint(root).unwrap().expect("checkpoint");
        assert!(run(root, &["ls-files", "-s"]).is_empty(), "index must stay empty");

        std::fs::write(root.join("x.txt"), "x2\n").unwrap();
        std::fs::write(root.join("y.txt"), "y\n").unwrap();
        let report = restore_checkpoint(root, &ckpt).unwrap();
        assert_eq!(read(&root.join("x.txt")), "x1\n");
        assert!(!root.join("y.txt").exists());
        assert!(!report.head_moved && !report.legacy);
        assert!(run(root, &["ls-files", "-s"]).is_empty());
    }

    #[test]
    fn checkpoint_and_restore_from_subdirectory_with_spaces_and_unicode() {
        let Some(repo) = new_repo(true) else { return };
        let root = &repo.root;
        let sub = root.join("sub dir").join("é ü");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("în sub.txt"), "sub v1\n").unwrap();
        std::fs::write(root.join("outside.txt"), "outside v1\n").unwrap();

        let ckpt = create_checkpoint(&sub).unwrap().expect("checkpoint");
        std::fs::write(sub.join("în sub.txt"), "sub v2\n").unwrap();
        std::fs::write(sub.join("new ünï.txt"), "n\n").unwrap();
        std::fs::write(root.join("outside.txt"), "outside v2\n").unwrap();

        let report = restore_checkpoint(&sub, &ckpt).unwrap();
        assert_eq!(report.removed_files, 1);
        assert_eq!(read(&sub.join("în sub.txt")), "sub v1\n");
        assert!(!sub.join("new ünï.txt").exists());
        assert!(sub.exists(), "the working dir itself must never be removed");
        assert_eq!(
            read(&root.join("outside.txt")),
            "outside v2\n",
            "files outside the working subdirectory are untouched"
        );
    }

    #[test]
    fn legacy_checkpoints_restore_tracked_files_only() {
        let Some(repo) = new_repo(true) else { return };
        let root = &repo.root;
        std::fs::write(root.join("a.txt"), "stash state\n").unwrap();
        let stash_hash = run(root, &["stash", "create"]).trim().to_string();
        assert!(!stash_hash.is_empty());
        let head_hash = run(root, &["rev-parse", "HEAD"]).trim().to_string();
        std::fs::write(root.join("pre-existing-untracked.txt"), "must survive\n").unwrap();

        for legacy_ref in [&stash_hash, &head_hash] {
            std::fs::write(root.join("a.txt"), "later edit\n").unwrap();
            let report = restore_checkpoint(root, legacy_ref).unwrap();
            assert!(report.legacy);
            assert_eq!(report.removed_files, 0);
            assert!(!report.head_moved);
            assert_eq!(
                read(&root.join("pre-existing-untracked.txt")),
                "must survive\n"
            );
        }
        // Last restore was the plain HEAD hash.
        assert_eq!(read(&root.join("a.txt")), "one\n");
    }

    #[test]
    fn head_moved_is_reported_without_moving_head() {
        let Some(repo) = new_repo(true) else { return };
        let root = &repo.root;
        let ckpt = create_checkpoint(root).unwrap().expect("checkpoint");
        std::fs::write(root.join("a.txt"), "committed later\n").unwrap();
        run(root, &["commit", "-q", "-am", "later"]);
        let head_before = run(root, &["rev-parse", "HEAD"]);

        let report = restore_checkpoint(root, &ckpt).unwrap();
        assert!(report.head_moved);
        assert_eq!(run(root, &["rev-parse", "HEAD"]), head_before, "HEAD must not move");
        assert_eq!(read(&root.join("a.txt")), "one\n");
    }

    #[test]
    fn restore_rejects_bad_and_missing_refs() {
        let Some(repo) = new_repo(true) else { return };
        let root = &repo.root;
        for bad in ["--help", "HEAD", "abc", "ZZZZZZZZ", "abcdef1 --oops", "", "abcdef1"] {
            assert!(restore_checkpoint(root, bad).is_err(), "{bad:?} should be rejected");
        }
        // Abbreviations of a real checkpoint are refused too (could be shadowed by a branch name).
        let ckpt = create_checkpoint(root).unwrap().expect("checkpoint");
        let err = restore_checkpoint(root, &ckpt[..12]).unwrap_err().to_string();
        assert!(err.contains("Invalid checkpoint reference"), "{err}");
        assert!(restore_checkpoint(root, &ckpt.to_uppercase()).is_err());

        let missing = "0123456789abcdef0123456789abcdef01234567";
        let err = restore_checkpoint(root, missing).unwrap_err().to_string();
        assert!(err.contains("no longer available"), "{err}");

        // A bad directory is a different failure from a missing checkpoint.
        let err = format!("{:#}", restore_checkpoint(&repo.root.join("does-not-exist"), &ckpt).unwrap_err());
        assert!(!err.contains("no longer available"), "{err}");
        let tmp = repo.base.parent().unwrap().to_path_buf();
        let _fence = CeilingGuard::set(&tmp);
        let err = format!("{:#}", restore_checkpoint(&repo.base, &ckpt).unwrap_err());
        assert!(!err.contains("no longer available"), "{err}");

        assert!(create_checkpoint(&repo.base).unwrap().is_none(), "non-repo dir yields Ok(None)");
    }

    /// Fences git's upward repository discovery for the current test thread only (no process-wide env).
    struct CeilingGuard;

    impl CeilingGuard {
        fn set(ceiling: &Path) -> Self {
            TEST_CEILING.with(|c| *c.borrow_mut() = Some(ceiling.to_path_buf()));
            Self
        }
    }

    impl Drop for CeilingGuard {
        fn drop(&mut self) {
            TEST_CEILING.with(|c| *c.borrow_mut() = None);
        }
    }

    #[test]
    fn parses_hunks_with_line_numbers_across_multiple_hunks() {
        let sample = "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -10,3 +10,4 @@ fn alpha()
 line_a
-old_b
+new_b
+added_c
 line_d
@@ -40,2 +41,2 @@ fn beta()
 keep
-drop
+swap
";
        let files = parse_unified_diff(sample);
        assert_eq!(files.len(), 1);
        let hunks = parse_file_diff_hunks(&files[0]);
        assert_eq!(hunks.len(), 2);

        assert_eq!(hunks[0].header.as_ref(), "@@ -10,3 +10,4 @@ fn alpha()");
        assert_eq!(hunks[0].lines.len(), 5);
        assert_eq!(hunks[0].lines[0], HunkLine { old_line: Some(10), new_line: Some(10), kind: HunkLineKind::Context, text: "line_a".into() });
        assert_eq!(hunks[0].lines[1], HunkLine { old_line: Some(11), new_line: None, kind: HunkLineKind::Removed, text: "old_b".into() });
        assert_eq!(hunks[0].lines[2], HunkLine { old_line: None, new_line: Some(11), kind: HunkLineKind::Added, text: "new_b".into() });
        assert_eq!(hunks[0].lines[3], HunkLine { old_line: None, new_line: Some(12), kind: HunkLineKind::Added, text: "added_c".into() });
        assert_eq!(hunks[0].lines[4], HunkLine { old_line: Some(12), new_line: Some(13), kind: HunkLineKind::Context, text: "line_d".into() });

        assert_eq!(hunks[1].header.as_ref(), "@@ -40,2 +41,2 @@ fn beta()");
        assert_eq!(hunks[1].lines[0].old_line, Some(40));
        assert_eq!(hunks[1].lines[0].new_line, Some(41));
        assert_eq!(hunks[1].lines[1].old_line, Some(41));
        assert_eq!(hunks[1].lines[1].new_line, None);
        assert_eq!(hunks[1].lines[2].old_line, None);
        assert_eq!(hunks[1].lines[2].new_line, Some(42));
    }

    #[test]
    fn raw_diff_lines_are_numbered_in_place() {
        let line = |kind, text: &str| DiffLine { kind, text: text.into() };
        let lines = [
            line(DiffLineKind::Context, "index 1..2"),
            line(DiffLineKind::Header, "@@ -10,3 +20,3 @@"),
            line(DiffLineKind::Context, " a"),
            line(DiffLineKind::Removed, "-b"),
            line(DiffLineKind::Context, "\\ No newline at end of file"),
            line(DiffLineKind::Added, "+-c"),
            line(DiffLineKind::Header, "@@ -40 +50 @@"),
            line(DiffLineKind::Added, "+d"),
        ];
        let got: Vec<_> = number_diff_lines(&lines).map(|l| l.map(|l| (l.old_line, l.new_line, l.text.to_string()))).collect();
        let at = |old, new, text: &str| Some((old, new, text.to_string()));
        assert_eq!(
            got,
            [None, None, at(Some(10), Some(20), "a"), at(Some(11), None, "b"), None, at(None, Some(21), "-c"), None, at(None, Some(50), "d")]
        );
    }

    #[test]
    fn parses_hunk_header_with_missing_count() {
        let sample = "\
diff --git a/src/one.rs b/src/one.rs
--- a/src/one.rs
+++ b/src/one.rs
@@ -3 +3 @@
-old
+new
";
        let files = parse_unified_diff(sample);
        let hunks = parse_file_diff_hunks(&files[0]);
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].lines.len(), 2);
        assert_eq!(hunks[0].lines[0].old_line, Some(3));
        assert_eq!(hunks[0].lines[0].new_line, None);
        assert_eq!(hunks[0].lines[1].old_line, None);
        assert_eq!(hunks[0].lines[1].new_line, Some(3));
    }

    #[test]
    fn parses_new_and_deleted_files() {
        let sample = "\
diff --git a/src/added.rs b/src/added.rs
new file mode 100644
index 0000000..1111111
--- /dev/null
+++ b/src/added.rs
@@ -0,0 +1,2 @@
+fn a() {}
+fn b() {}
diff --git a/src/removed.rs b/src/removed.rs
deleted file mode 100644
index 1111111..0000000
--- a/src/removed.rs
+++ /dev/null
@@ -1,2 +0,0 @@
-fn x() {}
-fn y() {}
";
        let files = parse_unified_diff(sample);
        assert_eq!(files.len(), 2);

        let added_hunks = parse_file_diff_hunks(&files[0]);
        assert_eq!(added_hunks.len(), 1);
        assert_eq!(added_hunks[0].lines.len(), 2);
        assert_eq!(added_hunks[0].lines[0].old_line, None);
        assert_eq!(added_hunks[0].lines[0].new_line, Some(1));
        assert_eq!(added_hunks[0].lines[1].new_line, Some(2));

        let deleted_hunks = parse_file_diff_hunks(&files[1]);
        assert_eq!(deleted_hunks.len(), 1);
        assert_eq!(deleted_hunks[0].lines.len(), 2);
        assert_eq!(deleted_hunks[0].lines[0].old_line, Some(1));
        assert_eq!(deleted_hunks[0].lines[0].new_line, None);
        assert_eq!(deleted_hunks[0].lines[1].old_line, Some(2));
    }

    #[test]
    fn handles_no_newline_at_eof_without_shifting_line_numbers() {
        let sample = "\
diff --git a/src/eof.rs b/src/eof.rs
--- a/src/eof.rs
+++ b/src/eof.rs
@@ -1,2 +1,2 @@
 line1
-old_eof
\\ No newline at end of file
+new_eof
\\ No newline at end of file
";
        let files = parse_unified_diff(sample);
        let hunks = parse_file_diff_hunks(&files[0]);
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].lines.len(), 3);
        assert_eq!(hunks[0].lines[0], HunkLine { old_line: Some(1), new_line: Some(1), kind: HunkLineKind::Context, text: "line1".into() });
        assert_eq!(hunks[0].lines[1], HunkLine { old_line: Some(2), new_line: None, kind: HunkLineKind::Removed, text: "old_eof".into() });
        assert_eq!(hunks[0].lines[2], HunkLine { old_line: None, new_line: Some(2), kind: HunkLineKind::Added, text: "new_eof".into() });
    }

    #[test]
    fn binary_file_diff_produces_no_hunks() {
        let sample = "\
diff --git a/assets/icon.png b/assets/icon.png
index 1111111..2222222 100644
Binary files a/assets/icon.png and b/assets/icon.png differ
";
        let files = parse_unified_diff(sample);
        assert_eq!(files.len(), 1);
        assert!(is_binary_file_diff(&files[0]));
        assert!(parse_file_diff_hunks(&files[0]).is_empty());
    }

    #[test]
    fn preserves_hunk_lines_starting_with_header_prefixes() {
        let sample = "\
diff --git a/query.sql b/query.sql
index 1111111..2222222 100644
--- a/query.sql
+++ b/query.sql
@@ -1,4 +1,4 @@
 SELECT 1;
--- note
+++ x
 index foo
index bar
";
        let files = parse_unified_diff(sample);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].removed, 1);
        assert_eq!(files[0].added, 1);

        let hunks = parse_file_diff_hunks(&files[0]);
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].lines.len(), 5);
        assert_eq!(
            hunks[0].lines[0],
            HunkLine {
                old_line: Some(1),
                new_line: Some(1),
                kind: HunkLineKind::Context,
                text: "SELECT 1;".into(),
            }
        );
        assert_eq!(
            hunks[0].lines[1],
            HunkLine {
                old_line: Some(2),
                new_line: None,
                kind: HunkLineKind::Removed,
                text: "-- note".into(),
            }
        );
        assert_eq!(
            hunks[0].lines[2],
            HunkLine {
                old_line: None,
                new_line: Some(2),
                kind: HunkLineKind::Added,
                text: "++ x".into(),
            }
        );
        assert_eq!(
            hunks[0].lines[3],
            HunkLine {
                old_line: Some(3),
                new_line: Some(3),
                kind: HunkLineKind::Context,
                text: "index foo".into(),
            }
        );
        assert_eq!(
            hunks[0].lines[4],
            HunkLine {
                old_line: Some(4),
                new_line: Some(4),
                kind: HunkLineKind::Context,
                text: "index bar".into(),
            }
        );
    }

    #[test]
    fn saturates_line_numbers_near_u32_max_without_panicking() {
        let sample = "\
diff --git a/huge.txt b/huge.txt
--- a/huge.txt
+++ b/huge.txt
@@ -4294967295 +1 @@
 ctx1
 ctx2
-rem
+add
";
        let files = parse_unified_diff(sample);
        assert_eq!(files.len(), 1);
        let hunks = parse_file_diff_hunks(&files[0]);
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].lines.len(), 4);
        assert_eq!(hunks[0].lines[0].old_line, Some(u32::MAX));
        assert_eq!(hunks[0].lines[0].new_line, Some(1));
        assert_eq!(hunks[0].lines[1].old_line, Some(u32::MAX));
        assert_eq!(hunks[0].lines[1].new_line, Some(2));
        assert_eq!(hunks[0].lines[2].old_line, Some(u32::MAX));
        assert_eq!(hunks[0].lines[2].new_line, None);
        assert_eq!(hunks[0].lines[3].old_line, None);
        assert_eq!(hunks[0].lines[3].new_line, Some(3));
    }

    #[test]
    fn parse_git_ls_files_z_handles_spaces_non_ascii_dedup_and_cap() {
        let raw = b"src/main.rs\0docs/my guide/read me.md\0src/\xE6\x97\xA5\xE6\x9C\xAC\xE8\xAA\x9E/caf\xC3\xA9.rs\0src/main.rs\0\0a\\b\\c.txt\0";
        let parsed = parse_git_ls_files_z(raw, 5_000);
        assert_eq!(
            parsed,
            vec![
                "a/b/c.txt".to_string(),
                "docs/my guide/read me.md".to_string(),
                "src/main.rs".to_string(),
                "src/日本語/café.rs".to_string(),
            ]
        );

        let capped = parse_git_ls_files_z(raw, 2);
        assert_eq!(capped.len(), 2);
        assert!(parse_git_ls_files_z(b"", 10).is_empty());
        assert!(parse_git_ls_files_z(raw, 0).is_empty());
    }

    #[test]
    fn incremental_reader_skips_submodule_directories_and_keeps_deleted_files() {
        let raw = concat!(
            "100644 45b983be36b73c0788dc9cbcb76cbb80fc7bb057 0\tREADME.md\0",
            "160000 1111111111111111111111111111111111111111 0\tvendor/submod\0",
            "100644 2222222222222222222222222222222222222222 0\tdeleted_tracked.rs\0",
            "nested_repo/\0",
            "untracked.txt\0",
        )
        .as_bytes();
        let stop = std::sync::atomic::AtomicBool::new(false);
        let collected = std::sync::Mutex::new(Vec::new());
        let hit_limit = read_git_ls_files_z_incremental(
            std::io::Cursor::new(raw),
            MAX_WORKSPACE_FILES,
            &stop,
            &collected,
        );
        assert!(!hit_limit);
        let mut out = collected.into_inner().unwrap();
        out.sort();
        assert_eq!(
            out,
            vec![
                "README.md".to_string(),
                "deleted_tracked.rs".to_string(),
                "untracked.txt".to_string(),
            ]
        );
    }

    struct TempGitRepo {
        path: PathBuf,
    }

    impl TempGitRepo {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("mu-git-safety-{tag}-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            let repo = Self { path };
            repo.run_git(&["init", "-q"]);
            repo.run_git(&["config", "user.name", "Mu Test"]);
            repo.run_git(&["config", "user.email", "mu@example.com"]);
            repo.run_git(&["config", "core.autocrlf", "false"]);
            repo
        }

        fn run_git(&self, args: &[&str]) -> String {
            let out = git_cmd()
                .current_dir(&self.path)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).into_owned()
        }

        fn write(&self, rel: &str, content: impl AsRef<[u8]>) {
            let p = self.path.join(rel);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(p, content).unwrap();
        }
    }

    impl Drop for TempGitRepo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn ceiling_guard_stops_discovery_of_an_enclosing_repo() {
        let Some(repo) = new_repo(true) else { return };
        let inner = repo.root.join("inner");
        std::fs::create_dir_all(&inner).unwrap();
        // Control: without the fence the enclosing repository is found.
        assert!(is_git_repo(&inner));
        {
            let _fence = CeilingGuard::set(&repo.root);
            assert!(!is_git_repo(&inner));
            assert!(create_checkpoint(&inner).unwrap().is_none());
        }
        assert!(is_git_repo(&inner));
    }

    /// Same path, compared the way git prints them (forward slashes on Windows, no trailing newline).
    fn same_path(a: &Path, b: &Path) -> bool {
        let canon = |p: &Path| std::fs::canonicalize(p).unwrap();
        canon(a) == canon(b)
    }

    #[test]
    fn git_roots_reports_top_git_dir_and_head_in_every_repo_shape() {
        // Normal repo, called from a subdirectory with spaces and non-ASCII characters.
        let Some(mut repo) = new_repo(true) else { return };
        let root = repo.root.clone();
        let sub = root.join("sub dir").join("é ü");
        std::fs::create_dir_all(&sub).unwrap();
        let head = run(&root, &["rev-parse", "HEAD"]).trim().to_string();
        for dir in [&root, &sub] {
            let (top, git_dir, h) = git_roots(dir).unwrap().expect("work tree");
            assert!(same_path(&top, &root), "{top:?}");
            assert!(same_path(&git_dir, &root.join(".git")), "{git_dir:?}");
            assert!(git_dir.is_absolute() && top.is_absolute());
            assert_eq!(h.as_deref(), Some(head.as_str()));
        }

        // Linked worktree: own toplevel, git dir under the main repo's `.git/worktrees`.
        let wt = add_worktree(&mut repo);
        let (top, git_dir, h) = git_roots(&wt).unwrap().expect("linked worktree");
        assert!(same_path(&top, &wt), "{top:?}");
        assert!(git_dir.starts_with(std::fs::canonicalize(root.join(".git")).unwrap().join("worktrees"))
            || git_dir.to_string_lossy().replace('\\', "/").contains("/.git/worktrees/"), "{git_dir:?}");
        assert_eq!(h.as_deref(), Some(head.as_str()));

        // Inside `.git` there is no work tree.
        assert!(git_roots(&root.join(".git")).unwrap().is_none());

        // Fresh unborn repo: roots are known, head is None (git exits 1 with two lines).
        let Some(unborn) = new_repo(false) else { return };
        let (top, git_dir, h) = git_roots(&unborn.root).unwrap().expect("unborn work tree");
        assert!(same_path(&top, &unborn.root));
        assert!(same_path(&git_dir, &unborn.root.join(".git")));
        assert_eq!(h, None);

        // Not a repository at all: Ok(None), fenced so an enclosing repo cannot be discovered.
        let plain = unborn.base.join("plain dir ünï");
        std::fs::create_dir_all(&plain).unwrap();
        let _fence = CeilingGuard::set(&unborn.base);
        assert!(git_roots(&plain).unwrap().is_none());
    }

    #[test]
    fn concurrent_checkpoint_of_same_repo_is_refused_until_the_first_finishes() {
        let Some(repo) = new_repo(true) else { return };
        let top = git_toplevel(&repo.root).unwrap();
        let held = SnapshotGuard::acquire(top).unwrap();
        let err = create_checkpoint(&repo.root).unwrap_err().to_string();
        assert!(err.contains("still running"), "{err}");
        drop(held);
        assert!(create_checkpoint(&repo.root).unwrap().is_some());
    }

    #[test]
    fn restore_in_empty_unborn_repo_removes_files_created_after_checkpoint() {
        let Some(repo) = new_repo(false) else { return };
        let root = &repo.root;
        let ckpt = create_checkpoint(root).unwrap().expect("checkpoint of empty tree");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(root.join("README.md"), "hi\n").unwrap();

        let report = restore_checkpoint(root, &ckpt).expect("restore must succeed with an empty checkpoint tree");
        assert_eq!(report.removed_files, 2);
        assert!(!root.join("src").exists());
        assert!(!root.join("README.md").exists());
        assert!(root.exists());
    }

    #[test]
    fn snapshot_includes_local_edits_to_skip_worktree_and_assume_unchanged_files() {
        for flag in ["--skip-worktree", "--assume-unchanged"] {
            let Some(repo) = new_repo(true) else { return };
            let root = &repo.root;
            std::fs::write(root.join("b.txt"), "b1\n").unwrap();
            run(root, &["add", "b.txt"]);
            run(root, &["commit", "-q", "-m", "b"]);
            run(root, &["update-index", flag, "a.txt", "b.txt"]);

            std::fs::write(root.join("a.txt"), "local edit\n").unwrap();
            // b.txt is flagged and absent on disk (sparse-checkout style): must not become a deletion.
            std::fs::remove_file(root.join("b.txt")).unwrap();
            let flags_before = run(root, &["ls-files", "-v"]);
            assert!(
                flags_before.lines().any(|l| l.ends_with("a.txt") && !l.starts_with("H")),
                "{flag}: flag not set: {flags_before}"
            );

            let ckpt = create_checkpoint(root).unwrap().expect("checkpoint");
            assert_eq!(
                run(root, &["show", &format!("{ckpt}:a.txt")]),
                "local edit\n",
                "{flag}: snapshot recorded the stale index blob"
            );
            assert_eq!(
                run(root, &["show", &format!("{ckpt}:b.txt")]),
                "b1\n",
                "{flag}: absent flagged file must not be recorded as deleted"
            );
            assert_eq!(run(root, &["ls-files", "-v"]), flags_before, "{flag}: real index flags changed");

            std::fs::write(root.join("a.txt"), "later edit\n").unwrap();
            let report = restore_checkpoint(root, &ckpt).unwrap();
            assert_eq!(
                read(&root.join("a.txt")),
                "local edit\n",
                "{flag}: restore must bring back the checkpointed local edit"
            );
            assert_eq!(
                run(root, &["show", &format!("{}:a.txt", report.pre_revert)]),
                "later edit\n",
                "{flag}: pre-revert snapshot lost the later edit"
            );
            assert_eq!(run(root, &["ls-files", "-v"]).lines().count(), flags_before.lines().count());
            assert!(
                run(root, &["ls-files", "-v"]).lines().any(|l| l.ends_with("a.txt") && !l.starts_with("H")),
                "{flag}: flag lost after restore"
            );
        }
    }

    /// Creates a worktree for `repo` (registered for cleanup) and returns its path.
    fn add_worktree(repo: &mut TempRepo) -> PathBuf {
        let wt = create_worker_worktree(&repo.root, "t").unwrap();
        repo.extra.push(wt.clone());
        wt
    }

    #[test]
    fn a_worktree_gets_the_ignored_files_the_project_lists() {
        let Some(repo) = new_repo(true) else { return };
        let root = &repo.root;
        let put = |rel: &str, text: &str| {
            std::fs::create_dir_all(root.join(rel).parent().unwrap()).unwrap();
            std::fs::write(root.join(rel), text).unwrap();
        };
        put(".gitignore", ".env*\nnode_modules/\nsecret.txt\n");
        run(root, &["add", "."]);
        run(root, &["commit", "-qm", "ignore"]);
        put(".env.local", "KEY=1");
        put("apps/web/.env.local", "KEY=2");
        put("node_modules/pkg/index.js", "x");
        put("node_modules/.cache/big", "x");
        put("node_modules/.prisma/client.js", "x");
        put("secret.txt", "not listed");
        put("notes.txt", "listed, but not ignored");

        let bare = create_worker_worktree(root, "t").unwrap();
        assert!(!bare.join(".env.local").exists(), "nothing comes along without the list");
        prune_worker_worktree(root, &bare);

        put(WORKTREE_INCLUDE, ".env.local\nnode_modules\nnotes.txt\n");
        let wt = create_worker_worktree(root, "t").unwrap();
        let has = |rel: &str| wt.join(rel).is_file();
        assert!(has(".env.local") && has("apps/web/.env.local"));
        assert!(has("node_modules/pkg/index.js") && has("node_modules/.prisma/client.js"));
        assert!(!has("node_modules/.cache/big") && !has("secret.txt") && !has("notes.txt"));
        assert_eq!(worktree_unmerged_work(root, &wt).unwrap(), Vec::<String>::new());

        // The worker's own edits stay in its copy, and removing it leaves the project whole.
        std::fs::write(wt.join(".env.local"), "changed").unwrap();
        std::fs::write(wt.join("node_modules/.prisma/client.js"), "changed").unwrap();
        prune_worker_worktree(root, &wt);
        assert!(!wt.exists());
        assert_eq!(std::fs::read_to_string(root.join(".env.local")).unwrap(), "KEY=1");
        assert_eq!(std::fs::read_to_string(root.join("node_modules/.prisma/client.js")).unwrap(), "x");
        assert_eq!(std::fs::read_to_string(root.join("node_modules/pkg/index.js")).unwrap(), "x");
    }

    #[test]
    fn worktree_unmerged_work_reports_clean_dirty_untracked_and_commits() {
        let Some(mut repo) = new_repo(true) else { return };
        let wt = add_worktree(&mut repo);
        let root = repo.root.clone();

        assert_eq!(worktree_unmerged_work(&root, &wt).unwrap(), Vec::<String>::new());

        std::fs::write(wt.join("a.txt"), "modified\n").unwrap();
        assert_eq!(worktree_unmerged_work(&root, &wt).unwrap(), vec!["a.txt".to_string()]);
        run(&wt, &["checkout", "HEAD", "--", "a.txt"]);

        std::fs::create_dir_all(wt.join("d")).unwrap();
        std::fs::write(wt.join("d/new file.txt"), "n\n").unwrap();
        assert_eq!(
            worktree_unmerged_work(&root, &wt).unwrap(),
            vec!["d/new file.txt".to_string()]
        );

        run(&wt, &["add", "-A"]);
        run(&wt, &["commit", "-q", "-m", "wt commit"]);
        let list = worktree_unmerged_work(&root, &wt).unwrap();
        assert_eq!(list, vec!["(commits not on any branch)".to_string()]);

        // A missing folder is "unknown", never "clean".
        assert!(worktree_unmerged_work(&root, &wt.join("nope")).is_err());
    }

    #[test]
    fn prune_refuses_non_mu_worktree_folders() {
        let Some(repo) = new_repo(true) else { return };
        let victim = repo.base.join("not-a-worktree");
        std::fs::create_dir_all(&victim).unwrap();
        std::fs::write(victim.join("precious.txt"), "data").unwrap();
        prune_worker_worktree(&repo.root, &victim);
        assert!(victim.join("precious.txt").exists());
    }

    #[test]
    fn apply_refuses_to_overwrite_different_untracked_file_and_writes_nothing() {
        let Some(mut repo) = new_repo(true) else { return };
        let wt = add_worktree(&mut repo);
        let root = repo.root.clone();

        std::fs::write(wt.join("a.txt"), "worktree change\n").unwrap();
        std::fs::write(wt.join("n.txt"), "from worktree\n").unwrap();
        std::fs::write(wt.join("same.txt"), "identical\n").unwrap();
        std::fs::write(root.join("n.txt"), "main has its own\n").unwrap();
        std::fs::write(root.join("same.txt"), "identical\n").unwrap();

        let err = apply_worktree_to_main(&root, &wt).unwrap_err().to_string();
        assert!(err.contains("n.txt"), "{err}");
        assert!(!err.contains("same.txt"), "identical files are not conflicts: {err}");
        assert_eq!(read(&root.join("a.txt")), "one\n", "tracked patch must not be applied");
        assert_eq!(read(&root.join("n.txt")), "main has its own\n");
    }

    #[test]
    fn apply_from_subdirectory_leaves_index_unchanged() {
        let Some(mut repo) = new_repo(true) else { return };
        let wt = add_worktree(&mut repo);
        let root = repo.root.clone();
        let sub = root.join("sub dir");
        std::fs::create_dir_all(&sub).unwrap();

        std::fs::write(wt.join("a.txt"), "worktree change\n").unwrap();
        std::fs::create_dir_all(wt.join("pkg/inner")).unwrap();
        std::fs::write(wt.join("pkg/inner/fresh.txt"), "fresh\n").unwrap();
        // Also committed work inside the worktree must be carried over.
        std::fs::write(wt.join("b.txt"), "committed in worktree\n").unwrap();
        run(&wt, &["add", "b.txt"]);
        run(&wt, &["commit", "-q", "-m", "wt"]);

        let before = index_state(&root);
        let msg = apply_worktree_to_main(&sub, &wt).unwrap();
        assert!(msg.contains("Applied"), "{msg}");
        assert!(!msg.contains("3-way"), "{msg}");
        assert_eq!(index_state(&root), before, "index must be untouched by a clean apply");

        assert_eq!(read(&root.join("a.txt")), "worktree change\n");
        assert_eq!(read(&root.join("b.txt")), "committed in worktree\n");
        assert_eq!(read(&root.join("pkg/inner/fresh.txt")), "fresh\n");
        let pre_refs = run(&root, &["for-each-ref", "--format=%(refname)", "refs/mu/pre-apply"]);
        assert_eq!(pre_refs.lines().count(), 1, "pre-apply snapshot should be pinned");
    }

    #[test]
    fn apply_message_lists_new_files_and_skipped_paths() {
        let Some(mut repo) = new_repo(true) else { return };
        let wt = add_worktree(&mut repo);
        let root = repo.root.clone();

        std::fs::write(wt.join("a.txt"), "worktree change\n").unwrap();
        std::fs::write(wt.join("fresh.txt"), "fresh\n").unwrap();
        std::fs::write(wt.join("added.txt"), "added by patch\n").unwrap();
        run(&wt, &["add", "added.txt"]);
        let nested = wt.join("nested-repo");
        std::fs::create_dir_all(&nested).unwrap();
        run(&nested, &["init", "-q"]);
        std::fs::write(nested.join("f.txt"), "x\n").unwrap();

        let msg = apply_worktree_to_main(&root, &wt).unwrap();
        assert_eq!(read(&root.join("fresh.txt")), "fresh\n");
        assert_eq!(read(&root.join("added.txt")), "added by patch\n");
        assert!(msg.contains("copied: fresh.txt"), "{msg}");
        assert!(msg.contains("does NOT delete"), "{msg}");
        assert!(msg.contains("added.txt") && msg.contains("fresh.txt"), "{msg}");
        assert!(msg.contains("NOT copied") && msg.contains("nested-repo/"), "{msg}");
        assert!(!msg.contains("3-way"), "{msg}");
    }

    #[test]
    fn list_helpers_cap_at_twenty() {
        let items: Vec<String> = (0..23).map(|i| format!("f{i}")).collect();
        let s = cap_list(&items);
        assert!(s.contains("f19") && !s.contains("f20") && s.ends_with("+3 more"), "{s}");
        assert_eq!(cap_list(&items[..2]), "f0, f1");
        assert!(skipped_note(&[]).is_empty());
    }

    #[test]
    fn discard_also_pins_staged_version_that_differs() {
        let Some(repo) = new_repo(true) else { return };
        let root = &repo.root;
        std::fs::write(root.join("a.txt"), "staged v2\n").unwrap();
        run(root, &["add", "a.txt"]);
        std::fs::write(root.join("a.txt"), "worktree v3\n").unwrap();

        let res = discard_file_changes(root, "a.txt").unwrap();
        assert_eq!(read(&root.join("a.txt")), "one\n");
        let backup = res.backup_blob_id.expect("worktree backup path");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "worktree v3\n");
        assert!(res.message.contains("cmd /c \"git cat-file -p"), "{}", res.message);
        assert!(res.message.contains("staged version"), "{}", res.message);
        let refs = run(root, &["for-each-ref", "--format=%(objectname)", "refs/mu/discarded"]);
        let contents: Vec<String> = refs
            .lines()
            .map(|b| run(root, &["cat-file", "-p", b]))
            .collect();
        assert_eq!(contents.len(), 1, "{contents:?}");
        assert!(contents.contains(&"staged v2\n".to_string()));

        // Staged == HEAD (nothing extra to save): only the worktree file is backed up.
        std::fs::write(root.join("a.txt"), "another edit\n").unwrap();
        let res = discard_file_changes(root, "a.txt").unwrap();
        assert!(!res.message.contains("staged version"), "{}", res.message);
    }

    #[test]
    fn discard_pins_blob_for_tracked_and_untracked_files() {
        let Some(repo) = new_repo(true) else { return };
        let root = &repo.root;
        std::fs::create_dir_all(root.join("sub dir")).unwrap();
        std::fs::write(root.join("sub dir/t.txt"), "tracked v1\n").unwrap();
        run(root, &["add", "-A"]);
        run(root, &["commit", "-q", "-m", "t"]);

        std::fs::write(root.join("sub dir/t.txt"), "tracked precious edit\n").unwrap();
        let res = discard_file_changes(&root.join("sub dir"), "sub dir/t.txt").unwrap();
        assert_eq!(read(&root.join("sub dir/t.txt")), "tracked v1\n");
        let tracked_backup = res.backup_blob_id.expect("tracked backup path");
        assert_eq!(
            std::fs::read_to_string(&tracked_backup).unwrap(),
            "tracked precious edit\n"
        );

        std::fs::write(root.join("scratch.txt"), "untracked precious\n").unwrap();
        let res = discard_file_changes(root, "scratch.txt").unwrap();
        assert!(!root.join("scratch.txt").exists());
        let untracked_backup = res.backup_blob_id.expect("untracked backup path");
        assert_eq!(
            std::fs::read_to_string(&untracked_backup).unwrap(),
            "untracked precious\n"
        );

        // Safety rails: directories, traversal and absolute paths are refused and nothing is deleted.
        std::fs::create_dir_all(root.join("untracked_dir")).unwrap();
        std::fs::write(root.join("untracked_dir/x.txt"), "x").unwrap();
        assert!(discard_file_changes(root, "untracked_dir").is_err());
        assert!(root.join("untracked_dir/x.txt").exists());
        assert!(discard_file_changes(root, "../outside.txt").is_err());
        assert!(discard_file_changes(root, "C:/Windows/win.ini").is_err());
        assert!(discard_file_changes(root, "/etc/passwd").is_err());
    }

    #[test]
    fn discard_does_not_delete_tracked_file_when_git_index_is_corrupt() {
        let repo = TempGitRepo::new("corrupt-index");
        repo.write("important.txt", "keep me\n");
        repo.run_git(&["add", "important.txt"]);
        repo.run_git(&["commit", "-q", "-m", "init"]);

        repo.write("important.txt", "modified locally\n");
        // Corrupt .git/index so both `git checkout` and `git status`/`ls-files` fail.
        std::fs::write(repo.path.join(".git/index"), b"NOT_A_VALID_GIT_INDEX").unwrap();

        let err = discard_file_changes(&repo.path, "important.txt")
            .expect_err("discard must fail when git index is unreadable");
        assert!(!err.to_string().is_empty());
        assert!(
            repo.path.join("important.txt").is_file(),
            "tracked file must never be deleted when git fails"
        );
        assert_eq!(
            std::fs::read_to_string(repo.path.join("important.txt")).unwrap(),
            "modified locally\n"
        );
    }

    #[test]
    fn discard_removes_positively_confirmed_untracked_file() {
        let repo = TempGitRepo::new("untracked");
        repo.write("tracked.txt", "hello\n");
        repo.run_git(&["add", "tracked.txt"]);
        repo.run_git(&["commit", "-q", "-m", "init"]);

        repo.write("scratch.txt", "temp\n");
        discard_file_changes(&repo.path, "scratch.txt").unwrap();
        assert!(!repo.path.join("scratch.txt").exists());
        assert!(repo.path.join("tracked.txt").is_file());
    }

    #[test]
    fn subfolder_workspace_stage_and_discard_use_repo_root_and_literal_pathspecs() {
        let repo = TempGitRepo::new("sub-literal");
        repo.write("sub/a[1].txt", "orig-bracket\n");
        repo.write("sub/a1.txt", "orig-one\n");
        repo.run_git(&["add", "--", "sub/a[1].txt", "sub/a1.txt"]);
        repo.run_git(&["commit", "-q", "-m", "init"]);

        repo.write("sub/a[1].txt", "mod-bracket\n");
        repo.write("sub/a1.txt", "mod-one\n");

        let sub_dir = repo.path.join("sub");
        let snap = working_tree_snapshot(&sub_dir);
        assert!(snap.repo_root.is_some());
        let action_paths: Vec<&str> = snap
            .metas
            .iter()
            .filter_map(|m| m.action_path.as_deref())
            .collect();
        assert!(action_paths.contains(&"sub/a[1].txt"));
        assert!(action_paths.contains(&"sub/a1.txt"));

        // Stage only the literal bracket file from the subfolder workspace.
        stage_file(&sub_dir, "sub/a[1].txt").unwrap();
        let status_after_stage = query_porcelain_status(&repo.path, &[]).unwrap();
        let bracket_entry = status_after_stage
            .iter()
            .find(|e| e.path == "sub/a[1].txt")
            .unwrap();
        let plain_entry = status_after_stage
            .iter()
            .find(|e| e.path == "sub/a1.txt")
            .unwrap();
        assert_eq!(bracket_entry.index_status, 'M');
        assert_eq!(plain_entry.index_status, ' ');
        assert_eq!(plain_entry.worktree_status, 'M');

        // Discard only the literal bracket file from the subfolder workspace.
        discard_file_changes(&sub_dir, "sub/a[1].txt").unwrap();
        assert_eq!(
            std::fs::read_to_string(repo.path.join("sub/a[1].txt")).unwrap(),
            "orig-bracket\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo.path.join("sub/a1.txt")).unwrap(),
            "mod-one\n"
        );
    }

    #[test]
    fn nul_delimited_action_path_handles_b_slash_and_non_ascii_names() {
        let repo = TempGitRepo::new("b-slash-utf8");
        repo.write("draft b/notes.txt", "orig-draft\n");
        repo.write("notes.txt", "orig-root\n");
        repo.write("café.txt", "orig-cafe\n");
        repo.run_git(&["add", "-A"]);
        repo.run_git(&["commit", "-q", "-m", "init"]);

        repo.write("draft b/notes.txt", "mod-draft\n");
        repo.write("notes.txt", "mod-root\n");
        repo.write("café.txt", "mod-cafe\n");

        let snap = working_tree_snapshot(&repo.path);
        let action_paths: Vec<&str> = snap
            .metas
            .iter()
            .filter_map(|m| m.action_path.as_deref())
            .collect();
        assert!(
            action_paths.contains(&"draft b/notes.txt"),
            "expected exact path 'draft b/notes.txt', got {action_paths:?}"
        );
        assert!(action_paths.contains(&"notes.txt"));
        assert!(
            action_paths.contains(&"café.txt"),
            "expected unescaped UTF-8 path 'café.txt', got {action_paths:?}"
        );

        // Discarding `draft b/notes.txt` must restore that file and leave root `notes.txt` modified.
        discard_file_changes(&repo.path, "draft b/notes.txt").unwrap();
        assert_eq!(
            std::fs::read_to_string(repo.path.join("draft b/notes.txt")).unwrap(),
            "orig-draft\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo.path.join("notes.txt")).unwrap(),
            "mod-root\n"
        );

        // Staging the non-ASCII path must succeed using the exact unescaped path.
        stage_file(&repo.path, "café.txt").unwrap();
        let status = query_porcelain_status(&repo.path, &["café.txt"]).unwrap();
        assert_eq!(status.len(), 1);
        assert_eq!(status[0].index_status, 'M');
    }

    #[test]
    fn discard_handles_staged_added_and_staged_rename_and_rejects_unsafe_status() {
        let repo = TempGitRepo::new("added-rename");
        repo.write("old_name.txt", "original\n");
        repo.run_git(&["add", "old_name.txt"]);
        repo.run_git(&["commit", "-q", "-m", "init"]);

        // 1. Staged newly added file
        repo.write("brand_new.txt", "new content\n");
        repo.run_git(&["add", "brand_new.txt"]);
        let snap_add = working_tree_snapshot(&repo.path);
        let add_meta = snap_add
            .metas
            .iter()
            .find(|m| m.action_path.as_deref() == Some("brand_new.txt"))
            .expect("staged added file in snapshot");
        assert_eq!(add_meta.status, GitFileStatus::Added);

        discard_file_changes_with_status(&repo.path, "brand_new.txt", Some(&add_meta.status))
            .unwrap();
        assert!(!repo.path.join("brand_new.txt").exists());
        assert!(query_porcelain_status(&repo.path, &[]).unwrap().is_empty());

        // 2. Staged rename (with both paths tracked)
        repo.run_git(&["mv", "old_name.txt", "new_name.txt"]);
        let snap_ren = working_tree_snapshot(&repo.path);
        let ren_meta = snap_ren
            .metas
            .iter()
            .find(|m| m.action_path.as_deref() == Some("new_name.txt"))
            .expect("staged rename in snapshot");
        assert_eq!(
            ren_meta.status,
            GitFileStatus::Renamed {
                old_path: "old_name.txt".into()
            }
        );
        assert!(ren_meta.display_label.contains("old_name.txt"));
        assert!(ren_meta.display_label.contains("new_name.txt"));

        discard_file_changes_with_status(&repo.path, "new_name.txt", Some(&ren_meta.status))
            .unwrap();
        assert!(repo.path.join("old_name.txt").is_file());
        assert_eq!(
            std::fs::read_to_string(repo.path.join("old_name.txt")).unwrap(),
            "original\n"
        );
        assert!(!repo.path.join("new_name.txt").exists());
        assert!(query_porcelain_status(&repo.path, &[]).unwrap().is_empty());

        // 3. Unsafe status is rejected without touching the file.
        repo.write("old_name.txt", "edited\n");
        let unsafe_status = GitFileStatus::Other("unmerged conflict".into());
        assert!(unsafe_status.discard_disabled_reason().is_some());
        assert!(
            discard_file_changes_with_status(&repo.path, "old_name.txt", Some(&unsafe_status))
                .is_err()
        );
        assert_eq!(
            std::fs::read_to_string(repo.path.join("old_name.txt")).unwrap(),
            "edited\n"
        );
    }

    #[test]
    fn binary_diff_preserves_index_object_ids() {
        let v1 = "\
diff --git a/assets/icon.png b/assets/icon.png
index 1111111..2222222 100644
Binary files a/assets/icon.png and b/assets/icon.png differ
";
        let v2 = "\
diff --git a/assets/icon.png b/assets/icon.png
index 1111111..3333333 100644
Binary files a/assets/icon.png and b/assets/icon.png differ
";
        let d1 = parse_unified_diff(v1);
        let d2 = parse_unified_diff(v2);
        assert_eq!(binary_index_ids(&d1[0]), Some("1111111..2222222"));
        assert_eq!(binary_index_ids(&d2[0]), Some("1111111..3333333"));
        assert_ne!(binary_index_ids(&d1[0]), binary_index_ids(&d2[0]));
    }

    #[test]
    fn discard_rename_refuses_to_overwrite_existing_file_at_original_path() {
        let repo = TempGitRepo::new("rename-overwrite");
        repo.write("a.txt", "original a\n");
        repo.run_git(&["add", "a.txt"]);
        repo.run_git(&["commit", "-q", "-m", "init"]);

        repo.run_git(&["mv", "a.txt", "b.txt"]);
        repo.write("a.txt", "brand new untracked a\n");

        let snap = working_tree_snapshot(&repo.path);
        let ren_meta = snap
            .metas
            .iter()
            .find(|m| m.action_path.as_deref() == Some("b.txt"))
            .expect("rename destination in snapshot");
        assert_eq!(
            ren_meta.status,
            GitFileStatus::Renamed {
                old_path: "a.txt".into()
            }
        );

        let err = discard_file_changes_with_status(&repo.path, "b.txt", Some(&ren_meta.status))
            .expect_err("discard rename must refuse when a file already exists at original path");
        assert!(
            err.to_string()
                .contains("A file already exists at a.txt; discard would overwrite it"),
            "unexpected error: {err}"
        );
        assert_eq!(
            std::fs::read_to_string(repo.path.join("a.txt")).unwrap(),
            "brand new untracked a\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo.path.join("b.txt")).unwrap(),
            "original a\n"
        );
    }

    #[test]
    fn discard_deleted_file_refuses_to_overwrite_recreated_file() {
        let repo = TempGitRepo::new("deleted-recreated");
        repo.write("a.txt", "original a\n");
        repo.write("ignored_del.txt", "original ignored\n");
        repo.run_git(&["add", "a.txt", "ignored_del.txt"]);
        repo.run_git(&["commit", "-q", "-m", "init"]);

        // Case 1: `git rm a.txt` + recreate `a.txt` produces both `D  a.txt` and `?? a.txt`.
        repo.run_git(&["rm", "-q", "a.txt"]);
        repo.write("a.txt", "recreated untracked a\n");

        let err_with_status =
            discard_file_changes_with_status(&repo.path, "a.txt", Some(&GitFileStatus::Deleted))
                .expect_err("discard must refuse when porcelain has D and ?? for the same path");
        assert!(
            err_with_status
                .to_string()
                .contains("A file already exists at a.txt; discard would overwrite it"),
            "unexpected error: {err_with_status}"
        );
        let err_no_status = discard_file_changes(&repo.path, "a.txt")
            .expect_err("discard without expected status must also refuse multiple porcelain entries");
        assert!(
            err_no_status
                .to_string()
                .contains("A file already exists at a.txt; discard would overwrite it"),
            "unexpected error: {err_no_status}"
        );
        assert_eq!(
            std::fs::read_to_string(repo.path.join("a.txt")).unwrap(),
            "recreated untracked a\n"
        );

        // Case 2: `git rm` + recreated file that is gitignored (no `??` entry, only `D ` + file on disk).
        repo.write(".gitignore", "ignored_del.txt\n");
        repo.run_git(&["rm", "-q", "ignored_del.txt"]);
        repo.write("ignored_del.txt", "recreated ignored\n");
        let err_ignored = discard_file_changes_with_status(
            &repo.path,
            "ignored_del.txt",
            Some(&GitFileStatus::Deleted),
        )
        .expect_err("discard must refuse via symlink_metadata when recreated file is gitignored");
        assert!(
            err_ignored
                .to_string()
                .contains("A file already exists at ignored_del.txt; discard would overwrite it"),
            "unexpected error: {err_ignored}"
        );
        assert_eq!(
            std::fs::read_to_string(repo.path.join("ignored_del.txt")).unwrap(),
            "recreated ignored\n"
        );
    }

    #[test]
    fn mismatched_diff_and_name_status_disables_only_unpaired_without_hiding_swap() {
        let repo = TempGitRepo::new("diff-ns-mismatch");
        repo.write("alpha.txt", "a1\n");
        repo.write("beta.txt", "b1\n");
        repo.write("same.txt", "s1\n");
        repo.run_git(&["add", "-A"]);
        repo.run_git(&["commit", "-q", "-m", "init"]);

        // Capture `git diff HEAD` while alpha.txt + same.txt are modified.
        repo.write("alpha.txt", "a2\n");
        repo.write("same.txt", "s2\n");
        let raw_diff = repo.run_git(&[
            "-c",
            "core.quotepath=false",
            "-c",
            "diff.noprefix=false",
            "-c",
            "diff.mnemonicPrefix=false",
            "-c",
            "diff.srcPrefix=a/",
            "-c",
            "diff.dstPrefix=b/",
            "diff",
            "HEAD",
            "--no-color",
            "--no-ext-diff",
            "--unified=3",
        ]);

        // Mutate working tree before `--name-status -z`: revert alpha.txt and modify beta.txt
        // so both outputs still have exactly 2 files, with index 0 swapped.
        repo.run_git(&["checkout", "HEAD", "--", "alpha.txt"]);
        repo.write("beta.txt", "b2\n");
        let ns_out = git_cmd()
            .current_dir(&repo.path)
            .args(["diff", "HEAD", "--name-status", "-z"])
            .output()
            .unwrap();
        assert!(ns_out.status.success());
        let ns_entries = parse_name_status_z(&ns_out.stdout);
        assert_eq!(ns_entries.len(), 2);

        let (diffs, metas) = pair_diffs_with_metadata(
            &raw_diff,
            &ns_entries,
            &std::collections::HashSet::new(),
        );
        // alpha.txt (unpaired section), same.txt (exact pair), beta.txt (unpaired metadata entry).
        assert_eq!(diffs.len(), 3);
        assert_eq!(metas.len(), 3);

        // The swapped diff must keep its own parsed path (`alpha.txt`), never overwritten to `beta.txt`,
        // and have its actions disabled.
        assert_eq!(diffs[0].path, "alpha.txt");
        assert_eq!(metas[0].display_label, "alpha.txt");
        assert_eq!(metas[0].action_path, None);
        assert_eq!(
            metas[0].discard_disabled_reason().as_deref(),
            Some(PAIRING_MISMATCH_REASON)
        );
        assert_eq!(
            metas[0].stage_disabled_reason().as_deref(),
            Some(PAIRING_MISMATCH_REASON)
        );

        // `same.txt` paired with certainty and keeps its actions.
        assert_eq!(diffs[1].path, "same.txt");
        assert_eq!(metas[1].action_path.as_deref(), Some("same.txt"));
        assert!(metas[1].discard_disabled_reason().is_none());
        assert!(metas[1].stage_disabled_reason().is_none());

        // `beta.txt` had no diff section, so it is shown with actions disabled.
        assert_eq!(diffs[2].path, "beta.txt");
        assert_eq!(metas[2].display_label, "beta.txt");
        assert_eq!(metas[2].action_path, None);
        assert_eq!(
            metas[2].discard_disabled_reason().as_deref(),
            Some(PAIRING_MISMATCH_REASON)
        );
    }

    #[test]
    fn discard_backs_up_modified_file_as_dangling_blob_with_undo_notice() {
        let repo = TempGitRepo::new("backup-blob");
        repo.write("notes.txt", "committed v1\n");
        repo.write("rename_src.txt", "rename orig\n");
        repo.run_git(&["add", "-A"]);
        repo.run_git(&["commit", "-q", "-m", "init"]);

        // 1. Modified regular file: backup blob matches discarded working-tree contents.
        repo.write("notes.txt", "unsaved work v2\r\n");
        let res = discard_file_changes_with_status(
            &repo.path,
            "notes.txt",
            Some(&GitFileStatus::Modified),
        )
        .unwrap();
        let blob_id = res
            .backup_blob_id
            .as_deref()
            .expect("modified file discard must return backup path");
        assert_eq!(res.message, format!("Discarded notes.txt. Backup: {blob_id}"));
        assert_eq!(
            std::fs::read_to_string(repo.path.join("notes.txt")).unwrap(),
            "committed v1\n"
        );
        // Byte-exact, including CRLF that git filters would have rewritten.
        assert_eq!(std::fs::read(blob_id).unwrap(), b"unsaved work v2\r\n");

        // 2. Discarding a deletion needs no backup blob.
        std::fs::remove_file(repo.path.join("notes.txt")).unwrap();
        let del_res = discard_file_changes_with_status(
            &repo.path,
            "notes.txt",
            Some(&GitFileStatus::Deleted),
        )
        .unwrap();
        assert_eq!(del_res.backup_blob_id, None);
        assert_eq!(
            std::fs::read_to_string(repo.path.join("notes.txt")).unwrap(),
            "committed v1\n"
        );

        // 3. Discarding a rename backs up the destination file.
        repo.run_git(&["mv", "rename_src.txt", "rename_dst.txt"]);
        repo.write("rename_dst.txt", "rename dst edited\n");
        let ren_res = discard_file_changes_with_status(
            &repo.path,
            "rename_dst.txt",
            Some(&GitFileStatus::Renamed {
                old_path: "rename_src.txt".into(),
            }),
        )
        .unwrap();
        let ren_blob = ren_res
            .backup_blob_id
            .as_deref()
            .expect("rename discard must back up destination file");
        assert_eq!(std::fs::read_to_string(ren_blob).unwrap(), "rename dst edited\n");
        assert!(repo.path.join("rename_src.txt").is_file());
        assert!(!repo.path.join("rename_dst.txt").exists());
    }

    #[test]
    fn discard_refuses_and_leaves_file_untouched_when_hash_object_fails() {
        let repo = TempGitRepo::new("backup-fail");
        repo.write("notes.txt", "committed v1\n");
        repo.run_git(&["add", "notes.txt"]);
        repo.run_git(&["commit", "-q", "-m", "init"]);

        repo.write("notes.txt", "precious edit that must survive\n");
        // A regular file where the backup folder should be makes the copy fail
        // while `git status` still succeeds.
        std::fs::write(repo.path.join(".git/mu-discard-backups"), b"block").unwrap();

        let err = discard_file_changes_with_status(
            &repo.path,
            "notes.txt",
            Some(&GitFileStatus::Modified),
        )
        .expect_err("discard must refuse when git hash-object -w fails");
        assert!(
            err.to_string().contains("backup failed"),
            "unexpected error: {err}"
        );
        assert_eq!(
            std::fs::read_to_string(repo.path.join("notes.txt")).unwrap(),
            "precious edit that must survive\n"
        );
    }

    #[test]
    fn discard_rename_checks_dst_vacancy_before_restoring_orig() {
        let repo = TempGitRepo::new("rename-order");
        repo.write("orig.txt", "orig head line 1\norig head line 2\n");
        repo.write("dst/sub.txt", "dst sub head\n");
        repo.run_git(&["add", "-A"]);
        repo.run_git(&["commit", "-q", "-m", "init"]);

        // Stage rename orig.txt -> dst (replacing path `dst` that exists in HEAD as a tree),
        // then delete `dst` in the working tree and place a directory at `dst` so porcelain is
        // `RD dst` (orig_path = orig.txt) while `dst` exists in HEAD and is occupied on disk.
        repo.run_git(&["rm", "-rq", "dst"]);
        repo.run_git(&["mv", "orig.txt", "dst"]);
        std::fs::remove_file(repo.path.join("dst")).unwrap();
        std::fs::create_dir(repo.path.join("dst")).unwrap();
        repo.write("dst/keep.txt", "keep dir contents\n");

        let before = query_porcelain_status(&repo.path, &["orig.txt", "dst"]).unwrap();
        assert!(
            before.iter().any(|e| e.path == "dst"
                && e.index_status == 'R'
                && e.worktree_status == 'D'
                && e.orig_path.as_deref() == Some("orig.txt")),
            "expected RD dst (from orig.txt) before discard, got {before:?}"
        );
        assert!(path_exists_in_head(&repo.path, "dst").unwrap());
        assert!(!repo.path.join("orig.txt").exists());

        let err = discard_file_changes_with_status(
            &repo.path,
            "dst",
            Some(&GitFileStatus::Renamed {
                old_path: "orig.txt".into(),
            }),
        )
        .expect_err("discard rename must refuse when dst is occupied");
        assert!(
            err.to_string()
                .contains("A file already exists at dst; discard would overwrite it"),
            "unexpected error: {err}"
        );

        // Both paths must be untouched: orig.txt must NOT have been restored, and dst remains intact.
        assert!(
            !repo.path.join("orig.txt").exists(),
            "orig.txt must not be restored when dst vacancy check fails"
        );
        assert!(repo.path.join("dst").is_dir());
        assert_eq!(
            std::fs::read_to_string(repo.path.join("dst/keep.txt")).unwrap(),
            "keep dir contents\n"
        );
        let after = query_porcelain_status(&repo.path, &["orig.txt", "dst"]).unwrap();
        assert_eq!(after, before);
    }

    #[test]
    fn type_change_and_copy_disable_only_affected_files_while_normal_keeps_actions() {
        // 1. Hand-written fixture covering two-section `T`, `C`, normal `M`, and unpaired entries.
        let patch = "\
diff --git a/normal.txt b/normal.txt
index 1111111..2222222 100644
--- a/normal.txt
+++ b/normal.txt
@@ -1 +1 @@
-old
+new
diff --git a/switched.txt b/switched.txt
deleted file mode 100644
index 3333333..0000000
--- a/switched.txt
+++ /dev/null
@@ -1 +0,0 @@
-regular body
diff --git a/switched.txt b/switched.txt
new file mode 120000
index 0000000..4444444
--- /dev/null
+++ b/switched.txt
@@ -0,0 +1 @@
+target.txt
\\ No newline at end of file
diff --git a/normal.txt b/copied.txt
similarity index 100%
copy from normal.txt
copy to copied.txt
";
        let ns_raw = b"M\0normal.txt\0T\0switched.txt\0C100\0normal.txt\0copied.txt\0";
        let ns_entries = parse_name_status_z(ns_raw);
        let (diffs, metas) =
            pair_diffs_with_metadata(patch, &ns_entries, &std::collections::HashSet::new());

        assert_eq!(diffs.len(), 3);
        assert_eq!(metas.len(), 3);

        // Normal file keeps its action path and enabled actions.
        assert_eq!(diffs[0].path, "normal.txt");
        assert_eq!(metas[0].action_path.as_deref(), Some("normal.txt"));
        assert_eq!(metas[0].status, GitFileStatus::Modified);
        assert!(metas[0].stage_disabled_reason().is_none());
        assert!(metas[0].discard_disabled_reason().is_none());

        // Type-changed file merges both consecutive sections into one entry with exact tooltip.
        assert_eq!(diffs[1].path, "switched.txt");
        assert_eq!(diffs[1].removed, 1);
        assert_eq!(diffs[1].added, 1);
        assert_eq!(count_file_diff_hunks(&diffs[1]), 2);
        assert_eq!(metas[1].action_path, None);
        assert_eq!(
            metas[1].stage_disabled_reason().as_deref(),
            Some("type change: use git directly")
        );
        assert_eq!(
            metas[1].discard_disabled_reason().as_deref(),
            Some("type change: use git directly")
        );

        // Copied file is disabled without breaking normal.txt.
        assert_eq!(diffs[2].path, "copied.txt");
        assert_eq!(metas[2].action_path, None);
        assert!(metas[2].stage_disabled_reason().is_some());
        assert!(metas[2].discard_disabled_reason().is_some());

        // 2. Live repo check with a real symlink type change + custom src/dst prefixes configured.
        let repo = TempGitRepo::new("type-change-live");
        repo.write("normal.txt", "v1\n");
        repo.write("target.txt", "target\n");
        repo.write("switched.txt", "regular file\n");
        repo.run_git(&["add", "-A"]);
        repo.run_git(&["commit", "-q", "-m", "init"]);

        // Configure custom diff prefixes to verify run_diff_pair overrides them to a/ and b/.
        repo.run_git(&["config", "diff.srcPrefix", "old/"]);
        repo.run_git(&["config", "diff.dstPrefix", "new/"]);

        repo.write("normal.txt", "v2\n");
        std::fs::remove_file(repo.path.join("switched.txt")).unwrap();

        #[cfg(windows)]
        let symlink_res = std::os::windows::fs::symlink_file("target.txt", repo.path.join("switched.txt"));
        #[cfg(unix)]
        let symlink_res = std::os::unix::fs::symlink("target.txt", repo.path.join("switched.txt"));

        match symlink_res {
            Ok(()) => {
                let snap = working_tree_snapshot(&repo.path);
                let normal_idx = snap
                    .diffs
                    .iter()
                    .position(|d| d.path == "normal.txt")
                    .expect("normal.txt in snapshot");
                assert_eq!(snap.metas[normal_idx].action_path.as_deref(), Some("normal.txt"));
                assert!(snap.metas[normal_idx].stage_disabled_reason().is_none());
                assert!(snap.metas[normal_idx].discard_disabled_reason().is_none());

                let switched_positions: Vec<usize> = snap
                    .diffs
                    .iter()
                    .enumerate()
                    .filter_map(|(i, d)| (d.path == "switched.txt").then_some(i))
                    .collect();
                assert_eq!(
                    switched_positions.len(),
                    1,
                    "two type-change diff sections must merge into one display entry"
                );
                let sw_meta = &snap.metas[switched_positions[0]];
                assert_eq!(sw_meta.action_path, None);
                assert_eq!(
                    sw_meta.stage_disabled_reason().as_deref(),
                    Some("type change: use git directly")
                );
                assert_eq!(
                    sw_meta.discard_disabled_reason().as_deref(),
                    Some("type change: use git directly")
                );
            }
            Err(err) => {
                eprintln!(
                    "Skipping live symlink type-change check on this platform ({err}); \
                     fixture pairing test above verified two-section T merging."
                );
                // Restore switched.txt and still verify custom srcPrefix/dstPrefix override on normal.txt.
                repo.run_git(&["checkout", "HEAD", "--", "switched.txt"]);
                let snap = working_tree_snapshot(&repo.path);
                assert_eq!(snap.metas.len(), 1);
                assert_eq!(snap.metas[0].action_path.as_deref(), Some("normal.txt"));
            }
        }
    }

    #[test]
    fn snapshot_detects_unmerged_file_with_untracked_files_present() {
        let repo = TempGitRepo::new("unmerged-no-untracked");
        repo.write("conflict.txt", "base\n");
        repo.run_git(&["add", "conflict.txt"]);
        repo.run_git(&["commit", "-q", "-m", "base"]);

        repo.run_git(&["checkout", "-q", "-b", "side"]);
        repo.write("conflict.txt", "side\n");
        repo.run_git(&["commit", "-q", "-am", "side"]);

        repo.run_git(&["checkout", "-q", "-"]);
        repo.write("conflict.txt", "main\n");
        repo.run_git(&["commit", "-q", "-am", "main"]);

        let merge_out = git_cmd()
            .current_dir(&repo.path)
            .args(["merge", "side"])
            .output()
            .unwrap();
        assert!(!merge_out.status.success());

        // Populate untracked files to verify `--untracked-files=no` ignores them yet still
        // detects unmerged conflicts.
        repo.write("untracked_top.txt", "noise\n");
        repo.write("nested/untracked_deep.txt", "more noise\n");

        let no_untracked =
            query_porcelain_status_with_untracked(&repo.path, &[], "--untracked-files=no")
                .unwrap();
        assert!(no_untracked.iter().all(|e| e.index_status != '?'));
        assert!(
            no_untracked
                .iter()
                .any(|e| e.path == "conflict.txt" && is_porcelain_unmerged(e))
        );

        let snap = working_tree_snapshot(&repo.path);
        let conflict_meta = snap
            .metas
            .iter()
            .find(|m| m.action_path.as_deref() == Some("conflict.txt"))
            .expect("conflicted file must still be detected in snapshot");
        assert!(conflict_meta.status.is_unmerged());
        assert!(conflict_meta.stage_disabled_reason().is_some());
        assert!(conflict_meta.discard_disabled_reason().is_some());
    }

    #[test]
    fn conflicted_file_is_marked_unmerged_with_stage_and_discard_disabled() {
        let repo = TempGitRepo::new("conflict-unmerged");
        repo.write("conflict.txt", "base line\n");
        repo.run_git(&["add", "conflict.txt"]);
        repo.run_git(&["commit", "-q", "-m", "base"]);

        repo.run_git(&["checkout", "-q", "-b", "side"]);
        repo.write("conflict.txt", "side change\n");
        repo.run_git(&["commit", "-q", "-am", "side"]);

        repo.run_git(&["checkout", "-q", "-"]);
        repo.write("conflict.txt", "main change\n");
        repo.run_git(&["commit", "-q", "-am", "main"]);

        let merge_out = git_cmd()
            .current_dir(&repo.path)
            .args(["merge", "side"])
            .output()
            .unwrap();
        assert!(
            !merge_out.status.success(),
            "expected merge conflict when merging diverging edits"
        );

        let snap = working_tree_snapshot(&repo.path);
        let conflict_meta = snap
            .metas
            .iter()
            .find(|m| m.action_path.as_deref() == Some("conflict.txt"))
            .expect("conflicted file must appear in snapshot");
        assert_eq!(
            conflict_meta.status,
            GitFileStatus::Other("unmerged conflict".into())
        );
        assert!(conflict_meta.discard_disabled_reason().is_some());
        assert!(conflict_meta.stage_disabled_reason().is_some());

        assert!(stage_file(&repo.path, "conflict.txt").is_err());
        assert!(
            discard_file_changes_with_status(
                &repo.path,
                "conflict.txt",
                Some(&conflict_meta.status)
            )
            .is_err()
        );
    }

    #[test]
    fn index_flag_scanner_detects_flagged_entries_and_accepts_clean_v2_and_v3() {
        let repo = TempGitRepo::new("idx-flags");
        repo.write("a.txt", "alpha\n");
        repo.write("sub/b.txt", "beta\n");
        repo.run_git(&["add", "-A"]);
        repo.run_git(&["commit", "-q", "-m", "init"]);

        let head = head_sha(&repo.path).expect("head sha");
        let idx_path = repo.path.join(".git").join("index");

        // Clean v2 index: fast path skips `git ls-files -v -z`.
        let clean = std::fs::read(&idx_path).unwrap();
        assert!(!index_needs_flag_clear(&clean, Some(&head)));
        // Unborn HEAD and truncated bytes conservatively fall back.
        assert!(index_needs_flag_clear(&clean, None));
        assert!(index_needs_flag_clear(&clean[..clean.len().min(16)], Some(&head)));

        // assume-unchanged sets CE_VALID (0x8000): must fall back to clear_worktree_flags.
        repo.run_git(&["update-index", "--assume-unchanged", "a.txt"]);
        assert!(index_needs_flag_clear(
            &std::fs::read(&idx_path).unwrap(),
            Some(&head)
        ));
        repo.run_git(&["update-index", "--no-assume-unchanged", "a.txt"]);
        assert!(!index_needs_flag_clear(
            &std::fs::read(&idx_path).unwrap(),
            Some(&head)
        ));

        // skip-worktree upgrades index to v3 and sets CE_SKIP_WORKTREE: must fall back.
        repo.run_git(&["update-index", "--skip-worktree", "sub/b.txt"]);
        assert!(index_needs_flag_clear(
            &std::fs::read(&idx_path).unwrap(),
            Some(&head)
        ));
        repo.run_git(&["update-index", "--no-skip-worktree", "sub/b.txt"]);
        assert!(!index_needs_flag_clear(
            &std::fs::read(&idx_path).unwrap(),
            Some(&head)
        ));

        // intent-to-add (`git add -N`) uses v3 extended flags WITHOUT skip-worktree: clean fast path.
        repo.write("ita.txt", "pending\n");
        repo.run_git(&["add", "-N", "ita.txt"]);
        assert!(!index_needs_flag_clear(
            &std::fs::read(&idx_path).unwrap(),
            Some(&head)
        ));
    }

    #[test]
    fn index_flag_scanner_falls_back_on_split_index_and_mandatory_extensions() {
        let repo = TempGitRepo::new("idx-split-ext");
        repo.write("a.txt", "alpha\n");
        repo.run_git(&["add", "-A"]);
        repo.run_git(&["commit", "-q", "-m", "init"]);

        let head = head_sha(&repo.path).expect("head sha");
        let idx_path = repo.path.join(".git").join("index");

        // Real split index uses lowercase `link` extension (not `LINK`) and must fall back.
        repo.run_git(&["update-index", "--split-index"]);
        let split_bytes = std::fs::read(&idx_path).unwrap();
        assert!(split_bytes.windows(4).any(|w| w == b"link"));
        assert!(index_needs_flag_clear(&split_bytes, Some(&head)));
        repo.run_git(&["update-index", "--no-split-index"]);
        assert!(!index_needs_flag_clear(
            &std::fs::read(&idx_path).unwrap(),
            Some(&head)
        ));

        // Synthetic v2 index with an extension: uppercase optional passes; any lowercase
        // (mandatory) extension falls back.
        let sha1_head = "0".repeat(40);
        let with_ext = |sig: &[u8; 4]| {
            let mut buf = Vec::with_capacity(40);
            buf.extend_from_slice(b"DIRC\0\0\0\x02\0\0\0\0");
            buf.extend_from_slice(sig);
            buf.extend_from_slice(&0u32.to_be_bytes());
            buf.extend_from_slice(&[0u8; 20]);
            buf
        };
        assert!(!index_needs_flag_clear(&with_ext(b"TREE"), Some(&sha1_head)));
        assert!(index_needs_flag_clear(&with_ext(b"link"), Some(&sha1_head)));
        assert!(index_needs_flag_clear(&with_ext(b"sdir"), Some(&sha1_head)));
        assert!(index_needs_flag_clear(&with_ext(b"xext"), Some(&sha1_head)));
    }

    #[test]
    fn two_phase_checkpoint_isolates_snapshot_from_immediate_worktree_edits() {
        let repo = TempGitRepo::new("two-phase-ckpt");
        repo.write("tracked.txt", "v1\n");
        repo.run_git(&["add", "-A"]);
        repo.run_git(&["commit", "-q", "-m", "init"]);

        // Pre-turn working tree state (tracked edit + untracked file).
        repo.write("tracked.txt", "pre-turn-edit\n");
        repo.write("untracked.txt", "keep-me\n");

        // Phase 1 barrier: hashes pre-turn state into `.git/objects` + private temp index.
        let roots = inspect_repo_roots(&repo.path)
            .unwrap()
            .expect("repo roots");
        let staged = stage_checkpoint_in_roots(roots).unwrap();

        // Simulate agent immediately mutating/deleting/creating files BEFORE Phase 2 runs!
        repo.write("tracked.txt", "agent-mutated\n");
        std::fs::remove_file(repo.path.join("untracked.txt")).unwrap();
        repo.write("agent_new.txt", "created-by-agent\n");

        // Phase 2 finalizes using only the private temp index and immutable objects.
        let ckpt = staged.finalize().unwrap();

        // Restoring the checkpoint must reproduce the exact pre-turn state.
        let report = restore_checkpoint(&repo.path, &ckpt).unwrap();
        assert!(!report.legacy);
        assert_eq!(report.removed_files, 1);
        assert_eq!(
            std::fs::read_to_string(repo.path.join("tracked.txt")).unwrap(),
            "pre-turn-edit\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo.path.join("untracked.txt")).unwrap(),
            "keep-me\n"
        );
        assert!(!repo.path.join("agent_new.txt").exists());
    }

    #[test]
    fn raw_working_tree_diff_matches_working_tree_snapshot_across_states() {
        // 1. Unborn HEAD (staged-only, then unstaged).
        let unborn = TempGitRepo::new("raw-diff-unborn");
        unborn.write("new.txt", "hello\n");
        unborn.run_git(&["add", "new.txt"]);
        let roots_u = inspect_repo_roots(&unborn.path).unwrap().unwrap();
        assert!(roots_u.head.is_none());
        assert_eq!(
            working_tree_raw_diff(&unborn.path),
            working_tree_snapshot(&unborn.path).raw
        );
        assert_eq!(
            raw_working_tree_diff_in_root(&roots_u.top, Some(false)),
            working_tree_snapshot(&unborn.path).raw
        );

        // 2. Normal repo with HEAD, subdir, and `diff.relative=true` configured.
        let repo = TempGitRepo::new("raw-diff-subdir");
        repo.write("sub/file.txt", "line1\n");
        repo.run_git(&["add", "-A"]);
        repo.run_git(&["commit", "-q", "-m", "init"]);
        repo.run_git(&["config", "diff.relative", "true"]);
        repo.write("sub/file.txt", "line1\nline2\n");

        let sub = repo.path.join("sub");
        let snap = working_tree_snapshot(&sub);
        assert!(snap.raw.contains("a/sub/file.txt"));
        assert_eq!(working_tree_raw_diff(&sub), snap.raw);
        let roots = inspect_repo_roots(&sub).unwrap().unwrap();
        assert_eq!(
            raw_working_tree_diff_in_root(&roots.top, Some(true)),
            snap.raw
        );
        assert_eq!(
            list_porcelain_changes_in_root(&roots.top),
            list_porcelain_changes(&sub)
        );
    }

    /// Reproducible offline latency benchmark comparing legacy sequential pre-turn / post-turn
    /// git barriers against the optimized shared-roots + two-phase checkpoint + raw-diff paths.
    /// Run with: `cargo test --bin mu git::tests::bench_pre_turn_and_snapshot_git_latency -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_pre_turn_and_snapshot_git_latency() {
        use std::time::Instant;

        let repo = TempGitRepo::new("bench-preturn");
        for i in 0..200 {
            repo.write(
                &format!("pkg_{}/mod_{}.rs", i / 20, i),
                format!("pub fn f_{i}() -> usize {{ {i} }}\n"),
            );
        }
        repo.run_git(&["add", "-A"]);
        repo.run_git(&["commit", "-q", "-m", "seed 200 files"]);
        // Dirty 5 files + 2 untracked files to model an active workspace turn.
        for i in 0..5 {
            repo.write(
                &format!("pkg_0/mod_{i}.rs"),
                format!("pub fn f_{i}() -> usize {{ {} }}\n", i + 100),
            );
        }
        repo.write("scratch_a.txt", "untracked a\n");
        repo.write("scratch_b.txt", "untracked b\n");

        let root = &repo.path;
        let iters = 5usize;

        // Legacy pre-turn barrier: `is_git_repo` -> (`working_tree_diff` || `list_porcelain_changes`)
        // concurrently with synchronous `create_checkpoint` (including `ls-files -v -z` + `write-tree` +
        // `commit-tree` + `update-ref`).
        let legacy_working_tree_snapshot = || {
            let top = resolve_repo_root(root).unwrap();
            let _ = has_head_commit(&top);
            let _ = build_diff_cmd(
                &top,
                &["diff", "HEAD", "--no-color", "--no-ext-diff", "--unified=3"],
            )
            .output();
            let _ = build_ns_cmd(&top, &["diff", "HEAD", "--name-status", "-z"]).output();
            let _ = query_porcelain_status_with_untracked(&top, &[], "--untracked-files=no");
        };

        let mut legacy_pre_ms = Vec::with_capacity(iters);
        for _ in 0..iters {
            let t0 = Instant::now();
            std::thread::scope(|s| {
                let fp = s.spawn(|| {
                    assert!(is_git_repo(root));
                    std::thread::scope(|s2| {
                        let t_porc = s2.spawn(|| list_porcelain_changes(root));
                        legacy_working_tree_snapshot();
                        let _ = t_porc.join().unwrap();
                    });
                });
                let ckpt = s.spawn(|| {
                    let (top, git_dir, head) = git_roots(root).unwrap().unwrap();
                    let tmp_idx = git_dir.join(format!("bench-legacy-{}.index", uuid::Uuid::new_v4()));
                    let _ = std::fs::copy(git_dir.join("index"), &tmp_idx);
                    clear_worktree_flags(&top, &tmp_idx).unwrap();
                    let _ = git_cmd()
                        .args(["add", "-A", "--ignore-errors"])
                        .env("GIT_INDEX_FILE", &tmp_idx)
                        .current_dir(&top)
                        .output();
                    let sha = finish_snapshot_with_index(&top, head.as_deref(), &tmp_idx).unwrap();
                    let _ = pin_snapshot(&top, "checkpoints", &sha);
                });
                fp.join().unwrap();
                ckpt.join().unwrap();
            });
            legacy_pre_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        }

        // Optimized pre-turn barrier: single shared `inspect_repo_roots`, then parallel
        // (Phase-1 checkpoint with in-memory index flag check) || (raw diff) || (porcelain).
        let mut opt_pre_ms = Vec::with_capacity(iters);
        for _ in 0..iters {
            let t0 = Instant::now();
            let roots = inspect_repo_roots(root).unwrap().unwrap();
            let top = roots.top.clone();
            let known_head = Some(roots.head.is_some());
            let staged = std::thread::scope(|s| {
                let t_diff = s.spawn(|| raw_working_tree_diff_in_root(&top, known_head));
                let t_porc = s.spawn(|| list_porcelain_changes_in_root(&top));
                let staged = stage_checkpoint_in_roots(roots).unwrap();
                let _ = t_diff.join().unwrap();
                let _ = t_porc.join().unwrap();
                staged
            });
            opt_pre_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            // Finalize outside barrier (overlaps with Lead LLM startup in production).
            staged.finalize().unwrap();
        }

        // Legacy vs optimized post-turn fingerprint (cached root).
        let mut legacy_post_ms = Vec::with_capacity(iters);
        for _ in 0..iters {
            let t0 = Instant::now();
            std::thread::scope(|s| {
                let t_porc = s.spawn(|| list_porcelain_changes(root));
                legacy_working_tree_snapshot();
                let _ = t_porc.join().unwrap();
            });
            legacy_post_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        }

        let cached_top = inspect_repo_roots(root).unwrap().unwrap().top;
        let mut opt_post_ms = Vec::with_capacity(iters);
        for _ in 0..iters {
            let t0 = Instant::now();
            std::thread::scope(|s| {
                let t_diff = s.spawn(|| raw_working_tree_diff_in_root(&cached_top, None));
                let _ = list_porcelain_changes_in_root(&cached_top);
                let _ = t_diff.join().unwrap();
            });
            opt_post_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        }

        // Legacy sequential vs optimized parallel `working_tree_snapshot`.
        let mut legacy_snap_ms = Vec::with_capacity(iters);
        for _ in 0..iters {
            let t0 = Instant::now();
            legacy_working_tree_snapshot();
            legacy_snap_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        }

        let mut opt_snap_ms = Vec::with_capacity(iters);
        for _ in 0..iters {
            let t0 = Instant::now();
            let snap = working_tree_snapshot(root);
            assert_eq!(snap.diffs.len(), 5);
            opt_snap_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        }

        legacy_pre_ms.sort_by(|a, b| a.total_cmp(b));
        opt_pre_ms.sort_by(|a, b| a.total_cmp(b));
        legacy_post_ms.sort_by(|a, b| a.total_cmp(b));
        opt_post_ms.sort_by(|a, b| a.total_cmp(b));
        legacy_snap_ms.sort_by(|a, b| a.total_cmp(b));
        opt_snap_ms.sort_by(|a, b| a.total_cmp(b));
        let mid = iters / 2;
        eprintln!(
            "pre-turn barrier:      legacy={:.1}ms -> optimized={:.1}ms ({:.2}x)",
            legacy_pre_ms[mid],
            opt_pre_ms[mid],
            legacy_pre_ms[mid] / opt_pre_ms[mid].max(0.1)
        );
        eprintln!(
            "post-turn fingerprint: legacy={:.1}ms -> optimized={:.1}ms ({:.2}x)",
            legacy_post_ms[mid],
            opt_post_ms[mid],
            legacy_post_ms[mid] / opt_post_ms[mid].max(0.1)
        );
        eprintln!(
            "working_tree_snapshot: legacy={:.1}ms -> optimized={:.1}ms ({:.2}x)",
            legacy_snap_ms[mid],
            opt_snap_ms[mid],
            legacy_snap_ms[mid] / opt_snap_ms[mid].max(0.1)
        );
    }
}
