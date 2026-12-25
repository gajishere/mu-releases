use crate::activity::ActivityState;
use crate::command_palette::CommandPaletteState;
use crate::config::{AnimationFeel, AppearanceSettings, SurfaceTheme};
use crate::conversation::ConversationState;
use crate::layout::LayoutState;
use crate::model::{ModelSpec, Provider};
use crate::review::ReviewState;
use crate::suggestions::ComposerSuggestionsState;
use crate::theme_studio::ThemeStudioState;
use crate::ui::motion::{MotionSpec, RefreshPolicy};
use crate::ui::palette::ACCENT_PRESETS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaygroundTab {
    Composer,
    Activity,
    Conversation,
    Components,
    Layout,
    Theme,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposerMode {
    Build,
    Plan,
}

impl ComposerMode {
    pub fn label(self) -> &'static str {
        match self {
            ComposerMode::Build => "Build",
            ComposerMode::Plan => "Plan",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            ComposerMode::Build => ComposerMode::Plan,
            ComposerMode::Plan => ComposerMode::Build,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageRole {
    User,
    Assistant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageStatus {
    Complete,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MockMessage {
    pub role: MessageRole,
    pub author: String,
    pub mode: ComposerMode,
    pub meta: String,
    pub body: String,
    pub status: MessageStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimulatedRun {
    pub run_id: u64,
    pub model_name: String,
    pub provider: Provider,
    pub mode: ComposerMode,
    pub prompt: String,
    pub stage: u8,
    pub streaming_preview: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionPreviewKind {
    Popover,
    Drawer,
}

impl MotionPreviewKind {
    pub fn label(self) -> &'static str {
        match self {
            MotionPreviewKind::Popover => "Popover",
            MotionPreviewKind::Drawer => "Drawer",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PlaygroundState {
    pub tab: PlaygroundTab,
    pub appearance: AppearanceSettings,
    pub os_reduced_motion: bool,
    pub reduced_motion_override: Option<bool>,
    pub composer_mode: ComposerMode,
    pub models: Vec<ModelSpec>,
    pub selected_model_idx: usize,
    pub model_menu_open: bool,
    pub model_menu_anim_gen: u64,
    pub messages: Vec<MockMessage>,
    pub active_run: Option<SimulatedRun>,
    pub next_run_id: u64,
    pub motion_preview_open: bool,
    pub motion_preview_kind: MotionPreviewKind,
    pub motion_replay_gen: u64,
    pub last_feedback: String,
    // Components tab local state
    pub demo_action_clicks: u32,
    pub demo_last_action: String,
    pub demo_pill_active: [bool; 3],
    pub demo_icon_active: [bool; 4],
    pub demo_menu_open: bool,
    pub demo_menu_choice: &'static str,
    pub demo_menu_anim_gen: u64,
    // Activity tab local simulation state
    pub activity: ActivityState,
    // Conversation tab local simulation state
    pub conversation: ConversationState,
    // Nested Changes review inside Conversation
    pub review: ReviewState,
    // Layout tab local studio state
    pub layout: LayoutState,
    // Theme tab local studio state
    pub theme_studio: ThemeStudioState,
    // Global Ctrl+K command palette overlay state
    pub command_palette: CommandPaletteState,
    // Inline composer @file / /command autocomplete state
    pub suggestions: ComposerSuggestionsState,
}

pub const DEMO_MENU_OPTIONS: [&str; 4] = [
    "Diff summary",
    "Compact transcript",
    "Focus composer",
    "Inspect tokens",
];

impl PlaygroundState {
    pub fn new(os_reduced_motion: bool) -> Self {
        let models = playground_models();
        let activity = ActivityState::new(&models[0], &models);
        let conversation = ConversationState::new(&models[0]);
        let appearance = AppearanceSettings::default();
        let theme_studio = ThemeStudioState::from_appearance(&appearance);
        Self {
            tab: PlaygroundTab::Composer,
            appearance,
            os_reduced_motion,
            reduced_motion_override: None,
            composer_mode: ComposerMode::Build,
            models,
            selected_model_idx: 0,
            model_menu_open: false,
            model_menu_anim_gen: 0,
            messages: Self::seed_messages(),
            active_run: None,
            next_run_id: 1,
            motion_preview_open: false,
            motion_preview_kind: MotionPreviewKind::Popover,
            motion_replay_gen: 0,
            last_feedback: "Ready — local state only, no engine calls.".into(),
            demo_action_clicks: 0,
            demo_last_action: "Select any control to verify hover, press, and feedback states.".into(),
            demo_pill_active: [true, false, false],
            demo_icon_active: [true, false, false, false],
            demo_menu_open: false,
            demo_menu_choice: DEMO_MENU_OPTIONS[0],
            demo_menu_anim_gen: 0,
            activity,
            conversation,
            review: ReviewState::new(),
            layout: LayoutState::new(),
            theme_studio,
            command_palette: CommandPaletteState::default(),
            suggestions: ComposerSuggestionsState::default(),
        }
    }

    pub fn seed_messages() -> Vec<MockMessage> {
        vec![
            MockMessage {
                role: MessageRole::User,
                author: "You".into(),
                mode: ComposerMode::Build,
                meta: "10:14".into(),
                body: "Add a retry cap to the webhook worker and return a clear timeout message when attempts run out.".into(),
                status: MessageStatus::Complete,
            },
            MockMessage {
                role: MessageRole::Assistant,
                author: "Claude Opus 5.6".into(),
                mode: ComposerMode::Build,
                meta: "Sample · 1.2s".into(),
                body: "Capped retries at 3 attempts with exponential backoff and surfaced the last status code in the timeout error so callers can tell transient failures from invalid payloads.".into(),
                status: MessageStatus::Complete,
            },
        ]
    }

    pub fn selected_model(&self) -> &ModelSpec {
        self.models
            .get(self.selected_model_idx)
            .unwrap_or(&self.models[0])
    }

    pub fn effective_reduced_motion(&self) -> bool {
        self.reduced_motion_override.unwrap_or(self.os_reduced_motion)
    }

    pub fn refresh_policy(&self) -> RefreshPolicy {
        RefreshPolicy::from_high_refresh_setting(self.appearance.high_refresh_120hz)
    }

    pub fn set_refresh_policy(&mut self, policy: RefreshPolicy) {
        self.appearance.high_refresh_120hz = policy.to_high_refresh_setting();
    }

    pub fn motion_spec(&self) -> MotionSpec {
        MotionSpec::new(
            self.appearance.animation_feel,
            self.effective_reduced_motion(),
        )
        .with_refresh(self.refresh_policy())
    }

    pub fn motion_timing_summary(&self) -> String {
        let spec = self.motion_spec();
        match self.motion_preview_kind {
            MotionPreviewKind::Popover => {
                let ms = spec.popover_duration().as_millis();
                let offset = spec.reveal_offset_px() as u32;
                if ms == 0 {
                    "Popover · 0ms · instant".into()
                } else if offset == 0 {
                    format!("Popover · {ms}ms · opacity only")
                } else {
                    format!("Popover · {ms}ms · {offset}px ease-out")
                }
            }
            MotionPreviewKind::Drawer => {
                let ms = spec.drawer_duration().as_millis();
                if ms == 0 {
                    "Drawer · 0ms · instant".into()
                } else {
                    format!("Drawer · {ms}ms · ease-drawer")
                }
            }
        }
    }

    pub fn accent_label(&self) -> &'static str {
        ACCENT_PRESETS
            .iter()
            .find(|(_, hex)| hex.eq_ignore_ascii_case(&self.appearance.accent_hex))
            .map(|(name, _)| *name)
            .unwrap_or("Custom")
    }

    pub fn can_send(&self, draft: &str) -> bool {
        self.active_run.is_none() && !draft.trim().is_empty()
    }

    pub fn start_send(&mut self, draft: &str) -> Option<u64> {
        let trimmed = draft.trim();
        if self.active_run.is_some() || trimmed.is_empty() {
            return None;
        }
        let run_id = self.next_run_id;
        self.next_run_id = self.next_run_id.wrapping_add(1).max(1);

        let model = self.selected_model().clone();
        let mode = self.composer_mode;

        self.model_menu_open = false;
        self.suggestions.clear();
        self.messages.push(MockMessage {
            role: MessageRole::User,
            author: "You".into(),
            mode,
            meta: "Just now".into(),
            body: trimmed.to_string(),
            status: MessageStatus::Complete,
        });

        self.active_run = Some(SimulatedRun {
            run_id,
            model_name: model.display_name.clone(),
            provider: model.provider,
            mode,
            prompt: trimmed.to_string(),
            stage: 0,
            streaming_preview: format!(
                "Previewing {} response in {} mode…",
                model.display_name,
                mode.label()
            ),
        });
        self.last_feedback = format!(
            "Simulated run #{run_id} started ({}, {}).",
            model.display_name,
            mode.label()
        );
        Some(run_id)
    }

    pub fn advance_run(&mut self, run_id: u64, stage: u8) -> bool {
        let Some(run) = self.active_run.as_mut() else {
            return false;
        };
        if run.run_id != run_id {
            return false;
        }
        run.stage = stage;
        let snippet = truncate_prompt(&run.prompt, 56);
        run.streaming_preview = match stage {
            1 => format!(
                "Simulating {} response for \"{snippet}\"…",
                run.mode.label().to_lowercase()
            ),
            _ => format!(
                "Finishing local mock reply for \"{snippet}\" ({})…",
                run.model_name
            ),
        };
        true
    }

    pub fn complete_run(&mut self, run_id: u64) -> bool {
        let matches = self
            .active_run
            .as_ref()
            .is_some_and(|r| r.run_id == run_id);
        if !matches {
            return false;
        }
        let run = self.active_run.take().unwrap();
        let snippet = truncate_prompt(&run.prompt, 72);
        let body = match run.mode {
            ComposerMode::Build => format!(
                "Simulated Build reply for \"{snippet}\" ({} · {} accent · {} motion). Local playground preview only — no model was called and no files were modified.",
                self.appearance.theme.label(),
                self.accent_label(),
                self.appearance.animation_feel.label()
            ),
            ComposerMode::Plan => format!(
                "Simulated Plan outline for \"{snippet}\": 1. Clarify inputs and edge cases. 2. Break the change into small steps. 3. Check the result before applying. Local playground preview only — no model was called.",
            ),
        };
        self.messages.push(MockMessage {
            role: MessageRole::Assistant,
            author: run.model_name.clone(),
            mode: run.mode,
            meta: "Local preview · complete".into(),
            body,
            status: MessageStatus::Complete,
        });
        self.last_feedback = format!("Simulated response completed ({}).", run.model_name);
        true
    }

    pub fn stop_run(&mut self) -> bool {
        let Some(run) = self.active_run.take() else {
            return false;
        };
        // Advance next_run_id so any stale async callbacks are guaranteed invalid.
        self.next_run_id = self.next_run_id.wrapping_add(1).max(1);
        let snippet = truncate_prompt(&run.prompt, 56);
        self.messages.push(MockMessage {
            role: MessageRole::Assistant,
            author: run.model_name.clone(),
            mode: run.mode,
            meta: "Local preview · stopped".into(),
            body: format!("Stopped local preview for \"{snippet}\" before completion."),
            status: MessageStatus::Stopped,
        });
        self.last_feedback = format!("Stopped simulated run #{}.", run.run_id);
        true
    }

    pub fn toggle_model_menu(&mut self) {
        self.model_menu_open = !self.model_menu_open;
        if self.model_menu_open {
            self.model_menu_anim_gen = self.model_menu_anim_gen.wrapping_add(1);
            self.demo_menu_open = false;
            self.suggestions.clear();
        }
    }

    pub fn open_model_menu(&mut self) {
        self.suggestions.clear();
        self.demo_menu_open = false;
        self.motion_preview_open = false;
        if !self.model_menu_open {
            self.model_menu_open = true;
            self.model_menu_anim_gen = self.model_menu_anim_gen.wrapping_add(1);
        }
        self.last_feedback = "Opened model picker.".into();
    }

    pub fn select_model(&mut self, idx: usize) {
        if idx < self.models.len() {
            self.selected_model_idx = idx;
            self.model_menu_open = false;
            let selected = self.models[idx].clone();
            self.activity.sync_idle_model(&selected, &self.models);
            self.conversation.sync_idle_model(&selected);
            self.last_feedback = format!("Model set to {}.", self.models[idx].display_name);
        }
    }

    pub fn select_model_by_id(&mut self, cli_model_id: &str) -> bool {
        if let Some(idx) = self
            .models
            .iter()
            .position(|m| m.cli_model_id.eq_ignore_ascii_case(cli_model_id))
        {
            self.select_model(idx);
            true
        } else {
            false
        }
    }

    pub fn open_command_palette(&mut self) {
        self.model_menu_open = false;
        self.demo_menu_open = false;
        self.motion_preview_open = false;
        self.suggestions.clear();
        self.layout.end_drag();
        self.theme_studio.end_rgb_drag();
        self.command_palette.open();
    }

    pub fn close_command_palette(&mut self) -> bool {
        if self.command_palette.open {
            self.command_palette.close();
            true
        } else {
            false
        }
    }

    /// Applies a surface theme only if Theme Studio has no pending unapplied draft,
    /// preserving any custom accent hex.
    pub fn set_surface_theme_preserving_draft(&mut self, theme: SurfaceTheme) -> bool {
        if self.theme_studio.is_dirty(&self.appearance) {
            return false;
        }
        self.set_theme(theme);
        true
    }

    pub fn switch_tab(&mut self, next: PlaygroundTab) -> Option<u64> {
        if self.tab == next {
            return None;
        }
        if self.tab == PlaygroundTab::Activity {
            self.activity.on_leave_tab();
        } else if self.tab == PlaygroundTab::Conversation {
            self.conversation.on_leave_tab();
            self.review.paused_conversation_stream = false;
        } else if self.tab == PlaygroundTab::Layout {
            self.layout.end_drag();
        } else if self.tab == PlaygroundTab::Theme {
            self.theme_studio.end_rgb_drag();
        }
        self.model_menu_open = false;
        self.demo_menu_open = false;
        self.suggestions.clear();
        self.tab = next;
        if next == PlaygroundTab::Activity {
            let selected = self.selected_model().clone();
            let started = self.activity.on_enter_tab(&selected, &self.models);
            if started.is_some() {
                self.last_feedback = format!(
                    "Activity preview started ({} lead).",
                    selected.display_name
                );
            }
            return started;
        }
        if next == PlaygroundTab::Conversation {
            if self.review.open {
                return None;
            }
            let selected = self.selected_model().clone();
            let started = self.conversation.on_enter_tab(&selected);
            if started.is_some() {
                self.last_feedback = format!(
                    "Conversation preview streaming ({} lead).",
                    selected.display_name
                );
            }
            return started;
        }
        None
    }

    pub fn open_changes_review(&mut self) -> bool {
        if self.tab != PlaygroundTab::Conversation || self.review.open {
            return false;
        }
        let was_streaming = self.conversation.is_streaming();
        self.conversation.on_leave_tab();
        self.model_menu_open = false;
        self.demo_menu_open = false;
        self.motion_preview_open = false;
        self.suggestions.clear();
        self.review.open_review(was_streaming);
        self.last_feedback = format!(
            "Reviewing local changes ({}/{} reviewed).",
            self.review.reviewed_count(),
            self.review.total_files()
        );
        true
    }

    pub fn close_changes_review(&mut self) -> Option<u64> {
        if !self.review.open {
            return None;
        }
        let should_resume = self.review.close_review();
        self.last_feedback = "Returned to conversation.".into();
        if should_resume
            && self.tab == PlaygroundTab::Conversation
            && self.conversation.is_paused()
        {
            self.conversation.toggle_play_pause()
        } else {
            None
        }
    }

    pub fn toggle_activity_playback(&mut self) -> Option<u64> {
        let selected = self.selected_model().clone();
        self.activity.toggle_play_pause(&selected, &self.models)
    }

    pub fn restart_activity(&mut self) -> u64 {
        let selected = self.selected_model().clone();
        self.activity.restart(&selected, &self.models)
    }

    pub fn replay_conversation(&mut self) -> u64 {
        let selected = self.selected_model().clone();
        self.conversation.replay(&selected)
    }

    pub fn toggle_composer_mode(&mut self) {
        self.composer_mode = self.composer_mode.toggle();
        self.last_feedback = format!("Composer mode: {}.", self.composer_mode.label());
    }

    pub fn set_composer_mode(&mut self, mode: ComposerMode) {
        self.composer_mode = mode;
        self.last_feedback = format!("Composer mode: {}.", mode.label());
    }

    pub fn set_theme(&mut self, theme: SurfaceTheme) {
        self.appearance.theme = theme;
        self.theme_studio.sync_from_appearance(&self.appearance);
        self.last_feedback = format!("Surface theme: {}.", theme.label());
    }

    pub fn set_accent(&mut self, hex: &str) {
        self.appearance.accent_hex = hex.to_string();
        self.theme_studio.sync_from_appearance(&self.appearance);
        self.last_feedback = format!("Accent: {} ({}).", self.accent_label(), hex);
    }

    pub fn apply_theme_studio(&mut self) -> bool {
        if self.theme_studio.apply_to(&mut self.appearance) {
            self.last_feedback = format!(
                "Applied {} surface with {} ({}).",
                self.appearance.theme.label(),
                self.accent_label(),
                self.appearance.accent_hex
            );
            true
        } else {
            false
        }
    }

    pub fn revert_theme_studio(&mut self) {
        self.theme_studio.revert_to(&self.appearance);
        self.last_feedback = format!(
            "Reverted Theme draft to active {} ({}).",
            self.appearance.theme.label(),
            self.appearance.accent_hex
        );
    }

    pub fn set_animation_feel(&mut self, feel: AnimationFeel) {
        self.appearance.animation_feel = feel;
        self.last_feedback = format!("Motion feel: {}.", feel.label());
    }

    pub fn cycle_reduced_motion(&mut self) {
        // Cycles: Honor OS -> Force Reduced -> Force Standard -> Honor OS
        self.reduced_motion_override = match self.reduced_motion_override {
            None => Some(!self.os_reduced_motion),
            Some(forced) if forced != self.os_reduced_motion => Some(self.os_reduced_motion),
            Some(_) => None,
        };
        self.last_feedback = match self.reduced_motion_override {
            None => format!(
                "Reduced motion: honoring OS ({}).",
                if self.os_reduced_motion { "On" } else { "Off" }
            ),
            Some(true) => "Reduced motion: previewing Reduced (On).".into(),
            Some(false) => "Reduced motion: previewing Standard (Off).".into(),
        };
    }

    pub fn set_motion_preview_kind(&mut self, kind: MotionPreviewKind) {
        self.motion_preview_kind = kind;
        if self.motion_preview_open {
            self.motion_replay_gen = self.motion_replay_gen.wrapping_add(1);
        }
        self.last_feedback = format!("Motion target: {}.", self.motion_timing_summary());
    }

    pub fn trigger_motion_replay(&mut self) {
        self.suggestions.clear();
        self.motion_preview_open = true;
        self.motion_replay_gen = self.motion_replay_gen.wrapping_add(1);
        self.last_feedback = format!("Replayed {}.", self.motion_timing_summary());
    }

    pub fn close_motion_preview(&mut self) {
        self.motion_preview_open = false;
    }

    pub fn trigger_demo_action(&mut self, variant_name: &str) {
        self.demo_action_clicks = self.demo_action_clicks.saturating_add(1);
        self.demo_last_action = format!(
            "Clicked {variant_name} button (#{})",
            self.demo_action_clicks
        );
        self.last_feedback = self.demo_last_action.clone();
    }

    pub fn toggle_demo_pill(&mut self, idx: usize, label: &str) {
        if idx < self.demo_pill_active.len() {
            self.demo_pill_active[idx] = !self.demo_pill_active[idx];
            let state = if self.demo_pill_active[idx] { "on" } else { "off" };
            self.demo_last_action = format!("Toggled {label} pill {state}");
            self.last_feedback = self.demo_last_action.clone();
        }
    }

    pub fn toggle_demo_icon(&mut self, idx: usize, label: &str) {
        if idx < self.demo_icon_active.len() {
            self.demo_icon_active[idx] = !self.demo_icon_active[idx];
            let state = if self.demo_icon_active[idx] { "active" } else { "idle" };
            self.demo_last_action = format!("Icon button {label}: {state}");
            self.last_feedback = self.demo_last_action.clone();
        }
    }

    pub fn toggle_demo_menu(&mut self) {
        self.demo_menu_open = !self.demo_menu_open;
        if self.demo_menu_open {
            self.demo_menu_anim_gen = self.demo_menu_anim_gen.wrapping_add(1);
            self.model_menu_open = false;
            self.suggestions.clear();
        }
    }

    pub fn select_demo_menu_option(&mut self, idx: usize) {
        if let Some(&opt) = DEMO_MENU_OPTIONS.get(idx) {
            self.demo_menu_choice = opt;
            self.demo_menu_open = false;
            self.demo_last_action = format!("Selected menu item: {opt}");
            self.last_feedback = self.demo_last_action.clone();
        }
    }

    pub fn close_open_menus(&mut self) -> bool {
        if self.model_menu_open {
            self.model_menu_open = false;
            self.last_feedback = "Closed model menu.".into();
            return true;
        }
        if self.demo_menu_open {
            self.demo_menu_open = false;
            self.last_feedback = "Closed sample menu.".into();
            return true;
        }
        false
    }

    pub fn restore_layout(&mut self) {
        self.layout.restore_layout();
        self.last_feedback = "Restored layout defaults (Compact · 246 / 244 px).".into();
    }

    pub fn handle_escape(&mut self) -> bool {
        if self.close_command_palette() {
            return true;
        }
        if self.suggestions.clear() {
            self.last_feedback = "Closed composer suggestions.".into();
            return true;
        }
        if self.close_open_menus() {
            return true;
        }
        if self.tab == PlaygroundTab::Layout && self.layout.end_drag() {
            self.last_feedback = "Cancelled pane resize.".into();
            return true;
        }
        if self.tab == PlaygroundTab::Theme && self.theme_studio.end_rgb_drag() {
            return true;
        }
        if self.tab == PlaygroundTab::Layout && self.layout.exit_focus() {
            self.last_feedback = "Exited layout focus mode.".into();
            return true;
        }
        if self.motion_preview_open {
            self.motion_preview_open = false;
            self.last_feedback = "Closed motion preview.".into();
            return true;
        }
        if self.tab == PlaygroundTab::Conversation && self.review.open {
            let _ = self.close_changes_review();
            return true;
        }
        if self.active_run.is_some() {
            return self.stop_run();
        }
        false
    }

    pub fn reset(&mut self) {
        let next_id = self.next_run_id.wrapping_add(1).max(1);
        let next_activity_gen = self.activity.playback_gen.wrapping_add(1).max(1);
        let next_conv_stream_gen = self.conversation.stream_gen.wrapping_add(1).max(1);
        let next_conv_scroll_gen = self.conversation.scroll_anim_gen.wrapping_add(1).max(1);
        let next_conv_copy_gen = self.conversation.copy_feedback_gen.wrapping_add(1).max(1);
        let next_theme_copy_gen = self.theme_studio.copy_feedback_gen.wrapping_add(1).max(1);
        let os_reduced = self.os_reduced_motion;
        *self = Self::new(os_reduced);
        // Preserve monotonic IDs so any in-flight async task from before reset is strictly ignored.
        self.next_run_id = next_id;
        self.activity.playback_gen = next_activity_gen;
        self.conversation.stream_gen = next_conv_stream_gen;
        self.conversation.scroll_anim_gen = next_conv_scroll_gen;
        self.conversation.copy_feedback_gen = next_conv_copy_gen;
        self.theme_studio.copy_feedback_gen = next_theme_copy_gen;
        self.last_feedback = "Reset playground to demo defaults.".into();
    }
}

fn playground_models() -> Vec<ModelSpec> {
    extend_playground_models(ModelSpec::catalog())
}

fn extend_playground_models(mut models: Vec<ModelSpec>) -> Vec<ModelSpec> {
    let astra_6_3 = ModelSpec {
        display_name: "GPT-6.3 Astra".into(),
        cli_model_id: "gpt-6.3-astra".into(),
        pi_model_id: "gpt-6.3-astra".into(),
        provider: Provider::OpenAI,
    };

    let already_present = models.iter().any(|m| {
        m.cli_model_id.eq_ignore_ascii_case(&astra_6_3.cli_model_id)
            || m.pi_model_id.eq_ignore_ascii_case(&astra_6_3.pi_model_id)
            || m.display_name.eq_ignore_ascii_case(&astra_6_3.display_name)
    });

    if !already_present {
        let insert_idx = models
            .iter()
            .position(|m| m.provider == Provider::OpenAI)
            .unwrap_or(models.len());
        models.insert(insert_idx, astra_6_3);
    }

    models
}

fn truncate_prompt(input: &str, max_chars: usize) -> String {
    let single_line = input.split_whitespace().collect::<Vec<_>>().join(" ");
    if single_line.chars().count() <= max_chars {
        single_line
    } else {
        let mut out: String = single_line.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_void_composer_playground() {
        let state = PlaygroundState::new(false);
        assert_eq!(state.tab, PlaygroundTab::Composer);
        assert_eq!(state.appearance.theme, SurfaceTheme::AmoledPureBlack);
        assert_eq!(state.accent_label(), "Cat-Eye Pink");
        assert_eq!(state.appearance.animation_feel, AnimationFeel::Fluid);
        assert_eq!(state.composer_mode, ComposerMode::Build);
        assert_eq!(state.messages.len(), 2);
        assert!(state.active_run.is_none());
        assert!(!state.can_send(""));
        assert!(!state.can_send("   \n\t  "));
        assert!(state.can_send("Check button spacing"));
    }

    #[test]
    fn send_advance_and_complete_flow() {
        let mut state = PlaygroundState::new(false);
        assert!(state.start_send("   ").is_none());

        let run_id = state.start_send("Polish popover contrast").expect("run starts");
        assert!(state.active_run.is_some());
        assert!(!state.can_send("Another prompt"));
        assert_eq!(state.messages.len(), 3);
        assert_eq!(state.messages[2].role, MessageRole::User);

        assert!(state.advance_run(run_id, 1));
        assert_eq!(state.active_run.as_ref().unwrap().stage, 1);

        assert!(state.complete_run(run_id));
        assert!(state.active_run.is_none());
        assert_eq!(state.messages.len(), 4);
        assert_eq!(state.messages[3].role, MessageRole::Assistant);
        assert_eq!(state.messages[3].status, MessageStatus::Complete);
    }

    #[test]
    fn stop_cancels_run_and_ignores_stale_completion() {
        let mut state = PlaygroundState::new(false);
        let run_id = state.start_send("Audit drawer easing").unwrap();

        assert!(state.stop_run());
        assert!(state.active_run.is_none());
        assert_eq!(state.messages.len(), 4);
        assert_eq!(state.messages[3].status, MessageStatus::Stopped);

        // Stale callbacks from the stopped run must be ignored
        assert!(!state.advance_run(run_id, 1));
        assert!(!state.complete_run(run_id));
        assert_eq!(state.messages.len(), 4);

        // Next run gets a fresh ID
        let next_id = state.start_send("Follow up").unwrap();
        assert_ne!(run_id, next_id);
        assert!(!state.complete_run(run_id));
        assert!(state.complete_run(next_id));
    }

    #[test]
    fn reset_restores_defaults_and_rejects_stale_run_completion() {
        let mut state = PlaygroundState::new(false);
        state.tab = PlaygroundTab::Components;
        state.set_theme(SurfaceTheme::PaperLight);
        state.set_accent("#3B82F6");
        state.set_animation_feel(AnimationFeel::Instant);
        state.toggle_composer_mode();
        state.select_model(3);
        state.trigger_motion_replay();
        let stale_run_id = state.start_send("Pending prompt before reset").unwrap();

        state.reset();

        assert_eq!(state.tab, PlaygroundTab::Composer);
        assert_eq!(state.appearance.theme, SurfaceTheme::AmoledPureBlack);
        assert_eq!(state.accent_label(), "Cat-Eye Pink");
        assert_eq!(state.appearance.animation_feel, AnimationFeel::Fluid);
        assert_eq!(state.composer_mode, ComposerMode::Build);
        assert_eq!(state.selected_model_idx, 0);
        assert!(!state.motion_preview_open);
        assert!(state.active_run.is_none());
        assert_eq!(state.messages.len(), 2);

        // Stale completion after reset must be ignored
        assert!(!state.advance_run(stale_run_id, 1));
        assert!(!state.complete_run(stale_run_id));
        assert_eq!(state.messages.len(), 2);

        // Even starting a new run after reset uses a strictly newer run_id
        let fresh_id = state.start_send("Fresh after reset").unwrap();
        assert_ne!(fresh_id, stale_run_id);
        assert!(!state.complete_run(stale_run_id));
    }

    #[test]
    fn escape_closes_overlays_then_stops_active_run() {
        let mut state = PlaygroundState::new(false);
        let _ = state.start_send("Streaming test").unwrap();
        state.toggle_model_menu();
        state.trigger_motion_replay();

        assert!(state.handle_escape());
        assert!(!state.model_menu_open);
        assert!(state.motion_preview_open);
        assert!(state.active_run.is_some());

        assert!(state.handle_escape());
        assert!(!state.motion_preview_open);
        assert!(state.active_run.is_some());

        assert!(state.handle_escape());
        assert!(state.active_run.is_none());

        assert!(!state.handle_escape());
    }

    #[test]
    fn motion_policy_honors_os_reduced_motion_and_feel() {
        let os_reduced = PlaygroundState::new(true);
        let spec = os_reduced.motion_spec();
        assert!(spec.is_reduced());
        assert_eq!(spec.reveal_offset_px(), 0.0);
        assert!(spec.drawer_duration().is_zero());
        assert!(spec.popover_duration().as_millis() > 0);
        assert!(os_reduced.motion_timing_summary().contains("opacity only"));

        let mut standard = PlaygroundState::new(false);
        assert!(!standard.motion_spec().is_reduced());
        assert!(standard.motion_timing_summary().contains("180ms"));

        standard.set_animation_feel(AnimationFeel::Instant);
        assert!(standard.motion_spec().popover_duration().is_zero());
        assert!(standard.motion_timing_summary().contains("0ms"));

        standard.set_animation_feel(AnimationFeel::Fluid);
        standard.set_motion_preview_kind(MotionPreviewKind::Drawer);
        assert!(standard.motion_timing_summary().contains("500ms"));

        let prev_gen = standard.motion_replay_gen;
        standard.trigger_motion_replay();
        assert!(standard.motion_preview_open);
        assert_eq!(standard.motion_replay_gen, prev_gen + 1);
    }

    #[test]
    fn refresh_policy_selector_updates_motion_spec_without_altering_durations() {
        let mut state = PlaygroundState::new(false);
        assert_eq!(state.refresh_policy(), RefreshPolicy::DisplaySync);
        assert_eq!(state.motion_spec().refresh_policy().max_fps(), None);
        let baseline_popover = state.motion_spec().popover_duration();
        let baseline_drawer = state.motion_spec().drawer_duration();

        state.set_refresh_policy(RefreshPolicy::Fps60);
        assert!(!state.appearance.high_refresh_120hz);
        assert_eq!(state.refresh_policy(), RefreshPolicy::Fps60);
        assert_eq!(state.motion_spec().refresh_policy().max_fps(), Some(60.0));
        assert_eq!(state.motion_spec().popover_duration(), baseline_popover);
        assert_eq!(state.motion_spec().drawer_duration(), baseline_drawer);

        state.set_refresh_policy(RefreshPolicy::DisplaySync);
        assert!(state.appearance.high_refresh_120hz);
        assert_eq!(state.motion_spec().refresh_policy().max_fps(), None);
    }

    #[test]
    fn gpt_6_3_astra_is_present_once_selectable_propagates_and_survives_reset() {
        let mut state = PlaygroundState::new(false);

        // Existing default stays Claude Opus 5.6
        assert_eq!(state.selected_model().display_name, "Claude Opus 5.6");

        // GPT-6.3 Astra appears exactly once with expected metadata, before the other OpenAI models
        let astra_6_3_indices: Vec<usize> = state
            .models
            .iter()
            .enumerate()
            .filter(|(_, m)| m.cli_model_id.eq_ignore_ascii_case("gpt-6.3-astra"))
            .map(|(idx, _)| idx)
            .collect();
        assert_eq!(astra_6_3_indices.len(), 1);
        let astra_6_3_idx = astra_6_3_indices[0];
        let astra_6_3 = &state.models[astra_6_3_idx];
        assert_eq!(astra_6_3.display_name, "GPT-6.3 Astra");
        assert_eq!(astra_6_3.cli_model_id, "gpt-6.3-astra");
        assert_eq!(astra_6_3.pi_model_id, "gpt-6.3-astra");
        assert_eq!(astra_6_3.provider, Provider::OpenAI);

        // Preserves GPT-6.3 Astra from the catalog alongside GPT-6.2 Astra without duplicating it
        let catalog = ModelSpec::catalog();
        assert_eq!(state.models.len(), catalog.len());
        let astra_6_2_idx = state
            .models
            .iter()
            .position(|m| m.display_name == "GPT-6.2 Astra" && m.cli_model_id == "gpt-6.2-astra")
            .expect("GPT-6.2 Astra present");
        assert!(astra_6_3_idx < astra_6_2_idx);

        // When a catalog does not include GPT-6.3 Astra, extend_playground_models inserts it as
        // the first OpenAI entry.
        let without_astra_6_3: Vec<ModelSpec> = catalog
            .iter()
            .filter(|m| !m.cli_model_id.eq_ignore_ascii_case("gpt-6.3-astra"))
            .cloned()
            .collect();
        let extended = extend_playground_models(without_astra_6_3.clone());
        let first_openai_idx = extended
            .iter()
            .position(|m| m.provider == Provider::OpenAI)
            .expect("OpenAI models present");
        assert_eq!(extended[first_openai_idx].cli_model_id, "gpt-6.3-astra");
        assert_eq!(extended.len(), without_astra_6_3.len() + 1);

        // Case-insensitive deduplication when a catalog already includes GPT-6.3 Astra
        let mut future_catalog = without_astra_6_3;
        future_catalog.push(ModelSpec {
            display_name: "gpt-6.3 astra".into(),
            cli_model_id: "GPT-6.3-ASTRA".into(),
            pi_model_id: "GPT-6.3-ASTRA".into(),
            provider: Provider::OpenAI,
        });
        let deduped = extend_playground_models(future_catalog);
        let deduped_count = deduped
            .iter()
            .filter(|m| m.cli_model_id.eq_ignore_ascii_case("gpt-6.3-astra"))
            .count();
        assert_eq!(deduped_count, 1);

        // Selectable and propagates to mock run and completed reply
        state.select_model(astra_6_3_idx);
        assert_eq!(state.selected_model().display_name, "GPT-6.3 Astra");
        assert!(state.last_feedback.contains("GPT-6.3 Astra"));

        let run_id = state
            .start_send("Verify GPT-6.3 Astra selection")
            .expect("mock run starts");
        let active = state.active_run.as_ref().expect("active mock run");
        assert_eq!(active.model_name, "GPT-6.3 Astra");
        assert_eq!(active.provider, Provider::OpenAI);
        assert!(active.streaming_preview.contains("GPT-6.3 Astra"));

        assert!(state.advance_run(run_id, 2));
        assert!(state
            .active_run
            .as_ref()
            .unwrap()
            .streaming_preview
            .contains("GPT-6.3 Astra"));

        assert!(state.complete_run(run_id));
        let reply = state.messages.last().expect("assistant reply appended");
        assert_eq!(reply.role, MessageRole::Assistant);
        assert_eq!(reply.author, "GPT-6.3 Astra");
        assert!(state.last_feedback.contains("GPT-6.3 Astra"));

        // Survives Reset as an available option (while default selection resets to index 0)
        state.reset();
        assert_eq!(state.selected_model_idx, 0);
        assert_eq!(
            state
                .models
                .iter()
                .filter(|m| m.display_name == "GPT-6.3 Astra"
                    && m.cli_model_id == "gpt-6.3-astra"
                    && m.pi_model_id == "gpt-6.3-astra"
                    && m.provider == Provider::OpenAI)
                .count(),
            1
        );
    }

    #[test]
    fn conversation_tab_wiring_propagates_model_pauses_on_leave_and_resets_cleanly() {
        let mut state = PlaygroundState::new(false);
        let astra_idx = state
            .models
            .iter()
            .position(|m| m.display_name == "GPT-6.3 Astra")
            .expect("GPT-6.3 Astra present");
        state.select_model(astra_idx);

        let stream_gen = state
            .switch_tab(PlaygroundTab::Conversation)
            .expect("auto-starts streaming on first Conversation visit");
        assert_eq!(state.tab, PlaygroundTab::Conversation);
        assert_eq!(state.conversation.lead_model.display_name, "GPT-6.3 Astra");
        assert!(state.conversation.is_streaming());

        // Switching away pauses streaming and rejects stale ticks
        assert!(state.switch_tab(PlaygroundTab::Composer).is_none());
        assert!(state.conversation.is_paused());
        assert_eq!(
            state.conversation.tick(stream_gen, false),
            crate::conversation::ConversationTickOutcome::Ignored
        );

        // Reset restores Composer default and invalidates previous conversation generation
        state.reset();
        assert_eq!(state.tab, PlaygroundTab::Composer);
        assert_eq!(
            state.conversation.phase,
            crate::conversation::ConversationPhase::NotStarted
        );
        assert_eq!(
            state.conversation.tick(stream_gen, false),
            crate::conversation::ConversationTickOutcome::Ignored
        );
    }

    #[test]
    fn layout_tab_isolation_focus_escape_priority_and_local_restore() {
        use crate::config::UiDensity;
        use crate::layout::{DEFAULT_LEFT_WIDTH_PX, DEFAULT_RIGHT_WIDTH_PX, DividerSide};

        let mut state = PlaygroundState::new(false);
        state.set_theme(SurfaceTheme::PaperLight);
        state.set_accent("#3B82F6");
        state.set_animation_feel(AnimationFeel::Instant);
        state.select_model(1);
        state.toggle_composer_mode();
        let initial_appearance_density = state.appearance.density;

        assert!(state.switch_tab(PlaygroundTab::Layout).is_none());
        assert_eq!(state.tab, PlaygroundTab::Layout);
        assert_eq!(state.layout.density, UiDensity::Compact);

        // Density change is local to Layout and never mutates shared AppearanceSettings.
        assert!(state.layout.set_density(UiDensity::Relaxed));
        assert_eq!(state.layout.density, UiDensity::Relaxed);
        assert_eq!(state.appearance.density, initial_appearance_density);

        // Resize, enter focus, and open model menu: Escape must close menu FIRST, then exit focus.
        state.layout.preferred_left_px = 300.0;
        state.layout.preferred_right_px = 290.0;
        state.layout.toggle_focus();
        state.toggle_model_menu();
        assert!(state.model_menu_open);
        assert!(state.layout.focus_mode);

        assert!(state.handle_escape());
        assert!(!state.model_menu_open);
        assert!(state.layout.focus_mode);

        assert!(state.handle_escape());
        assert!(!state.layout.focus_mode);
        assert!(state.layout.left_visible);
        assert!(state.layout.right_visible);
        assert_eq!(state.layout.preferred_left_px, 300.0);
        assert_eq!(state.layout.preferred_right_px, 290.0);
        assert_eq!(state.layout.density, UiDensity::Relaxed);

        // Switching away ends any active divider drag.
        state.layout.begin_drag(DividerSide::Left, 300.0, 1160.0);
        assert!(state.layout.active_drag.is_some());
        state.switch_tab(PlaygroundTab::Composer);
        assert!(state.layout.active_drag.is_none());
        state.switch_tab(PlaygroundTab::Layout);

        // Local Restore resets ONLY layout, preserving shared theme, accent, motion, model, mode, and tab.
        let run_id = state.start_send("Keep this message").unwrap();
        assert!(state.complete_run(run_id));
        let msg_count = state.messages.len();

        state.restore_layout();
        assert_eq!(state.tab, PlaygroundTab::Layout);
        assert_eq!(state.layout.density, UiDensity::Compact);
        assert_eq!(state.layout.preferred_left_px, DEFAULT_LEFT_WIDTH_PX);
        assert_eq!(state.layout.preferred_right_px, DEFAULT_RIGHT_WIDTH_PX);
        assert!(state.layout.left_visible);
        assert!(state.layout.right_visible);
        assert!(!state.layout.focus_mode);
        assert_eq!(state.appearance.theme, SurfaceTheme::PaperLight);
        assert_eq!(state.appearance.accent_hex, "#3B82F6");
        assert_eq!(state.appearance.animation_feel, AnimationFeel::Instant);
        assert_eq!(state.selected_model_idx, 1);
        assert_eq!(state.composer_mode, ComposerMode::Plan);
        assert_eq!(state.messages.len(), msg_count);
    }

    #[test]
    fn theme_studio_apply_revert_rail_sync_reset_and_isolation() {
        use crate::config::UiDensity;

        let mut state = PlaygroundState::new(false);
        // Customize unrelated settings that must be preserved across Theme Studio Apply
        state.select_model(2);
        state.toggle_composer_mode();
        state.set_animation_feel(AnimationFeel::Instant);
        state.cycle_reduced_motion();
        state.layout.set_density(UiDensity::Relaxed);
        state.layout.preferred_left_px = 288.0;
        let run_id = state.start_send("Keep composer history").unwrap();
        assert!(state.complete_run(run_id));
        let msg_count = state.messages.len();
        let saved_model = state.selected_model_idx;
        let saved_reduced = state.reduced_motion_override;
        let saved_code_font = state.appearance.code_font.clone();

        // Switch to Theme tab and stage a custom accent + Paper surface
        assert!(state.switch_tab(PlaygroundTab::Theme).is_none());
        assert_eq!(state.tab, PlaygroundTab::Theme);
        state.theme_studio.select_surface(SurfaceTheme::PaperLight);
        state.theme_studio.set_hex_input("14b8a6");

        // Before explicit Apply, active playground appearance is untouched
        assert_eq!(state.appearance.theme, SurfaceTheme::AmoledPureBlack);
        assert_eq!(state.accent_label(), "Cat-Eye Pink");

        // Explicit Apply updates ONLY theme + accent_hex and reflects Custom in appearance rail
        assert!(state.apply_theme_studio());
        assert_eq!(state.appearance.theme, SurfaceTheme::PaperLight);
        assert_eq!(state.appearance.accent_hex, "#14B8A6");
        assert_eq!(state.accent_label(), "Custom");

        // All other state is strictly preserved
        assert_eq!(state.selected_model_idx, saved_model);
        assert_eq!(state.composer_mode, ComposerMode::Plan);
        assert_eq!(state.appearance.animation_feel, AnimationFeel::Instant);
        assert_eq!(state.reduced_motion_override, saved_reduced);
        assert_eq!(state.appearance.code_font, saved_code_font);
        assert_eq!(state.layout.density, UiDensity::Relaxed);
        assert_eq!(state.layout.preferred_left_px, 288.0);
        assert_eq!(state.messages.len(), msg_count);

        // Make an invalid edit in Theme Studio, then change theme via external rail:
        // rail selection must sync draft and clear stale invalid input/copy feedback.
        state.theme_studio.set_hex_input("#ZZZ");
        let stale_copy_gen = state.theme_studio.mark_copied();
        assert!(state.theme_studio.input_error.is_some());
        state.switch_tab(PlaygroundTab::Composer);
        state.set_theme(SurfaceTheme::MidnightSlate);
        assert_eq!(state.theme_studio.draft_theme, SurfaceTheme::MidnightSlate);
        assert!(state.theme_studio.input_error.is_none());
        assert_eq!(state.theme_studio.hex_input, "#14B8A6");
        assert!(!state.theme_studio.copied_feedback_active);
        assert!(!state.theme_studio.clear_copied(stale_copy_gen));

        // External rail accent change syncs draft too
        state.set_accent("#3B82F6");
        assert_eq!(state.theme_studio.draft_accent_hex(), "#3B82F6");
        assert_eq!(state.theme_studio.hex_input, "#3B82F6");

        // Draft edit + Revert restores active appearance
        state.theme_studio.select_surface(SurfaceTheme::ObsidianCharcoal);
        state.theme_studio.set_hex_input("#AA2244");
        state.revert_theme_studio();
        assert_eq!(state.theme_studio.draft_theme, SurfaceTheme::MidnightSlate);
        assert_eq!(state.theme_studio.hex_input, "#3B82F6");

        // Global Reset restores defaults and invalidates copy feedback generation
        let pre_reset_copy_gen = state.theme_studio.mark_copied();
        state.reset();
        assert_eq!(state.tab, PlaygroundTab::Composer);
        assert_eq!(state.appearance.theme, SurfaceTheme::AmoledPureBlack);
        assert_eq!(state.appearance.accent_hex, "#F75275");
        assert_eq!(state.theme_studio.draft_theme, SurfaceTheme::AmoledPureBlack);
        assert_eq!(state.theme_studio.hex_input, "#F75275");
        assert!(!state.theme_studio.copied_feedback_active);
        assert!(!state.theme_studio.clear_copied(pre_reset_copy_gen));
    }

    #[test]
    fn theme_rgb_drag_cleans_up_on_tab_switch_escape_and_reset() {
        use crate::theme_studio::{RgbChannel, RgbTrackBounds};

        let mut state = PlaygroundState::new(false);
        let track = RgbTrackBounds {
            left_px: 40.0,
            width_px: 140.0,
        };

        state.switch_tab(PlaygroundTab::Theme);
        state.theme_studio.begin_rgb_drag(RgbChannel::Blue, track, 110.0);
        assert!(state.theme_studio.active_rgb_drag.is_some());

        // Switching away from Theme tab ends the drag
        state.switch_tab(PlaygroundTab::Composer);
        assert!(state.theme_studio.active_rgb_drag.is_none());

        // Escape on Theme tab ends the drag
        state.switch_tab(PlaygroundTab::Theme);
        state.theme_studio.begin_rgb_drag(RgbChannel::Red, track, 80.0);
        assert!(state.theme_studio.active_rgb_drag.is_some());
        assert!(state.handle_escape());
        assert!(state.theme_studio.active_rgb_drag.is_none());

        // Global reset ends the drag
        state.theme_studio.begin_rgb_drag(RgbChannel::Green, track, 90.0);
        assert!(state.theme_studio.active_rgb_drag.is_some());
        state.reset();
        assert!(state.theme_studio.active_rgb_drag.is_none());
    }

    #[test]
    fn command_palette_overlay_isolation_escape_and_reset() {
        use crate::layout::DividerSide;
        use crate::theme_studio::{RgbChannel, RgbTrackBounds};

        let mut state = PlaygroundState::new(false);

        // Active run + open menus + motion preview + layout focus + drag
        let _ = state.start_send("Keep running on Esc").unwrap();
        state.toggle_model_menu();
        state.trigger_motion_replay();
        state.layout.toggle_focus();
        state.layout.begin_drag(DividerSide::Left, 240.0, 1160.0);
        let track = RgbTrackBounds {
            left_px: 20.0,
            width_px: 120.0,
        };
        state.theme_studio.begin_rgb_drag(RgbChannel::Red, track, 60.0);

        // Opening palette closes conflicting overlays and ends drags without stopping run or Focus
        state.open_command_palette();
        assert!(state.command_palette.open);
        assert!(!state.model_menu_open);
        assert!(!state.demo_menu_open);
        assert!(!state.motion_preview_open);
        assert!(state.layout.active_drag.is_none());
        assert!(state.theme_studio.active_rgb_drag.is_none());
        assert!(state.active_run.is_some());
        assert!(state.layout.focus_mode);

        // Esc closes ONLY the command palette; active run and Focus remain intact
        assert!(state.handle_escape());
        assert!(!state.command_palette.open);
        assert!(state.active_run.is_some());
        assert!(state.layout.focus_mode);

        // Reset clears palette state
        state.open_command_palette();
        state.command_palette.set_query("astra");
        state.reset();
        assert!(!state.command_palette.open);
        assert!(state.command_palette.query.is_empty());
        assert_eq!(state.command_palette.selected_index, 0);
    }

    #[test]
    fn command_palette_preserves_custom_accent_and_dirty_theme_draft() {
        let mut state = PlaygroundState::new(false);

        // Apply custom accent via Theme Studio
        state.theme_studio.set_hex_input("#14B8A6");
        assert!(state.apply_theme_studio());
        assert_eq!(state.appearance.accent_hex, "#14B8A6");
        assert!(!state.theme_studio.is_dirty(&state.appearance));

        // Clean state: switching surface via palette preserves custom accent and syncs Theme Studio
        assert!(state.set_surface_theme_preserving_draft(SurfaceTheme::PaperLight));
        assert_eq!(state.appearance.theme, SurfaceTheme::PaperLight);
        assert_eq!(state.appearance.accent_hex, "#14B8A6");
        assert_eq!(state.theme_studio.draft_theme, SurfaceTheme::PaperLight);
        assert_eq!(state.theme_studio.hex_input, "#14B8A6");

        // Dirty Theme Studio draft: surface theme mutation is refused and draft stays intact
        state.theme_studio.set_hex_input("#FFAA00");
        assert!(state.theme_studio.is_dirty(&state.appearance));
        assert!(!state.set_surface_theme_preserving_draft(SurfaceTheme::MidnightSlate));
        assert_eq!(state.appearance.theme, SurfaceTheme::PaperLight);
        assert_eq!(state.theme_studio.hex_input, "#FFAA00");

        // Model selection by stable ID works (including GPT-6.3 Astra)
        assert!(state.select_model_by_id("gpt-6.3-astra"));
        assert_eq!(state.selected_model().display_name, "GPT-6.3 Astra");
        assert!(!state.select_model_by_id("nonexistent-model-id"));
    }

    #[test]
    fn changes_review_pauses_and_restores_conversation_preserves_progress_and_resets_cleanly() {
        use crate::conversation::{ConversationPhase, ConversationTickOutcome, WEBHOOK_RETRY_CODE_ID};

        let mut state = PlaygroundState::new(false);

        // Cannot open Changes review outside Conversation
        assert!(!state.open_changes_review());
        assert!(!state.review.open);

        // Enter Conversation -> starts streaming intro
        let stream_gen = state.switch_tab(PlaygroundTab::Conversation).unwrap();
        assert_eq!(state.conversation.phase, ConversationPhase::StreamingIntro);
        state.conversation.toggle_code_folded(WEBHOOK_RETRY_CODE_ID);
        assert!(state.conversation.is_code_folded(WEBHOOK_RETRY_CODE_ID));

        // Open Changes review -> pauses streaming and rejects stale ticks
        assert!(state.open_changes_review());
        assert!(state.review.open);
        assert_eq!(state.conversation.phase, ConversationPhase::PausedIntro);
        assert_eq!(
            state.conversation.tick(stream_gen, false),
            ConversationTickOutcome::Ignored
        );

        // Mark first file reviewed, navigate to second file
        assert!(state.review.toggle_selected_reviewed());
        assert_eq!(state.review.reviewed_count(), 1);
        assert!(state.review.select_file(1));

        // Close review -> restores streaming without losing code fold or review progress
        let resumed_gen = state.close_changes_review().unwrap();
        assert!(!state.review.open);
        assert_eq!(state.conversation.phase, ConversationPhase::StreamingIntro);
        assert!(state.conversation.is_code_folded(WEBHOOK_RETRY_CODE_ID));
        assert_eq!(state.review.reviewed_count(), 1);
        assert_eq!(state.review.selected_file_idx, 1);

        // Advance to AwaitingApproval, then open and close review -> decision stays pending, no unwanted replay
        while state.conversation.phase == ConversationPhase::StreamingIntro {
            let _ = state.conversation.tick(resumed_gen, true);
        }
        assert_eq!(state.conversation.phase, ConversationPhase::AwaitingApproval);
        assert!(state.conversation.has_pending_decision());

        assert!(state.open_changes_review());
        // Esc while palette open closes ONLY palette, keeping review open
        state.open_command_palette();
        assert!(state.handle_escape());
        assert!(!state.command_palette.open);
        assert!(state.review.open);

        // Tab switch while reviewing preserves review state and does not start Conversation stream on return
        let _ = state.switch_tab(PlaygroundTab::Composer);
        assert!(state.review.open);
        assert_eq!(state.review.reviewed_count(), 1);
        assert!(state.switch_tab(PlaygroundTab::Conversation).is_none());
        assert!(state.review.open);

        // Esc closes review back to Conversation with pending decision intact and no stream resume
        assert!(state.handle_escape());
        assert!(!state.review.open);
        assert_eq!(state.conversation.phase, ConversationPhase::AwaitingApproval);
        assert!(state.conversation.has_pending_decision());
        assert_eq!(state.review.reviewed_count(), 1);

        // Global reset clears review progress, selection, and closes review
        assert!(state.open_changes_review());
        state.reset();
        assert!(!state.review.open);
        assert_eq!(state.review.reviewed_count(), 0);
        assert_eq!(state.review.selected_file_idx, 0);
        assert_eq!(state.review.active_hunk_idx, 0);
    }
}
