//! Suggested reply: when an agent ends its turn on a question it can hand Mu the answer it
//! expects (`suggest_reply`). Mu shows it as the empty composer's placeholder; Tab fills it in and
//! Enter sends it as usual.

use gpui_kit::{Context, Window};

use super::MuApp;

const CHAT_PLACEHOLDER: &str = "Ask anything (Enter to send, Shift+Enter for newline)…";
pub(super) const COMPOSER_PLACEHOLDER: &str =
    "Direct this session (Enter to run, Shift+Enter for newline)…";

/// Placeholder text for a suggestion: the reply itself plus the key that takes it.
pub(super) fn suggestion_placeholder(text: &str) -> String {
    format!("{text}    Tab ⇥")
}

/// Trim and cap an agent-supplied suggestion; None when there is nothing usable.
pub(super) fn clean_suggestion(raw: &str) -> Option<String> {
    let one_line = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.is_empty() {
        return None;
    }
    Some(one_line.chars().take(200).collect())
}

/// Mu's own suggestion when the agent didn't send one: its reply ends on a yes/no offer
/// ("Want me to commit this?"). Open and either/or questions get none: a guess there is noise.
pub(super) fn inferred_suggestion(body: &str) -> Option<String> {
    let last = body.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    let last = last.trim_matches(|c: char| matches!(c, '*' | '_' | '>' | '`') || c.is_whitespace());
    if !last.ends_with('?') {
        return None;
    }
    // The question is the line's last sentence.
    let q = last
        .rsplit_terminator(['.', '!', ':'])
        .find(|s| s.contains('?'))
        .unwrap_or(last)
        .trim()
        .to_lowercase();
    if q.contains(" or ") && !q.contains(" or not") {
        return None;
    }
    const OFFERS: [&str; 10] = [
        "want me to", "should i ", "shall i ", "shall we ", "should we ", "would you like me to",
        "do you want me to", "ok to ", "okay to ", "go ahead",
    ];
    OFFERS
        .iter()
        .any(|p| q.contains(p))
        .then(|| "Yes, go ahead".to_string())
}

impl MuApp {
    /// The active session's suggestion, when the composer is empty and no question card is up.
    pub(super) fn visible_reply_suggestion(&self, cx: &Context<Self>) -> Option<String> {
        let sid = &self.active_session().id;
        if self.pending_questions.contains_key(sid) {
            return None;
        }
        let text = self.reply_suggestions.get(sid)?;
        if !self.composer_input.read(cx).value().is_empty() {
            return None;
        }
        Some(text.clone())
    }

    /// Tab on an empty composer: fill in the suggestion. Returns whether it did.
    pub(super) fn accept_reply_suggestion(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.visible_reply_suggestion(cx) else {
            return false;
        };
        let sid = self.active_session().id.clone();
        self.reply_suggestions.remove(&sid);
        self.remote_tracker.mark_dirty();
        self.composer_input.update(cx, |s, cx| {
            s.set_value(text, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
        true
    }

    /// Keep the composer placeholder in step with the visible suggestion (called from render,
    /// the one place with a window; cached so the input only updates on change).
    pub(super) fn sync_composer_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self
            .visible_reply_suggestion(cx)
            .map(|s| suggestion_placeholder(&s))
            .or_else(|| self.research_placeholder().map(str::to_string))
            .unwrap_or_else(|| {
                let chat = self.active_session().chat;
                if chat { CHAT_PLACEHOLDER } else { COMPOSER_PLACEHOLDER }.to_string()
            });
        if self.composer_placeholder == wanted {
            return;
        }
        self.composer_placeholder = wanted.clone();
        self.composer_input
            .update(cx, |s, cx| s.set_placeholder(wanted, window, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_are_single_line_capped_and_never_empty() {
        assert_eq!(clean_suggestion("  \n "), None);
        assert_eq!(
            clean_suggestion("Yes,\n  build   both").as_deref(),
            Some("Yes, build both")
        );
        assert_eq!(clean_suggestion(&"a".repeat(500)).unwrap().len(), 200);
    }

    #[test]
    fn infers_yes_only_for_yes_no_offers() {
        let yes = Some("Yes, go ahead".to_string());
        assert_eq!(inferred_suggestion("Done.\n\nWant me to commit this?"), yes);
        assert_eq!(inferred_suggestion("Tests pass. **Should I push it?**\n"), yes);
        assert_eq!(inferred_suggestion("Fixed it. Would you like me to add a test?"), yes);
        assert_eq!(inferred_suggestion("Should I use Redis or Postgres?"), None);
        assert_eq!(inferred_suggestion("What should the button say?"), None);
        assert_eq!(inferred_suggestion("Want me to commit this?\n\nAll done."), None);
        assert_eq!(inferred_suggestion(""), None);
    }
}
