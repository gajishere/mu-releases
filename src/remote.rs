use anyhow::{Context, Result, anyhow};
use iroh::{Endpoint, EndpointAddr, SecretKey, endpoint::{QuicTransportConfig, presets}};
use qrcode::{Color, QrCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::sync::{broadcast, mpsc, oneshot, watch};

use crate::backend::AgentEvent;
use crate::config::MuConfig;

pub const MU_REMOTE_ALPN: &[u8] = b"/mu/remote/1";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PairedDevice {
    pub endpoint_id: String,
    pub name: String,
    pub paired_at_unix: i64,
    /// Last time this phone connected (unix seconds). 0 = unknown (old file); `migrate_devices`
    /// stamps those with "now" so an upgrade never silently unpairs anyone.
    #[serde(default)]
    pub last_seen_unix: i64,
}

/// A pairing code is valid for this long and for one successful pairing only.
pub const PAIR_TOKEN_TTL: Duration = Duration::from_secs(5 * 60);
/// Consecutive bad tokens from one remote endpoint before that endpoint is locked out.
const MAX_FAILURES: u8 = 5;
/// Lock-out length. Fixed from the fifth failure: attempts made while locked are refused
/// without extending it, so a phone that keeps retrying is unlocked 60 s after its fifth miss.
const LOCKOUT: Duration = Duration::from_secs(60);
/// Failures older than this no longer count toward the lock-out.
const FAILURE_WINDOW: Duration = Duration::from_secs(10 * 60);
/// At most this many endpoints are tracked; the least recently seen one is evicted.
const MAX_TRACKED_ENDPOINTS: usize = 64;
/// `last_seen_unix` is persisted at most this often while a phone stays connected.
pub const LAST_SEEN_WRITE_GAP_SECS: i64 = 10 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairResult {
    Ok,
    Expired,
    Bad,
    Locked,
}

#[derive(Debug, Clone)]
struct AttemptEntry {
    id: String,
    failures: u8,
    locked_until: Option<Instant>,
    last: Instant,
}

/// Per-remote-endpoint failure tracking (bounded). Keyed by endpoint id so a revoked phone that
/// keeps retrying its old token only ever locks out itself, never a legitimate new pairing.
#[derive(Debug, Clone, Default)]
struct AttemptLimiter {
    entries: Vec<AttemptEntry>,
}

impl AttemptLimiter {
    fn is_locked(&mut self, id: &str, now: Instant) -> bool {
        let Some(e) = self.entries.iter_mut().find(|e| e.id == id) else {
            return false;
        };
        match e.locked_until {
            Some(t) if now < t => true,
            Some(_) => {
                e.failures = 0;
                e.locked_until = None;
                false
            }
            None => false,
        }
    }

    fn record_failure(&mut self, id: &str, now: Instant) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            if e.locked_until.is_some_and(|t| now < t) {
                return; // never extend a running lock
            }
            if now.saturating_duration_since(e.last) > FAILURE_WINDOW {
                e.failures = 0;
            }
            e.last = now;
            e.failures = e.failures.saturating_add(1);
            if e.failures >= MAX_FAILURES {
                e.locked_until = Some(now + LOCKOUT);
            }
            return;
        }
        if self.entries.len() >= MAX_TRACKED_ENDPOINTS {
            if let Some(oldest) = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.last)
                .map(|(i, _)| i)
            {
                self.entries.swap_remove(oldest);
            }
        }
        self.entries.push(AttemptEntry {
            id: id.to_string(),
            failures: 1,
            locked_until: None,
            last: now,
        });
    }

    fn clear_endpoint(&mut self, id: &str) {
        self.entries.retain(|e| e.id != id);
    }

    fn clear_all(&mut self) {
        self.entries.clear();
    }
}

/// Single-use, time-limited pairing code. 32 hex chars (122 random bits from a v4 UUID).
#[derive(Debug, Clone)]
pub struct PairGate {
    token: String,
    expires_at: Instant,
    ttl: Duration,
    limiter: AttemptLimiter,
}

impl PairGate {
    pub fn new(ttl: Duration, now: Instant) -> Self {
        Self {
            token: generate_pair_token(),
            expires_at: now + ttl,
            ttl,
            limiter: AttemptLimiter::default(),
        }
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn expires_at(&self) -> Instant {
        self.expires_at
    }

    pub fn is_expired(&self, now: Instant) -> bool {
        now >= self.expires_at
    }

    /// New code + new expiry. Does not touch the per-endpoint lock-outs (they are about who is
    /// guessing, not about which code is live).
    pub fn refresh(&mut self, now: Instant) {
        self.token = generate_pair_token();
        self.expires_at = now + self.ttl;
    }

    /// User-requested rotation: new code and a clean slate for every endpoint's failures.
    pub fn rotate(&mut self, now: Instant) {
        self.refresh(now);
        self.limiter.clear_all();
    }

    /// Checks `presented` from `endpoint_id`. `Ok` consumes the code (a fresh one is minted
    /// immediately). An empty token is `Bad` but is not a failure: an unpaired phone that sends
    /// nothing must not lock itself out. An expired-but-correct code regenerates and returns
    /// `Expired` (also not a failure).
    ///
    /// The token is compared first: it carries 122 random bits, so a correct current code always
    /// pairs (and clears that endpoint's failures) even when stale-ticket retries had locked the
    /// endpoint. The lock-out only refuses *wrong* tokens.
    pub fn try_consume(&mut self, endpoint_id: &str, presented: &str, now: Instant) -> PairResult {
        let presented = presented.trim();
        if presented.is_empty() {
            return if self.limiter.is_locked(endpoint_id, now) {
                PairResult::Locked
            } else {
                PairResult::Bad
            };
        }
        if token_len_acceptable(presented.len()) && ct_eq(presented.as_bytes(), self.token.as_bytes()) {
            if self.is_expired(now) {
                self.refresh(now);
                return PairResult::Expired;
            }
            self.limiter.clear_endpoint(endpoint_id);
            self.refresh(now);
            return PairResult::Ok;
        }
        if self.limiter.is_locked(endpoint_id, now) {
            return PairResult::Locked;
        }
        self.limiter.record_failure(endpoint_id, now);
        PairResult::Bad
    }
}

/// Longest presented token that is even compared. Real codes are 32 chars; anything past this is
/// rejected before `ct_eq` so an attacker cannot make the (mutex-holding) compare walk a huge
/// string.
const MAX_TOKEN_LEN: usize = 128;

/// True when a presented token of `len` bytes is short enough to be compared.
fn token_len_acceptable(len: usize) -> bool {
    len <= MAX_TOKEN_LEN
}

/// Constant-time equality: always walks the longer input; a length mismatch is folded into the
/// result instead of exiting early. Callers cap the attacker-controlled side with
/// [`token_len_acceptable`] first.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= (x ^ y) as usize;
    }
    std::hint::black_box(diff) == 0
}

/// True when the phone has not connected for more than `idle_days` days. 0 = never expires;
/// an unknown last-seen (0) is never treated as expired.
pub fn device_is_expired(d: &PairedDevice, now_unix: i64, idle_days: u32) -> bool {
    if idle_days == 0 || d.last_seen_unix <= 0 {
        return false;
    }
    now_unix.saturating_sub(d.last_seen_unix) > i64::from(idle_days) * 86_400
}

/// Stamps devices from an old file (no last-seen) with `now`. Returns true if anything changed.
pub fn migrate_devices(list: &mut [PairedDevice], now_unix: i64) -> bool {
    let mut changed = false;
    for d in list.iter_mut().filter(|d| d.last_seen_unix <= 0) {
        d.last_seen_unix = now_unix;
        changed = true;
    }
    changed
}

/// Updates one device's last-seen if it is at least `min_gap_secs` old. Returns true if changed.
fn touch_device(list: &mut [PairedDevice], endpoint_id: &str, now_unix: i64, min_gap_secs: i64) -> bool {
    match list.iter_mut().find(|d| d.endpoint_id == endpoint_id) {
        Some(d) if now_unix.saturating_sub(d.last_seen_unix) >= min_gap_secs => {
            d.last_seen_unix = now_unix;
            true
        }
        _ => false,
    }
}

/// Short human text for a "last seen" timestamp ("just now", "5 min ago", "3 d ago").
pub fn relative_time(now_unix: i64, then_unix: i64) -> String {
    if then_unix <= 0 {
        return "never".into();
    }
    let secs = now_unix.saturating_sub(then_unix).max(0);
    match secs {
        0..=89 => "just now".into(),
        90..=3_599 => format!("{} min ago", secs / 60),
        3_600..=172_799 => format!("{} h ago", secs / 3_600),
        _ => format!("{} d ago", secs / 86_400),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthDecision {
    /// Already paired (and not idle-expired).
    Known,
    /// Presented the live code; device added, code consumed.
    Paired,
    Denied(PairResult),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthOutcome {
    pub decision: AuthDecision,
    /// `devices` was modified (added, pruned, or last-seen bumped): persist it.
    pub devices_changed: bool,
}

/// Pure connect-time authorization. A paired device is accepted regardless of the token it
/// sends; an idle-expired one is pruned and then has to present the live code like a stranger.
#[allow(clippy::too_many_arguments)]
pub fn authorize(
    devices: &mut Vec<PairedDevice>,
    gate: &mut PairGate,
    endpoint_id: &str,
    device_name: &str,
    presented_token: &str,
    now: Instant,
    now_unix: i64,
    idle_days: u32,
) -> AuthOutcome {
    let mut changed = false;
    if let Some(i) = devices.iter().position(|d| d.endpoint_id == endpoint_id) {
        if !device_is_expired(&devices[i], now_unix, idle_days) {
            changed = touch_device(devices, endpoint_id, now_unix, LAST_SEEN_WRITE_GAP_SECS);
            return AuthOutcome {
                decision: AuthDecision::Known,
                devices_changed: changed,
            };
        }
        devices.remove(i);
        changed = true;
    }
    match gate.try_consume(endpoint_id, presented_token, now) {
        PairResult::Ok => {
            devices.push(PairedDevice {
                endpoint_id: endpoint_id.to_string(),
                name: device_name.to_string(),
                paired_at_unix: now_unix,
                last_seen_unix: now_unix,
            });
            AuthOutcome {
                decision: AuthDecision::Paired,
                devices_changed: true,
            }
        }
        other => AuthOutcome {
            decision: AuthDecision::Denied(other),
            devices_changed: changed,
        },
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingTicket {
    pub v: u8,
    pub addr: EndpointAddr,
    pub token: String,
    pub host: String,
}

impl PairingTicket {
    pub fn encode(&self) -> Result<String> {
        let bytes = serde_json::to_vec(self)?;
        let b64 = crate::notify::encode_base64(&bytes);
        Ok(format!("mu-pair://{b64}"))
    }

    #[allow(dead_code)]
    pub fn decode(raw: &str) -> Result<Self> {
        let stripped = raw
            .trim()
            .strip_prefix("mu-pair://")
            .unwrap_or_else(|| raw.trim());
        let bytes = base64_decode(stripped).context("Invalid base64 in pairing ticket")?;
        let ticket: Self = serde_json::from_slice(&bytes).context("Invalid pairing ticket JSON")?;
        Ok(ticket)
    }
}

pub fn base64_decode(input: &str) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        if b.is_ascii_whitespace() || b == b'=' {
            continue;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return Err(anyhow!("Unexpected base64 byte: {b}")),
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Ok(out)
}

/// Builds a crisp boolean QR matrix (`true` = dark module) for native GPUI rendering.
pub fn qr_matrix(data: &str) -> Option<(usize, Vec<bool>)> {
    let code = QrCode::new(data.as_bytes()).ok()?;
    let width = code.width();
    let cells: Vec<bool> = code
        .to_colors()
        .into_iter()
        .map(|c| matches!(c, Color::Dark))
        .collect();
    Some((width, cells))
}

fn secret_key_path() -> PathBuf {
    MuConfig::config_dir().join("remote_key.bin")
}

fn paired_devices_path() -> PathBuf {
    // Unit tests pair fake phones: never let them overwrite the user's real device list.
    #[cfg(test)]
    {
        std::env::temp_dir().join(format!("mu-remote-devices-test-{}.json", std::process::id()))
    }
    #[cfg(not(test))]
    {
        MuConfig::config_dir().join("remote_devices.json")
    }
}

/// Loads the persisted key; creates one only when the file is missing or empty (a torn first
/// write). Any other read problem is an error so a good key is never silently replaced.
fn load_or_create_secret_key_at(path: &std::path::Path) -> std::io::Result<SecretKey> {
    match std::fs::read(path) {
        Ok(bytes) if bytes.len() == 32 => {
            let mut arr = [0u8; 32];
            arr.copy_from_slice(&bytes);
            return Ok(SecretKey::from_bytes(&arr));
        }
        Ok(bytes) if bytes.is_empty() => {}
        Ok(_) => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "remote_key.bin has an unexpected size",
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let sk = SecretKey::generate();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::storage::atomic_write(path, sk.to_bytes()).map_err(std::io::Error::other)?;
    Ok(sk)
}

pub fn load_or_create_secret_key() -> SecretKey {
    load_or_create_secret_key_at(&secret_key_path()).unwrap_or_else(|e| {
        // ponytail: one-session throwaway identity; paired phones reconnect after the file is fixed.
        eprintln!("mu: remote key unavailable ({e}); using a temporary identity");
        SecretKey::generate()
    })
}

/// What this process last wrote to (or found in) each paired-devices file: `Some(bytes)` = exactly
/// those bytes, `None` = the file must not exist. Lets mu notice (and undo) an edit made behind its
/// back, even though the server task rewrites the file outside the UI's own state guard. Keyed by
/// path so tests with their own temp files stay independent. The lock is held across the write, so
/// a concurrent check never sees the new file next to the old record.
type DeviceFileRecord = Option<Vec<u8>>;
static DEVICE_FILE_RECORD: StdMutex<BTreeMap<PathBuf, DeviceFileRecord>> = StdMutex::new(BTreeMap::new());

fn record_lock() -> std::sync::MutexGuard<'static, BTreeMap<PathBuf, DeviceFileRecord>> {
    DEVICE_FILE_RECORD.lock().unwrap_or_else(|e| e.into_inner())
}

/// `Ok(None)` = the file does not exist.
fn read_disk(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn file_label(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "remote_devices.json".into())
}

/// Parses the device file. A missing file is an empty list; an unreadable or unparseable one is
/// copied aside first (so the next save cannot destroy it), starts empty, and yields a notice.
fn load_paired_devices_at(path: &Path) -> (Vec<PairedDevice>, Option<String>) {
    let unreadable = |path: &Path| {
        let name = file_label(path);
        match crate::storage::backup_corrupt(path) {
            Some(b) => format!(
                "{name} could not be read. A copy was kept as {} and the paired phone list starts empty.",
                file_label(&b)
            ),
            None => format!(
                "{name} could not be read and could not be backed up. The paired phone list starts empty."
            ),
        }
    };
    match std::fs::read(path) {
        Ok(raw) => match serde_json::from_slice::<Vec<PairedDevice>>(&raw) {
            Ok(list) => (list, None),
            Err(_) => (Vec::new(), Some(unreadable(path))),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vec::new(), None),
        Err(_) => (Vec::new(), Some(unreadable(path))),
    }
}

pub fn load_paired_devices() -> Vec<PairedDevice> {
    load_paired_devices_at(&paired_devices_path()).0
}

/// Server-start load. If this process already wrote the file and it has since changed on disk, the
/// last-written content wins (the changed copy is kept aside) and a notice is returned. With no
/// record (first launch) it loads normally. Either way the result becomes the tamper baseline.
fn load_for_start_at(path: &Path) -> (Vec<PairedDevice>, Option<String>) {
    let recorded = record_lock().get(path).cloned();
    if let Some(expected) = recorded {
        if !matches!(read_disk(path), Ok(ref d) if *d == expected) {
            let kept = if path.exists() { crate::storage::backup_tampered(path) } else { None };
            let restored = restore_from_record_at(path).is_ok();
            let list = expected
                .as_deref()
                .and_then(|b| serde_json::from_slice(b).ok())
                .unwrap_or_default();
            let mut notice = format!(
                "{} changed outside mu since mu last saved it; the last saved copy was {}.",
                file_label(path),
                if restored { "restored" } else { "used (it could not be rewritten)" }
            );
            if let Some(k) = kept {
                notice.push_str(&format!(" The changed copy was kept as {}.", file_label(&k)));
            }
            return (list, Some(notice));
        }
    }
    let out = load_paired_devices_at(path);
    ensure_baseline_at(path);
    out
}

/// Records the file's current state as the tamper baseline unless this process already has one.
fn ensure_baseline_at(path: &Path) {
    let mut rec = record_lock();
    if !rec.contains_key(path) {
        if let Ok(now) = read_disk(path) {
            rec.insert(path.to_path_buf(), now);
        }
    }
}

/// Baselines `remote_devices.json` (no-op if already known). Call when the tamper guard arms, so an
/// edit during the very first run is caught even when Remote Control was never started.
pub fn ensure_paired_devices_baseline() {
    ensure_baseline_at(&paired_devices_path());
}

fn save_paired_devices_at(path: &Path, devices: &[PairedDevice]) -> Result<()> {
    let raw = serde_json::to_string_pretty(devices)?;
    let mut rec = record_lock();
    crate::storage::atomic_write(path, raw.as_bytes())?;
    rec.insert(path.to_path_buf(), Some(raw.into_bytes()));
    Ok(())
}

/// Saves the paired phones atomically and records what was written (for tamper detection).
pub fn save_paired_devices(devices: &[PairedDevice]) -> Result<()> {
    // The pairing test runs the real handler; it must not overwrite the user's device list.
    if cfg!(test) {
        return Ok(());
    }
    save_paired_devices_at(&paired_devices_path(), devices)
}

fn paired_devices_tampered_at(path: &Path) -> bool {
    let rec = record_lock();
    let Some(expected) = rec.get(path) else {
        return false;
    };
    // Unreadable counts as changed: it cannot be verified, so the caller tries to restore it.
    !matches!(read_disk(path), Ok(ref d) if d == expected)
}

/// True when `remote_devices.json` no longer matches what this process last wrote or loaded.
pub fn paired_devices_tampered() -> bool {
    paired_devices_tampered_at(&paired_devices_path())
}

fn accept_on_disk_at(path: &Path) {
    // Lock first: a concurrent save (which holds the lock across its write) cannot be overwritten
    // by bytes read before it landed.
    let mut rec = record_lock();
    if let Ok(now) = read_disk(path) {
        rec.insert(path.to_path_buf(), now);
    }
}

/// Bypass mode: records whatever `remote_devices.json` holds now as the trusted copy, so it is not
/// reported as tampered and the next server start loads it instead of undoing it. A running
/// server keeps its in-memory list until it next saves (which overwrites the file).
pub fn accept_paired_devices_on_disk() {
    accept_on_disk_at(&paired_devices_path());
}

fn restore_from_record_at(path: &Path) -> Result<()> {
    let rec = record_lock();
    match rec.get(path) {
        None => Ok(()),
        Some(Some(bytes)) => crate::storage::atomic_write(path, bytes),
        Some(None) => match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        },
    }
}

/// Puts back the last-written paired-devices bytes. For use when the server is not running; a
/// running server re-saves its in-memory list via [`RemoteServerHandle::restore_paired_devices`].
pub fn restore_paired_devices_from_record() -> Result<()> {
    restore_from_record_at(&paired_devices_path())
}

/// Path of the paired-devices file (for the UI's tamper backup and notices).
pub fn paired_devices_file() -> PathBuf {
    paired_devices_path()
}

fn generate_pair_token() -> String {
    // v4 UUID = 122 bits from the OS CSPRNG; `simple()` is 32 lowercase hex chars.
    uuid::Uuid::new_v4().simple().to_string()
}

fn default_host_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Mu Desktop".into())
}

#[derive(Debug, Clone, Default)]
pub struct RemoteServerStatus {
    pub running: bool,
    pub endpoint_id: String,
    pub pairing_ticket: String,
    pub qr_size: usize,
    pub qr_cells: Vec<bool>,
    pub paired_devices: Vec<PairedDevice>,
    pub connected_peers: Vec<String>,
    pub error: Option<String>,
    /// A paired-phones file problem the user should know about: the last save failed, or the file
    /// was corrupt / changed behind mu's back at start. Shown in the Remote tab.
    pub last_error: Option<String>,
    /// Unix time at which the current pairing code stops working.
    pub pair_expires_unix: i64,
}

struct CachedPairingQr {
    endpoint_addr: EndpointAddr,
    token: String,
    host_name: String,
    ticket: String,
    qr_size: usize,
    qr_cells: Vec<bool>,
}

struct RemoteSharedState {
    host_name: String,
    endpoint_id: String,
    endpoint_addr: Option<EndpointAddr>,
    gate: PairGate,
    paired_devices: Vec<PairedDevice>,
    /// Live connections per endpoint id. A count, not a set: a phone that reconnects before its
    /// old connection has exited must stay online when the stale one finally ends.
    connected_peers: HashMap<String, usize>,
    error: Option<String>,
    /// Set when saving the paired phones failed; cleared by the next successful save.
    save_error: Option<String>,
    /// Set once at start when the file was corrupt or had been changed behind mu's back.
    load_notice: Option<String>,
    idle_days: u32,
    /// A connection needs a full snapshot built from now on; the UI's next tick sends it.
    snapshot_wanted: bool,
    /// Cached pairing ticket and QR matrix so frequent status refreshes (peer connect/disconnect,
    /// last-seen updates) do not re-encode the ticket or recompute the QR matrix when unchanged.
    cached_qr: Option<CachedPairingQr>,
    #[cfg(test)]
    qr_rebuilds: u64,
}

/// Registers one more live connection for `id`.
fn peer_connect(peers: &mut HashMap<String, usize>, id: &str) {
    *peers.entry(id.to_string()).or_insert(0) += 1;
}

/// Unregisters one connection for `id`; the peer goes offline only when its last one is gone.
/// An unknown id is ignored (never underflows).
fn peer_disconnect(peers: &mut HashMap<String, usize>, id: &str) {
    if let Some(n) = peers.get_mut(id) {
        *n = n.saturating_sub(1);
        if *n == 0 {
            peers.remove(id);
        }
    }
}

/// Ids shown as online: they have a live connection AND are still paired (a just-revoked phone
/// reads as offline at once, while its connection is still winding down). Sorted for a stable UI.
fn online_peers(peers: &HashMap<String, usize>, devices: &[PairedDevice]) -> Vec<String> {
    let mut v: Vec<String> = peers
        .iter()
        .filter(|(id, n)| **n > 0 && devices.iter().any(|d| &d.endpoint_id == *id))
        .map(|(id, _)| id.clone())
        .collect();
    v.sort();
    v
}

/// Ids of phones to forget for idling past `idle_days`. A phone with a live connection is in use
/// right now, so it is never idle regardless of its stored last-seen.
///
/// Known limitation, left as is: a forward jump of the system clock makes every disconnected phone
/// look idle at the next tick. They can re-pair with the current code.
fn idle_prune_ids(
    devices: &[PairedDevice],
    connected: &HashMap<String, usize>,
    now_unix: i64,
    idle_days: u32,
) -> Vec<String> {
    devices
        .iter()
        .filter(|d| !connected.get(&d.endpoint_id).is_some_and(|n| *n > 0))
        .filter(|d| device_is_expired(d, now_unix, idle_days))
        .map(|d| d.endpoint_id.clone())
        .collect()
}

/// Whole seconds left, rounded up, so a code with 0.4 s to go still reads "0:01" rather than
/// "expired".
fn ceil_secs(d: Duration) -> i64 {
    let ms = d.as_millis().min(i64::MAX as u128 - 999) as i64;
    (ms + 999) / 1000
}

impl RemoteSharedState {
    fn new(
        host_name: String,
        endpoint_id: String,
        endpoint_addr: Option<EndpointAddr>,
        paired_devices: Vec<PairedDevice>,
        idle_days: u32,
    ) -> Self {
        Self {
            host_name,
            endpoint_id,
            endpoint_addr,
            gate: PairGate::new(PAIR_TOKEN_TTL, Instant::now()),
            paired_devices,
            connected_peers: HashMap::new(),
            error: None,
            save_error: None,
            load_notice: None,
            idle_days,
            snapshot_wanted: false,
            cached_qr: None,
            #[cfg(test)]
            qr_rebuilds: 0,
        }
    }

    /// Regenerates the pairing code if it ran out. Returns true when it did.
    fn refresh_gate_if_expired(&mut self) -> bool {
        let now = Instant::now();
        if self.gate.is_expired(now) {
            self.gate.refresh(now);
            true
        } else {
            false
        }
    }

    /// Saves the paired phones. A failure is remembered in `save_error` (shown in the Remote tab)
    /// and returned as `false`; the in-memory list stays authoritative for this run.
    fn persist(&mut self) -> bool {
        match save_paired_devices(&self.paired_devices) {
            Ok(()) => {
                self.save_error = None;
                true
            }
            Err(e) => {
                self.save_error = Some(format!(
                    "Could not save the paired phones list ({e}). Pairing changes may be lost when mu restarts."
                ));
                false
            }
        }
    }

    /// Drops idle-expired phones that are not connected, saving the list. Returns the dropped ids
    /// so the caller can tell their live connections (if a race left one) to close.
    fn prune_idle(&mut self, now_unix: i64) -> Vec<String> {
        let ids = idle_prune_ids(&self.paired_devices, &self.connected_peers, now_unix, self.idle_days);
        if !ids.is_empty() {
            self.paired_devices.retain(|d| !ids.contains(&d.endpoint_id));
            self.persist();
        }
        ids
    }

    fn build_status(&mut self, running: bool) -> RemoteServerStatus {
        let now_unix = chrono::Utc::now().timestamp();
        let remaining = ceil_secs(self.gate.expires_at().saturating_duration_since(Instant::now()));
        let (ticket, qr_size, qr_cells) = match self.endpoint_addr.as_ref() {
            None => {
                self.cached_qr = None;
                (String::new(), 0, Vec::new())
            }
            Some(addr) => {
                let token = self.gate.token();
                let cache_hit = self.cached_qr.as_ref().is_some_and(|c| {
                    c.token == token && c.host_name == self.host_name && c.endpoint_addr == *addr
                });
                if !cache_hit {
                    #[cfg(test)]
                    {
                        self.qr_rebuilds += 1;
                    }
                    let ticket = PairingTicket {
                        v: 1,
                        addr: addr.clone(),
                        token: token.to_string(),
                        host: self.host_name.clone(),
                    }
                    .encode()
                    .unwrap_or_default();
                    let (qr_size, qr_cells) = if ticket.is_empty() {
                        (0, Vec::new())
                    } else {
                        qr_matrix(&ticket).unwrap_or((0, Vec::new()))
                    };
                    self.cached_qr = Some(CachedPairingQr {
                        endpoint_addr: addr.clone(),
                        token: token.to_string(),
                        host_name: self.host_name.clone(),
                        ticket,
                        qr_size,
                        qr_cells,
                    });
                }
                let c = self.cached_qr.as_ref().expect("populated above");
                (c.ticket.clone(), c.qr_size, c.qr_cells.clone())
            }
        };
        RemoteServerStatus {
            running,
            endpoint_id: self.endpoint_id.clone(),
            pairing_ticket: ticket,
            qr_size,
            qr_cells,
            paired_devices: self.paired_devices.clone(),
            connected_peers: online_peers(&self.connected_peers, &self.paired_devices),
            error: self.error.clone(),
            last_error: self.save_error.clone().or_else(|| self.load_notice.clone()),
            pair_expires_unix: now_unix + remaining,
        }
    }
}

/// What the phones' writers follow. A change that keeps `seq` is only a sign of life.
#[derive(Default)]
struct SnapshotFeed {
    seq: u64,
    line: Arc<str>,
}

#[derive(Clone)]
pub struct RemoteServerHandle {
    shutdown_tx: watch::Sender<bool>,
    /// Newest snapshot only: a slow phone skips the ones a newer one replaced.
    feed_tx: watch::Sender<SnapshotFeed>,
    /// Endpoint ids of phones that were just revoked; every live connection listens.
    revoke_tx: broadcast::Sender<String>,
    shared: Arc<StdMutex<RemoteSharedState>>,
}

impl RemoteServerHandle {
    pub fn status(&self) -> RemoteServerStatus {
        let running = !*self.shutdown_tx.borrow();
        self.shared
            .lock()
            .map(|mut s| {
                s.refresh_gate_if_expired();
                s.build_status(running)
            })
            .unwrap_or_default()
    }

    /// Mints a new code now (the old one stops working) and clears every endpoint's lock-out.
    pub fn rotate_pair_token(&self) -> RemoteServerStatus {
        if let Ok(mut s) = self.shared.lock() {
            s.gate.rotate(Instant::now());
        }
        self.status()
    }

    pub fn is_paired(&self, endpoint_id: &str) -> bool {
        is_authorized(&self.shared, endpoint_id)
    }

    /// Removes the phone and closes its live connection right away.
    pub fn revoke_device(&self, endpoint_id: &str) -> RemoteServerStatus {
        if let Ok(mut s) = self.shared.lock() {
            s.paired_devices.retain(|d| d.endpoint_id != endpoint_id);
            // The phone's connection(s) remove themselves from `connected_peers` as they close;
            // `status()` already reads a no-longer-paired phone as offline.
            s.persist();
        }
        // After the list is updated, so a connection that wakes up re-checks the new state.
        let _ = self.revoke_tx.send(endpoint_id.to_string());
        self.status()
    }

    /// Applies a changed "forget idle phones after" setting to the running server and forgets
    /// phones that are already past the new limit right away. Returns the fresh status.
    pub fn set_idle_days(&self, days: u32) -> RemoteServerStatus {
        let pruned = match self.shared.lock() {
            Ok(mut s) => {
                s.idle_days = days;
                s.prune_idle(chrono::Utc::now().timestamp())
            }
            Err(_) => Vec::new(),
        };
        for id in pruned {
            let _ = self.revoke_tx.send(id);
        }
        self.status()
    }

    /// Re-saves the in-memory paired phones over a `remote_devices.json` that changed behind mu's
    /// back. The in-memory list is the truth while the server runs.
    pub fn restore_paired_devices(&self) -> Result<()> {
        let mut s = self
            .shared
            .lock()
            .map_err(|_| anyhow!("remote state is unavailable"))?;
        if s.persist() {
            Ok(())
        } else {
            Err(anyhow!(s.save_error.clone().unwrap_or_else(|| "save failed".into())))
        }
    }

    pub fn has_subscribers(&self) -> bool {
        self.feed_tx.receiver_count() > 0
    }

    /// True once after a connection asked for a full snapshot (see `snapshot_wanted`).
    pub fn take_snapshot_wanted(&self) -> bool {
        self.shared.lock().is_ok_and(|mut s| std::mem::take(&mut s.snapshot_wanted))
    }

    /// An empty `snapshot_json` sends a blank line: the sign of life phones need every few seconds
    /// (they give up after 20 s without bytes, and skip blank lines).
    pub fn push_snapshot_json(&self, snapshot_json: &str) {
        if !self.has_subscribers() {
            return;
        }
        if snapshot_json.is_empty() {
            self.feed_tx.send_modify(|_| {});
            return;
        }
        let mut line = String::with_capacity(snapshot_json.len() + 28);
        line.push_str("{\"data\":");
        line.push_str(snapshot_json);
        line.push_str(",\"type\":\"snapshot\"}\n");
        self.feed_tx.send_modify(|f| {
            f.seq += 1;
            f.line = line.into();
        });
    }

    #[allow(dead_code)]
    pub fn push_snapshot(&self, snapshot: &Value) {
        if let Ok(payload) = serde_json::to_string(snapshot) {
            self.push_snapshot_json(&payload);
        }
    }

    pub fn stop(&self) {
        let _ = self.shutdown_tx.send(true);
    }
}

/// Starts Mu's pure-Rust Iroh 1.6 QUIC Remote Control server on `ALPN = /mu/remote/1`.
pub fn start_remote_server(
    host_name: String,
    idle_days: u32,
    event_tx: mpsc::UnboundedSender<AgentEvent>,
    rt: &tokio::runtime::Runtime,
) -> RemoteServerHandle {
    let secret_key = load_or_create_secret_key();
    let endpoint_id = secret_key.public().to_string();
    let (mut paired_devices, load_notice) = load_for_start_at(&paired_devices_path());
    let migrated = migrate_devices(&mut paired_devices, chrono::Utc::now().timestamp());
    let host = if host_name.trim().is_empty() {
        default_host_name()
    } else {
        host_name.trim().to_string()
    };

    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let (feed_tx, _) = watch::channel(SnapshotFeed::default());
    let (revoke_tx, _) = broadcast::channel::<String>(16);
    let mut state = RemoteSharedState::new(host, endpoint_id, None, paired_devices, idle_days);
    state.load_notice = load_notice;
    if migrated {
        state.persist();
    }
    let shared = Arc::new(StdMutex::new(state));

    let handle = RemoteServerHandle {
        shutdown_tx,
        feed_tx: feed_tx.clone(),
        revoke_tx: revoke_tx.clone(),
        shared: shared.clone(),
    };

    let shared_task = shared.clone();
    let event_tx_task = event_tx.clone();
    let feed_task = feed_tx.clone();
    let revoke_task = revoke_tx.clone();

    rt.spawn(async move {
        let ep_res = Endpoint::builder(presets::N0)
            .secret_key(secret_key)
            .alpns(vec![MU_REMOTE_ALPN.to_vec()])
            .transport_config(QuicTransportConfig::builder().send_window(SEND_WINDOW).build())
            .bind()
            .await;

        let endpoint = match ep_res {
            Ok(ep) => ep,
            Err(e) => {
                if let Ok(mut s) = shared_task.lock() {
                    s.error = Some(format!("Iroh bind failed: {e}"));
                }
                let _ = event_tx_task.send(AgentEvent::RemoteStatusChanged);
                return;
            }
        };

        // Wait briefly for relay + direct address discovery so the QR ticket works across NAT immediately.
        let _ = tokio::time::timeout(Duration::from_secs(5), endpoint.online()).await;
        if let Ok(mut s) = shared_task.lock() {
            s.endpoint_addr = Some(endpoint.addr());
            s.error = None;
        }
        let _ = event_tx_task.send(AgentEvent::RemoteStatusChanged);

        // Periodically refresh EndpointAddr in case network / relay changes
        let ep_addr_watch = endpoint.clone();
        let shared_addr = shared_task.clone();
        let ev_addr = event_tx_task.clone();
        let revoke_addr = revoke_task.clone();
        let mut sd_addr = shutdown_rx.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(30));
            loop {
                tokio::select! {
                    _ = sd_addr.changed() => {
                        if *sd_addr.borrow() {
                            break;
                        }
                    }
                    _ = interval.tick() => {
                        let next_addr = ep_addr_watch.addr();
                        let (changed, pruned_ids) = if let Ok(mut s) = shared_addr.lock() {
                            let differs = s.endpoint_addr.as_ref() != Some(&next_addr);
                            if differs {
                                s.endpoint_addr = Some(next_addr);
                            }
                            // An expired pairing code is replaced so the QR on screen is always live.
                            let regenerated = s.refresh_gate_if_expired();
                            // Phones idle past the configured limit are forgotten here too
                            // (connected ones never are).
                            let pruned = s.prune_idle(chrono::Utc::now().timestamp());
                            (differs || regenerated || !pruned.is_empty(), pruned)
                        } else {
                            (false, Vec::new())
                        };
                        for id in pruned_ids {
                            let _ = revoke_addr.send(id);
                        }
                        if changed {
                            let _ = ev_addr.send(AgentEvent::RemoteStatusChanged);
                        }
                    }
                }
            }
        });

        loop {
            tokio::select! {
                biased;
                _ = crate::backend::wait_cancelled(&mut shutdown_rx) => {
                    break;
                }
                incoming = endpoint.accept() => {
                    let Some(inc) = incoming else {
                        break;
                    };
                    let shared_c = shared_task.clone();
                    let ev_c = event_tx_task.clone();
                    let feed_c = feed_task.clone();
                    let revoke_c = revoke_task.clone();
                    let sd_c = shutdown_rx.clone();
                    tokio::spawn(async move {
                        if let Ok(conn) = inc.await {
                            handle_remote_connection(conn, shared_c, ev_c, feed_c, revoke_c, sd_c).await;
                        }
                    });
                }
            }
        }

        endpoint.close().await;
    });

    handle
}

/// Most bytes sent to a phone and not yet confirmed: whatever sits here is delivered before anything
/// newer. Measured at 200 ms round trip: half of this slows a 1 MB reply by a third, twice gains little.
const SEND_WINDOW: u64 = 512 * 1024;

/// Longest `hello` line that is read. A real one is well under 300 bytes.
const MAX_HELLO_BYTES: u64 = 8 * 1024;
/// Time an unauthenticated peer gets to open its stream and send `hello`.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// At most this many connections may sit in the unauthenticated handshake at once; extra ones are
/// closed at once so a flood cannot pin tasks (and the shared lock's waiters) open.
const MAX_CONCURRENT_HANDSHAKES: usize = 16;
static HANDSHAKES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(MAX_CONCURRENT_HANDSHAKES);

const REVOKED_LINE: &str = "{\"type\":\"error\",\"error\":\"Device access revoked\"}\n";

/// Wire protocol version announced in `welcome` and in every snapshot (`mobile/PROTOCOL.md`).
pub const REMOTE_PROTO: u32 = 2;
/// Optional features this desktop supports; phones hide UI for caps that are missing.
pub const REMOTE_CAPS: [&str; 24] = [
    "ctx",
    "lead",
    "activity",
    "delegated",
    "git",
    "queue",
    "sessions_meta",
    "models",
    "reply_errors",
    "bypass",
    "attention",
    "any_session",
    "needs_you",
    "folders",
    "diffs",
    "held_queue",
    "run_actions",
    "missed",
    "chat",
    "modes",
    "tasks",
    "tool_details",
    "media",
    "check",
];

/// The `welcome` line sent after a successful hello.
pub fn welcome_value(host: &str, peer_id: &str, now_ms: i64) -> Value {
    json!({
        "type": "welcome",
        "host": host,
        "peer_id": peer_id,
        "proto": REMOTE_PROTO,
        "caps": REMOTE_CAPS,
        "server_now_ms": now_ms,
    })
}

/// Longest command line accepted after the handshake (uploads travel as inline base64).
const MAX_LINE_BYTES: usize = 32 * 1024 * 1024;
const TOO_LONG_LINE: &str = "{\"type\":\"error\",\"error\":\"Line too long\"}\n";

/// Outcome of one [`read_line_capped`] call.
#[derive(Debug, PartialEq, Eq)]
enum LineRead {
    /// `buf` holds a complete line, newline included.
    Line,
    /// The stream ended or failed.
    Eof,
    /// More than `cap` bytes arrived without a newline.
    TooLong,
}

/// Reads one `\n`-terminated line into `buf`, never buffering more than `cap` bytes of it.
/// `buf` may hold a partial line from an interrupted call (the select loop can cancel this
/// future); the unread cap shrinks accordingly.
async fn read_line_capped<R: AsyncRead + Unpin>(
    reader: &mut BufReader<tokio::io::Take<R>>,
    buf: &mut Vec<u8>,
    cap: usize,
) -> LineRead {
    let room = (cap as u64 + 1).saturating_sub(buf.len() as u64);
    reader.get_mut().set_limit(room);
    match reader.read_until(b'\n', buf).await {
        Err(_) => LineRead::Eof,
        // Bytes already sitting in the reader's buffer are not metered by the take limit, so the
        // length is checked here as well.
        Ok(_) if buf.last() == Some(&b'\n') && buf.len() <= cap + 1 => LineRead::Line,
        Ok(_) if buf.len() > cap => LineRead::TooLong,
        Ok(_) => LineRead::Eof,
    }
}

/// Reads the `hello` line, at most [`MAX_HELLO_BYTES`] of it. `None` when the peer closed first,
/// the line is over-long (no newline within the cap) or the read failed. On success the reader's
/// cap is lifted so the same buffered reader serves the rest of the session.
async fn read_hello<R: AsyncRead + Unpin>(recv: R) -> Option<(BufReader<tokio::io::Take<R>>, Vec<u8>)> {
    let mut reader = BufReader::new(recv.take(MAX_HELLO_BYTES));
    let mut buf = Vec::new();
    reader.read_until(b'\n', &mut buf).await.ok()?;
    if buf.last() != Some(&b'\n') {
        return None;
    }
    reader.get_mut().set_limit(u64::MAX);
    Some((reader, buf))
}

async fn handle_remote_connection(
    conn: iroh::endpoint::Connection,
    shared: Arc<StdMutex<RemoteSharedState>>,
    event_tx: mpsc::UnboundedSender<AgentEvent>,
    feed_tx: watch::Sender<SnapshotFeed>,
    revoke_tx: broadcast::Sender<String>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let remote_id = conn.remote_id().to_string();
    // Subscribed before authentication so a revoke can never slip between auth and the loop.
    let mut revoke_rx = revoke_tx.subscribe();
    let Ok(handshake_permit) = HANDSHAKES.try_acquire() else {
        conn.close(3u32.into(), b"busy");
        return;
    };

    // 1. Handshake: open the stream and read `hello`, both under one deadline and a size cap.
    let handshake = tokio::time::timeout(HANDSHAKE_TIMEOUT, async {
        let (send, recv) = conn.accept_bi().await.ok()?;
        let (reader, buf) = read_hello(recv).await?;
        Some((send, reader, buf))
    })
    .await;
    let Ok(Some((mut send_stream, reader, hello_buf))) = handshake else {
        conn.close(2u32.into(), b"bad handshake");
        return;
    };
    let mut reader = reader;
    // The hello may carry a `client` object (proto, app_version, caps); it is bounded by the
    // 8 KB handshake cap and deliberately ignored: only `token` and `device_name` are read.
    let hello_line = String::from_utf8_lossy(&hello_buf).into_owned();
    let Ok(hello) = serde_json::from_str::<Value>(hello_line.trim()) else {
        let _ = send_stream
            .write_all(b"{\"type\":\"error\",\"error\":\"Invalid handshake JSON\"}\n")
            .await;
        return;
    };
    let token = hello
        .get("token")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let device_name = hello
        .get("device_name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("Mobile Device")
        .chars()
        .take(48)
        .collect::<String>();

    let (decision, host_name, list_changed, save_failed) = {
        let Ok(mut s) = shared.lock() else {
            return;
        };
        let idle_days = s.idle_days;
        let host_name = s.host_name.clone();
        let st = &mut *s;
        let out = authorize(
            &mut st.paired_devices,
            &mut st.gate,
            &remote_id,
            &device_name,
            token,
            Instant::now(),
            chrono::Utc::now().timestamp(),
            idle_days,
        );
        let save_failed = out.devices_changed && !st.persist();
        if matches!(out.decision, AuthDecision::Known | AuthDecision::Paired) {
            peer_connect(&mut st.connected_peers, &remote_id);
        }
        (out.decision, host_name, out.devices_changed, save_failed)
    };
    // Authenticated or refused, this connection is out of the handshake pool now.
    drop(handshake_permit);

    if let AuthDecision::Denied(why) = decision {
        let msg: &[u8] = match why {
            PairResult::Locked => {
                b"{\"type\":\"error\",\"error\":\"Too many failed attempts. Try again in a minute.\"}\n"
            }
            _ => {
                b"{\"type\":\"error\",\"error\":\"Unauthorized device. Scan the QR code in Mu Settings -> Remote Control.\"}\n"
            }
        };
        let _ = send_stream.write_all(msg).await;
        let _ = send_stream.finish();
        let _ = tokio::time::timeout(Duration::from_millis(500), send_stream.stopped()).await;
        conn.close(1u32.into(), b"unauthorized");
        // Tell the UI only when something it shows changed: an expired code was just regenerated
        // (new QR), an idle phone was pruned, or saving failed. A wrong or locked attempt changes
        // nothing, so a peer cannot make the UI rebuild the QR at connection rate.
        if matches!(why, PairResult::Expired) || list_changed || save_failed {
            let _ = event_tx.send(AgentEvent::RemoteStatusChanged);
        }
        return;
    }

    let _ = event_tx.send(AgentEvent::RemoteStatusChanged);

    let welcome = format!(
        "{}\n",
        welcome_value(&host_name, &remote_id, chrono::Utc::now().timestamp_millis())
    );
    if send_stream.write_all(welcome.as_bytes()).await.is_err() {
        remove_connected_peer(&shared, &remote_id, &event_tx);
        return;
    }

    // Send initial full Mu state snapshot immediately
    let init_state = dispatch_remote_cmd(&event_tx, &remote_id, "state".into(), json!({})).await;
    // A push between building that state and subscribing here is missed, so ask for one more.
    let mut feed_rx = feed_tx.subscribe();
    let mut seen = feed_rx.borrow_and_update().seq;
    want_snapshot(&shared);
    // Each line with the newest snapshot there was before it was made.
    let (direct_tx, mut direct_rx) = mpsc::unbounded_channel::<(u64, String)>();
    if let Some(init_state) = init_state {
        // The dispatch can wait up to 10 s: a revoke in that window must not still get state.
        if !is_authorized(&shared, &remote_id) {
            let _ = send_stream.write_all(REVOKED_LINE.as_bytes()).await;
            let _ = send_stream.finish();
            let _ = tokio::time::timeout(Duration::from_millis(500), send_stream.stopped()).await;
            conn.close(1u32.into(), b"revoked");
            remove_connected_peer(&shared, &remote_id, &event_tx);
            return;
        }
        let snap_line = format!("{}\n", json!({ "type": "snapshot", "data": init_state }));
        let _ = direct_tx.send((seen, snap_line));
    }

    let writer_shared = shared.clone();
    let writer_id = remote_id.clone();
    let writer_conn = conn.clone();
    let mut writer_task = tokio::spawn(async move {
        // What QUIC has sent for good: a lost packet is sent again, and then counts again.
        let sent_now = || {
            let stats = writer_conn.stats();
            stats.sent_bytes as i64 - stats.lost_bytes as i64
        };
        // Bytes given to QUIC and not sent yet, as of `sent_before`.
        let (mut queued, mut sent_before) = (0i64, sent_now());
        let mut last_write = Instant::now();
        loop {
            // A snapshot starts only when all earlier bytes have left: until then a newer one can
            // still replace it, and a reply has at most one snapshot ahead of it.
            let sent = sent_now();
            queued = (queued - (sent - sent_before)).max(0);
            sent_before = sent;
            // Some lost bytes are never sent again (QUIC's own probes), so a few may stay missing, and
            // the time limit keeps signs of life coming whatever the count says.
            let drained = queued <= 16 * 1024 || last_write.elapsed() >= Duration::from_secs(10);
            tokio::select! {
                biased;
                msg = direct_rx.recv() => {
                    match msg {
                        Some((made_after, line)) => {
                            // A waiting snapshot may be older than this reply (an approval just
                            // answered): drop it for a new one, so the phone never goes back in time.
                            // One that already went out while the reply was made may be newer than
                            // the state in it: then too, a new one follows.
                            let waiting = feed_rx.borrow_and_update().seq;
                            if waiting != seen || seen != made_after {
                                seen = waiting;
                                want_snapshot(&writer_shared);
                            }
                            queued += line.len() as i64;
                            if send_stream.write_all(line.as_bytes()).await.is_err() {
                                return;
                            }
                            last_write = Instant::now();
                        }
                        None => break,
                    }
                }
                changed = feed_rx.changed(), if drained => {
                    // Defense in depth: never push a snapshot to a revoked phone.
                    if changed.is_err() || !is_authorized(&writer_shared, &writer_id) {
                        break;
                    }
                    let (seq, line) = {
                        let feed = feed_rx.borrow_and_update();
                        (feed.seq, if feed.seq == seen { "\n".into() } else { feed.line.clone() })
                    };
                    seen = seq;
                    queued += line.len() as i64;
                    if send_stream.write_all(line.as_bytes()).await.is_err() {
                        return;
                    }
                    last_write = Instant::now();
                }
                _ = tokio::time::sleep(Duration::from_millis(20)), if !drained => {}
            }
        }
        // Graceful end: let the peer read what was queued (e.g. the revoke notice) before close.
        let _ = send_stream.finish();
        let _ = tokio::time::timeout(Duration::from_millis(500), send_stream.stopped()).await;
    });

    // Re-stamp last-seen at most every 10 minutes while connected.
    let mut touch = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_secs(LAST_SEEN_WRITE_GAP_SECS as u64),
        Duration::from_secs(LAST_SEEN_WRITE_GAP_SECS as u64),
    );

    // Reader loop: dispatch incoming mobile commands to MuApp
    let mut line_buf: Vec<u8> = Vec::new();
    loop {
        tokio::select! {
            biased;
            _ = crate::backend::wait_cancelled(&mut shutdown_rx) => break,
            ev = revoke_rx.recv() => {
                let hit = match ev {
                    Ok(id) => id == remote_id,
                    Err(broadcast::error::RecvError::Lagged(_)) => true,
                    Err(broadcast::error::RecvError::Closed) => break,
                };
                if hit && !is_authorized(&shared, &remote_id) {
                    let _ = direct_tx.send((0, REVOKED_LINE.into()));
                    break;
                }
            }
            _ = touch.tick() => {
                let failed = if let Ok(mut s) = shared.lock() {
                    touch_device(&mut s.paired_devices, &remote_id, chrono::Utc::now().timestamp(), 0)
                        && !s.persist()
                } else {
                    false
                };
                if failed {
                    let _ = event_tx.send(AgentEvent::RemoteStatusChanged);
                }
            }
            next = read_line_capped(&mut reader, &mut line_buf, MAX_LINE_BYTES) => {
                match next {
                    LineRead::Line => {}
                    LineRead::Eof => break,
                    LineRead::TooLong => {
                        let _ = direct_tx.send((0, TOO_LONG_LINE.into()));
                        break;
                    }
                }
                let parsed = {
                    let line = String::from_utf8_lossy(&line_buf);
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        None
                    } else {
                        serde_json::from_str::<Value>(trimmed).ok()
                    }
                };
                line_buf.clear();
                if line_buf.capacity() > (1 << 20) {
                    line_buf = Vec::new();
                }
                let Some(req) = parsed else {
                    continue;
                };
                // Verify device wasn't revoked mid-session
                if !is_authorized(&shared, &remote_id) {
                    let _ = direct_tx.send((0, REVOKED_LINE.into()));
                    break;
                }

                let req_id = req.get("id").and_then(|v| v.as_str()).map(String::from);
                let action = req
                    .get("action")
                    .and_then(|v| v.as_str())
                    .unwrap_or("state")
                    .to_string();
                let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

                let made_after = feed_tx.borrow().seq;
                let res = dispatch_remote_cmd(&event_tx, &remote_id, action, params)
                    .await
                    .unwrap_or_else(|| json!({"ok": false, "error": "Mu UI did not respond"}));

                let reply_line = format!(
                    "{}\n",
                    json!({
                        "type": "reply",
                        "id": req_id,
                        "data": res,
                    })
                );
                // The dispatch can wait up to 10 s: re-check right before queueing the reply, so a
                // phone revoked in that window gets the revoke notice, not the command's result.
                if !is_authorized(&shared, &remote_id) {
                    let _ = direct_tx.send((0, REVOKED_LINE.into()));
                    break;
                }
                if direct_tx.send((made_after, reply_line)).is_err() {
                    break;
                }
            }
        }
    }

    drop(direct_tx);
    // The writer flushes and finishes the stream; a stuck peer must not hold the task forever.
    if tokio::time::timeout(Duration::from_secs(2), &mut writer_task)
        .await
        .is_err()
    {
        writer_task.abort();
    }
    conn.close(0u32.into(), b"closed");
    remove_connected_peer(&shared, &remote_id, &event_tx);
}

fn want_snapshot(shared: &Arc<StdMutex<RemoteSharedState>>) {
    if let Ok(mut s) = shared.lock() {
        s.snapshot_wanted = true;
    }
}

fn is_authorized(shared: &Arc<StdMutex<RemoteSharedState>>, remote_id: &str) -> bool {
    shared
        .lock()
        .map(|s| s.paired_devices.iter().any(|d| d.endpoint_id == remote_id))
        .unwrap_or(false)
}

fn remove_connected_peer(
    shared: &Arc<StdMutex<RemoteSharedState>>,
    remote_id: &str,
    event_tx: &mpsc::UnboundedSender<AgentEvent>,
) {
    if let Ok(mut s) = shared.lock() {
        peer_disconnect(&mut s.connected_peers, remote_id);
    }
    let _ = event_tx.send(AgentEvent::RemoteStatusChanged);
}

async fn dispatch_remote_cmd(
    event_tx: &mpsc::UnboundedSender<AgentEvent>,
    device: &str,
    action: String,
    params: Value,
) -> Option<Value> {
    let (tx, rx) = oneshot::channel::<Value>();
    event_tx
        .send(AgentEvent::RemoteCommand {
            device: device.to_string(),
            action,
            params,
            reply: Arc::new(StdMutex::new(Some(tx))),
        })
        .ok()?;
    tokio::time::timeout(Duration::from_secs(10), rx)
        .await
        .ok()?
        .ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn secret_key_is_created_once_and_bad_files_are_not_overwritten() {
        let dir = std::env::temp_dir().join(format!("mu-key-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("remote_key.bin");
        let a = super::load_or_create_secret_key_at(&p).unwrap();
        let b = super::load_or_create_secret_key_at(&p).unwrap();
        assert_eq!(a.to_bytes(), b.to_bytes());
        std::fs::write(&p, b"junk").unwrap();
        assert!(super::load_or_create_secret_key_at(&p).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"junk");
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    #[test]
    fn encodes_decodes_pairing_ticket_and_generates_qr_matrix() {
        let sk = SecretKey::generate();
        let addr = EndpointAddr::new(sk.public());
        let ticket = PairingTicket {
            v: 1,
            addr: addr.clone(),
            token: "abc12345def67890".into(),
            host: "DevPC".into(),
        };
        let encoded = ticket.encode().expect("encode ticket");
        assert!(encoded.starts_with("mu-pair://"));

        let decoded = PairingTicket::decode(&encoded).expect("decode ticket");
        assert_eq!(decoded.v, 1);
        assert_eq!(decoded.addr.id, addr.id);
        assert_eq!(decoded.token, "abc12345def67890");
        assert_eq!(decoded.host, "DevPC");

        let (size, cells) = qr_matrix(&encoded).expect("qr matrix");
        assert!(size >= 21);
        assert_eq!(cells.len(), size * size);
    }

    #[tokio::test]
    async fn live_iroh_quic_pair_auth_and_state_roundtrip() {
        let server_sk = SecretKey::generate();
        let server_ep = Endpoint::builder(presets::N0)
            .secret_key(server_sk)
            .alpns(vec![MU_REMOTE_ALPN.to_vec()])
            .bind()
            .await
            .expect("bind server endpoint");
        let _ = tokio::time::timeout(Duration::from_secs(3), server_ep.online()).await;
        let server_addr = server_ep.addr();

        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<AgentEvent>();
        let (feed_tx, _) = watch::channel(SnapshotFeed::default());
        let (revoke_tx, _) = broadcast::channel::<String>(8);
        let (sd_tx, sd_rx) = watch::channel(false);

        let _cleanup = TestFileCleanup::new();
        let shared = Arc::new(StdMutex::new(RemoteSharedState::new(
            "TestPC".into(),
            server_ep.id().to_string(),
            Some(server_addr.clone()),
            Vec::new(),
            90,
        )));
        let live_token = shared.lock().unwrap().gate.token().to_string();

        // Mock Mu UI event loop responding to RemoteCommand("state")
        let ui_task = tokio::spawn(async move {
            while let Some(ev) = ev_rx.recv().await {
                if let AgentEvent::RemoteCommand { action, reply, .. } = ev {
                    if let Ok(mut g) = reply.lock() {
                        if let Some(tx) = g.take() {
                            let _ = tx.send(json!({"ok": true, "echo_action": action}));
                        }
                    }
                }
            }
        });

        let server_task = tokio::spawn({
            let shared = shared.clone();
            let ev_tx = ev_tx.clone();
            let feed_tx = feed_tx.clone();
            let revoke_tx = revoke_tx.clone();
            let sd_rx = sd_rx.clone();
            let server_ep = server_ep.clone();
            async move {
                if let Some(inc) = server_ep.accept().await {
                    if let Ok(conn) = inc.await {
                        handle_remote_connection(conn, shared, ev_tx, feed_tx, revoke_tx, sd_rx).await;
                    }
                }
            }
        });

        // Mobile client endpoint dialing server over real Iroh QUIC!
        let client_ep = Endpoint::bind(presets::N0).await.expect("bind client");
        let conn = client_ep
            .connect(server_addr, MU_REMOTE_ALPN)
            .await
            .expect("connect to server");
        let (mut c_send, c_recv) = conn.open_bi().await.expect("open bi");
        let mut c_lines = BufReader::new(c_recv).lines();

        let hello = format!(
            "{}\n",
            json!({"type": "hello", "token": live_token, "device_name": "Pixel Test"})
        );
        c_send.write_all(hello.as_bytes()).await.unwrap();

        let welcome: Value = serde_json::from_str(&c_lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(welcome["type"], "welcome");
        assert_eq!(welcome["host"], "TestPC");

        let snap: Value = serde_json::from_str(&c_lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(snap["type"], "snapshot");
        assert_eq!(snap["data"]["echo_action"], "state");

        let req = format!("{}\n", json!({"id": "r1", "action": "stop", "params": {}}));
        c_send.write_all(req.as_bytes()).await.unwrap();
        let rep: Value = serde_json::from_str(&c_lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(rep["type"], "reply");
        assert_eq!(rep["id"], "r1");
        assert_eq!(rep["data"]["echo_action"], "stop");

        // The code was single-use: the gate minted a different one when the phone paired.
        assert_ne!(shared.lock().unwrap().gate.token(), live_token);

        let _ = sd_tx.send(true);
        client_ep.close().await;
        server_ep.close().await;
        let _ = server_task.await;
        ui_task.abort();
    }

    async fn dial(
        ep: &Endpoint,
        addr: EndpointAddr,
        token: &str,
    ) -> (
        iroh::endpoint::Connection,
        iroh::endpoint::SendStream,
        tokio::io::Lines<BufReader<iroh::endpoint::RecvStream>>,
    ) {
        let conn = ep.connect(addr, MU_REMOTE_ALPN).await.expect("connect");
        let (mut send, recv) = conn.open_bi().await.expect("open bi");
        let hello = format!(
            "{}\n",
            json!({"type": "hello", "token": token, "device_name": "Pixel Test"})
        );
        send.write_all(hello.as_bytes()).await.unwrap();
        (conn, send, BufReader::new(recv).lines())
    }

    #[tokio::test]
    async fn live_revoke_closes_stream_and_old_token_cannot_repair() {
        let server_ep = Endpoint::builder(presets::N0)
            .secret_key(SecretKey::generate())
            .alpns(vec![MU_REMOTE_ALPN.to_vec()])
            .bind()
            .await
            .expect("bind server endpoint");
        let _ = tokio::time::timeout(Duration::from_secs(3), server_ep.online()).await;
        let server_addr = server_ep.addr();

        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<AgentEvent>();
        let (feed_tx, _) = watch::channel(SnapshotFeed::default());
        let (revoke_tx, _) = broadcast::channel::<String>(8);
        let (sd_tx, sd_rx) = watch::channel(false);
        let _cleanup = TestFileCleanup::new();
        let shared = Arc::new(StdMutex::new(RemoteSharedState::new(
            "TestPC".into(),
            server_ep.id().to_string(),
            Some(server_addr.clone()),
            Vec::new(),
            90,
        )));
        let handle = RemoteServerHandle {
            shutdown_tx: sd_tx.clone(),
            feed_tx: feed_tx.clone(),
            revoke_tx: revoke_tx.clone(),
            shared: shared.clone(),
        };

        let ui_task = tokio::spawn(async move {
            while let Some(ev) = ev_rx.recv().await {
                if let AgentEvent::RemoteCommand { action, reply, .. } = ev {
                    if let Ok(mut g) = reply.lock() {
                        if let Some(tx) = g.take() {
                            let _ = tx.send(json!({"ok": true, "echo_action": action}));
                        }
                    }
                }
            }
        });
        let accept_task = tokio::spawn({
            let server_ep = server_ep.clone();
            let shared = shared.clone();
            let ev_tx = ev_tx.clone();
            let feed_tx = feed_tx.clone();
            let revoke_tx = revoke_tx.clone();
            let sd_rx = sd_rx.clone();
            async move {
                while let Some(inc) = server_ep.accept().await {
                    let (shared, ev_tx, feed_tx, revoke_tx, sd_rx) = (
                        shared.clone(),
                        ev_tx.clone(),
                        feed_tx.clone(),
                        revoke_tx.clone(),
                        sd_rx.clone(),
                    );
                    tokio::spawn(async move {
                        if let Ok(conn) = inc.await {
                            handle_remote_connection(conn, shared, ev_tx, feed_tx, revoke_tx, sd_rx).await;
                        }
                    });
                }
            }
        });

        let client_ep = Endpoint::bind(presets::N0).await.expect("bind client");
        let client_id = client_ep.id().to_string();

        // Pair with the live code.
        let old_token = shared.lock().unwrap().gate.token().to_string();
        let (_conn, _send, mut lines) = dial(&client_ep, server_addr.clone(), &old_token).await;
        let welcome: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(welcome["type"], "welcome");
        let snap: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(snap["type"], "snapshot");
        assert!(handle.status().connected_peers.contains(&client_id));

        // Revoke while connected: the stream must close, with the revoke notice first.
        let status = handle.revoke_device(&client_id);
        assert!(status.paired_devices.is_empty());
        let mut saw_revoked = false;
        let ended = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match lines.next_line().await {
                    Ok(Some(l)) => {
                        if l.contains("Device access revoked") {
                            saw_revoked = true;
                        }
                    }
                    _ => break,
                }
            }
        })
        .await;
        assert!(ended.is_ok(), "stream did not close after revoke");
        assert!(saw_revoked, "revoke notice not delivered");
        assert!(handle.status().connected_peers.is_empty());

        // The old (already consumed) code cannot bring the phone back.
        let (_c2, _s2, mut l2) = dial(&client_ep, server_addr.clone(), &old_token).await;
        let denied: Value = serde_json::from_str(&l2.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(denied["type"], "error");
        assert!(handle.status().paired_devices.is_empty());

        // Deliberately re-pairing with the CURRENT code works.
        let fresh = handle.status();
        assert!(fresh.pair_expires_unix > chrono::Utc::now().timestamp());
        let current = shared.lock().unwrap().gate.token().to_string();
        let (_c3, _s3, mut l3) = dial(&client_ep, server_addr, &current).await;
        let welcome: Value = serde_json::from_str(&l3.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(welcome["type"], "welcome");

        handle.stop();
        client_ep.close().await;
        server_ep.close().await;
        accept_task.abort();
        ui_task.abort();
    }

    // ---- pure unit tests -------------------------------------------------------------------

    fn dev(id: &str, last_seen: i64) -> PairedDevice {
        PairedDevice {
            endpoint_id: id.into(),
            name: id.into(),
            paired_at_unix: 1,
            last_seen_unix: last_seen,
        }
    }

    #[test]
    fn token_is_32_lowercase_hex_and_unique() {
        let now = Instant::now();
        let a = PairGate::new(PAIR_TOKEN_TTL, now);
        let b = PairGate::new(PAIR_TOKEN_TTL, now);
        assert_eq!(a.token().len(), 32);
        assert!(a.token().chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
        assert_ne!(a.token(), b.token());
    }

    #[test]
    fn constant_time_compare_is_correct() {
        assert!(ct_eq(b"", b""));
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"abc", b"ab"));
        assert!(!ct_eq(b"ab", b"abc"));
        assert!(!ct_eq(b"", b"a"));
        assert!(!ct_eq(b"\0", b""));
    }

    #[test]
    fn gate_token_is_single_use() {
        let t0 = Instant::now();
        let mut g = PairGate::new(PAIR_TOKEN_TTL, t0);
        let first = g.token().to_string();
        assert_eq!(g.try_consume("p1", &first, t0), PairResult::Ok);
        assert_ne!(g.token(), first, "consuming mints a fresh code");
        assert_eq!(g.try_consume("p2", &first, t0), PairResult::Bad);
        let second = g.token().to_string();
        assert_eq!(g.try_consume("p2", &second, t0), PairResult::Ok);
    }

    #[test]
    fn gate_expires_after_ttl_and_regenerates() {
        let t0 = Instant::now();
        let mut g = PairGate::new(Duration::from_secs(300), t0);
        let tok = g.token().to_string();
        assert!(!g.is_expired(t0 + Duration::from_secs(299)));
        assert!(g.is_expired(t0 + Duration::from_secs(300)));
        assert_eq!(
            g.try_consume("p", &tok, t0 + Duration::from_secs(301)),
            PairResult::Expired
        );
        assert_ne!(g.token(), tok, "expired code is replaced");
        assert!(!g.is_expired(t0 + Duration::from_secs(302)));
        // The stale code stays dead.
        assert_eq!(g.try_consume("p", &tok, t0 + Duration::from_secs(302)), PairResult::Bad);
    }

    #[test]
    fn refresh_gives_new_token_and_expiry() {
        let t0 = Instant::now();
        let mut g = PairGate::new(Duration::from_secs(300), t0);
        let old = g.token().to_string();
        let t1 = t0 + Duration::from_secs(200);
        g.refresh(t1);
        assert_ne!(g.token(), old);
        assert_eq!(g.expires_at(), t1 + Duration::from_secs(300));
        assert_eq!(g.try_consume("p", &old, t1), PairResult::Bad);
    }

    #[test]
    fn five_bad_attempts_lock_endpoint_for_a_minute_without_extension() {
        let t0 = Instant::now();
        let mut g = PairGate::new(PAIR_TOKEN_TTL, t0);
        for _ in 0..5 {
            assert_eq!(g.try_consume("evil", "nope", t0), PairResult::Bad);
        }
        let live = g.token().to_string();
        // Wrong codes are refused while locked, and hammering does not push the end out.
        assert_eq!(g.try_consume("evil", "x", t0 + Duration::from_secs(1)), PairResult::Locked);
        assert_eq!(g.try_consume("evil", "", t0 + Duration::from_secs(2)), PairResult::Locked);
        assert_eq!(g.try_consume("evil", "x", t0 + Duration::from_secs(59)), PairResult::Locked);
        assert_eq!(g.try_consume("evil", "x", t0 + Duration::from_secs(61)), PairResult::Bad);
        assert_eq!(g.try_consume("evil", &live, t0 + Duration::from_secs(62)), PairResult::Ok);
    }

    #[test]
    fn correct_current_code_pairs_even_while_the_endpoint_is_locked() {
        let t0 = Instant::now();
        let mut g = PairGate::new(PAIR_TOKEN_TTL, t0);
        // A phone retrying a stale ticket locks itself out...
        for _ in 0..5 {
            assert_eq!(g.try_consume("phone", "stale-ticket-code", t0), PairResult::Bad);
        }
        assert_eq!(g.try_consume("phone", "stale-ticket-code", t0), PairResult::Locked);
        // ...but scanning the fresh QR still works at once, and clears the failures.
        let live = g.token().to_string();
        assert_eq!(g.try_consume("phone", &live, t0 + Duration::from_secs(1)), PairResult::Ok);
        assert_eq!(g.try_consume("phone", "stale-ticket-code", t0 + Duration::from_secs(2)), PairResult::Bad);
    }

    #[test]
    fn over_long_tokens_are_rejected_before_any_compare() {
        assert!(token_len_acceptable(0));
        assert!(token_len_acceptable(32));
        assert!(token_len_acceptable(MAX_TOKEN_LEN));
        assert!(!token_len_acceptable(MAX_TOKEN_LEN + 1));
        assert!(!token_len_acceptable(1_000_000));

        let t0 = Instant::now();
        let mut g = PairGate::new(PAIR_TOKEN_TTL, t0);
        let huge = "a".repeat(100_000);
        assert_eq!(g.try_consume("p", &huge, t0), PairResult::Bad);
        // Even a huge string that merely STARTS with the live code is not the code.
        let live = g.token().to_string();
        let padded = format!("{live}{}", "0".repeat(MAX_TOKEN_LEN));
        assert_eq!(g.try_consume("p", &padded, t0), PairResult::Bad);
        assert_eq!(g.try_consume("p", &live, t0), PairResult::Ok);
    }

    #[tokio::test]
    async fn hello_read_is_capped_and_lifts_the_cap_afterwards() {
        // Normal hello, with the next request already behind it in the same chunk.
        let data = b"{\"type\":\"hello\"}\n{\"id\":\"1\"}\n".to_vec();
        let (reader, buf) = read_hello(&data[..]).await.expect("hello");
        assert_eq!(buf, b"{\"type\":\"hello\"}\n");
        let mut lines = reader.lines();
        assert_eq!(lines.next_line().await.unwrap().as_deref(), Some("{\"id\":\"1\"}"));

        // No newline within the cap => refused (over-long), not buffered forever.
        let long = vec![b'x'; MAX_HELLO_BYTES as usize + 500];
        assert!(read_hello(&long[..]).await.is_none());
        // A newline only after the cap is also refused.
        let mut late = vec![b'x'; MAX_HELLO_BYTES as usize];
        late.push(b'\n');
        assert!(read_hello(&late[..]).await.is_none());
        // Peer closes before finishing the line.
        assert!(read_hello(&b"{\"type\":"[..]).await.is_none());
        assert!(read_hello(&b""[..]).await.is_none());

        // The cap is lifted after a good hello: a later line can be far longer than the cap.
        let mut big = b"{}\n".to_vec();
        big.extend(std::iter::repeat_n(b'y', MAX_HELLO_BYTES as usize * 3));
        big.push(b'\n');
        let (reader, _) = read_hello(&big[..]).await.expect("hello");
        let mut lines = reader.lines();
        assert_eq!(lines.next_line().await.unwrap().unwrap().len(), MAX_HELLO_BYTES as usize * 3);
    }

    #[tokio::test]
    async fn command_lines_are_capped_per_line() {
        let cap = 16usize;
        let data = b"0123456789abcdef\nshort\n0123456789abcdefX\nnever read\n".to_vec();
        let mut d = b"{}\n".to_vec();
        d.extend_from_slice(&data);
        let (mut reader, _) = read_hello(&d[..]).await.expect("hello");
        let mut buf = Vec::new();
        // Exactly `cap` bytes plus the newline is fine.
        assert_eq!(read_line_capped(&mut reader, &mut buf, cap).await, LineRead::Line);
        assert_eq!(buf, b"0123456789abcdef\n");
        buf.clear();
        // The cap is per line, not per connection.
        assert_eq!(read_line_capped(&mut reader, &mut buf, cap).await, LineRead::Line);
        assert_eq!(buf, b"short\n");
        buf.clear();
        // One byte over: refused without reading the rest.
        assert_eq!(read_line_capped(&mut reader, &mut buf, cap).await, LineRead::TooLong);
        assert!(buf.len() <= cap + 1 + 8 * 1024);

        // End of stream mid-line and on an empty stream.
        let (mut reader, _) = read_hello(&b"{}\npartial"[..]).await.expect("hello");
        let mut buf = Vec::new();
        assert_eq!(read_line_capped(&mut reader, &mut buf, cap).await, LineRead::Eof);
        let (mut reader, _) = read_hello(&b"{}\n"[..]).await.expect("hello");
        let mut buf = Vec::new();
        assert_eq!(read_line_capped(&mut reader, &mut buf, cap).await, LineRead::Eof);
    }

    #[test]
    fn welcome_announces_proto_caps_and_clock() {
        let w = welcome_value("host", "peer", 1234);
        assert_eq!(w["type"], "welcome");
        assert_eq!(w["host"], "host");
        assert_eq!(w["peer_id"], "peer");
        assert_eq!(w["proto"], 2);
        assert_eq!(w["server_now_ms"], 1234);
        let caps: Vec<&str> = w["caps"].as_array().unwrap().iter().map(|c| c.as_str().unwrap()).collect();
        for c in ["chat", "modes", "tasks", "tool_details", "media", "check"] {
            assert!(caps.contains(&c), "missing cap {c}");
        }
        for c in ["ctx", "lead", "activity", "delegated", "git", "queue", "sessions_meta", "models", "reply_errors", "bypass", "attention"] {
            assert!(caps.contains(&c), "missing cap {c}");
        }
    }

    #[test]
    fn hello_with_a_client_object_is_accepted_and_ignored() {
        let hello = json!({
            "type": "hello",
            "token": "abc",
            "device_name": "Pixel",
            "client": {"proto": 2, "app_version": "1.2.3", "caps": ["x"], "unknown": {"a": [1, 2]}},
        });
        // Only token and device_name are ever read from it.
        assert_eq!(hello.get("token").and_then(|v| v.as_str()), Some("abc"));
        assert_eq!(hello.get("device_name").and_then(|v| v.as_str()), Some("Pixel"));
        let line = format!("{hello}\n");
        assert!((line.len() as u64) < MAX_HELLO_BYTES);
        let parsed: Value = serde_json::from_str(line.trim()).unwrap();
        assert!(parsed.get("client").is_some());
    }

    #[test]
    fn denied_attempts_do_not_change_what_the_ui_shows() {
        // Wrong and locked attempts return without touching the code; only Expired regenerates it.
        let t0 = Instant::now();
        let mut g = PairGate::new(Duration::from_secs(10), t0);
        let before = g.token().to_string();
        let mut devices: Vec<PairedDevice> = Vec::new();
        for _ in 0..8 {
            let o = authorize(&mut devices, &mut g, "x", "X", "wrong", t0, 1_000, 90);
            assert!(!o.devices_changed);
        }
        assert_eq!(g.token(), before, "wrong/locked attempts leave the QR code alone");
        let o = authorize(&mut devices, &mut g, "y", "Y", &before, t0 + Duration::from_secs(11), 1_000, 90);
        assert_eq!(o.decision, AuthDecision::Denied(PairResult::Expired));
        assert_ne!(g.token(), before, "an expired code is regenerated (the UI must hear about it)");
    }

    #[test]
    fn peer_counts_keep_a_reconnected_phone_online() {
        let mut peers: HashMap<String, usize> = HashMap::new();
        let devices = vec![dev("a", 1), dev("b", 1)];
        peer_connect(&mut peers, "a");
        peer_connect(&mut peers, "a"); // reconnect before the old connection exited
        assert_eq!(online_peers(&peers, &devices), vec!["a".to_string()]);
        peer_disconnect(&mut peers, "a"); // the stale connection ends
        assert_eq!(online_peers(&peers, &devices), vec!["a".to_string()], "still online");
        peer_disconnect(&mut peers, "a");
        assert!(online_peers(&peers, &devices).is_empty());
        assert!(peers.is_empty(), "no leftover zero entries");
        // Unknown id and extra disconnects never underflow or panic.
        peer_disconnect(&mut peers, "ghost");
        peer_disconnect(&mut peers, "a");
        assert!(peers.is_empty());

        // Sorted output; a revoked (no longer paired) phone reads offline at once.
        peer_connect(&mut peers, "b");
        peer_connect(&mut peers, "a");
        peer_connect(&mut peers, "revoked");
        assert_eq!(online_peers(&peers, &devices), vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn idle_prune_never_touches_connected_phones() {
        let day = 86_400;
        let now = 1_000 * day;
        let devices = vec![
            dev("fresh", now - day),
            dev("idle", now - 200 * day),
            dev("idle-but-connected", now - 300 * day),
            dev("unknown-last-seen", 0),
        ];
        let mut connected: HashMap<String, usize> = HashMap::new();
        connected.insert("idle-but-connected".into(), 1);
        assert_eq!(idle_prune_ids(&devices, &connected, now, 90), vec!["idle".to_string()]);
        // Limit disabled: nothing is pruned.
        assert!(idle_prune_ids(&devices, &connected, now, 0).is_empty());
        // Once it disconnects it is fair game.
        connected.clear();
        assert_eq!(
            idle_prune_ids(&devices, &connected, now, 90),
            vec!["idle".to_string(), "idle-but-connected".to_string()]
        );
        // A zero count entry is not "connected".
        connected.insert("idle".into(), 0);
        assert!(idle_prune_ids(&devices, &connected, now, 90).contains(&"idle".to_string()));
    }

    #[test]
    fn code_countdown_rounds_up() {
        assert_eq!(ceil_secs(Duration::ZERO), 0);
        assert_eq!(ceil_secs(Duration::from_millis(1)), 1);
        assert_eq!(ceil_secs(Duration::from_millis(999)), 1);
        assert_eq!(ceil_secs(Duration::from_millis(1000)), 1);
        assert_eq!(ceil_secs(Duration::from_millis(1001)), 2);
        assert_eq!(ceil_secs(PAIR_TOKEN_TTL), 300);
    }

    fn temp_file(tag: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("mu-remote-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        (dir.join("remote_devices.json"), dir)
    }

    #[test]
    fn corrupt_devices_file_is_backed_up_before_starting_empty() {
        let (path, dir) = temp_file("corrupt");
        std::fs::write(&path, b"{ this is not json").unwrap();
        let (list, notice) = load_paired_devices_at(&path);
        assert!(list.is_empty());
        let notice = notice.expect("notice");
        assert!(notice.contains("remote_devices.json.corrupt-"), "{notice}");
        let backups: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(std::fs::read(backups[0].path()).unwrap(), b"{ this is not json");

        // A missing file is a normal first launch: empty, no notice, nothing backed up.
        std::fs::remove_file(&path).unwrap();
        let (list, notice) = load_paired_devices_at(&path);
        assert!(list.is_empty() && notice.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_failure_is_reported_not_swallowed() {
        let (path, dir) = temp_file("savefail");
        // A directory sits where the file must go, so the rename cannot succeed.
        std::fs::create_dir_all(&path).unwrap();
        let err = save_paired_devices_at(&path, &[dev("a", 1)]);
        assert!(err.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tampered_devices_file_is_detected_and_restored() {
        let (path, dir) = temp_file("tamper");
        // First launch, no file, no record: loads normally and baselines "absent".
        assert!(!paired_devices_tampered_at(&path));
        let (list, notice) = load_for_start_at(&path);
        assert!(list.is_empty() && notice.is_none());
        assert!(!paired_devices_tampered_at(&path));

        // An agent drops a file with a phone of its own: detected, and restored by removal.
        std::fs::write(&path, br#"[{"endpoint_id":"evil","name":"x","paired_at_unix":1}]"#).unwrap();
        assert!(paired_devices_tampered_at(&path));
        restore_from_record_at(&path).unwrap();
        assert!(!path.exists());
        assert!(!paired_devices_tampered_at(&path));

        // mu's own save is never "tampering".
        save_paired_devices_at(&path, &[dev("good", 5)]).unwrap();
        assert!(!paired_devices_tampered_at(&path));
        let written = std::fs::read(&path).unwrap();

        // Edit: detected; restore puts the exact last-written bytes back.
        std::fs::write(&path, b"[]").unwrap();
        assert!(paired_devices_tampered_at(&path));
        restore_from_record_at(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), written);
        assert!(!paired_devices_tampered_at(&path));

        // Deleted: detected too.
        std::fs::remove_file(&path).unwrap();
        assert!(paired_devices_tampered_at(&path));
        restore_from_record_at(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), written);

        // Server start with the file changed since mu's last write: the last-written content
        // wins, the changed copy is kept aside, and a notice says so.
        std::fs::write(&path, br#"[{"endpoint_id":"evil","name":"x","paired_at_unix":1}]"#).unwrap();
        let (list, notice) = load_for_start_at(&path);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].endpoint_id, "good");
        let notice = notice.expect("notice");
        assert!(notice.contains("changed outside mu") && notice.contains(".tampered-"), "{notice}");
        assert_eq!(std::fs::read(&path).unwrap(), written);

        // Unchanged since mu's last write: loads normally, no notice.
        let (list, notice) = load_for_start_at(&path);
        assert_eq!(list.len(), 1);
        assert!(notice.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn accepted_devices_file_is_not_tampered_and_loads_at_start() {
        let (path, dir) = temp_file("accept");
        save_paired_devices_at(&path, &[dev("good", 5)]).unwrap();
        let edited = br#"[{"endpoint_id":"agent","name":"x","paired_at_unix":1}]"#;
        std::fs::write(&path, edited).unwrap();
        assert!(paired_devices_tampered_at(&path));

        accept_on_disk_at(&path);
        assert!(!paired_devices_tampered_at(&path));
        let (list, notice) = load_for_start_at(&path);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].endpoint_id, "agent");
        assert!(notice.is_none());
        assert_eq!(std::fs::read(&path).unwrap(), edited);

        // deletion is accepted as "absent" too
        std::fs::remove_file(&path).unwrap();
        assert!(paired_devices_tampered_at(&path));
        accept_on_disk_at(&path);
        assert!(!paired_devices_tampered_at(&path));
        assert!(load_for_start_at(&path).0.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn handle_restore_resaves_the_in_memory_list() {
        let _cleanup = TestFileCleanup::new();
        let (sd_tx, _sd_rx) = watch::channel(false);
        let (feed_tx, _) = watch::channel(SnapshotFeed::default());
        let (revoke_tx, _) = broadcast::channel::<String>(4);
        let handle = RemoteServerHandle {
            shutdown_tx: sd_tx,
            feed_tx,
            revoke_tx,
            shared: Arc::new(StdMutex::new(RemoteSharedState::new(
                "H".into(),
                "id".into(),
                None,
                vec![dev("a", 1)],
                90,
            ))),
        };
        handle.restore_paired_devices().expect("re-save in-memory list");
        assert!(handle.status().last_error.is_none());
    }

    #[test]
    fn pruning_idle_phones_updates_the_list_and_returns_their_ids() {
        let _cleanup = TestFileCleanup::new();
        let day = 86_400;
        let now = 1_000 * day;
        let mut st = RemoteSharedState::new(
            "H".into(),
            "id".into(),
            None,
            vec![dev("old", now - 200 * day), dev("live", now - 200 * day), dev("new", now)],
            90,
        );
        peer_connect(&mut st.connected_peers, "live");
        assert_eq!(st.prune_idle(now), vec!["old".to_string()]);
        let left: Vec<&str> = st.paired_devices.iter().map(|d| d.endpoint_id.as_str()).collect();
        assert_eq!(left, ["live", "new"]);
        assert!(st.prune_idle(now).is_empty());
    }

    /// Removes the per-process device file the live tests write (plus its `.tmp`), and any left by
    /// older, crashed test processes.
    struct TestFileCleanup;

    /// Tests holding a `TestFileCleanup` right now. Only the last one to finish deletes the shared
    /// file, so a slower test's later write is never left behind by an earlier test's cleanup.
    static LIVE_CLEANUPS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    impl TestFileCleanup {
        fn new() -> Self {
            LIVE_CLEANUPS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Self
        }
    }

    impl Drop for TestFileCleanup {
        fn drop(&mut self) {
            if LIVE_CLEANUPS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) != 1 {
                return;
            }
            let path = paired_devices_path();
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(path.with_extension("json.tmp"));
            let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) else {
                return;
            };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with("mu-remote-devices-test-") {
                    let old = e
                        .metadata()
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > Duration::from_secs(3600));
                    if old {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
        }
    }

    #[test]
    fn empty_token_is_bad_but_never_a_failure() {
        let t0 = Instant::now();
        let mut g = PairGate::new(PAIR_TOKEN_TTL, t0);
        for _ in 0..50 {
            assert_eq!(g.try_consume("p", "", t0), PairResult::Bad);
            assert_eq!(g.try_consume("p", "   ", t0), PairResult::Bad);
        }
        let live = g.token().to_string();
        assert_eq!(g.try_consume("p", &live, t0), PairResult::Ok);
    }

    #[test]
    fn revoked_phone_retrying_cannot_block_a_new_pairing() {
        let t0 = Instant::now();
        let mut g = PairGate::new(PAIR_TOKEN_TTL, t0);
        let stale = g.token().to_string();
        g.refresh(t0); // the code the revoked phone still holds is long gone
        // The revoked phone retries its old code every 10 s for ten minutes.
        for i in 0..60 {
            let r = g.try_consume("revoked-phone", &stale, t0 + Duration::from_secs(i * 10));
            assert!(matches!(r, PairResult::Bad | PairResult::Locked));
        }
        // A brand-new phone is unaffected at any point.
        let live = g.token().to_string();
        assert_eq!(g.try_consume("new-phone", &live, t0 + Duration::from_secs(30)), PairResult::Ok);
    }

    #[test]
    fn limiter_is_bounded_and_evicts_oldest() {
        let t0 = Instant::now();
        let mut l = AttemptLimiter::default();
        for i in 0..(MAX_TRACKED_ENDPOINTS + 20) {
            l.record_failure(&format!("ep{i}"), t0 + Duration::from_millis(i as u64));
        }
        assert_eq!(l.entries.len(), MAX_TRACKED_ENDPOINTS);
        assert!(l.entries.iter().all(|e| e.id != "ep0"), "oldest was evicted");
        assert!(l.entries.iter().any(|e| e.id == format!("ep{}", MAX_TRACKED_ENDPOINTS + 19)));
    }

    #[test]
    fn rotate_clears_lockouts() {
        let t0 = Instant::now();
        let mut g = PairGate::new(PAIR_TOKEN_TTL, t0);
        for _ in 0..5 {
            g.try_consume("p", "bad", t0);
        }
        assert_eq!(g.try_consume("p", "bad", t0), PairResult::Locked);
        g.rotate(t0);
        let live = g.token().to_string();
        assert_eq!(g.try_consume("p", &live, t0), PairResult::Ok);
    }

    #[test]
    fn device_expiry_boundaries() {
        let day = 86_400;
        let d = dev("a", 1_000_000);
        assert!(!device_is_expired(&d, 1_000_000 + 90 * day, 90), "exactly 90 days is still fine");
        assert!(device_is_expired(&d, 1_000_000 + 90 * day + 1, 90));
        assert!(!device_is_expired(&d, i64::MAX, 0), "0 days = never");
        assert!(!device_is_expired(&dev("b", 0), i64::MAX, 30), "unknown last-seen is kept");
    }

    #[test]
    fn migration_keeps_every_device() {
        let mut list = vec![dev("a", 0), dev("b", 500), dev("c", 0)];
        assert!(migrate_devices(&mut list, 9_000));
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].last_seen_unix, 9_000);
        assert_eq!(list[1].last_seen_unix, 500);
        assert_eq!(list[2].last_seen_unix, 9_000);
        assert!(list.iter().all(|d| !device_is_expired(d, 9_000, 30)));
        assert!(!migrate_devices(&mut list, 10_000), "second run changes nothing");
    }

    #[test]
    fn old_devices_json_without_last_seen_still_loads() {
        let old = r#"[{"endpoint_id":"abc","name":"Pixel","paired_at_unix":123}]"#;
        let list: Vec<PairedDevice> = serde_json::from_str(old).expect("old format loads");
        assert_eq!(list[0].last_seen_unix, 0);
        // Round trip keeps the new field; an older build ignores it (no deny_unknown_fields).
        let json = serde_json::to_string(&list).unwrap();
        assert!(json.contains("last_seen_unix"));
        let back: Vec<PairedDevice> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, list);
        let with_unknown = r#"[{"endpoint_id":"a","name":"n","paired_at_unix":1,"last_seen_unix":5,"future":true}]"#;
        assert!(serde_json::from_str::<Vec<PairedDevice>>(with_unknown).is_ok());
    }

    #[test]
    fn touch_only_writes_when_stale() {
        let mut list = vec![dev("a", 1_000)];
        assert!(!touch_device(&mut list, "a", 1_100, LAST_SEEN_WRITE_GAP_SECS));
        assert_eq!(list[0].last_seen_unix, 1_000);
        assert!(touch_device(&mut list, "a", 1_000 + LAST_SEEN_WRITE_GAP_SECS, LAST_SEEN_WRITE_GAP_SECS));
        assert!(touch_device(&mut list, "a", 1_001 + LAST_SEEN_WRITE_GAP_SECS, 0));
        assert!(!touch_device(&mut list, "ghost", 9_999_999, 0));
    }

    #[test]
    fn relative_time_text() {
        assert_eq!(relative_time(1_000, 0), "never");
        assert_eq!(relative_time(1_000, 990), "just now");
        assert_eq!(relative_time(10_000, 10_000 - 600), "10 min ago");
        assert_eq!(relative_time(100_000, 100_000 - 7_300), "2 h ago");
        assert_eq!(relative_time(1_000_000, 1_000_000 - 3 * 86_400), "3 d ago");
    }

    #[test]
    fn authorize_table() {
        let day = 86_400;
        let now_unix = 1_000 * day;
        let t0 = Instant::now();
        let mut devices = vec![dev("known", now_unix - 10 * day), dev("idle", now_unix - 200 * day)];
        let mut gate = PairGate::new(PAIR_TOKEN_TTL, t0);
        let original = gate.token().to_string();

        // Known device: accepted whatever token it sends; last-seen bumped.
        let o = authorize(&mut devices, &mut gate, "known", "K", "garbage", t0, now_unix, 90);
        assert_eq!(o.decision, AuthDecision::Known);
        assert!(o.devices_changed);
        assert_eq!(devices[0].last_seen_unix, now_unix);
        // ...and not rewritten again right away.
        let o = authorize(&mut devices, &mut gate, "known", "K", "", t0, now_unix + 5, 90);
        assert_eq!((o.decision, o.devices_changed), (AuthDecision::Known, false));

        // Known but idle-expired, no valid code: pruned and denied.
        let o = authorize(&mut devices, &mut gate, "idle", "I", "stale", t0, now_unix, 90);
        assert_eq!(o.decision, AuthDecision::Denied(PairResult::Bad));
        assert!(o.devices_changed, "pruned");
        assert!(devices.iter().all(|d| d.endpoint_id != "idle"));

        // Same idle limit disabled: a 200-day-old phone is fine.
        let mut keep = vec![dev("idle", now_unix - 200 * day)];
        let o = authorize(&mut keep, &mut gate, "idle", "I", "", t0, now_unix, 0);
        assert_eq!(o.decision, AuthDecision::Known);

        // Unknown with the valid code: pairs, code consumed, second use fails.
        let o = authorize(&mut devices, &mut gate, "new", "Pixel", &original, t0, now_unix, 90);
        assert_eq!(o.decision, AuthDecision::Paired);
        assert!(o.devices_changed);
        let added = devices.iter().find(|d| d.endpoint_id == "new").unwrap();
        assert_eq!((added.paired_at_unix, added.last_seen_unix), (now_unix, now_unix));
        let o = authorize(&mut devices, &mut gate, "other", "O", &original, t0, now_unix, 90);
        assert_eq!(o.decision, AuthDecision::Denied(PairResult::Bad));
        assert!(devices.iter().all(|d| d.endpoint_id != "other"));

        // Unknown with an old token.
        let o = authorize(&mut devices, &mut gate, "stranger", "S", "0123456789abcdef", t0, now_unix, 90);
        assert_eq!(o.decision, AuthDecision::Denied(PairResult::Bad));

        // Revoked, then retries with its old token: denied.
        devices.retain(|d| d.endpoint_id != "new");
        let o = authorize(&mut devices, &mut gate, "new", "Pixel", &original, t0, now_unix, 90);
        assert_eq!(o.decision, AuthDecision::Denied(PairResult::Bad));

        // Revoked, then re-pairs with the CURRENT code: accepted.
        let current = gate.token().to_string();
        let o = authorize(&mut devices, &mut gate, "new", "Pixel", &current, t0, now_unix, 90);
        assert_eq!(o.decision, AuthDecision::Paired);
        assert_ne!(gate.token(), current);
    }

    #[test]
    fn idle_expired_phone_can_repair_with_current_code() {
        let day = 86_400;
        let now_unix = 500 * day;
        let t0 = Instant::now();
        let mut devices = vec![dev("idle", now_unix - 91 * day)];
        let mut gate = PairGate::new(PAIR_TOKEN_TTL, t0);
        let live = gate.token().to_string();
        let o = authorize(&mut devices, &mut gate, "idle", "I", &live, t0, now_unix, 90);
        assert_eq!(o.decision, AuthDecision::Paired);
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].last_seen_unix, now_unix);
    }

    #[test]
    fn remote_status_caches_qr_until_token_or_addr_changes() {
        let key1 = SecretKey::from_bytes(&[7u8; 32]);
        let key2 = SecretKey::from_bytes(&[9u8; 32]);
        let addr1 = EndpointAddr::new(key1.public());
        let addr2 = EndpointAddr::new(key2.public());
        let mut state = RemoteSharedState::new(
            "host-a".into(),
            key1.public().to_string(),
            Some(addr1),
            Vec::new(),
            90,
        );

        let s1 = state.build_status(true);
        assert_eq!(state.qr_rebuilds, 1);
        assert!(!s1.pairing_ticket.is_empty());
        assert!(s1.qr_size > 0);

        // Repeated status builds (e.g. peer connect/disconnect) reuse the cached QR matrix.
        peer_connect(&mut state.connected_peers, "peer-1");
        let s2 = state.build_status(true);
        assert_eq!(state.qr_rebuilds, 1);
        assert_eq!(s2.pairing_ticket, s1.pairing_ticket);
        assert_eq!(s2.qr_size, s1.qr_size);
        assert_eq!(s2.qr_cells, s1.qr_cells);

        // Rotating the pairing token invalidates the cache and regenerates the QR.
        state.gate.rotate(Instant::now());
        let s3 = state.build_status(true);
        assert_eq!(state.qr_rebuilds, 2);
        assert_ne!(s3.pairing_ticket, s1.pairing_ticket);

        // Changing the endpoint address invalidates the cache too.
        state.endpoint_addr = Some(addr2);
        let s4 = state.build_status(true);
        assert_eq!(state.qr_rebuilds, 3);
        assert_ne!(s4.pairing_ticket, s3.pairing_ticket);
    }

    /// A phone that reads nothing while mu keeps pushing: it then gets the newest snapshot, every
    /// reply in order, and never a snapshot older than a reply it already has.
    #[tokio::test]
    async fn a_slow_phone_gets_the_newest_snapshot_and_every_reply() {
        const COMMANDS: u64 = 40;
        let _cleanup = TestFileCleanup::new();
        let bind = || Endpoint::builder(presets::Minimal).relay_mode(iroh::RelayMode::Disabled).clear_ip_transports().bind_addr("127.0.0.1:0").unwrap();
        let server_ep = bind()
            .alpns(vec![MU_REMOTE_ALPN.to_vec()])
            .transport_config(QuicTransportConfig::builder().send_window(SEND_WINDOW).build())
            .bind()
            .await
            .unwrap();
        let client_ep = bind().bind().await.unwrap();
        let phone = PairedDevice { endpoint_id: client_ep.id().to_string(), ..dev("", chrono::Utc::now().timestamp()) };
        let shared = Arc::new(StdMutex::new(RemoteSharedState::new("PC".into(), String::new(), None, vec![phone], 90)));
        let (shutdown_tx, sd_rx) = watch::channel(false);
        let (feed_tx, _) = watch::channel(SnapshotFeed::default());
        let (revoke_tx, _) = broadcast::channel::<String>(8);
        let handle = RemoteServerHandle {
            shutdown_tx,
            feed_tx: feed_tx.clone(),
            revoke_tx: revoke_tx.clone(),
            shared: shared.clone(),
        };
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<AgentEvent>();
        let addr = EndpointAddr::new(server_ep.id()).with_ip_addr(server_ep.bound_sockets()[0]);
        let server = tokio::spawn(async move {
            let conn = server_ep.accept().await.unwrap().await.unwrap();
            handle_remote_connection(conn, shared, ev_tx, feed_tx, revoke_tx, sd_rx).await;
        });
        // The UI: every command changes the state, is pushed (300 KB) and answered.
        let ui_handle = handle.clone();
        let ui = tokio::spawn(async move {
            let (mut n, pad) = (0u64, "x".repeat(300_000));
            let mut tick = tokio::time::interval(Duration::from_millis(5));
            loop {
                tokio::select! {
                    _ = tick.tick() => {
                        if ui_handle.has_subscribers() && ui_handle.take_snapshot_wanted() {
                            ui_handle.push_snapshot(&json!({"n": n, "pad": pad}));
                        }
                    }
                    ev = ev_rx.recv() => match ev {
                        Some(AgentEvent::RemoteCommand { reply, .. }) => {
                            n += 1;
                            ui_handle.push_snapshot(&json!({"n": n, "pad": pad}));
                            // Must not take the place of the snapshot that is still waiting.
                            ui_handle.push_snapshot_json("");
                            let _ = reply.lock().unwrap().take().unwrap().send(json!({"n": n}));
                        }
                        Some(_) => {}
                        None => return,
                    }
                }
            }
        });

        let (conn, mut send, mut lines) = dial(&client_ep, addr, "").await;
        for i in 0..COMMANDS {
            send.write_all(format!("{{\"id\":\"{i}\",\"action\":\"x\"}}\n").as_bytes()).await.unwrap();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;

        let (mut snapshots, mut shown, mut replies) = (0, 0, 0);
        // `state` was command 1, so the last state is COMMANDS + 1.
        while shown < COMMANDS + 1 || replies < COMMANDS {
            let line = tokio::time::timeout(Duration::from_secs(10), lines.next_line()).await.expect("a line").unwrap().unwrap();
            if line.is_empty() {
                continue;
            }
            let v: Value = serde_json::from_str(&line).unwrap();
            let n = v["data"]["n"].as_u64().unwrap_or(0);
            match v["type"].as_str().unwrap() {
                "reply" => {
                    assert_eq!(v["id"], replies.to_string(), "replies in order, none lost");
                    replies += 1;
                    shown = shown.max(n);
                }
                "snapshot" => {
                    assert!(n >= shown, "went back from {shown} to {n}");
                    shown = n;
                    snapshots += 1;
                }
                other => assert_eq!(other, "welcome"),
            }
        }
        assert!(snapshots < 15, "{snapshots} snapshots, replaced ones included");

        // Nothing new: a blank line, and nothing else.
        while tokio::time::timeout(Duration::from_millis(300), lines.next_line()).await.is_ok() {}
        handle.push_snapshot_json("");
        let line = tokio::time::timeout(Duration::from_secs(5), lines.next_line()).await.unwrap().unwrap();
        assert_eq!(line.as_deref(), Some(""));
        // A connection has one more full snapshot sent than the one it got at the handshake.
        assert!(!handle.take_snapshot_wanted());
        assert!(snapshots > 1);

        conn.close(0u32.into(), b"bye");
        let _ = tokio::time::timeout(Duration::from_secs(5), server).await;
        ui.abort();
    }

    #[test]
    fn push_snapshot_json_matches_push_snapshot_wire_format() {
        let (shutdown_tx, _) = watch::channel(false);
        let (feed_tx, rx) = watch::channel(SnapshotFeed::default());
        let (revoke_tx, _) = broadcast::channel::<String>(4);
        let state = RemoteSharedState::new("h".into(), "id".into(), None, Vec::new(), 90);
        let handle = RemoteServerHandle {
            shutdown_tx,
            feed_tx,
            revoke_tx,
            shared: Arc::new(StdMutex::new(state)),
        };
        assert!(handle.has_subscribers());

        let snap = json!({ "running": true, "sessions": [{ "id": "s1", "title": "T" }] });
        let json_str = serde_json::to_string(&snap).unwrap();
        handle.push_snapshot(&snap);
        let line1 = rx.borrow().line.clone();
        handle.push_snapshot_json(&json_str);
        let line2 = rx.borrow().line.clone();
        assert_eq!(line1, line2);
        assert!(line2.ends_with('\n'));
        let parsed: Value = serde_json::from_str(line2.trim()).unwrap();
        assert_eq!(parsed["type"], "snapshot");
        assert_eq!(parsed["data"], snap);
    }
}
