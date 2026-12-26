//! Keys and passwords the user hands over by name (`/secret STRIPE_KEY`, or an agent's
//! `ask_secret`). An agent only learns the name: it runs a command through `mu-secret.mjs`, which
//! gets the value from here over the bridge, sets it as an environment variable for that one
//! command and hides it in the output. Whatever still slips through is hidden again in mu's own
//! transcript ([`redact_event`]).
//!
//! This stops accidental leaks. An agent that sets out to read a value can: the command it runs has it.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};

use serde_json::{Value, json};

use crate::backend::AgentEvent;
use crate::config::MuConfig;

const HELPER_SRC: &str = include_str!("../assets/mu-secret.mjs");
/// Shorter values would be "found" all over ordinary text.
const MIN_LEN: usize = 6;
/// Names that would break or hijack the command instead of giving it a key.
const TAKEN: &[&str] = &[
    "PATH", "PATHEXT", "HOME", "USERPROFILE", "SYSTEMROOT", "WINDIR", "COMSPEC", "TEMP", "TMP", "SHELL", "ENV", "BASH_ENV",
    "NODE_OPTIONS", "LD_PRELOAD", "PSMODULEPATH",
];

#[derive(Default)]
struct Store {
    /// Session id -> name -> value. Gone when mu closes.
    sessions: HashMap<String, BTreeMap<String, String>>,
    /// Project folder -> name -> value: what the user chose to keep.
    kept: HashMap<String, BTreeMap<String, String>>,
    /// Which project folder a session works in.
    folders: HashMap<String, String>,
    loaded: bool,
    /// Every form of every value and what is shown instead, longest first.
    hide: Vec<(String, String)>,
}

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(Mutex::default);
/// Lets the event loop skip the lock while there is nothing to hide.
static ANY: AtomicBool = AtomicBool::new(false);

fn store() -> MutexGuard<'static, Store> {
    let mut s = STORE.lock().unwrap_or_else(|e| e.into_inner());
    if !s.loaded {
        s.loaded = true;
        s.kept = load_kept(&kept_path());
        s.refresh();
    }
    s
}

/// At startup: reads what was kept, so it is hidden from the first event on, and writes the helper.
pub fn load() {
    drop(store());
    let _ = ensure_helper();
}

impl Store {
    fn refresh(&mut self) {
        self.hide = self.sessions.values().chain(self.kept.values()).flatten().flat_map(|(n, v)| forms(v).into_iter().map(move |f| (f, format!("[{n}]")))).collect();
        self.hide.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.cmp(b)));
        self.hide.dedup();
        ANY.store(!self.hide.is_empty(), Ordering::Relaxed);
    }

    /// The session's own values win over those kept for its folder.
    fn of(&self, sid: &str) -> BTreeMap<&str, &str> {
        let kept = self.folders.get(sid).and_then(|f| self.kept.get(f));
        kept.into_iter().chain(self.sessions.get(sid)).flatten().map(|(n, v)| (n.as_str(), v.as_str())).collect()
    }
}

fn folder_key(dir: &Path) -> String {
    let s = dir.to_string_lossy().replace('\\', "/");
    let s = s.trim_end_matches('/');
    if cfg!(windows) { s.to_lowercase() } else { s.to_string() }
}

/// `STRIPE_KEY` for `stripe_key`, or what is wrong with it.
pub fn clean_name(raw: &str) -> Result<String, String> {
    let name = raw.trim().trim_start_matches('$').to_ascii_uppercase();
    let ok = name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !ok {
        return Err("Use a name like STRIPE_KEY: letters, numbers and _".into());
    }
    if TAKEN.contains(&name.as_str()) {
        return Err(format!("{name} already means something to this PC. Pick another name"));
    }
    Ok(name)
}

/// `/secret`, `/secret NAME`, `/secret NAME value` or `/secret NAME=value`: the name and the value typed with it.
pub fn parse_command(text: &str) -> Option<(&str, &str)> {
    let rest = text.trim().strip_prefix("/secret")?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim();
    let end = rest.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(rest.len());
    let (name, value) = rest.split_at(end);
    Some((name, value.trim_start_matches(|c: char| c.is_whitespace() || c == '=')))
}

/// Tells the store which folder a session works in, which decides the kept values it may use.
pub fn bind(sid: &str, dir: impl AsRef<Path>) {
    store().folders.insert(sid.to_string(), folder_key(dir.as_ref()));
}

/// Saves a value for a session, or for every session in its folder with `keep`.
pub fn save(sid: &str, dir: impl AsRef<Path>, name: &str, value: &str, keep: bool) -> Result<(), String> {
    let value = value.trim();
    if value.chars().count() < MIN_LEN {
        return Err(format!("Too short to hide safely. It needs at least {MIN_LEN} characters"));
    }
    if value.contains('\0') {
        return Err("That value has a character no program accepts".into());
    }
    let mut s = store();
    let folder = folder_key(dir.as_ref());
    s.folders.insert(sid.to_string(), folder.clone());
    if keep {
        let mut kept = s.kept.clone();
        kept.entry(folder).or_default().insert(name.to_string(), value.to_string());
        write_kept(&kept_path(), &kept)?;
        s.kept = kept;
        // An older value of this session's own would win over the one just kept.
        if let Some(own) = s.sessions.get_mut(sid) {
            own.remove(name);
        }
    } else {
        s.sessions.entry(sid.to_string()).or_default().insert(name.to_string(), value.to_string());
    }
    s.refresh();
    Ok(())
}

/// Forgets a name for this session and its folder.
pub fn forget(sid: &str, name: &str) -> Result<(), String> {
    let mut s = store();
    if let Some(folder) = s.folders.get(sid).cloned()
        && s.kept.get(&folder).is_some_and(|k| k.contains_key(name))
    {
        let mut kept = s.kept.clone();
        if let Some(k) = kept.get_mut(&folder) {
            k.remove(name);
        }
        kept.retain(|_, k| !k.is_empty());
        write_kept(&kept_path(), &kept)?;
        s.kept = kept;
    }
    if let Some(own) = s.sessions.get_mut(sid) {
        own.remove(name);
    }
    s.refresh();
    Ok(())
}

/// The names a session can use, and whether each is kept on this PC.
pub fn names(sid: &str) -> Vec<(String, bool)> {
    let s = store();
    let own = s.sessions.get(sid);
    s.of(sid).keys().map(|n| (n.to_string(), !own.is_some_and(|o| o.contains_key(*n)))).collect()
}

/// What `mu-secret.mjs` gets: the values it asked for, and every text it has to hide.
pub fn bridge_reply(sid: &str, params: &Value) -> Value {
    let s = store();
    let have = s.of(sid);
    let mut env = serde_json::Map::new();
    for name in params.get("names").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        let name = name.to_ascii_uppercase();
        let Some(value) = have.get(name.as_str()) else {
            let list = have.keys().copied().collect::<Vec<_>>().join(", ");
            let list = if list.is_empty() { "none".to_string() } else { list };
            return json!({"ok": false, "error": format!("No secret named {name} here (saved: {list}). Ask the user for it with mu-ctl's ask_secret.")});
        };
        env.insert(name, json!(value));
    }
    if env.is_empty() {
        return json!({"ok": false, "error": "Name at least one secret"});
    }
    // Only this session's own: another session's values are none of this agent's business.
    let hide: Vec<_> = s.hide.iter().filter(|(form, shown)| have.get(shown.trim_matches(['[', ']'])).is_some_and(|v| forms(v).contains(form))).collect();
    json!({"ok": true, "env": env, "hide": hide})
}

/// How an agent uses the secrets it has; empty when there are none.
pub fn note(sid: &str) -> String {
    let names = names(sid).into_iter().map(|(n, _)| n).collect::<Vec<_>>().join(", ");
    if names.is_empty() {
        return String::new();
    }
    format!("[SECRETS] The user saved these for you to use by name: {names}. {}\n\n", usage(sid))
}

pub fn usage(sid: &str) -> String {
    let Ok(helper) = ensure_helper() else { return String::new() };
    format!(
        "You never see a value. To use one, run the command through mu, which sets it as an environment variable for that command only and hides it in the output:\n\
          node \"{}\" --session {sid} NAME[,NAME2] -- 'curl -u \"$NAME:\" https://api.example.com'\n\
        Keep the single quotes, so your own shell does not expand $NAME. The command runs in {}. To put one in a file, let the command write it (`echo \"NAME=$NAME\" >> .env.local`, git-ignored files only) and don't read that file back. Never try to print, encode or look up a value.",
        helper.display(),
        if cfg!(windows) { "Git Bash (PowerShell, with $env:NAME, on a PC without it)" } else { "sh" },
    )
}

pub fn ensure_helper() -> std::io::Result<PathBuf> {
    let dir = MuConfig::config_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("mu-secret.mjs");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(HELPER_SRC) {
        std::fs::write(&path, HELPER_SRC)?;
    }
    Ok(path)
}

// ---------------------------------------------------------------------------------------------
// Hiding
// ---------------------------------------------------------------------------------------------

/// The value as it may turn up in output: plain, inside JSON, in a URL, in base64.
fn forms(value: &str) -> Vec<String> {
    let json = serde_json::to_string(value).unwrap_or_default();
    let mut out = vec![value.to_string(), json[1..json.len() - 1].to_string()];
    for keep in ["-_.~", "-_.!~*'()"] {
        out.push(value.bytes().map(|b| if b.is_ascii_alphanumeric() || keep.as_bytes().contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect());
    }
    // Base64 of `user:value` depends on where the value starts, so take the part that is the same
    // whatever stands around it, for each of the three positions.
    for lead in 0..3 {
        let mut bytes = vec![0u8; lead];
        bytes.extend_from_slice(value.as_bytes());
        let b64 = base64(&bytes);
        let core = &b64[(lead * 8).div_ceil(6)..bytes.len() * 8 / 6];
        if core.len() >= 8 {
            out.push(core.to_string());
            out.push(core.replace('+', "-").replace('/', "_"));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Without padding.
fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - chunk.len()));
        for i in 0..=chunk.len() {
            out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

fn hide_all<'a>(hide: &[(String, String)], text: &'a str) -> Cow<'a, str> {
    let mut out = Cow::Borrowed(text);
    for (form, shown) in hide {
        if out.contains(form.as_str()) {
            out = Cow::Owned(out.replace(form.as_str(), shown));
        }
    }
    out
}

/// `text` with every saved value replaced by its name in brackets.
pub fn redact(text: &str) -> Cow<'_, str> {
    if !ANY.load(Ordering::Relaxed) {
        return Cow::Borrowed(text);
    }
    hide_all(&store().hide, text)
}

fn redact_in_place(text: &mut String) {
    if let Cow::Owned(clean) = redact(text) {
        *text = clean;
    }
}

/// After `added` bytes were streamed onto `text`: hides a value that arrived in pieces.
pub fn redact_tail(text: &mut String, added: usize) {
    if !ANY.load(Ordering::Relaxed) {
        return;
    }
    let s = store();
    let longest = s.hide.first().map_or(0, |(f, _)| f.len());
    let mut from = text.len().saturating_sub(added + longest);
    while !text.is_char_boundary(from) {
        from -= 1;
    }
    if let Cow::Owned(clean) = hide_all(&s.hide, &text[from..]) {
        text.truncate(from);
        text.push_str(&clean);
    }
}

/// Hides saved values in what an agent said, ran or got back, before mu shows, saves or sends it on.
pub fn redact_event(ev: &mut AgentEvent) {
    if !ANY.load(Ordering::Relaxed) {
        return;
    }
    match ev {
        AgentEvent::SystemNotice { text, .. } | AgentEvent::StageError { message: text, .. } | AgentEvent::TextDelta { delta: text, .. } => redact_in_place(text),
        AgentEvent::ThinkingState { delta: Some(text), .. } => redact_in_place(text),
        AgentEvent::ToolActivity { target, preview, .. } | AgentEvent::ToolUpsert { target, preview, .. } => {
            redact_in_place(target);
            preview.iter_mut().for_each(redact_in_place);
        }
        AgentEvent::WorkersUpdated { workers, .. } | AgentEvent::BackgroundWaveStarted { workers, .. } => {
            for w in workers {
                redact_in_place(&mut w.task);
                redact_in_place(&mut w.preview);
                redact_in_place(&mut w.full_output);
            }
        }
        AgentEvent::ApprovalNeeded { request, .. } => redact_in_place(&mut request.command),
        AgentEvent::ResearchReportReady { markdown, .. } => redact_in_place(markdown),
        _ => {}
    }
}

/// What was already written before the value was saved, such as a key the user pasted into the
/// chat. `None` when there is nothing to hide in it.
pub fn redact_entries(entries: &[crate::model::FlightEntry]) -> Option<Vec<crate::model::FlightEntry>> {
    let text = serde_json::to_string(entries).ok()?;
    match redact(&text) {
        Cow::Owned(clean) => serde_json::from_str(&clean).ok(),
        Cow::Borrowed(_) => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Kept on this PC
// ---------------------------------------------------------------------------------------------

/// Whether this PC can keep a value encrypted.
pub const CAN_KEEP: bool = cfg!(windows);

fn kept_path() -> PathBuf {
    MuConfig::config_dir().join("secrets.json")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let digits: Option<Vec<u8>> = s.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect();
    Some(digits?.chunks(2).map(|p| p.iter().fold(0, |n, d| n << 4 | d)).collect())
}

fn load_kept(path: &Path) -> HashMap<String, BTreeMap<String, String>> {
    let Ok(raw) = std::fs::read(path) else { return HashMap::new() };
    let sealed: HashMap<String, BTreeMap<String, String>> = serde_json::from_slice(&raw).unwrap_or_default();
    let open = |v: &String| String::from_utf8(seal(&unhex(v)?, false)?).ok();
    sealed.into_iter().map(|(f, k)| (f, k.iter().filter_map(|(n, v)| Some((n.clone(), open(v)?))).collect())).collect()
}

fn write_kept(path: &Path, kept: &HashMap<String, BTreeMap<String, String>>) -> Result<(), String> {
    let mut sealed: BTreeMap<&str, BTreeMap<&str, String>> = BTreeMap::new();
    for (folder, values) in kept {
        for (name, value) in values {
            let bytes = seal(value.as_bytes(), true).ok_or("Windows could not encrypt it, so it was not kept")?;
            sealed.entry(folder).or_default().insert(name, hex(&bytes));
        }
    }
    let raw = serde_json::to_vec_pretty(&sealed).map_err(|e| e.to_string())?;
    crate::storage::atomic_write(path, raw).map_err(|e| format!("It could not be saved: {e}"))
}

/// Encrypts (or decrypts) with the key Windows holds for this user account (DPAPI).
#[cfg(windows)]
fn seal(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};
    let input = CRYPT_INTEGER_BLOB { cbData: data.len().try_into().ok()?, pbData: data.as_ptr().cast_mut() };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `input` points at `data`, which outlives the call and is only read. Windows allocates
    // `out` on success; it is copied and then freed once.
    unsafe {
        if encrypt {
            CryptProtectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        Some(bytes)
    }
}

#[cfg(not(windows))]
fn seal(_data: &[u8], _encrypt: bool) -> Option<Vec<u8>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_commands() {
        assert_eq!(clean_name(" stripe_key "), Ok("STRIPE_KEY".into()));
        assert_eq!(clean_name("$STRIPE_KEY"), Ok("STRIPE_KEY".into()));
        for bad in ["", "1KEY", "MY KEY", "A-B", "path", "KEY;rm"] {
            assert!(clean_name(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_command("/secret"), Some(("", "")));
        assert_eq!(parse_command(" /secret  API_KEY "), Some(("API_KEY", "")));
        assert_eq!(parse_command("/secret API_KEY sk_1 2="), Some(("API_KEY", "sk_1 2=")));
        assert_eq!(parse_command("/secret API_KEY=sk_12="), Some(("API_KEY", "sk_12=")));
        assert_eq!(parse_command("/secrets"), None);
        assert_eq!(parse_command("use /secret X"), None);
    }

    #[test]
    fn every_form_of_a_value_is_hidden() {
        let dir = Path::new("C:/hide-test");
        let value = "p\"q/ x+Zk93_hidden";
        save("hide-1", dir, "HIDE_ME", value, false).unwrap();
        let json = serde_json::to_string(value).unwrap();
        for (lead, tail) in [("", ":"), ("u:", ""), ("ab:", "zz")] {
            let all = base64(format!("{lead}{value}{tail}").as_bytes());
            assert!(redact(&all).contains("[HIDE_ME]"), "{all}");
        }
        for text in [value.to_string(), json, "a=p%22q%2F%20x%2BZk93_hidden&b".into()] {
            let shown = redact(&text).into_owned();
            assert!(shown.contains("[HIDE_ME]") && !shown.contains("Zk93"), "{shown}");
        }
        // Streamed in two pieces.
        let mut body = format!("é key: {}", &value[..9]);
        body.push_str(&value[9..]);
        redact_tail(&mut body, value.len() - 9);
        assert_eq!(body, "é key: [HIDE_ME]");
        assert!(save("hide-1", dir, "SHORT", "abc", false).is_err());
        forget("hide-1", "HIDE_ME").unwrap();
        assert_eq!(redact(value), value);
    }

    #[test]
    fn a_session_gets_only_its_own_values() {
        let dir = Path::new("C:/own-test");
        save("own-1", dir, "OWN_KEY", "own-value-123", false).unwrap();
        assert_eq!(bridge_reply("own-1", &json!({"names": ["own_key"]}))["env"]["OWN_KEY"], "own-value-123");
        let other = bridge_reply("own-2", &json!({"names": ["OWN_KEY"]}));
        assert_eq!(other["ok"], false);
        assert!(!other.to_string().contains("own-value-123"));
        assert!(note("own-1").contains("OWN_KEY") && !note("own-1").contains("own-value-123"));
        assert_eq!(note("own-2"), "");
        forget("own-1", "OWN_KEY").unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn kept_values_are_encrypted_on_disk() {
        let dir = std::env::temp_dir().join(format!("mu-secrets-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("secrets.json");
        let kept = HashMap::from([("c:/p".to_string(), BTreeMap::from([("K".to_string(), "kept-välue-9".to_string())]))]);
        write_kept(&path, &kept).unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("kept-v") && !raw.contains(&hex(b"kept-v")));
        assert_eq!(load_kept(&path), kept);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The real helper against a stand-in bridge: the command gets the value, the output does not.
    #[test]
    fn the_helper_hides_what_a_command_prints() {
        use std::io::{Read, Write};
        let dir = std::env::temp_dir().join(format!("mu-secret-helper-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("mu-secret.mjs");
        std::fs::write(&script, HELPER_SRC).unwrap();
        save("helper-1", &dir, "HELPER_KEY", "sk_test_Hq82nVbz", false).unwrap();
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::fs::write(dir.join("mu-browser-bridge.json"), json!({"port": port, "token": "t"}).to_string()).unwrap();
        let bridge = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut c, _) = server.accept().unwrap();
                let mut got = String::new();
                let mut buf = [0u8; 4096];
                let body = loop {
                    let n = c.read(&mut buf).unwrap();
                    got.push_str(&String::from_utf8_lossy(&buf[..n]));
                    if let Some(body) = got.split_once("\r\n\r\n").and_then(|(_, b)| serde_json::from_str::<Value>(b).ok()) {
                        break body;
                    }
                };
                assert_eq!(body["kind"], "mu_secret");
                let reply = bridge_reply(body["session_id"].as_str().unwrap(), &body).to_string();
                write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
            }
        });
        let run = |name: &str, command: &str| {
            std::process::Command::new("node")
                .arg(&script)
                .args(["--session", "helper-1", name, "--", command])
                .env("MU_CONFIG_DIR", &dir)
                .output()
                .unwrap()
        };
        // In two writes with a pause, then on stderr and with an exit code of its own.
        let out = run("HELPER_KEY", "printf 'a %s' \"${HELPER_KEY:0:7}\"; sleep 0.4; printf '%s b\\n' \"${HELPER_KEY:7}\"; echo \"${#HELPER_KEY} $HELPER_KEY\" >&2; exit 3");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "a [HELPER_KEY] b\n");
        assert_eq!(String::from_utf8_lossy(&out.stderr), "16 [HELPER_KEY]\n");
        assert_eq!(out.status.code(), Some(3));
        let out = run("NOT_THERE", "echo ran");
        assert!(out.stdout.is_empty() && !out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("ask_secret"));
        bridge.join().unwrap();
        forget("helper-1", "HELPER_KEY").unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
