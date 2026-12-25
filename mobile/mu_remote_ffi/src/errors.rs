//! Machine-readable error classification.
//!
//! `kind` is one of: `auth` (pairing rejected/revoked/expired: stop retrying, ask to re-pair),
//! `network`, `timeout`, `stale`, `protocol`, `internal`.

pub const AUTH: &str = "auth";
pub const NETWORK: &str = "network";
pub const TIMEOUT: &str = "timeout";
pub const STALE: &str = "stale";
pub const PROTOCOL: &str = "protocol";
pub const INTERNAL: &str = "internal";

/// Whether the phone should keep auto-retrying after this kind of failure.
pub fn retryable(kind: &str) -> bool {
    kind != AUTH
}

/// Classifies a desktop `{"type":"error","error":"..."}` text or a QUIC close reason.
/// Strings come from `src/remote.rs` ("Device access revoked", "Unauthorized device. ...",
/// "Too many failed attempts. ...", "Invalid handshake JSON"; close reasons "revoked",
/// "unauthorized", "bad handshake").
pub fn classify_desktop_error(msg: &str) -> (&'static str, &'static str) {
    let m = msg.to_ascii_lowercase();
    if m.contains("revoked") {
        (AUTH, "revoked")
    } else if m.contains("too many failed") {
        (AUTH, "locked")
    } else if m.contains("unauthorized") {
        (AUTH, "unauthorized")
    } else if m.contains("pairing") && m.contains("expired") || m.contains("code expired") {
        (AUTH, "expired")
    } else if m.contains("invalid handshake") || m.contains("bad handshake") {
        (PROTOCOL, "bad_handshake")
    } else if m.contains("line too long") || m.contains("too large") {
        (PROTOCOL, "line_too_long")
    } else {
        (PROTOCOL, "remote_error")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_strings_map_to_kinds() {
        assert_eq!(classify_desktop_error("Device access revoked"), (AUTH, "revoked"));
        assert_eq!(
            classify_desktop_error("Unauthorized device. Scan the QR code in Mu Settings -> Remote Control."),
            (AUTH, "unauthorized")
        );
        assert_eq!(
            classify_desktop_error("Too many failed attempts. Try again in a minute."),
            (AUTH, "locked")
        );
        assert_eq!(classify_desktop_error("Invalid handshake JSON"), (PROTOCOL, "bad_handshake"));
        assert_eq!(classify_desktop_error("bad handshake"), (PROTOCOL, "bad_handshake"));
        assert_eq!(classify_desktop_error("revoked"), (AUTH, "revoked"));
        assert_eq!(classify_desktop_error("something odd").0, PROTOCOL);
    }

    #[test]
    fn only_auth_is_not_retryable() {
        assert!(!retryable(AUTH));
        for k in [NETWORK, TIMEOUT, STALE, PROTOCOL, INTERNAL] {
            assert!(retryable(k));
        }
    }
}
