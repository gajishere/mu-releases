use gpui_kit::{
    AnyElement, ClickEvent, Context, Div, ElementId, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Rgba, Role, SharedString, StatefulInteractiveElement as _,
    Styled, Window,
    component::{StyledExt as _, scroll::ScrollableElement as _, text::TextView, tooltip::Tooltip},
    div, prelude::FluentBuilder as _, px, rgb, svg,
};

use crate::PlaygroundApp;
use crate::accent_label_ink;
use crate::config::AnimationFeel;
use crate::conversation::{
    ApprovalDecision, CodeSample, ConversationPhase, ConversationRole, ConversationTurn,
    DiffLineKind, InlineDiff, RustTokenKind, SIMULATED_TEST_COMMAND, tokenize_rust_line,
};
use crate::ui::assets::provider_svg_path;
use crate::ui::palette::OledPalette;
use crate::ui::primitives::{
    BadgeTone, ButtonVariant, action_button, chrome_pill, icon_button, status_badge,
};

pub(crate) fn rust_token_color(kind: RustTokenKind, p: &OledPalette) -> Rgba {
    if p.is_light {
        match kind {
            RustTokenKind::Keyword => rgb(0xbe185d),
            RustTokenKind::Type => rgb(0x0369a1),
            RustTokenKind::StringLit => rgb(0x166534),
            RustTokenKind::Number => rgb(0x92400e),
            RustTokenKind::Comment => p.ink_3,
            RustTokenKind::Macro => rgb(0x6d28d9),
            RustTokenKind::Attribute => rgb(0x1d4ed8),
            RustTokenKind::Lifetime => rgb(0x9a3412),
            RustTokenKind::Plain => p.ink_1,
            RustTokenKind::Punct => p.ink_2,
        }
    } else {
        match kind {
            RustTokenKind::Keyword => rgb(0xf472b6),
            RustTokenKind::Type => rgb(0x7dd3fc),
            RustTokenKind::StringLit => rgb(0x86efac),
            RustTokenKind::Number => rgb(0xfdba74),
            RustTokenKind::Comment => p.ink_3,
            RustTokenKind::Macro => rgb(0xc4b5fd),
            RustTokenKind::Attribute => rgb(0x93c5fd),
            RustTokenKind::Lifetime => rgb(0xfbbf24),
            RustTokenKind::Plain => p.ink_1,
            RustTokenKind::Punct => p.ink_2,
        }
    }
}

impl PlaygroundApp {
    pub(crate) fn render_conversation_stage(
        &self,
        p: &OledPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.state.review.open {
            return self.render_changes_review_stage(p, window, cx);
        }

        let conv = &self.state.conversation;
        let review = &self.state.review;
        let reviewed_count = review.reviewed_count();
        let total_review_files = review.total_files();
        let all_reviewed = review.all_reviewed();
        let changes_label = if reviewed_count > 0 {
            format!("Changes {reviewed_count}/{total_review_files}")
        } else {
            format!("Changes ({total_review_files})")
        };
        let motion_spec = self.state.motion_spec();
        let allow_stream_fade = !motion_spec.is_reduced()
            && self.state.appearance.animation_feel != AnimationFeel::Instant;
        let code_font = self.state.appearance.code_font.clone();
        let rad = px(6.);

        let status_tone = match conv.phase {
            ConversationPhase::AwaitingApproval => BadgeTone::Warning,
            ConversationPhase::StreamingIntro | ConversationPhase::StreamingOutcome => {
                BadgeTone::Accent
            }
            ConversationPhase::Completed => match conv.decision {
                ApprovalDecision::Approved => BadgeTone::Success,
                ApprovalDecision::Denied => BadgeTone::Neutral,
                ApprovalDecision::Pending => BadgeTone::Neutral,
            },
            ConversationPhase::NotStarted
            | ConversationPhase::PausedIntro
            | ConversationPhase::PausedOutcome => BadgeTone::Neutral,
        };

        let toolbar = div()
            .w_full()
            .flex_shrink_0()
            .bg(p.bg_0)
            .border_b_1()
            .border_color(p.line)
            .px_4()
            .py_1p5()
            .child(
                div()
                    .w_full()
                    .max_w(px(720.))
                    .mx_auto()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_semibold()
                                    .text_color(p.ink_1)
                                    .child("Conversation"),
                            )
                            .child(status_badge(p, "Local preview", BadgeTone::Neutral))
                            .child(status_badge(p, conv.status_label(), status_tone)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_1()
                            .child(
                                chrome_pill("conv-review-changes-btn", p, false, rad)
                                    .h(px(24.))
                                    .px(px(7.))
                                    .border_1()
                                    .border_color(if all_reviewed {
                                        p.diff_add_fg
                                    } else {
                                        p.line_strong
                                    })
                                    .when(all_reviewed, |d| d.bg(p.diff_add_bg))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            window.prevent_default();
                                            this.open_changes_review(window, cx);
                                        }),
                                    )
                                    .child(
                                        svg()
                                            .path(if all_reviewed {
                                                "icons/check.svg"
                                            } else {
                                                "icons/files.svg"
                                            })
                                            .size(px(11.))
                                            .text_color(if all_reviewed {
                                                p.diff_add_fg
                                            } else {
                                                p.ink_2
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_medium()
                                            .text_color(if all_reviewed {
                                                p.diff_add_fg
                                            } else {
                                                p.ink_1
                                            })
                                            .child(changes_label),
                                    ),
                            )
                            .child(
                                icon_button("conv-nav-earlier", p, 24., false, rad)
                                    .border_1()
                                    .border_color(p.line)
                                    .tab_index(0)
                                    .role(Role::Button)
                                    .aria_label("Jump to earlier message")
                                    .tooltip(|window, cx| {
                                        Tooltip::new("Jump to earlier message").build(window, cx)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            window.prevent_default();
                                            this.scroll_conversation_to_earlier(cx);
                                        }),
                                    )
                                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                                        if !ev.is_keyboard() {
                                            return;
                                        }
                                        this.scroll_conversation_to_earlier(cx);
                                    }))
                                    .child(
                                        svg()
                                            .path("icons/arrow-up.svg")
                                            .size(px(14.))
                                            .text_color(p.ink_2),
                                    ),
                            )
                            .when(conv.has_pending_decision(), |d| {
                                let selected_ink = accent_label_ink(p);
                                d.child(
                                    chrome_pill("conv-nav-decision", p, true, rad)
                                        .h(px(24.))
                                        .px(px(7.))
                                        .border_1()
                                        .border_color(p.signal)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                window.prevent_default();
                                                this.scroll_conversation_to_latest(cx);
                                            }),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .font_medium()
                                                .text_color(selected_ink)
                                                .child("Decision"),
                                        ),
                                )
                            })
                            .child(
                                icon_button("conv-nav-latest", p, 24., false, rad)
                                    .border_1()
                                    .border_color(p.line)
                                    .tab_index(0)
                                    .role(Role::Button)
                                    .aria_label("Jump to latest message")
                                    .tooltip(|window, cx| {
                                        Tooltip::new("Jump to latest message").build(window, cx)
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            window.prevent_default();
                                            this.scroll_conversation_to_latest(cx);
                                        }),
                                    )
                                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                                        if !ev.is_keyboard() {
                                            return;
                                        }
                                        this.scroll_conversation_to_latest(cx);
                                    }))
                                    .child(
                                        svg()
                                            .path("icons/arrow-down.svg")
                                            .size(px(14.))
                                            .text_color(p.ink_2),
                                    ),
                            )
                            .when(conv.can_toggle_pause(), |d| {
                                let is_streaming = conv.is_streaming();
                                d.child(
                                    action_button(
                                        "conv-pause-resume-btn",
                                        p,
                                        if is_streaming {
                                            ButtonVariant::Secondary
                                        } else {
                                            ButtonVariant::Primary
                                        },
                                        if is_streaming { "Pause" } else { "Resume" },
                                        px(11.5),
                                        rad,
                                    )
                                    .h(px(24.))
                                    .py(px(0.))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            window.prevent_default();
                                            this.toggle_conversation_playback(cx);
                                        }),
                                    ),
                                )
                            })
                            .child(
                                chrome_pill("conv-replay-btn", p, false, rad)
                                    .h(px(24.))
                                    .px(px(7.))
                                    .border_1()
                                    .border_color(p.line)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            window.prevent_default();
                                            this.replay_conversation(cx);
                                        }),
                                    )
                                    .child(
                                        svg()
                                            .path("icons/revert.svg")
                                            .size(px(11.))
                                            .text_color(p.ink_3),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(p.ink_2)
                                            .child("Replay"),
                                    ),
                            ),
                    ),
            );

        let mut transcript_col = div()
            .w_full()
            .max_w(px(720.))
            .mx_auto()
            .px_4()
            .py_3()
            .flex()
            .flex_col()
            .gap_2p5();

        // Compact folded-history bar if any older turns are currently folded
        let folded_older = conv
            .turns
            .iter()
            .filter(|t| t.default_folded && conv.is_turn_folded(t.id))
            .count();
        if folded_older > 0 {
            transcript_col = transcript_col.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_1()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.ink_3)
                            .child(format!(
                                "{folded_older} earlier {} folded · click any turn to inspect",
                                if folded_older == 1 { "turn" } else { "turns" }
                            )),
                    )
                    .child(
                        div()
                            .id("conv-expand-older-btn")
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .cursor_pointer()
                            .text_size(px(11.))
                            .font_medium()
                            .text_color(p.ink_2)
                            .hover(|s| s.bg(p.hover).text_color(p.ink_1))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    this.expand_conversation_older_turns(cx);
                                }),
                            )
                            .child("Expand all"),
                    ),
            );
        }

        // Seeded multi-turn history
        for turn in &conv.turns {
            transcript_col = transcript_col.child(self.render_conversation_turn(
                turn,
                p,
                &code_font,
                cx,
            ));
        }

        // Newest streaming assistant turn (auto-streams on first visit)
        if conv.intro_chunks_revealed > 0 {
            let intro_md = conv.intro_markdown_visible();
            let fade_intro = allow_stream_fade && conv.phase == ConversationPhase::StreamingIntro;
            let lead = &conv.lead_model;
            let stream_meta = match conv.phase {
                ConversationPhase::StreamingIntro => "Streaming…",
                ConversationPhase::PausedIntro => "Paused",
                _ => "10:16",
            };

            transcript_col = transcript_col.child(
                div()
                    .id("conv-turn-newest-intro")
                    .w_full()
                    .pt_1()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        svg()
                                            .path(provider_svg_path(lead.provider))
                                            .size(px(13.))
                                            .text_color(p.provider_color(lead.provider)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_semibold()
                                            .text_color(p.ink_1)
                                            .child(lead.display_name.clone()),
                                    )
                                    .child(status_badge(p, "Lead", BadgeTone::Neutral)),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.ink_3)
                                    .child(stream_meta),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(13.))
                            .text_color(p.ink_2)
                            .child(
                                TextView::markdown(
                                    ElementId::Name(SharedString::from("conv-stream-intro-md")),
                                    intro_md,
                                )
                                .selectable(true)
                                .stream_fade(fade_intro),
                            ),
                    ),
            );
        }

        // Inline simulated approval / denial card
        if conv.show_approval_card() {
            transcript_col = transcript_col.child(self.render_approval_card(p, &code_font, cx));
        }

        // Post-decision assistant reply
        if conv.outcome_chunks_revealed > 0 {
            let outcome_md = conv.outcome_markdown_visible();
            let fade_outcome =
                allow_stream_fade && conv.phase == ConversationPhase::StreamingOutcome;
            let lead = &conv.lead_model;
            let outcome_badge = match conv.decision {
                ApprovalDecision::Approved => ("Simulated test output", BadgeTone::Success),
                ApprovalDecision::Denied => ("Skipped command", BadgeTone::Neutral),
                ApprovalDecision::Pending => ("Local preview", BadgeTone::Neutral),
            };

            transcript_col = transcript_col.child(
                div()
                    .id("conv-turn-outcome")
                    .w_full()
                    .pt_1()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        svg()
                                            .path(provider_svg_path(lead.provider))
                                            .size(px(13.))
                                            .text_color(p.provider_color(lead.provider)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_semibold()
                                            .text_color(p.ink_1)
                                            .child(lead.display_name.clone()),
                                    )
                                    .child(status_badge(p, outcome_badge.0, outcome_badge.1)),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.ink_3)
                                    .child(if conv.phase == ConversationPhase::StreamingOutcome {
                                        "Streaming…"
                                    } else {
                                        "10:17"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(13.))
                            .text_color(p.ink_2)
                            .child(
                                TextView::markdown(
                                    ElementId::Name(SharedString::from("conv-stream-outcome-md")),
                                    outcome_md,
                                )
                                .selectable(true)
                                .stream_fade(fade_outcome),
                            ),
                    ),
            );
        }

        // Bottom breathing room so the latest card never hugs the window edge
        transcript_col = transcript_col.child(div().h(px(16.)));

        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(toolbar)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(
                        div()
                            .id("conversation-transcript-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.conversation_scroll_handle)
                            .child(transcript_col),
                    )
                    .vertical_scrollbar(&self.conversation_scroll_handle),
            )
            .into_any_element()
    }

    fn render_conversation_turn(
        &self,
        turn: &ConversationTurn,
        p: &OledPalette,
        code_font: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_folded = self.state.conversation.is_turn_folded(turn.id);
        let turn_id_toggle = turn.id.to_string();

        if is_folded {
            return div()
                .id(ElementId::Name(SharedString::from(format!(
                    "conv-folded-{}",
                    turn.id
                ))))
                .w_full()
                .rounded(px(7.))
                .bg(p.bg_1)
                .border_1()
                .border_color(p.line)
                .px_2p5()
                .py_1p5()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        window.prevent_default();
                        this.toggle_conversation_turn_folded(&turn_id_toggle, cx);
                    }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            svg()
                                .path("icons/chevron-right.svg")
                                .size(px(12.))
                                .text_color(p.ink_3),
                        )
                        .when_some(turn.provider, |d, provider| {
                            d.child(
                                svg()
                                    .path(provider_svg_path(provider))
                                    .size(px(11.5))
                                    .text_color(p.provider_color(provider)),
                            )
                        })
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.5))
                                .font_medium()
                                .text_color(p.ink_1)
                                .child(turn.author.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(11.5))
                                .text_color(p.ink_3)
                                .child(turn.summary),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(p.ink_3)
                                .child(turn.timestamp),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_medium()
                                .text_color(p.ink_2)
                                .child("Expand"),
                        ),
                )
                .into_any_element();
        }

        let fold_button = div()
            .id(ElementId::Name(SharedString::from(format!(
                "conv-fold-btn-{}",
                turn.id
            ))))
            .px(px(6.))
            .py(px(1.5))
            .rounded(px(4.))
            .flex()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .text_size(px(11.))
            .text_color(p.ink_3)
            .hover(|s| s.bg(p.hover).text_color(p.ink_1))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    this.toggle_conversation_turn_folded(&turn_id_toggle, cx);
                }),
            )
            .child(
                svg()
                    .path("icons/chevron-down.svg")
                    .size(px(11.))
                    .text_color(p.ink_3),
            )
            .child("Fold");

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .min_w_0()
                    .when_some(turn.provider, |d, provider| {
                        d.child(
                            svg()
                                .path(provider_svg_path(provider))
                                .size(px(13.))
                                .text_color(p.provider_color(provider)),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_semibold()
                            .text_color(p.ink_1)
                            .child(turn.author.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.ink_3)
                            .child(turn.timestamp),
                    ),
            )
            .child(fold_button);

        let body = div()
            .w_full()
            .min_w_0()
            .text_size(px(13.))
            .text_color(if turn.role == ConversationRole::User {
                p.ink_1
            } else {
                p.ink_2
            })
            .child(
                TextView::markdown(
                    ElementId::Name(SharedString::from(format!("conv-md-{}", turn.id))),
                    turn.body_markdown.clone(),
                )
                .selectable(true)
                .stream_fade(false),
            );

        let mut container = match turn.role {
            ConversationRole::User => div()
                .w_full()
                .rounded(px(9.))
                .bg(p.bg_1)
                .border_1()
                .border_color(p.line)
                .px_3()
                .py_2()
                .flex()
                .flex_col()
                .gap_1(),
            ConversationRole::Assistant => div()
                .w_full()
                .py_0p5()
                .flex()
                .flex_col()
                .gap_2(),
        };

        container = container.child(header).child(body);

        if let Some(sample) = turn.code_sample {
            container = container.child(self.render_code_block(sample, p, code_font, cx));
        }

        if let Some(diff) = turn.inline_diff {
            container = container.child(self.render_inline_diff(diff, p, code_font, cx));
        }

        container.into_any_element()
    }

    fn render_code_block(
        &self,
        sample: CodeSample,
        p: &OledPalette,
        code_font: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_folded = self.state.conversation.is_code_folded(sample.id);
        let is_copied = self.state.conversation.copied_code_id.as_deref() == Some(sample.id);
        let line_count = sample.code.lines().count();
        let fold_id = sample.id.to_string();
        let copy_id = sample.id.to_string();
        let selected_ink = accent_label_ink(p);

        let header = div()
            .w_full()
            .px_2p5()
            .py_1p5()
            .bg(p.bg_2)
            .when(!is_folded, |d| d.border_b_1().border_color(p.line))
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "conv-code-toggle-{}",
                        sample.id
                    ))))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            this.toggle_conversation_code_folded(&fold_id, cx);
                        }),
                    )
                    .child(
                        svg()
                            .path(if is_folded {
                                "icons/chevron-right.svg"
                            } else {
                                "icons/chevron-down.svg"
                            })
                            .size(px(12.))
                            .text_color(p.ink_3),
                    )
                    .child(status_badge(p, sample.language, BadgeTone::Neutral))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(code_font.to_string())
                            .text_size(px(11.5))
                            .font_medium()
                            .text_color(p.ink_1)
                            .child(sample.file_path),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(p.ink_3)
                            .child(format!(
                                "{line_count} lines{}",
                                if is_folded { " · collapsed" } else { "" }
                            )),
                    ),
            )
            .child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "conv-code-copy-{}",
                        sample.id
                    ))))
                    .flex_shrink_0()
                    .px(px(7.5))
                    .py(px(2.5))
                    .rounded(px(5.))
                    .bg(if is_copied { p.signal_soft } else { p.bg_3 })
                    .border_1()
                    .border_color(if is_copied { p.signal } else { p.line_strong })
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .active(|s| s.opacity(0.76))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.copy_conversation_code(&copy_id, cx);
                        }),
                    )
                    .child(
                        svg()
                            .path(if is_copied {
                                "icons/check.svg"
                            } else {
                                "icons/copy.svg"
                            })
                            .size(px(11.5))
                            .text_color(if is_copied { selected_ink } else { p.ink_2 }),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_medium()
                            .text_color(if is_copied { selected_ink } else { p.ink_2 })
                            .child(if is_copied { "Copied" } else { "Copy" }),
                    ),
            );

        let mut card = div()
            .w_full()
            .min_w_0()
            .rounded(px(8.))
            .bg(p.bg_1)
            .border_1()
            .border_color(p.line_strong)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(header);

        if !is_folded {
            let mut lines_col = div()
                .min_w_full()
                .py_2()
                .px_2p5()
                .font_family(code_font.to_string())
                .text_size(px(12.))
                .line_height(px(18.))
                .flex()
                .flex_col();

            for (idx, line) in sample.code.lines().enumerate() {
                let mut code_spans = div().flex().items_center().whitespace_nowrap();
                if line.is_empty() {
                    code_spans = code_spans.child(" ");
                } else {
                    for tok in tokenize_rust_line(line) {
                        code_spans = code_spans.child(
                            div()
                                .text_color(rust_token_color(tok.kind, p))
                                .whitespace_nowrap()
                                .child(tok.text.to_string()),
                        );
                    }
                }

                lines_col = lines_col.child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2p5()
                        .child(
                            div()
                                .w(px(26.))
                                .flex_shrink_0()
                                .text_right()
                                .text_size(px(11.))
                                .text_color(p.ink_3)
                                .child(format!("{}", idx + 1)),
                        )
                        .child(code_spans),
                );
            }

            card = card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_x_scrollbar()
                    .child(lines_col),
            );
        }

        card
    }

    fn render_inline_diff(
        &self,
        diff: InlineDiff,
        p: &OledPalette,
        code_font: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let hunk_summary = if diff.hunks.len() == 1 {
            "1 hunk".to_string()
        } else {
            format!("{} hunks", diff.hunks.len())
        };
        let header = div()
            .w_full()
            .px_2p5()
            .py_1p5()
            .bg(p.bg_2)
            .border_b_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_1p5()
                    .child(status_badge(p, "Diff", BadgeTone::Neutral))
                    .child(
                        div()
                            .font_family(code_font.to_string())
                            .text_size(px(11.5))
                            .font_medium()
                            .text_color(p.ink_1)
                            .child(diff.file_path),
                    )
                    .child(
                        div()
                            .font_family(code_font.to_string())
                            .text_size(px(11.))
                            .text_color(p.ink_3)
                            .child(hunk_summary),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .font_family(code_font.to_string())
                            .text_size(px(11.))
                            .font_medium()
                            .child(
                                div()
                                    .text_color(p.diff_add_fg)
                                    .child(format!("+{}", diff.added_count)),
                            )
                            .child(
                                div()
                                    .text_color(p.diff_del_fg)
                                    .child(format!("-{}", diff.removed_count)),
                            ),
                    )
                    .child(
                        div()
                            .id("conv-inline-diff-review-btn")
                            .px(px(7.))
                            .py(px(2.))
                            .rounded(px(5.))
                            .bg(p.bg_3)
                            .border_1()
                            .border_color(p.line_strong)
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .hover(|s| s.bg(p.hover))
                            .active(|s| s.opacity(0.76))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    this.open_changes_review(window, cx);
                                }),
                            )
                            .child(
                                svg()
                                    .path("icons/files.svg")
                                    .size(px(11.))
                                    .text_color(p.ink_2),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_medium()
                                    .text_color(p.ink_1)
                                    .child("Review"),
                            ),
                    ),
            );

        let mut rows = div()
            .min_w_full()
            .pb_1()
            .font_family(code_font.to_string())
            .text_size(px(11.5))
            .line_height(px(18.))
            .flex()
            .flex_col();

        for (hunk_idx, hunk) in diff.hunks.iter().enumerate() {
            rows = rows.child(
                div()
                    .w_full()
                    .px_2p5()
                    .py(px(2.))
                    .when(hunk_idx > 0, |d| {
                        d.mt(px(2.)).border_t_1().border_color(p.line)
                    })
                    .border_b_1()
                    .border_color(p.line)
                    .bg(p.bg_2)
                    .text_size(px(10.5))
                    .text_color(p.ink_3)
                    .whitespace_nowrap()
                    .child(hunk.header),
            );

            for line in hunk.lines {
                let (row_bg, gutter, fg) = match line.kind {
                    DiffLineKind::Context => (None, " ", p.ink_2),
                    DiffLineKind::Added => (Some(p.diff_add_bg), "+", p.diff_add_fg),
                    DiffLineKind::Removed => (Some(p.diff_del_bg), "-", p.diff_del_fg),
                };
                let old_str = line
                    .old_line
                    .map_or_else(String::new, |n| n.to_string());
                let new_str = line
                    .new_line
                    .map_or_else(String::new, |n| n.to_string());

                rows = rows.child(
                    div()
                        .w_full()
                        .px_2p5()
                        .when_some(row_bg, |d, bg| d.bg(bg))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .w(px(22.))
                                .flex_shrink_0()
                                .text_right()
                                .text_size(px(10.5))
                                .text_color(p.ink_3)
                                .child(old_str),
                        )
                        .child(
                            div()
                                .w(px(22.))
                                .flex_shrink_0()
                                .text_right()
                                .text_size(px(10.5))
                                .text_color(p.ink_3)
                                .child(new_str),
                        )
                        .child(
                            div()
                                .w(px(12.))
                                .flex_shrink_0()
                                .text_center()
                                .font_semibold()
                                .text_color(fg)
                                .child(gutter),
                        )
                        .child(
                            div()
                                .text_color(fg)
                                .whitespace_nowrap()
                                .child(line.text),
                        ),
                );
            }
        }

        div()
            .w_full()
            .min_w_0()
            .rounded(px(8.))
            .bg(p.bg_1)
            .border_1()
            .border_color(p.line_strong)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_x_scrollbar()
                    .child(rows),
            )
    }

    fn render_approval_card(
        &self,
        p: &OledPalette,
        code_font: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let conv = &self.state.conversation;
        let pending = conv.has_pending_decision();
        let rad = px(6.);

        let (badge_label, badge_tone) = match conv.decision {
            ApprovalDecision::Pending => ("Awaiting decision", BadgeTone::Warning),
            ApprovalDecision::Approved => ("Approved · simulated", BadgeTone::Success),
            ApprovalDecision::Denied => ("Denied · simulated", BadgeTone::Danger),
        };

        div()
            .id("conv-approval-card")
            .w_full()
            .rounded(px(9.))
            .bg(p.bg_1)
            .border_1()
            .border_color(if pending { p.signal } else { p.line_strong })
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                svg()
                                    .path("icons/terminal.svg")
                                    .size(px(13.5))
                                    .text_color(if pending { p.ink_1 } else { p.ink_3 }),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_semibold()
                                    .text_color(p.ink_1)
                                    .child("Command permission request"),
                            ),
                    )
                    .child(status_badge(p, badge_label, badge_tone)),
            )
            .child(
                div()
                    .w_full()
                    .rounded(px(6.))
                    .bg(p.bg_2)
                    .border_1()
                    .border_color(p.line)
                    .px_2p5()
                    .py_1p5()
                    .overflow_x_scrollbar()
                    .child(
                        div()
                            .font_family(code_font.to_string())
                            .text_size(px(12.))
                            .text_color(p.ink_1)
                            .whitespace_nowrap()
                            .child(format!("$ {SIMULATED_TEST_COMMAND}")),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(p.ink_3)
                    .child("Simulated local check only — no shell command is executed, no files are modified, and no real permission is granted."),
            )
            .child(if pending {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                action_button(
                                    "conv-approve-btn",
                                    p,
                                    ButtonVariant::Primary,
                                    "Approve",
                                    px(12.),
                                    rad,
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.prevent_default();
                                        this.approve_conversation_command(cx);
                                    }),
                                ),
                            )
                            .child(
                                action_button(
                                    "conv-deny-btn",
                                    p,
                                    ButtonVariant::Secondary,
                                    "Deny",
                                    px(12.),
                                    rad,
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.prevent_default();
                                        this.deny_conversation_command(cx);
                                    }),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.ink_3)
                            .child("Paused until you choose"),
                    )
            } else {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.ink_2)
                            .child(match conv.decision {
                                ApprovalDecision::Approved => {
                                    "Approved in local preview — showing simulated test summary."
                                }
                                ApprovalDecision::Denied => {
                                    "Denied in local preview — command skipped."
                                }
                                ApprovalDecision::Pending => "",
                            }),
                    )
                    .child(
                        chrome_pill("conv-card-replay-btn", p, false, rad)
                            .h(px(24.))
                            .px(px(7.))
                            .border_1()
                            .border_color(p.line)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    this.replay_conversation(cx);
                                }),
                            )
                            .child(
                                svg()
                                    .path("icons/revert.svg")
                                    .size(px(11.))
                                    .text_color(p.ink_3),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.ink_2)
                                    .child("Replay to try other branch"),
                            ),
                    )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppearanceSettings, SurfaceTheme};
    use crate::wcag_contrast;

    #[test]
    fn rust_syntax_colors_meet_aa_contrast_on_all_themes() {
        let all_kinds = [
            RustTokenKind::Plain,
            RustTokenKind::Keyword,
            RustTokenKind::Type,
            RustTokenKind::StringLit,
            RustTokenKind::Number,
            RustTokenKind::Comment,
            RustTokenKind::Macro,
            RustTokenKind::Attribute,
            RustTokenKind::Lifetime,
            RustTokenKind::Punct,
        ];

        for theme in SurfaceTheme::all() {
            let app = AppearanceSettings {
                theme,
                ..AppearanceSettings::default()
            };
            let p = OledPalette::from_appearance(&app);
            for kind in all_kinds {
                let fg = rust_token_color(kind, &p);
                let ratio = wcag_contrast(fg, p.bg_1);
                assert!(
                    ratio >= 4.5,
                    "Syntax color {kind:?} on {theme:?} bg_1 has contrast {ratio:.2} < 4.5"
                );
            }
        }
    }
}
