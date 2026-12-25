//! Routing and preflight for running Gemini-model stages through Pi on the user's Google AI Ultra
//! plan (Pi 1.9.0+ provider `google-ai-ultra`). mu never reads or handles Google tokens: Pi owns
//! the sign-in (`/login google-ai-ultra`). Everything here is pure except `ultra_preflight`.

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::config::GeminiRoute;
use crate::model::Provider;

pub const ULTRA_PROVIDER: &str = "google-ai-ultra";

/// Which engine actually runs a Google/Gemini stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoogleRoute {
    Agy,
    PiApiKey,
    PiUltra,
}

/// The single decision point for Google stages. Choosing the Ultra route explicitly always wins;
/// otherwise this is the historical rule: Pi API key, else the `agy` binary, else Pi.
pub fn resolve_google_route(setting: GeminiRoute, has_api_key: bool, agy_ok: bool) -> GoogleRoute {
    if setting.is_ultra() {
        GoogleRoute::PiUltra
    } else if has_api_key {
        GoogleRoute::PiApiKey
    } else if agy_ok {
        GoogleRoute::Agy
    } else {
        GoogleRoute::PiApiKey
    }
}

/// `resolve_google_route` fed from the live config and environment.
pub fn google_route(config: &crate::config::MuConfig) -> GoogleRoute {
    // The explicit Ultra choice wins, so skip the credentials lookup (a file read) entirely.
    if config.providers.gemini_route.is_ultra() {
        return GoogleRoute::PiUltra;
    }
    resolve_google_route(
        config.providers.gemini_route,
        crate::config::MuConfig::pi_has_google_credentials(),
        super::gemini::is_agy_binary(config.providers.gemini_bin.trim()),
    )
}

/// Pi `--provider` value for a model provider on the resolved Google route.
pub fn pi_provider_for(provider: Provider, route: GoogleRoute) -> &'static str {
    if provider == Provider::Google && route == GoogleRoute::PiUltra {
        ULTRA_PROVIDER
    } else {
        super::pi::pi_provider_name(provider)
    }
}

/// First `major.minor.patch` triple found in `stdout` (tolerates a `v` prefix and extra text).
pub fn parse_pi_version(stdout: &str) -> Option<(u32, u32, u32)> {
    for word in stdout.split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')') {
        let w = word.trim_start_matches(['v', 'V']);
        let mut parts = w.split('.');
        let (Some(a), Some(b), Some(c)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        // The patch part may carry a pre-release suffix such as `0-beta.1`.
        let c: String = c.chars().take_while(|ch| ch.is_ascii_digit()).collect();
        if let (Ok(a), Ok(b), Ok(c)) = (a.parse(), b.parse(), c.parse()) {
            return Some((a, b, c));
        }
    }
    None
}

pub fn pi_version_supports_ultra(v: (u32, u32, u32)) -> bool {
    v >= (1, 9, 0)
}

/// Whether the first whitespace-separated column of any `pi --list-models` row equals `provider`.
pub fn list_models_has_provider(table: &str, provider: &str) -> bool {
    table
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .any(|first| first == provider)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthCheck {
    Ready,
    NotSignedIn,
    Unknown,
}

/// Interprets `pi auth check --provider google-ai-ultra --json`. The real shape is unverified, so
/// only obvious booleans/strings are trusted and anything else is `Unknown`.
pub fn parse_auth_check(stdout: &str, exit_ok: bool) -> AuthCheck {
    let Some(start) = stdout.find(['{', '[']) else {
        return AuthCheck::Unknown;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(stdout[start..].trim()) else {
        return AuthCheck::Unknown;
    };
    match auth_verdict(&v, 0) {
        Some(true) if exit_ok => AuthCheck::Ready,
        Some(false) => AuthCheck::NotSignedIn,
        _ => AuthCheck::Unknown,
    }
}

fn auth_verdict(v: &serde_json::Value, depth: u8) -> Option<bool> {
    let obj = v.as_object()?;
    // Specific keys first; a generic `ok` is only trusted last (and only when true).
    for key in [
        "authenticated",
        "signedIn",
        "signed_in",
        "loggedIn",
        "logged_in",
        "ready",
    ] {
        if let Some(b) = obj.get(key).and_then(|x| x.as_bool()) {
            return Some(b);
        }
    }
    if let Some(s) = obj.get("status").and_then(|x| x.as_str()) {
        match s.trim().to_ascii_lowercase().replace([' ', '-'], "_").as_str() {
            "ready" | "ok" | "authenticated" | "signed_in" | "logged_in" | "valid" => {
                return Some(true);
            }
            "not_signed_in" | "unauthenticated" | "not_authenticated" | "signed_out"
            | "logged_out" | "missing" | "expired" | "not_logged_in" | "no_credentials" => {
                return Some(false);
            }
            _ => {}
        }
    }
    if depth < 2 {
        for key in ["result", "data", "provider", "google-ai-ultra"] {
            if let Some(inner) = obj.get(key) {
                if let Some(r) = auth_verdict(inner, depth + 1) {
                    return Some(r);
                }
            }
        }
    }
    if obj.get("ok").and_then(|x| x.as_bool()) == Some(true) {
        return Some(true);
    }
    None
}

const UPDATE_PI_MSG: &str = "Google AI Ultra needs a newer Pi that knows the google-ai-ultra provider (Pi 1.9.0 or newer). Update Pi with `pi update self`, then run /login google-ai-ultra in Pi.";
const NOT_SIGNED_IN_MSG: &str =
    "Pi is not signed in to Google AI Ultra. Run /login google-ai-ultra in Pi, then try again.";

/// Pure preflight decision from the captured outputs. Lenient: anything unclear is `Ok` so Pi's
/// own error surfaces instead of a guess from mu.
pub fn decide_ultra_preflight(
    version_out: Option<&str>,
    list_out: Option<&str>,
    auth_out: Option<(&str, bool)>,
) -> Result<(), String> {
    if let Some(v) = version_out.and_then(parse_pi_version) {
        if !pi_version_supports_ultra(v) {
            return Err(format!(
                "Google AI Ultra needs Pi 1.9.0 or newer (found {}.{}.{}). Update Pi with `pi update self`, then run /login google-ai-ultra in Pi.",
                v.0, v.1, v.2
            ));
        }
    }
    let auth = auth_out
        .map(|(s, ok)| parse_auth_check(s, ok))
        .unwrap_or(AuthCheck::Unknown);
    match auth {
        AuthCheck::NotSignedIn => return Err(NOT_SIGNED_IN_MSG.to_string()),
        AuthCheck::Ready => return Ok(()),
        AuthCheck::Unknown => {}
    }
    if let Some(table) = list_out {
        let informative = table.contains("No models matching")
            || table
                .lines()
                .filter_map(|l| l.split_whitespace().next())
                .any(|c| c.eq_ignore_ascii_case("provider"));
        if informative && !list_models_has_provider(table, ULTRA_PROVIDER) {
            return Err(NOT_SIGNED_IN_MSG.to_string());
        }
    }
    Ok(())
}

/// Last finished preflight for one binary; the async mutex doubles as the single-flight gate.
type Slot = Arc<tokio::sync::Mutex<Option<(Instant, Result<(), String>)>>>;

const OK_TTL: Duration = Duration::from_secs(30);
const PROBE_TIMEOUT: Duration = Duration::from_secs(15);

async fn run_probe(bin: &str, args: &[&str]) -> Option<(String, bool)> {
    let mut cmd = super::build_cli_command(bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    match tokio::time::timeout(PROBE_TIMEOUT, cmd.output()).await {
        Ok(Ok(out)) => {
            let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
            if s.trim().is_empty() {
                s = String::from_utf8_lossy(&out.stderr).into_owned();
            }
            Some((s, out.status.success()))
        }
        _ => None,
    }
}

/// Checks that Pi can run the Google AI Ultra route before a stage starts. Never reads
/// credentials (no `--credentials`, never auth.json). Successes are cached ~30 s per binary;
/// failures are never cached. One preflight runs per binary at a time: concurrent callers wait for
/// it and share its result.
pub async fn ultra_preflight(pi_bin: &str) -> Result<(), String> {
    static SLOTS: OnceLock<Mutex<HashMap<String, Slot>>> = OnceLock::new();
    let arrived = Instant::now();
    let slot: Slot = {
        let mut map = SLOTS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
        map.entry(pi_bin.to_string()).or_default().clone()
    };
    let mut last = slot.lock().await;
    if let Some((done_at, res)) = last.as_ref() {
        // Finished while this caller was waiting (shared in-flight run), or a fresh success.
        if *done_at >= arrived || (res.is_ok() && done_at.elapsed() < OK_TTL) {
            return res.clone();
        }
    }
    let res = gather_and_decide(pi_bin).await;
    *last = Some((Instant::now(), res.clone()));
    res
}

async fn gather_and_decide(pi_bin: &str) -> Result<(), String> {
    // Version first: an older Pi might treat `auth check ...` as a prompt and start a model turn.
    let ver = run_probe(pi_bin, &["--version"]).await;
    let ver_text = ver.as_ref().map(|(s, _)| s.as_str());
    match ver_text.and_then(parse_pi_version) {
        Some(v) if pi_version_supports_ultra(v) => {
            let (list, auth) = tokio::join!(
                run_probe(pi_bin, &["--list-models", ULTRA_PROVIDER]),
                run_probe(
                    pi_bin,
                    &["auth", "check", "--provider", ULTRA_PROVIDER, "--json"]
                ),
            );
            decide_ultra_preflight(
                ver_text,
                list.as_ref().map(|(s, _)| s.as_str()),
                auth.as_ref().map(|(s, ok)| (s.as_str(), *ok)),
            )
        }
        // Too old: no further probes needed.
        Some(_) => decide_ultra_preflight(ver_text, None, None),
        // Unknown version: only the harmless listing, and stay lenient.
        None => {
            let list = run_probe(pi_bin, &["--list-models", ULTRA_PROVIDER]).await;
            decide_ultra_preflight(None, list.as_ref().map(|(s, _)| s.as_str()), None)
        }
    }
}

/// True when `tok` occurs in `hay` not adjacent to another alphanumeric character.
fn has_token(hay: &str, tok: &str) -> bool {
    let bytes = hay.as_bytes();
    let mut from = 0;
    while let Some(pos) = hay[from..].find(tok) {
        let s = from + pos;
        let e = s + tok.len();
        let before_ok = s == 0 || !bytes[s - 1].is_ascii_alphanumeric();
        let after_ok = e >= bytes.len() || !bytes[e].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return true;
        }
        from = s + 1;
    }
    false
}

/// Turns a raw Pi error into a plain explanation when it matches a known Google AI Ultra failure.
/// Unrecognised text is returned unchanged.
pub fn explain_ultra_error(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let msg = if lower.contains("invalid_grant") || lower.contains("invalid_dpop_proof") {
        "Google AI Ultra sign-in expired (Google requires reconnecting every 7 days). Run /login google-ai-ultra in Pi."
    } else if has_token(&lower, "403") || lower.contains("not eligible") {
        "This Google account is not eligible for the Google AI Ultra route (needs a personal Ultra plan)."
    } else if has_token(&lower, "429") || lower.contains("quota") || lower.contains("rate limit") {
        "Google AI Ultra limit reached: either the 1-minute burst limit (retry in a minute) or the monthly third-party allowance."
    } else if lower.contains("unknown provider") || lower.contains("no models matching") {
        UPDATE_PI_MSG
    } else if has_token(&lower, "400") && lower.contains("model") {
        "This model is not available on the Google AI Ultra route."
    } else {
        return raw.to_string();
    };
    let one_line: String = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(400)
        .collect();
    format!("{msg} (Pi said: {one_line})")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::GeminiRoute::{Agy, PiGoogleAiUltra};

    #[test]
    fn route_truth_table_matches_old_predicate_when_not_ultra() {
        for has_key in [false, true] {
            for agy_ok in [false, true] {
                let old_agy = !has_key && agy_ok;
                let got = resolve_google_route(Agy, has_key, agy_ok);
                assert_eq!(got == GoogleRoute::Agy, old_agy, "key={has_key} agy={agy_ok}");
                assert_ne!(got, GoogleRoute::PiUltra);
                // Ultra wins regardless.
                assert_eq!(
                    resolve_google_route(PiGoogleAiUltra, has_key, agy_ok),
                    GoogleRoute::PiUltra
                );
            }
        }
    }

    #[test]
    fn provider_names_for_every_provider_and_route() {
        for route in [GoogleRoute::Agy, GoogleRoute::PiApiKey, GoogleRoute::PiUltra] {
            for p in [Provider::Anthropic, Provider::OpenAI, Provider::Google] {
                let want = if p == Provider::Google && route == GoogleRoute::PiUltra {
                    "google-ai-ultra"
                } else {
                    crate::backend::pi::pi_provider_name(p)
                };
                assert_eq!(pi_provider_for(p, route), want);
            }
        }
        assert_eq!(pi_provider_for(Provider::Google, GoogleRoute::PiApiKey), "google");
    }

    #[test]
    fn version_parsing_and_threshold() {
        assert_eq!(parse_pi_version("0.99.1\n"), Some((0, 99, 1)));
        assert_eq!(parse_pi_version("pi v1.10.2"), Some((1, 10, 2)));
        assert_eq!(parse_pi_version("1.9.0-beta.1"), Some((1, 9, 0)));
        assert_eq!(parse_pi_version("not a version"), None);
        assert!(!pi_version_supports_ultra((0, 99, 1)));
        assert!(pi_version_supports_ultra((1, 9, 0)));
        assert!(pi_version_supports_ultra((1, 10, 2)));
    }

    #[test]
    fn list_models_provider_column() {
        let table = "provider       model              context  max-out  thinking  images\ngoogle         gemini-2.5-pro     1M       64K      yes       yes\ngoogle-ai-ultra gemini-3-pro      1M       64K      yes       yes\n";
        assert!(list_models_has_provider(table, "google-ai-ultra"));
        assert!(list_models_has_provider(table, "google"));
        assert!(!list_models_has_provider(table, "anthropic"));
        assert!(!list_models_has_provider(
            "No models matching \"google-ai-ultra\"\n",
            "google-ai-ultra"
        ));
    }

    #[test]
    fn auth_check_specific_keys_beat_generic_ok() {
        assert_eq!(
            parse_auth_check(r#"{"ok":true,"authenticated":false}"#, true),
            AuthCheck::NotSignedIn
        );
        assert_eq!(parse_auth_check(r#"{"ok":false}"#, false), AuthCheck::Unknown);
        assert_eq!(
            parse_auth_check(r#"{"ok":true,"status":"not_signed_in"}"#, true),
            AuthCheck::NotSignedIn
        );
        assert_eq!(parse_auth_check(r#"{"ok":true}"#, true), AuthCheck::Ready);
    }

    #[test]
    fn auth_check_parsing() {
        assert_eq!(parse_auth_check(r#"{"ready":true}"#, true), AuthCheck::Ready);
        assert_eq!(parse_auth_check(r#"{"authenticated":false}"#, false), AuthCheck::NotSignedIn);
        assert_eq!(parse_auth_check(r#"{"status":"not_signed_in"}"#, false), AuthCheck::NotSignedIn);
        assert_eq!(parse_auth_check(r#"{"result":{"ok":true}}"#, true), AuthCheck::Ready);
        assert_eq!(parse_auth_check(r#"{"foo":1}"#, true), AuthCheck::Unknown);
        assert_eq!(parse_auth_check("error: unknown command auth", false), AuthCheck::Unknown);
    }

    #[test]
    fn preflight_decisions() {
        let listed = "provider model context\ngoogle-ai-ultra gemini-3-pro 1M\n";
        let missing = "No models matching \"google-ai-ultra\"\n";
        // Old Pi.
        let e = decide_ultra_preflight(Some("0.99.1"), Some(missing), None).unwrap_err();
        assert!(e.contains("1.9.0") && e.contains("0.99.1"), "{e}");
        // New Pi, signed in.
        assert!(decide_ultra_preflight(Some("1.9.0"), Some(listed), Some((r#"{"ready":true}"#, true))).is_ok());
        assert!(decide_ultra_preflight(Some("1.9.0"), Some(listed), None).is_ok());
        // New Pi, auth unknown and provider not listed.
        let e = decide_ultra_preflight(Some("1.9.0"), Some(missing), None).unwrap_err();
        assert!(e.contains("not signed in"), "{e}");
        // Auth Ready wins over an odd listing.
        assert!(decide_ultra_preflight(Some("1.9.0"), Some(missing), Some((r#"{"ready":true}"#, true))).is_ok());
        // Explicit auth says not signed in.
        assert!(decide_ultra_preflight(Some("1.9.0"), Some(listed), Some((r#"{"ready":false}"#, false))).is_err());
        // Everything unparseable.
        assert!(decide_ultra_preflight(Some("???"), Some("garbage"), Some(("??", false))).is_ok());
        assert!(decide_ultra_preflight(None, None, None).is_ok());
    }

    #[test]
    fn explain_known_errors() {
        let e = explain_ultra_error("OAuth failed: Invalid_Grant\nreason");
        assert!(e.starts_with("Google AI Ultra sign-in expired"));
        assert!(e.contains("(Pi said: OAuth failed: Invalid_Grant reason)"));
        assert!(explain_ultra_error("invalid_dpop_proof").contains("sign-in expired"));
        assert!(explain_ultra_error("HTTP 403 forbidden").contains("not eligible"));
        assert!(explain_ultra_error("account Not Eligible").contains("not eligible"));
        assert!(explain_ultra_error("status 429").contains("limit reached"));
        assert!(explain_ultra_error("Quota exceeded").contains("limit reached"));
        assert!(explain_ultra_error("Rate limit hit").contains("limit reached"));
        assert!(explain_ultra_error("400 bad request: model not found").contains("not available on the Google AI Ultra route"));
        assert!(explain_ultra_error("Unknown provider \"google-ai-ultra\"").contains("pi update self"));
        assert!(explain_ultra_error("No models matching x").contains("pi update self"));
    }

    #[test]
    fn explain_passes_through_and_matches_whole_tokens() {
        assert_eq!(explain_ultra_error("something odd"), "something odd");
        assert_eq!(explain_ultra_error("error code 14030"), "error code 14030");
        assert_eq!(explain_ultra_error("id 4290 and 1400"), "id 4290 and 1400");
        let long = format!("403 {}", "x".repeat(400));
        let e = explain_ultra_error(&long);
        assert!(e.len() < 700);
        assert!(e.contains(&"x".repeat(390)));
    }
}
