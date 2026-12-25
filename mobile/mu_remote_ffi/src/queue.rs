//! Byte-bounded, coalescing, connection-aware event queue.
//!
//! * Every event JSON carries `conn` (the connection attempt id). Events whose `conn` is not the
//!   current one are dropped on push, so a superseded connection can never leak late events.
//! * Consecutive snapshots coalesce (only the newest is queued) and a snapshot over
//!   [`MAX_SNAPSHOT_BYTES`] is refused (the previous one stays; one `error` is raised).
//! * `welcome` and `status` coalesce to the latest of each kind; `error` events are capped in
//!   count ([`MAX_ERRORS_QUEUED`], oldest dropped) and every one of the three is shrunk to a
//!   few short fields when it exceeds [`STICKY_MAX_BYTES`] (long messages are truncated).
//! * `reply` (and unknown large types) are bounded by `cap` bytes. Overflowing replies are
//!   replaced by a tiny `{"ok":false,"error":"overflow","kind":"internal"}` reply (so the
//!   request fails instead of hanging) and one visible `error` event is raised.
//! * Every queued byte of every kind is counted ([`EventQueue::total_bytes`]).

use serde_json::{Map, Value, json};
use std::collections::VecDeque;

/// Hard cap for queued reply-class bytes (snapshots are tracked separately: at most one).
pub const QUEUE_CAP_BYTES: usize = 48 * 1024 * 1024;
/// Largest snapshot line the queue accepts.
pub const MAX_SNAPSHOT_BYTES: usize = 8 * 1024 * 1024;
/// welcome/status/error events above this size are shrunk.
pub const STICKY_MAX_BYTES: usize = 4 * 1024;
/// Queued `error` events kept (newest win).
pub const MAX_ERRORS_QUEUED: usize = 32;
const SHRUNK_FIELD_CHARS: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventClass {
    /// Coalesced: only the newest is kept.
    Snapshot,
    /// Coalesced: only the newest is kept.
    Welcome,
    /// Coalesced: only the newest is kept.
    Status,
    /// Capped in count and size.
    Error,
    /// reply and unknown types: subject to the byte cap.
    Capped,
}

impl EventClass {
    pub fn of_type(ty: &str) -> Self {
        match ty {
            "snapshot" => Self::Snapshot,
            "welcome" => Self::Welcome,
            "status" => Self::Status,
            "error" => Self::Error,
            _ => Self::Capped,
        }
    }

    fn type_name(self) -> &'static str {
        match self {
            Self::Snapshot => "snapshot",
            Self::Welcome => "welcome",
            Self::Status => "status",
            Self::Error => "error",
            Self::Capped => "reply",
        }
    }
}

struct Entry {
    class: EventClass,
    text: String,
}

pub struct EventQueue {
    q: VecDeque<Entry>,
    capped_bytes: usize,
    total_bytes: usize,
    cap: usize,
    current: u64,
    overflow_reported: bool,
}

/// Splices `"conn":N` into an already-serialized JSON object line without re-parsing it.
pub fn splice_conn(line: &str, conn: u64) -> Option<String> {
    let t = line.trim();
    let rest = t.strip_prefix('{')?;
    let rest_trim = rest.trim_start();
    if rest_trim.starts_with('}') {
        Some(format!("{{\"conn\":{conn}}}"))
    } else {
        Some(format!("{{\"conn\":{conn},{rest}"))
    }
}

/// Keeps only short, known fields of an oversized welcome/status/error event.
fn shrink_sticky(text: &str, class: EventClass, conn: u64) -> String {
    const KEEP: &[&str] = &[
        "type", "conn", "state", "kind", "code", "retryable", "reason", "host", "error", "message",
    ];
    let mut out = Map::new();
    if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(text) {
        for k in KEEP {
            match m.get(*k) {
                Some(Value::String(s)) => {
                    let t: String = s.chars().take(SHRUNK_FIELD_CHARS).collect();
                    out.insert((*k).into(), Value::String(t));
                }
                Some(v @ (Value::Bool(_) | Value::Number(_))) => {
                    out.insert((*k).into(), v.clone());
                }
                _ => {}
            }
        }
    }
    out.insert("type".into(), json!(class.type_name()));
    out.insert("conn".into(), json!(conn));
    out.insert("truncated".into(), json!(true));
    Value::Object(out).to_string()
}

#[allow(dead_code)]
impl EventQueue {
    pub fn new(cap: usize) -> Self {
        Self {
            q: VecDeque::new(),
            capped_bytes: 0,
            total_bytes: 0,
            cap,
            current: 0,
            overflow_reported: false,
        }
    }

    pub fn current(&self) -> u64 {
        self.current
    }

    /// Starts a new connection generation: purges everything queued and only accepts `conn`.
    pub fn begin(&mut self, conn: u64) {
        self.current = conn;
        self.q.clear();
        self.capped_bytes = 0;
        self.total_bytes = 0;
        self.overflow_reported = false;
    }

    pub fn len(&self) -> usize {
        self.q.len()
    }

    pub fn is_empty(&self) -> bool {
        self.q.is_empty()
    }

    pub fn capped_bytes(&self) -> usize {
        self.capped_bytes
    }

    /// Bytes of every queued event, whatever its kind.
    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    /// Pushes a locally built event (adds `conn`). Returns false when dropped.
    pub fn push_value(&mut self, conn: u64, mut ev: Value) -> bool {
        if conn != self.current {
            return false;
        }
        let class = EventClass::of_type(ev.get("type").and_then(Value::as_str).unwrap_or(""));
        if let Some(o) = ev.as_object_mut() {
            o.insert("conn".into(), json!(conn));
        }
        self.push_text(conn, class, ev.to_string(), ev.get("id").cloned())
    }

    /// Pushes a raw JSON line from the desktop that already has `conn` spliced in.
    pub fn push_raw(&mut self, conn: u64, class: EventClass, text: String, id: Option<Value>) -> bool {
        if conn != self.current {
            return false;
        }
        self.push_text(conn, class, text, id)
    }

    fn add(&mut self, class: EventClass, text: String) {
        self.total_bytes += text.len();
        if class == EventClass::Capped {
            self.capped_bytes += text.len();
        }
        self.q.push_back(Entry { class, text });
    }

    fn remove_at(&mut self, i: usize) {
        if let Some(e) = self.q.remove(i) {
            self.total_bytes = self.total_bytes.saturating_sub(e.text.len());
            if e.class == EventClass::Capped {
                self.capped_bytes = self.capped_bytes.saturating_sub(e.text.len());
            }
        }
    }

    fn drop_class(&mut self, class: EventClass) {
        while let Some(i) = self.q.iter().position(|e| e.class == class) {
            self.remove_at(i);
        }
    }

    fn push_error(&mut self, conn: u64, text: String) {
        let text = if text.len() > STICKY_MAX_BYTES {
            shrink_sticky(&text, EventClass::Error, conn)
        } else {
            text
        };
        while self.q.iter().filter(|e| e.class == EventClass::Error).count() >= MAX_ERRORS_QUEUED {
            let Some(i) = self.q.iter().position(|e| e.class == EventClass::Error) else {
                break;
            };
            self.remove_at(i);
        }
        self.add(EventClass::Error, text);
    }

    fn push_text(&mut self, conn: u64, class: EventClass, text: String, id: Option<Value>) -> bool {
        match class {
            EventClass::Snapshot => {
                if text.len() > MAX_SNAPSHOT_BYTES {
                    self.push_error(
                        conn,
                        json!({
                            "type":"error","kind":"protocol","code":"snapshot_too_large","conn":conn,
                            "error":"Mu Desktop sent a snapshot that is too large"
                        })
                        .to_string(),
                    );
                    return false;
                }
                self.drop_class(EventClass::Snapshot);
                self.add(class, text);
                true
            }
            EventClass::Welcome | EventClass::Status => {
                let text = if text.len() > STICKY_MAX_BYTES {
                    shrink_sticky(&text, class, conn)
                } else {
                    text
                };
                self.drop_class(class);
                self.add(class, text);
                true
            }
            EventClass::Error => {
                self.push_error(conn, text);
                true
            }
            EventClass::Capped => {
                if self.capped_bytes + text.len() <= self.cap {
                    self.add(class, text);
                    return true;
                }
                // Overflow: keep the request correlatable with a tiny reply, and say so once.
                if let Some(id) = id {
                    let small = json!({
                        "type":"reply","id":id,
                        "data":{"ok":false,"error":"overflow","kind":"internal"},"conn":conn
                    })
                    .to_string();
                    self.add(class, small);
                }
                if !self.overflow_reported {
                    self.overflow_reported = true;
                    self.push_error(
                        conn,
                        json!({
                            "type":"error","kind":"internal","code":"queue_overflow","conn":conn,
                            "error":"Mu Mobile fell behind and dropped some replies"
                        })
                        .to_string(),
                    );
                }
                false
            }
        }
    }

    pub fn pop(&mut self) -> Option<String> {
        let e = self.q.pop_front()?;
        self.total_bytes = self.total_bytes.saturating_sub(e.text.len());
        if e.class == EventClass::Capped {
            self.capped_bytes = self.capped_bytes.saturating_sub(e.text.len());
        }
        if self.capped_bytes == 0 {
            self.overflow_reported = false;
        }
        Some(e.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn types(q: &mut EventQueue) -> Vec<String> {
        let mut out = vec![];
        while let Some(t) = q.pop() {
            let v: Value = serde_json::from_str(&t).unwrap();
            out.push(v["type"].as_str().unwrap().to_string());
        }
        out
    }

    #[test]
    fn snapshots_coalesce_to_newest_and_keep_sticky_events() {
        let mut q = EventQueue::new(1024);
        q.begin(1);
        q.push_value(1, json!({"type":"status","state":"connecting"}));
        q.push_value(1, json!({"type":"welcome","host":"pc"}));
        for i in 0..500 {
            q.push_value(1, json!({"type":"snapshot","data":{"n":i}}));
        }
        q.push_value(1, json!({"type":"reply","id":"a","data":{"ok":true}}));
        assert_eq!(q.len(), 4);
        assert_eq!(types(&mut q), vec!["status", "welcome", "snapshot", "reply"]);
    }

    #[test]
    fn only_newest_snapshot_survives() {
        let mut q = EventQueue::new(1024);
        q.begin(7);
        q.push_value(7, json!({"type":"snapshot","data":{"n":1}}));
        q.push_value(7, json!({"type":"snapshot","data":{"n":2}}));
        let t = q.pop().unwrap();
        let v: Value = serde_json::from_str(&t).unwrap();
        assert_eq!(v["data"]["n"], 2);
        assert_eq!(v["conn"], 7);
        assert!(q.pop().is_none());
    }

    #[test]
    fn reply_overflow_is_visible_and_never_evicts_welcome_or_status() {
        let mut q = EventQueue::new(200);
        q.begin(1);
        q.push_value(1, json!({"type":"welcome","host":"pc"}));
        q.push_value(1, json!({"type":"status","state":"connecting"}));
        let big = "x".repeat(150);
        assert!(q.push_value(1, json!({"type":"reply","id":"1","data":{"s":big}})));
        // second big reply overflows the cap
        assert!(!q.push_value(1, json!({"type":"reply","id":"2","data":{"s":"y".repeat(150)}})));
        q.push_value(1, json!({"type":"snapshot","data":{}}));
        let mut seen = vec![];
        while let Some(t) = q.pop() {
            seen.push(serde_json::from_str::<Value>(&t).unwrap());
        }
        assert_eq!(seen[0]["type"], "welcome");
        assert_eq!(seen[1]["type"], "status");
        assert!(seen.iter().any(|v| v["type"] == "error" && v["code"] == "queue_overflow"));
        let r2 = seen.iter().find(|v| v["id"] == "2").expect("overflow reply keeps id");
        assert_eq!(r2["data"]["error"], "overflow");
        assert_eq!(seen.iter().filter(|v| v["type"] == "error").count(), 1);
    }

    #[test]
    fn superseded_connection_events_are_dropped_and_queue_purged() {
        let mut q = EventQueue::new(1024);
        q.begin(1);
        q.push_value(1, json!({"type":"snapshot","data":{}}));
        q.begin(2);
        assert!(q.is_empty(), "old events purged on new connection");
        assert!(!q.push_value(1, json!({"type":"status","state":"disconnected"})));
        assert!(!q.push_value(1, json!({"type":"welcome"})));
        assert!(q.push_value(2, json!({"type":"welcome"})));
        assert_eq!(q.len(), 1);
    }

    #[test]
    fn splice_conn_keeps_json_valid() {
        let s = splice_conn("{\"data\":{\"a\":1},\"type\":\"snapshot\"}", 9).unwrap();
        let v: Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["conn"], 9);
        assert_eq!(v["type"], "snapshot");
        assert_eq!(splice_conn("{}", 3).unwrap(), "{\"conn\":3}");
        assert!(splice_conn("[1]", 3).is_none());
    }

    #[test]
    fn welcome_and_status_coalesce_to_the_latest() {
        let mut q = EventQueue::new(1024);
        q.begin(1);
        for i in 0..1000 {
            q.push_value(1, json!({"type":"status","state":"connecting","n":i}));
            q.push_value(1, json!({"type":"welcome","host":"pc","n":i}));
        }
        assert_eq!(q.len(), 2);
        let a: Value = serde_json::from_str(&q.pop().unwrap()).unwrap();
        let b: Value = serde_json::from_str(&q.pop().unwrap()).unwrap();
        assert_eq!((a["type"].as_str(), a["n"].as_i64()), (Some("status"), Some(999)));
        assert_eq!((b["type"].as_str(), b["n"].as_i64()), (Some("welcome"), Some(999)));
        assert_eq!(q.total_bytes(), 0);
    }

    #[test]
    fn error_events_are_capped_in_count_and_size() {
        let mut q = EventQueue::new(1024);
        q.begin(1);
        for i in 0..500 {
            q.push_value(1, json!({"type":"error","code":format!("e{i}"),"error":"x".repeat(100_000)}));
        }
        assert_eq!(q.len(), MAX_ERRORS_QUEUED);
        assert!(q.total_bytes() <= MAX_ERRORS_QUEUED * (STICKY_MAX_BYTES + 256), "{}", q.total_bytes());
        let first: Value = serde_json::from_str(&q.pop().unwrap()).unwrap();
        assert_eq!(first["code"], "e468", "oldest errors are dropped");
        assert_eq!(first["truncated"], true);
        assert!(first["error"].as_str().unwrap().chars().count() <= SHRUNK_FIELD_CHARS);
        assert_eq!(first["type"], "error");
        assert_eq!(first["conn"], 1);
    }

    #[test]
    fn huge_welcome_and_status_are_shrunk_and_counted() {
        let mut q = EventQueue::new(1024);
        q.begin(2);
        q.push_value(2, json!({"type":"welcome","host":"h".repeat(5_000_000)}));
        q.push_value(2, json!({"type":"status","state":"error","error":"y".repeat(5_000_000)}));
        assert!(q.total_bytes() < 8 * 1024, "{}", q.total_bytes());
        let w: Value = serde_json::from_str(&q.pop().unwrap()).unwrap();
        assert_eq!(w["type"], "welcome");
        assert_eq!(w["truncated"], true);
    }

    #[test]
    fn oversized_snapshot_is_refused_and_keeps_the_previous_one() {
        let mut q = EventQueue::new(1024);
        q.begin(1);
        assert!(q.push_value(1, json!({"type":"snapshot","data":{"n":1}})));
        let big = format!("{{\"type\":\"snapshot\",\"conn\":1,\"d\":\"{}\"}}", "a".repeat(MAX_SNAPSHOT_BYTES));
        assert!(!q.push_raw(1, EventClass::Snapshot, big, None));
        let snap: Value = serde_json::from_str(&q.pop().unwrap()).unwrap();
        assert_eq!(snap["data"]["n"], 1);
        let err: Value = serde_json::from_str(&q.pop().unwrap()).unwrap();
        assert_eq!(err["code"], "snapshot_too_large");
    }

    #[test]
    fn overflowed_reply_fails_with_an_error_kind_not_silence() {
        let mut q = EventQueue::new(100);
        q.begin(1);
        assert!(!q.push_value(1, json!({"type":"reply","id":"9","data":{"s":"z".repeat(500)}})));
        let r: Value = serde_json::from_str(&q.pop().unwrap()).unwrap();
        assert_eq!(r["id"], "9");
        assert_eq!(r["data"]["ok"], false);
        assert_eq!(r["data"]["kind"], "internal");
    }
}
