//! Registry of background diff reviews (at most one per session).
//!
//! A background review outlives the run that launched it, so it owns its own cancel channel and
//! approval channel. The registry keeps the sender side of both per session; the
//! `ReviewTicket` held by the review task carries the receiver side. Approval decisions for
//! review stages are routed here by review-tagged request ids (`rv{id}~{orig}`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::{mpsc, watch};

use super::{AgentEvent, ApprovalDecision, ApprovalInbox, StageTiming};

struct Slot {
    review_id: u64,
    cancel_tx: watch::Sender<bool>,
    approval_tx: mpsc::UnboundedSender<ApprovalDecision>,
}

pub struct ReviewRegistry {
    slots: Mutex<HashMap<String, Slot>>,
    next_id: AtomicU64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BeginDenied {
    AlreadyRunning { review_id: u64 },
}

pub struct ReviewTicket {
    pub review_id: u64,
    pub cancel_rx: watch::Receiver<bool>,
    pub inbox: Arc<ApprovalInbox>,
    session_id: String,
    tx: mpsc::UnboundedSender<AgentEvent>,
    registry: Arc<ReviewRegistry>,
    finished: bool,
}

impl ReviewRegistry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            slots: Mutex::new(HashMap::new()),
            // Review ids end up in persisted transcript entry ids, so start from
            // the clock rather than 1 to keep them unique across app launches.
            next_id: AtomicU64::new(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(1)
                    .max(1),
            ),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Slot>> {
        self.slots.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn try_begin(
        self: &Arc<Self>,
        session_id: &str,
        tx: mpsc::UnboundedSender<AgentEvent>,
    ) -> Result<ReviewTicket, BeginDenied> {
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let (approval_tx, approval_rx) = mpsc::unbounded_channel::<ApprovalDecision>();
        let review_id = {
            let mut slots = self.lock();
            if let Some(existing) = slots.get(session_id) {
                return Err(BeginDenied::AlreadyRunning {
                    review_id: existing.review_id,
                });
            }
            let review_id = self.next_id.fetch_add(1, Ordering::Relaxed);
            slots.insert(
                session_id.to_string(),
                Slot {
                    review_id,
                    cancel_tx,
                    approval_tx,
                },
            );
            review_id
        };
        Ok(ReviewTicket {
            review_id,
            cancel_rx,
            inbox: ApprovalInbox::new(approval_rx),
            session_id: session_id.to_string(),
            tx,
            registry: Arc::clone(self),
            finished: false,
        })
    }

    pub fn active(&self, session_id: &str) -> Option<u64> {
        self.lock().get(session_id).map(|s| s.review_id)
    }

    /// Flips the review's cancel watch. The slot stays until the ticket finishes or drops.
    pub fn cancel(&self, session_id: &str) -> bool {
        let slots = self.lock();
        match slots.get(session_id) {
            Some(slot) => {
                slot.cancel_tx.send_replace(true);
                true
            }
            None => false,
        }
    }

    pub fn cancel_all(&self) {
        for slot in self.lock().values() {
            slot.cancel_tx.send_replace(true);
        }
    }

    /// Routes a decision for a review-tagged request. Tagged + live review of this session:
    /// delivered with the original (untagged) id. Tagged without a matching live review:
    /// swallowed (`true`). Untagged: `false` (not ours).
    pub fn send_decision(&self, session_id: &str, d: ApprovalDecision) -> bool {
        let Some((review_id, orig)) = parse_review_request_id(&d.request_id) else {
            return false;
        };
        let target = {
            let slots = self.lock();
            slots
                .get(session_id)
                .filter(|s| s.review_id == review_id)
                .map(|s| s.approval_tx.clone())
        };
        if let Some(approval_tx) = target {
            let _ = approval_tx.send(ApprovalDecision {
                request_id: orig.to_string(),
                approved: d.approved,
            });
        }
        true
    }

    /// Removes the slot only if it still belongs to `review_id`.
    fn free(&self, session_id: &str, review_id: u64) {
        let mut slots = self.lock();
        if slots.get(session_id).is_some_and(|s| s.review_id == review_id) {
            slots.remove(session_id);
        }
    }
}

impl ReviewTicket {
    /// Sends `BackgroundReviewFinished` exactly once, then frees the slot.
    pub fn finish(
        mut self,
        cancelled: bool,
        errors: Vec<String>,
        timing_rows: Vec<(String, StageTiming)>,
    ) {
        self.complete(cancelled, errors, timing_rows);
    }

    fn complete(
        &mut self,
        cancelled: bool,
        errors: Vec<String>,
        timing_rows: Vec<(String, StageTiming)>,
    ) {
        if self.finished {
            return;
        }
        self.finished = true;
        // Send BEFORE freeing the slot: once the slot is free a new review's `Started` may be sent
        // from another task, and it must never overtake this review's `Finished` on the channel.
        // No registry lock is held across the send.
        let _ = self.tx.send(AgentEvent::BackgroundReviewFinished {
            session_id: self.session_id.clone(),
            review_id: self.review_id,
            cancelled,
            errors,
            timing_rows,
        });
        self.registry.free(&self.session_id, self.review_id);
    }
}

impl Drop for ReviewTicket {
    fn drop(&mut self) {
        self.complete(true, vec!["review ended unexpectedly".to_string()], Vec::new());
    }
}

/// `rv{id}~{orig}`
pub fn tag_review_request_id(review_id: u64, orig: &str) -> String {
    format!("rv{review_id}~{orig}")
}

/// Inverse of `tag_review_request_id`; `orig` may itself contain `~`.
pub fn parse_review_request_id(tagged: &str) -> Option<(u64, &str)> {
    let rest = tagged.strip_prefix("rv")?;
    let (digits, orig) = rest.split_once('~')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((digits.parse().ok()?, orig))
}

pub fn is_review_request_id(id: &str) -> bool {
    parse_review_request_id(id).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chan() -> (
        mpsc::UnboundedSender<AgentEvent>,
        mpsc::UnboundedReceiver<AgentEvent>,
    ) {
        mpsc::unbounded_channel()
    }

    fn dec(id: &str, approved: bool) -> ApprovalDecision {
        ApprovalDecision {
            request_id: id.to_string(),
            approved,
        }
    }

    #[test]
    fn try_begin_twice_denied_then_allowed_after_finish() {
        let reg = ReviewRegistry::new();
        let (tx, mut rx) = chan();
        let t1 = reg.try_begin("s", tx.clone()).unwrap();
        assert_eq!(reg.active("s"), Some(t1.review_id));
        let denied = reg.try_begin("s", tx.clone()).err().unwrap();
        assert_eq!(
            denied,
            BeginDenied::AlreadyRunning {
                review_id: t1.review_id
            }
        );
        // Another session is independent.
        let other = reg.try_begin("s2", tx.clone()).unwrap();
        assert_ne!(other.review_id, t1.review_id);
        let id1 = t1.review_id;
        t1.finish(false, vec![], vec![]);
        assert_eq!(reg.active("s"), None);
        let t2 = reg.try_begin("s", tx).unwrap();
        assert!(t2.review_id > id1);
        match rx.try_recv().unwrap() {
            AgentEvent::BackgroundReviewFinished {
                session_id,
                review_id,
                cancelled,
                errors,
                ..
            } => {
                assert_eq!(session_id, "s");
                assert_eq!(review_id, id1);
                assert!(!cancelled);
                assert!(errors.is_empty());
            }
            _ => panic!("expected BackgroundReviewFinished"),
        }
    }

    #[test]
    fn finished_is_queued_before_the_slot_is_free() {
        for _ in 0..50 {
            let reg = ReviewRegistry::new();
            let (tx, mut rx) = chan();
            let t = reg.try_begin("s", tx).unwrap();
            let reg2 = Arc::clone(&reg);
            let watcher = std::thread::spawn(move || {
                // The instant the slot is observable as free, Finished must already be queued.
                while reg2.active("s").is_some() {
                    std::thread::yield_now();
                }
                rx.try_recv().map(|ev| matches!(ev, AgentEvent::BackgroundReviewFinished { .. }))
            });
            t.finish(false, vec![], vec![]);
            assert_eq!(watcher.join().unwrap(), Ok(true));
        }
    }

    #[test]
    fn cancel_flips_watch_and_keeps_slot_until_finish() {
        let reg = ReviewRegistry::new();
        let (tx, _rx) = chan();
        let t = reg.try_begin("s", tx).unwrap();
        assert!(!*t.cancel_rx.borrow());
        assert!(!reg.cancel("missing"));
        assert!(reg.cancel("s"));
        assert!(*t.cancel_rx.borrow());
        assert_eq!(reg.active("s"), Some(t.review_id));
        t.finish(true, vec![], vec![]);
        assert_eq!(reg.active("s"), None);
        assert!(!reg.cancel("s"));
    }

    #[test]
    fn drop_frees_slot_and_emits_finished() {
        let reg = ReviewRegistry::new();
        let (tx, mut rx) = chan();
        let t = reg.try_begin("s", tx).unwrap();
        let id = t.review_id;
        drop(t);
        assert_eq!(reg.active("s"), None);
        match rx.try_recv().unwrap() {
            AgentEvent::BackgroundReviewFinished {
                review_id,
                cancelled,
                errors,
                ..
            } => {
                assert_eq!(review_id, id);
                assert!(cancelled);
                assert_eq!(errors, vec!["review ended unexpectedly".to_string()]);
            }
            _ => panic!("expected BackgroundReviewFinished"),
        }
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn finish_emits_exactly_once() {
        let reg = ReviewRegistry::new();
        let (tx, mut rx) = chan();
        let t = reg.try_begin("s", tx).unwrap();
        t.finish(false, vec!["boom".into()], vec![]);
        assert!(matches!(
            rx.try_recv().unwrap(),
            AgentEvent::BackgroundReviewFinished { .. }
        ));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn closed_event_channel_does_not_panic() {
        let reg = ReviewRegistry::new();
        let (tx, rx) = chan();
        drop(rx);
        let t = reg.try_begin("s", tx.clone()).unwrap();
        t.finish(false, vec![], vec![]);
        let t = reg.try_begin("s", tx).unwrap();
        drop(t);
        assert_eq!(reg.active("s"), None);
    }

    #[test]
    fn stale_ticket_does_not_free_newer_slot() {
        let reg = ReviewRegistry::new();
        let (tx, _rx) = chan();
        let t1 = reg.try_begin("s", tx.clone()).unwrap();
        // Simulate a newer review taking the slot while t1 is still alive.
        reg.lock().remove("s");
        let t2 = reg.try_begin("s", tx).unwrap();
        drop(t1);
        assert_eq!(reg.active("s"), Some(t2.review_id));
    }

    #[test]
    fn tag_parse_round_trip() {
        let t = tag_review_request_id(7, "abc");
        assert_eq!(t, "rv7~abc");
        assert_eq!(parse_review_request_id(&t), Some((7, "abc")));
        let t = tag_review_request_id(12, "a~b~c");
        assert_eq!(parse_review_request_id(&t), Some((12, "a~b~c")));
        let t = tag_review_request_id(3, "");
        assert_eq!(parse_review_request_id(&t), Some((3, "")));
        assert!(is_review_request_id(&t));
    }

    #[test]
    fn parse_rejects_non_matching_ids() {
        for id in ["", "rv", "rv~x", "rvx~y", "rv1x~y", "rv1", "x-rv1~y", "RV1~y", "1~y", "rv-1~y"] {
            assert_eq!(parse_review_request_id(id), None, "{id}");
            assert!(!is_review_request_id(id));
        }
        assert_eq!(parse_review_request_id("rv99999999999999999999999~y"), None);
    }

    #[tokio::test]
    async fn send_decision_routes_by_tag_and_liveness() {
        let reg = ReviewRegistry::new();
        let (tx, _rx) = chan();
        let mut t = reg.try_begin("s", tx).unwrap();
        let id = t.review_id;

        // Untagged: not ours.
        assert!(!reg.send_decision("s", dec("plain", true)));

        // Tagged + live: delivered to the review's inbox with the original id.
        assert!(reg.send_decision("s", dec(&tag_review_request_id(id, "orig~1"), true)));
        let got = t
            .inbox
            .wait_for("orig~1", &mut t.cancel_rx)
            .await;
        assert_eq!(got, Some(true));

        // Tagged for another session: swallowed, nothing delivered.
        assert!(reg.send_decision("other", dec(&tag_review_request_id(id, "x"), true)));
        // Tagged with a stale review id: swallowed.
        assert!(reg.send_decision("s", dec(&tag_review_request_id(id + 100, "y"), true)));
        reg.cancel("s");
        assert_eq!(t.inbox.wait_for("x", &mut t.cancel_rx).await, None);

        // After finish, tagged decisions are swallowed (true), untagged still false.
        t.finish(false, vec![], vec![]);
        assert!(reg.send_decision("s", dec(&tag_review_request_id(id, "z"), false)));
        assert!(!reg.send_decision("s", dec("z", false)));
    }

    #[test]
    fn cancel_all_flips_every_review() {
        let reg = ReviewRegistry::new();
        let (tx, _rx) = chan();
        let a = reg.try_begin("a", tx.clone()).unwrap();
        let b = reg.try_begin("b", tx).unwrap();
        reg.cancel_all();
        assert!(*a.cancel_rx.borrow());
        assert!(*b.cancel_rx.borrow());
    }
}
