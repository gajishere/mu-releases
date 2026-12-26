#![cfg_attr(feature = "gui-subsystem", windows_subsystem = "windows")]

#[allow(dead_code)]
#[path = "../../src/model.rs"]
mod model;

#[allow(dead_code)]
#[path = "../../src/config.rs"]
mod config;

#[allow(dead_code)]
#[path = "../../src/research.rs"]
mod research;

/// `config.rs` asks for the Mu Design add-on, which the playground does not have.
mod mu_design {
    pub fn is_on() -> bool {
        false
    }
    pub fn skills_root() -> std::path::PathBuf {
        std::path::PathBuf::new()
    }
}

#[allow(dead_code)]
#[path = "../../src"]
mod shared {
    pub mod storage;
}
use shared::storage;

mod activity;
mod activity_view;
mod command_palette;
mod command_palette_view;
mod conversation;
mod conversation_view;
mod layout;
mod layout_view;
mod mentions;
mod review;
mod review_view;
mod slash_commands;
mod state;
mod suggestions;
mod agent_setup_lab;
mod motion_lab;
mod motion_lab_popovers;
mod panel_color;
mod theme_studio;
mod theme_view;
mod ui;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{
    AnimationExt as _, AnyElement, App, AppContext as _, Bounds, ClipboardItem,
    Context, Div, ElementId, Entity, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyBinding, KeyDownEvent, Keystroke, MouseButton, ParentElement as _, Pixels, Point, Render,
    Rgba, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled, Subscription,
    Window, WindowBounds, WindowOptions,
    base::animation::Lerp,
    component::{
        StyledExt as _, TitleBar,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        scroll::ScrollableElement as _,
    },
    deferred, div, img, point, prelude::FluentBuilder as _, px, rgb, size, svg,
};

use crate::activity::{
    INSTANT_TICK_MS, PlaybackState, REDUCED_TICK_MS, STANDARD_TICK_MS, TickOutcome,
};
use crate::command_palette::{PaletteAction, compute_scroll_y_for_row, filter_commands};
use crate::config::{AnimationFeel, SurfaceTheme, UiDensity};
use crate::conversation::{
    ConversationTickOutcome, STREAM_CHUNK_INSTANT_MS, STREAM_CHUNK_REDUCED_MS,
    STREAM_CHUNK_STANDARD_MS, interpolate_scroll_y, should_animate_scroll, should_auto_follow,
};
use crate::layout::{DividerSide, LayoutDensityMetrics};
use crate::review::{DiffViewMode, compute_hunk_scroll_y};
use crate::state::{
    ComposerMode, DEMO_MENU_OPTIONS, MessageRole, MessageStatus, MotionPreviewKind,
    PlaygroundState, PlaygroundTab,
};
use crate::suggestions::{
    AcceptanceSideEffect, SUGGESTION_MAX_LIST_H_PX, SuggestionItem, apply_suggestion_acceptance,
    compute_suggestion_scroll_y,
};
use crate::panel_color::{PanelColorFeedback, PanelColorState};
use crate::theme_studio::{RgbChannel, RgbTrackBounds};
use crate::ui::assets::{MuAssets, provider_svg_path};
use crate::ui::motion::{
    FRAME_INTERVAL_60_FPS, FramePacerState, FrameRedrawAction, RefreshPolicy,
    detect_system_reduced_motion, ease_drawer, ease_out_ui,
};
use crate::ui::palette::{ACCENT_PRESETS, OledPalette, apply_gpui_theme, parse_hex_rgb};
use crate::ui::primitives::{
    BadgeTone, ButtonVariant, action_button, chrome_pill, empty_state_hint, icon_button, kbd_chip,
    status_badge, surface_card,
};

gpui_kit::actions!(playground, [CloseOrStop]);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CapturedKeyIntent {
    ToggleCommandPalette,
    PaletteDismiss,
    PaletteMoveSelection(isize),
    PaletteExecuteSelected,
    PalettePassthrough,
    SuggestionsDismiss,
    SuggestionsMoveSelection(i32),
    SuggestionsAcceptSelected,
    SuggestionsBlockSubmit,
    HandleEscape,
    SubmitComposer,
    ToggleLayoutSessions,
    ToggleLayoutInspector,
    ToggleActivityPlayback,
    StepActivityPrev,
    StepActivityNext,
    ToggleChangesReview,
    ReviewNextChange,
    ReviewPrevChange,
    Ignore,
}

fn route_captured_key_down(ev: &KeyDownEvent, state: &PlaygroundState) -> CapturedKeyIntent {
    route_keystroke(&ev.keystroke, state)
}

fn route_suggestion_interceptor(
    ks: &Keystroke,
    state: &PlaygroundState,
    suggestion_key_consumed: &mut bool,
) -> Option<CapturedKeyIntent> {
    *suggestion_key_consumed = false;
    let intent = route_keystroke(ks, state);
    match intent {
        CapturedKeyIntent::SuggestionsDismiss
        | CapturedKeyIntent::SuggestionsMoveSelection(_)
        | CapturedKeyIntent::SuggestionsAcceptSelected
        | CapturedKeyIntent::SuggestionsBlockSubmit => {
            *suggestion_key_consumed = true;
            Some(intent)
        }
        _ => None,
    }
}

fn route_capture_after_interceptor(
    ev: &KeyDownEvent,
    state: &PlaygroundState,
    suggestion_key_consumed: &mut bool,
) -> Option<CapturedKeyIntent> {
    if std::mem::take(suggestion_key_consumed) {
        return None;
    }
    Some(route_captured_key_down(ev, state))
}

fn route_keystroke(ks: &Keystroke, state: &PlaygroundState) -> CapturedKeyIntent {
    let mods = ks.modifiers;

    // Global Ctrl+K opens or dismisses the command palette from any tab or focused input.
    if mods.control
        && !mods.alt
        && !mods.platform
        && !mods.shift
        && ks.key.eq_ignore_ascii_case("k")
    {
        return CapturedKeyIntent::ToggleCommandPalette;
    }

    // Isolate all keyboard interaction while the command palette is open.
    if state.command_palette.open {
        if ks.key.eq_ignore_ascii_case("escape") {
            return CapturedKeyIntent::PaletteDismiss;
        }
        if ks.key.eq_ignore_ascii_case("up") && !mods.control && !mods.alt {
            return CapturedKeyIntent::PaletteMoveSelection(-1);
        }
        if ks.key.eq_ignore_ascii_case("down") && !mods.control && !mods.alt {
            return CapturedKeyIntent::PaletteMoveSelection(1);
        }
        if ks.key.eq_ignore_ascii_case("enter") && !mods.control && !mods.alt && !mods.platform {
            return CapturedKeyIntent::PaletteExecuteSelected;
        }
        return CapturedKeyIntent::PalettePassthrough;
    }

    // Inline composer autocomplete intercepts navigation, acceptance, dismissal, and submit guards
    // while keeping Shift+Enter newline insertion and normal typing working.
    if matches!(state.tab, PlaygroundTab::Composer | PlaygroundTab::Layout)
        && state.suggestions.is_open()
    {
        if ks.key.eq_ignore_ascii_case("escape") {
            return CapturedKeyIntent::SuggestionsDismiss;
        }
        if ks.key.eq_ignore_ascii_case("up")
            && !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.shift
        {
            return CapturedKeyIntent::SuggestionsMoveSelection(-1);
        }
        if ks.key.eq_ignore_ascii_case("down")
            && !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.shift
        {
            return CapturedKeyIntent::SuggestionsMoveSelection(1);
        }
        if ks.key.eq_ignore_ascii_case("tab")
            && !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.shift
        {
            return CapturedKeyIntent::SuggestionsAcceptSelected;
        }
        if ks.key.eq_ignore_ascii_case("enter") {
            if mods.shift && !mods.control && !mods.alt && !mods.platform {
                return CapturedKeyIntent::Ignore;
            }
            if mods.control && !mods.alt && !mods.platform {
                return CapturedKeyIntent::SuggestionsBlockSubmit;
            }
            if !mods.control && !mods.alt && !mods.platform && !mods.shift {
                return CapturedKeyIntent::SuggestionsAcceptSelected;
            }
        }
    }

    if ks.key.eq_ignore_ascii_case("escape") {
        CapturedKeyIntent::HandleEscape
    } else if mods.control
        && !mods.alt
        && ks.key.eq_ignore_ascii_case("enter")
        && matches!(state.tab, PlaygroundTab::Composer | PlaygroundTab::Layout)
    {
        CapturedKeyIntent::SubmitComposer
    } else if state.tab == PlaygroundTab::Layout
        && mods.control
        && !mods.alt
        && !mods.platform
        && !mods.shift
    {
        if ks.key.eq_ignore_ascii_case("b") {
            CapturedKeyIntent::ToggleLayoutSessions
        } else if ks.key.eq_ignore_ascii_case("i") {
            CapturedKeyIntent::ToggleLayoutInspector
        } else {
            CapturedKeyIntent::Ignore
        }
    } else if state.tab == PlaygroundTab::Activity
        && !state.model_menu_open
        && !state.demo_menu_open
        && !state.motion_preview_open
        && !mods.control
        && !mods.alt
        && !mods.platform
    {
        if ks.key.eq_ignore_ascii_case("space") {
            CapturedKeyIntent::ToggleActivityPlayback
        } else if ks.key.eq_ignore_ascii_case("left") {
            CapturedKeyIntent::StepActivityPrev
        } else if ks.key.eq_ignore_ascii_case("right") {
            CapturedKeyIntent::StepActivityNext
        } else {
            CapturedKeyIntent::Ignore
        }
    } else if state.tab == PlaygroundTab::Conversation
        && mods.control
        && !mods.alt
        && !mods.platform
        && !mods.shift
        && ks.key.eq_ignore_ascii_case("d")
    {
        CapturedKeyIntent::ToggleChangesReview
    } else if state.tab == PlaygroundTab::Conversation
        && state.review.open
        && !state.model_menu_open
        && !state.demo_menu_open
        && !state.motion_preview_open
        && !mods.control
        && !mods.alt
        && !mods.platform
        && !mods.shift
    {
        if ks.key.eq_ignore_ascii_case("j") {
            CapturedKeyIntent::ReviewNextChange
        } else if ks.key.eq_ignore_ascii_case("k") {
            CapturedKeyIntent::ReviewPrevChange
        } else {
            CapturedKeyIntent::Ignore
        }
    } else {
        CapturedKeyIntent::Ignore
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PalettePriorFocus {
    Root,
    ComposerInput,
    MotionLabComposerInput,
    ThemeHexInput,
    PanelColorHexInput,
}

struct PlaygroundApp {
    state: PlaygroundState,
    composer_input: Entity<TextareaState>,
    composer_syncing: bool,
    motion_lab_composer_input: Entity<TextareaState>,
    motion_lab_composer_syncing: bool,
    suggestion_key_consumed: bool,
    suggestions_scroll_handle: ScrollHandle,
    theme_hex_input: Entity<InputState>,
    theme_hex_syncing: bool,
    panel_color: PanelColorState,
    panel_color_hex_input: Entity<InputState>,
    panel_color_hex_syncing: bool,
    palette_search_input: Entity<InputState>,
    palette_query_syncing: bool,
    palette_scroll_handle: ScrollHandle,
    palette_prior_focus: PalettePriorFocus,
    pub(crate) model_popover_prior_focus: PalettePriorFocus,
    pub(crate) agent_setup_name_input: Entity<InputState>,
    pub(crate) agent_setup_job_input: Entity<InputState>,
    pub(crate) agent_setup_model_search_input: Entity<InputState>,
    pub(crate) agent_setup_inputs_syncing: bool,
    pub(crate) agent_setup_scroll_handle: ScrollHandle,
    pub(crate) agent_setup_role_list_scroll: ScrollHandle,
    pub(crate) agent_setup_model_list_scroll: ScrollHandle,
    pub(crate) agent_chain_scroll_handle: ScrollHandle,
    pub(crate) agent_setup_prior_focus: PalettePriorFocus,
    theme_rgb_track_bounds: Rc<Cell<[Option<RgbTrackBounds>; 3]>>,
    focus_handle: FocusHandle,
    transcript_scroll_handle: ScrollHandle,
    conversation_scroll_handle: ScrollHandle,
    review_diff_scroll_handle: ScrollHandle,
    model_menu_scroll_handle: ScrollHandle,
    saved_conv_scroll_offset: Option<Point<Pixels>>,
    pending_conv_scroll_restore: Option<Point<Pixels>>,
    motion_lab: motion_lab::MotionLab,
    frame_pacer: Rc<RefCell<FramePacerState>>,
    pending_scroll_bottom: bool,
    pending_conv_auto_follow: bool,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for PlaygroundApp {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl PlaygroundApp {
    fn new(window: &mut Window, cx: &mut Context<Self>, start_full_window_motion_lab: bool) -> Self {
        let os_reduced = detect_system_reduced_motion();
        let mut state = PlaygroundState::new(os_reduced);
        if start_full_window_motion_lab {
            state.tab = PlaygroundTab::Components;
        }
        apply_gpui_theme(&state.appearance, cx);

        let focus_handle = cx.focus_handle();
        let composer_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Ask anything, @ for files, / for commands")
                .auto_grow(2, 6)
        });
        let motion_lab_composer_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(motion_lab::SHELL_COMPOSER_PLACEHOLDER)
                .auto_grow(
                    motion_lab::SHELL_COMPOSER_MIN_ROWS,
                    motion_lab::SHELL_COMPOSER_MAX_ROWS,
                )
                .submit_on_enter(true)
        });
        if start_full_window_motion_lab {
            window.focus(&focus_handle, cx);
        } else {
            composer_input.update(cx, |input, cx| input.focus(window, cx));
        }

        let initial_theme_hex = state.theme_studio.hex_input.clone();
        let theme_hex_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("#F75275");
            input.set_value(initial_theme_hex, window, cx);
            input
        });

        let panel_color_hex_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("#141926"));

        let palette_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Jump to tab, switch model, or run action…")
        });
        let agent_setup_inputs = agent_setup_lab::init_agent_setup_inputs(window, cx);

        let composer_sub = cx.subscribe_in(
            &composer_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if this.state.command_palette.open {
                    return;
                }
                match event {
                    InputEvent::PressEnter { shift: false, .. } => {
                        if this.state.suggestions.is_open() {
                            return;
                        }
                        this.submit_composer(window, cx);
                    }
                    InputEvent::Change => {
                        if this.composer_syncing {
                            return;
                        }
                        this.sync_suggestions_on_edit(cx);
                        cx.notify();
                    }
                    _ => {}
                }
            },
        );

        let composer_obs = cx.observe(&composer_input, |this, _, cx| {
            if this.composer_syncing || this.state.command_palette.open {
                return;
            }
            if this.sync_suggestions_on_cursor(cx) {
                cx.notify();
            }
        });

        let motion_lab_composer_obs = cx.observe(&motion_lab_composer_input, |this, input, cx| {
            if !this.motion_lab.full_window {
                return;
            }
            let (rows, line_height_px) = {
                let state = input.read(cx);
                (
                    state.display_map().wrap_row_count(),
                    state.line_height().map(f32::from),
                )
            };
            let reduced = this.state.motion_spec().is_reduced();
            if this.motion_lab.sync_composer_measured_rows(
                rows,
                line_height_px,
                Instant::now(),
                reduced,
            ) {
                cx.notify();
            }
        });

        let motion_lab_composer_sub = cx.subscribe_in(
            &motion_lab_composer_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if !this.motion_lab.full_window || this.state.command_palette.open {
                    return;
                }
                match event {
                    InputEvent::PressEnter { shift, .. } => {
                        if !this.motion_lab.is_settings_open()
                            && !this.motion_lab.is_model_popover_open()
                            && !this.motion_lab.is_agent_setup_open()
                            && motion_lab::should_submit_shell_enter(*shift)
                        {
                            this.motion_lab_submit_composer(window, cx);
                        }
                    }
                    InputEvent::Change => {
                        if this.motion_lab_composer_syncing
                            || this.motion_lab.is_settings_open()
                            || this.motion_lab.is_model_popover_open()
                            || this.motion_lab.is_agent_setup_open()
                        {
                            return;
                        }
                        this.motion_lab_on_composer_change(cx);
                    }
                    InputEvent::Focus => {
                        this.motion_lab_on_composer_focus(true, cx);
                    }
                    InputEvent::Blur => {
                        this.motion_lab_on_composer_focus(false, cx);
                    }
                }
            },
        );

        // Intercept suggestion navigation, acceptance, dismissal, and submit guards before
        // Textarea's Input-context keybindings (Enter/Tab/Up/Down/Esc) can run.
        let weak_for_keys = cx.weak_entity();
        let suggestion_key_interceptor = cx.intercept_keystrokes(move |ev, window, cx| {
            let _ = weak_for_keys.update(cx, |this, cx| {
                if this.motion_lab.full_window {
                    return;
                }
                let Some(intent) = route_suggestion_interceptor(
                    &ev.keystroke,
                    &this.state,
                    &mut this.suggestion_key_consumed,
                ) else {
                    return;
                };
                window.prevent_default();
                cx.stop_propagation();
                match intent {
                    CapturedKeyIntent::SuggestionsDismiss => {
                        this.dismiss_suggestions(window, cx);
                    }
                    CapturedKeyIntent::SuggestionsMoveSelection(delta) => {
                        this.move_suggestion_selection(delta, cx);
                    }
                    CapturedKeyIntent::SuggestionsAcceptSelected => {
                        this.accept_selected_suggestion(window, cx);
                    }
                    CapturedKeyIntent::SuggestionsBlockSubmit => {}
                    _ => {}
                }
            });
        });

        let theme_hex_sub = cx.subscribe_in(
            &theme_hex_input,
            window,
            |this, state, event: &InputEvent, window, cx| {
                if this.state.command_palette.open {
                    return;
                }
                match event {
                    InputEvent::Change => {
                        if this.theme_hex_syncing {
                            return;
                        }
                        let raw = state.read(cx).value().to_string();
                        this.state.theme_studio.set_hex_input(&raw);
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        if this.state.theme_studio.normalize_hex_input_if_valid() {
                            this.sync_theme_hex_input(window, cx);
                        }
                        cx.notify();
                    }
                    _ => {}
                }
            },
        );

        let panel_color_hex_sub = cx.subscribe_in(
            &panel_color_hex_input,
            window,
            |this, state, event: &InputEvent, window, cx| {
                if this.state.command_palette.open {
                    return;
                }
                match event {
                    InputEvent::Change => {
                        if this.panel_color_hex_syncing {
                            return;
                        }
                        let raw = state.read(cx).value().to_string();
                        let p = this.palette();
                        this.panel_color.set_hex_input(&raw, &p);
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        let p = this.palette();
                        if this.panel_color.normalize_hex_input_if_valid(&p) {
                            this.sync_panel_color_hex_input(window, cx);
                        }
                        cx.notify();
                    }
                    _ => {}
                }
            },
        );

        let palette_sub = cx.subscribe_in(
            &palette_search_input,
            window,
            |this, state, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    if this.palette_query_syncing || !this.state.command_palette.open {
                        return;
                    }
                    let raw = state.read(cx).value().to_string();
                    if this.state.command_palette.set_query(&raw) {
                        this.palette_scroll_handle.set_offset(point(px(0.), px(0.)));
                        cx.notify();
                    }
                }
            },
        );

        let mut subscriptions = vec![
            composer_sub,
            composer_obs,
            motion_lab_composer_obs,
            motion_lab_composer_sub,
            suggestion_key_interceptor,
            theme_hex_sub,
            panel_color_hex_sub,
            palette_sub,
        ];
        subscriptions.extend(agent_setup_inputs.subscriptions);

        let mut app = Self {
            state,
            composer_input,
            composer_syncing: false,
            motion_lab_composer_input,
            motion_lab_composer_syncing: false,
            suggestion_key_consumed: false,
            suggestions_scroll_handle: ScrollHandle::new(),
            theme_hex_input,
            theme_hex_syncing: false,
            panel_color: PanelColorState::default(),
            panel_color_hex_input,
            panel_color_hex_syncing: false,
            palette_search_input,
            palette_query_syncing: false,
            palette_scroll_handle: ScrollHandle::new(),
            palette_prior_focus: PalettePriorFocus::ComposerInput,
            model_popover_prior_focus: PalettePriorFocus::Root,
            agent_setup_name_input: agent_setup_inputs.name_input,
            agent_setup_job_input: agent_setup_inputs.job_input,
            agent_setup_model_search_input: agent_setup_inputs.model_search_input,
            agent_setup_inputs_syncing: false,
            agent_setup_scroll_handle: ScrollHandle::new(),
            agent_setup_role_list_scroll: ScrollHandle::new(),
            agent_setup_model_list_scroll: ScrollHandle::new(),
            agent_chain_scroll_handle: ScrollHandle::new(),
            agent_setup_prior_focus: PalettePriorFocus::Root,
            theme_rgb_track_bounds: Rc::new(Cell::new([None; 3])),
            focus_handle,
            transcript_scroll_handle: ScrollHandle::new(),
            conversation_scroll_handle: ScrollHandle::new(),
            review_diff_scroll_handle: ScrollHandle::new(),
            model_menu_scroll_handle: ScrollHandle::new(),
            saved_conv_scroll_offset: None,
            pending_conv_scroll_restore: None,
            motion_lab: motion_lab::MotionLab::new(start_full_window_motion_lab),
            frame_pacer: Rc::new(RefCell::new(FramePacerState::default())),
            pending_scroll_bottom: false,
            pending_conv_auto_follow: false,
            _subscriptions: subscriptions,
        };
        if start_full_window_motion_lab {
            app.motion_lab_trigger_startup_reveal(false, cx);
        }
        app
    }

    fn palette(&self) -> OledPalette {
        OledPalette::from_appearance(&self.state.appearance)
    }

    pub(crate) fn workspace_panel_bg(&self, p: &OledPalette) -> Rgba {
        self.panel_color.resolve_bg(p)
    }

    fn sync_theme(&self, cx: &mut Context<Self>) {
        apply_gpui_theme(&self.state.appearance, cx);
    }

    pub(crate) fn set_refresh_policy(&mut self, policy: RefreshPolicy, cx: &mut Context<Self>) {
        if self.state.refresh_policy() != policy {
            self.state.set_refresh_policy(policy);
            self.frame_pacer.borrow_mut().reset();
            cx.notify();
        }
    }

    pub(crate) fn request_paced_animation_frame(&self, window: &Window, cx: &mut Context<Self>) {
        let policy = self.state.refresh_policy();
        let action = self
            .frame_pacer
            .borrow_mut()
            .request_frame(policy, Instant::now());
        match action {
            FrameRedrawAction::RequestDisplayFrame => {
                window.request_animation_frame();
            }
            FrameRedrawAction::ScheduleAfter { delay, generation } => {
                let pacer = self.frame_pacer.clone();
                cx.spawn(async move |weak, cx| {
                    cx.background_executor().timer(delay).await;
                    let should_notify = pacer
                        .borrow_mut()
                        .complete_scheduled(generation, Instant::now());
                    if should_notify {
                        let _ = weak.update(cx, |_, cx| {
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
            FrameRedrawAction::AlreadyScheduled => {}
        }
    }

    fn read_composer_snapshot(&self, cx: &Context<Self>) -> (String, usize, bool) {
        let input = self.composer_input.read(cx);
        let text = input.value().to_string();
        let selection = input.selected_range();
        let mut caret = input.cursor().min(text.len());
        while caret > 0 && !text.is_char_boundary(caret) {
            caret -= 1;
        }
        (text, caret, selection.is_empty())
    }

    fn sync_suggestions_on_edit(&mut self, cx: &mut Context<Self>) {
        if !matches!(
            self.state.tab,
            PlaygroundTab::Composer | PlaygroundTab::Layout
        ) {
            self.state.suggestions.clear();
            return;
        }
        let (text, caret, sel_empty) = self.read_composer_snapshot(cx);
        let prev_token = self.state.suggestions.active_token.clone();
        let opened = self.state.suggestions.sync_on_edit(&text, caret, sel_empty);
        if opened {
            self.state.model_menu_open = false;
            self.state.demo_menu_open = false;
            self.state.motion_preview_open = false;
            if prev_token != self.state.suggestions.active_token {
                self.suggestions_scroll_handle
                    .set_offset(point(px(0.), px(0.)));
            }
        }
    }

    fn sync_suggestions_on_cursor(&mut self, cx: &mut Context<Self>) -> bool {
        if !matches!(
            self.state.tab,
            PlaygroundTab::Composer | PlaygroundTab::Layout
        ) {
            return self.state.suggestions.clear();
        }
        let (text, caret, sel_empty) = self.read_composer_snapshot(cx);
        let changed = self
            .state
            .suggestions
            .sync_on_cursor_or_selection(&text, caret, sel_empty);
        if changed && self.state.suggestions.is_open() {
            self.suggestions_scroll_handle
                .set_offset(point(px(0.), px(0.)));
        }
        changed
    }

    fn dismiss_suggestions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (text, caret, _) = self.read_composer_snapshot(cx);
        if self.state.suggestions.dismiss(&text, caret) {
            self.suggestions_scroll_handle
                .set_offset(point(px(0.), px(0.)));
            self.state.last_feedback = "Dismissed composer suggestions.".into();
            if matches!(
                self.state.tab,
                PlaygroundTab::Composer | PlaygroundTab::Layout
            ) {
                self.composer_input
                    .update(cx, |input, cx| input.focus(window, cx));
            }
            cx.notify();
            true
        } else {
            false
        }
    }

    fn move_suggestion_selection(&mut self, delta: i32, cx: &mut Context<Self>) {
        if let Some((next_idx, count)) = self.state.suggestions.move_selection(delta) {
            let current_y: f32 = self.suggestions_scroll_handle.offset().y.into();
            let next_y = compute_suggestion_scroll_y(
                next_idx,
                count,
                current_y,
                SUGGESTION_MAX_LIST_H_PX,
            );
            self.suggestions_scroll_handle
                .set_offset(point(px(0.), px(next_y)));
            cx.notify();
        }
    }

    fn accept_selected_suggestion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.state.suggestions.selected_item() else {
            self.dismiss_suggestions(window, cx);
            return;
        };
        self.accept_suggestion_item(item, window, cx);
    }

    pub(crate) fn accept_suggestion_item(
        &mut self,
        item: SuggestionItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(token) = self.state.suggestions.active_token.clone() else {
            return;
        };
        let (text, _, _) = self.read_composer_snapshot(cx);
        let Some(outcome) = apply_suggestion_acceptance(&text, &token, &item) else {
            self.dismiss_suggestions(window, cx);
            return;
        };

        self.state
            .suggestions
            .mark_accepted(&outcome.new_text, outcome.new_caret);
        self.suggestions_scroll_handle
            .set_offset(point(px(0.), px(0.)));

        let new_text = outcome.new_text.clone();
        let mut new_caret = outcome.new_caret.min(new_text.len());
        while new_caret > 0 && !new_text.is_char_boundary(new_caret) {
            new_caret -= 1;
        }

        self.composer_syncing = true;
        self.composer_input.update(cx, |input, cx| {
            input.replace_all(new_text, window, cx);
            input.set_selected_range(new_caret..new_caret, cx);
            input.focus(window, cx);
        });
        self.composer_syncing = false;

        match outcome.side_effect {
            AcceptanceSideEffect::None => {
                self.state.last_feedback = outcome.feedback;
            }
            AcceptanceSideEffect::SetMode(mode) => {
                self.state.set_composer_mode(mode);
            }
            AcceptanceSideEffect::OpenModelPicker => {
                self.state.open_model_menu();
            }
        }
        cx.notify();
    }

    fn submit_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(
            self.state.tab,
            PlaygroundTab::Composer | PlaygroundTab::Layout
        ) {
            return;
        }
        if self.state.suggestions.is_open() {
            return;
        }
        let draft = self.composer_input.read(cx).value().to_string();
        let Some(run_id) = self.state.start_send(&draft) else {
            return;
        };

        self.suggestions_scroll_handle
            .set_offset(point(px(0.), px(0.)));
        self.composer_syncing = true;
        self.composer_input
            .update(cx, |input, cx| input.set_value(String::new(), window, cx));
        self.composer_syncing = false;
        self.pending_scroll_bottom = true;
        cx.notify();

        // Purely local staged simulation; stale completions are rejected by run_id.
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(420))
                .await;
            let ok = weak.update(cx, |this, cx| {
                if this.state.advance_run(run_id, 1) {
                    cx.notify();
                }
            });
            if ok.is_err() {
                return;
            }

            cx.background_executor()
                .timer(Duration::from_millis(520))
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.state.complete_run(run_id) {
                    this.pending_scroll_bottom = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn stop_active_run(&mut self, cx: &mut Context<Self>) {
        if self.state.stop_run() {
            self.pending_scroll_bottom = true;
            cx.notify();
        }
    }

    fn handle_escape_action(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.state.command_palette.open {
            self.dismiss_command_palette(window, cx);
            return true;
        }
        if self.motion_lab_handle_escape(window, cx) {
            return true;
        }
        if self.state.suggestions.is_open() {
            self.dismiss_suggestions(window, cx);
            return true;
        }
        if self.state.close_open_menus() {
            if matches!(
                self.state.tab,
                PlaygroundTab::Composer | PlaygroundTab::Layout
            ) {
                self.composer_input
                    .update(cx, |input, cx| input.focus(window, cx));
            }
            cx.notify();
            return true;
        }
        if self.state.tab == PlaygroundTab::Conversation
            && self.state.review.open
            && !self.state.motion_preview_open
        {
            self.close_changes_review(window, cx);
            return true;
        }
        let prev_len = self.state.messages.len();
        if self.state.handle_escape() {
            if self.state.messages.len() > prev_len {
                self.pending_scroll_bottom = true;
            }
            cx.notify();
            true
        } else {
            false
        }
    }

    fn clear_palette_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_query_syncing = true;
        self.palette_search_input
            .update(cx, |input, cx| input.set_value(String::new(), window, cx));
        self.palette_query_syncing = false;
        self.palette_scroll_handle.set_offset(point(px(0.), px(0.)));
    }

    pub(crate) fn capture_prior_focus(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> PalettePriorFocus {
        if self.motion_lab.full_window
            && self
                .motion_lab_composer_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        {
            PalettePriorFocus::MotionLabComposerInput
        } else if self
            .composer_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            PalettePriorFocus::ComposerInput
        } else if self
            .theme_hex_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            PalettePriorFocus::ThemeHexInput
        } else if self
            .panel_color_hex_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            PalettePriorFocus::PanelColorHexInput
        } else {
            PalettePriorFocus::Root
        }
    }

    pub(crate) fn restore_focus_for_target(
        &self,
        target: PalettePriorFocus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            PalettePriorFocus::MotionLabComposerInput if self.motion_lab.full_window => {
                self.motion_lab_composer_input
                    .update(cx, |input, cx| input.focus(window, cx));
            }
            PalettePriorFocus::ComposerInput
                if !self.motion_lab.full_window
                    && matches!(
                        self.state.tab,
                        PlaygroundTab::Composer | PlaygroundTab::Layout
                    ) =>
            {
                self.composer_input
                    .update(cx, |input, cx| input.focus(window, cx));
            }
            PalettePriorFocus::ThemeHexInput
                if !self.motion_lab.full_window && self.state.tab == PlaygroundTab::Theme =>
            {
                self.theme_hex_input
                    .update(cx, |input, cx| input.focus(window, cx));
            }
            PalettePriorFocus::PanelColorHexInput
                if !self.motion_lab.full_window
                    && self.state.tab == PlaygroundTab::Components
                    && self.panel_color.is_custom() =>
            {
                self.panel_color_hex_input
                    .update(cx, |input, cx| input.focus(window, cx));
            }
            _ => {
                window.focus(&self.focus_handle, cx);
            }
        }
    }

    pub(crate) fn open_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = std::time::Instant::now();
        let reduced = self.state.motion_spec().is_reduced();
        let prior = if self.motion_lab.full_window && self.motion_lab.is_settings_open() {
            let prior = self.motion_lab.feedback.settings_prior_focus;
            let _ = self.motion_lab.close_settings(now, reduced);
            prior
        } else if self.motion_lab.full_window && self.motion_lab.is_agent_setup_open() {
            let _ = self.motion_lab.close_agent_setup(now, reduced);
            self.motion_lab.set_shell_control_press(
                motion_lab::ShellControl::ComposerSubagent,
                false,
                now,
                reduced,
            );
            self.agent_setup_prior_focus
        } else if self.motion_lab.full_window && self.motion_lab.is_model_popover_open() {
            let _ = self.motion_lab.close_model_popover(now, reduced);
            self.motion_lab.set_shell_control_press(
                motion_lab::ShellControl::ComposerModel,
                false,
                now,
                reduced,
            );
            self.model_popover_prior_focus
        } else {
            self.capture_prior_focus(window, cx)
        };
        self.palette_prior_focus = prior;
        self.state.open_command_palette();
        if self.motion_lab.full_window {
            self.motion_lab
                .open_command_palette_transition(now, reduced);
        }
        self.clear_palette_input(window, cx);
        self.palette_search_input
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn dismiss_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.command_palette.open {
            let snapshot = if self.motion_lab.full_window {
                Some(self.capture_palette_close_snapshot())
            } else {
                None
            };
            let _ = self.state.close_command_palette();
            self.clear_palette_input(window, cx);
            if self.motion_lab.full_window {
                let reduced = self.state.motion_spec().is_reduced();
                self.motion_lab.close_command_palette_transition(
                    snapshot,
                    std::time::Instant::now(),
                    reduced,
                );
            }
            let target = self.palette_prior_focus;
            self.restore_focus_for_target(target, window, cx);
            cx.notify();
        }
    }

    pub(crate) fn toggle_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.command_palette.open {
            self.dismiss_command_palette(window, cx);
        } else {
            self.open_command_palette(window, cx);
        }
    }

    fn palette_move_selection(&mut self, delta: isize, window: &Window, cx: &mut Context<Self>) {
        let query = self.state.command_palette.query.clone();
        let results = filter_commands(&self.state, &query);
        if let Some(next_idx) = self.state.command_palette.move_selection(delta, &results) {
            let viewport_h = self.palette_list_viewport_height(window);
            let current_y: f32 = self.palette_scroll_handle.offset().y.into();
            let next_y = compute_scroll_y_for_row(next_idx, results.len(), current_y, viewport_h);
            self.palette_scroll_handle
                .set_offset(point(px(0.), px(next_y)));
            cx.notify();
        }
    }

    fn palette_execute_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.state.command_palette.query.clone();
        let results = filter_commands(&self.state, &query);
        let Some(cmd) = self.state.command_palette.selected_command(&results).cloned() else {
            return;
        };
        self.execute_palette_action(cmd.action, window, cx);
    }

    pub(crate) fn execute_palette_action(
        &mut self,
        action: PaletteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prior = self.palette_prior_focus;
        let snapshot = if self.motion_lab.full_window {
            Some(self.capture_palette_close_snapshot())
        } else {
            None
        };
        let _ = self.state.close_command_palette();
        self.clear_palette_input(window, cx);

        match action {
            PaletteAction::SwitchTab(tab) => {
                self.switch_tab(tab, window, cx);
                if matches!(tab, PlaygroundTab::Composer | PlaygroundTab::Layout) {
                    self.composer_input
                        .update(cx, |input, cx| input.focus(window, cx));
                } else {
                    window.focus(&self.focus_handle, cx);
                }
            }
            PaletteAction::SelectModel { cli_model_id } => {
                self.state.select_model_by_id(&cli_model_id);
                self.restore_focus_for_target(prior, window, cx);
            }
            PaletteAction::SetSurfaceTheme(theme) => {
                if self.state.set_surface_theme_preserving_draft(theme) {
                    self.sync_theme_hex_input(window, cx);
                    self.sync_theme(cx);
                }
                self.restore_focus_for_target(prior, window, cx);
            }
            PaletteAction::SetAnimationFeel(feel) => {
                self.state.set_animation_feel(feel);
                self.restore_focus_for_target(prior, window, cx);
            }
            PaletteAction::CycleReducedMotion => {
                self.state.cycle_reduced_motion();
                self.restore_focus_for_target(prior, window, cx);
            }
            PaletteAction::ToggleComposerMode => {
                self.state.toggle_composer_mode();
                self.restore_focus_for_target(prior, window, cx);
            }
            PaletteAction::ToggleLayoutFocus => {
                self.toggle_layout_focus(cx);
                self.restore_focus_for_target(prior, window, cx);
            }
            PaletteAction::ToggleLayoutSessions => {
                self.toggle_layout_sessions(cx);
                self.restore_focus_for_target(prior, window, cx);
            }
            PaletteAction::ToggleLayoutInspector => {
                self.toggle_layout_inspector(cx);
                self.restore_focus_for_target(prior, window, cx);
            }
            PaletteAction::ToggleActivityPlayback => {
                self.toggle_activity_playback(cx);
                self.restore_focus_for_target(prior, window, cx);
            }
            PaletteAction::ToggleActivityChecklist => {
                self.toggle_activity_checklist(cx);
                self.restore_focus_for_target(prior, window, cx);
            }
            PaletteAction::RestartActivity => {
                self.restart_activity_playback(cx);
                self.restore_focus_for_target(prior, window, cx);
            }
            PaletteAction::ScrollConversationLatest => {
                if !self.state.review.open {
                    self.scroll_conversation_to_latest(cx);
                }
                self.restore_focus_for_target(prior, window, cx);
            }
            PaletteAction::ScrollConversationEarlier => {
                if !self.state.review.open {
                    self.scroll_conversation_to_earlier(cx);
                }
                self.restore_focus_for_target(prior, window, cx);
            }
            PaletteAction::ToggleConversationCodeFold => {
                if !self.state.review.open {
                    self.toggle_conversation_code_folded(
                        crate::conversation::WEBHOOK_RETRY_CODE_ID,
                        cx,
                    );
                }
                self.restore_focus_for_target(prior, window, cx);
            }
            PaletteAction::ReplayConversation => {
                if !self.state.review.open {
                    self.replay_conversation(cx);
                }
                self.restore_focus_for_target(prior, window, cx);
            }
            PaletteAction::ToggleChangesReview => {
                if self.state.tab == PlaygroundTab::Conversation {
                    self.toggle_changes_review(window, cx);
                } else {
                    self.restore_focus_for_target(prior, window, cx);
                }
            }
            PaletteAction::ReplayMotionPreview => {
                self.state.trigger_motion_replay();
                self.restore_focus_for_target(prior, window, cx);
            }
            PaletteAction::ToggleMotionPreviewKind => {
                let next = match self.state.motion_preview_kind {
                    MotionPreviewKind::Popover => MotionPreviewKind::Drawer,
                    MotionPreviewKind::Drawer => MotionPreviewKind::Popover,
                };
                self.state.set_motion_preview_kind(next);
                self.restore_focus_for_target(prior, window, cx);
            }
            PaletteAction::ApplyThemeDraft => {
                self.apply_theme_studio(window, cx);
                self.restore_focus_for_target(prior, window, cx);
            }
            PaletteAction::RevertThemeDraft => {
                self.revert_theme_studio(window, cx);
                self.restore_focus_for_target(prior, window, cx);
            }
        }
        if self.motion_lab.full_window {
            let reduced = self.state.motion_spec().is_reduced();
            self.motion_lab.close_command_palette_transition(
                snapshot,
                std::time::Instant::now(),
                reduced,
            );
        } else {
            self.motion_lab.reset_command_palette_transition();
        }
        cx.notify();
    }

    fn reset_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.reset();
        self.pending_scroll_bottom = false;
        self.pending_conv_auto_follow = false;
        self.saved_conv_scroll_offset = None;
        self.pending_conv_scroll_restore = None;
        self.transcript_scroll_handle
            .set_offset(point(px(0.), px(0.)));
        self.conversation_scroll_handle
            .set_offset(point(px(0.), px(0.)));
        self.review_diff_scroll_handle
            .set_offset(point(px(0.), px(0.)));
        self.model_menu_scroll_handle
            .set_offset(point(px(0.), px(0.)));
        self.suggestions_scroll_handle
            .set_offset(point(px(0.), px(0.)));
        self.clear_palette_input(window, cx);
        self.palette_prior_focus = PalettePriorFocus::ComposerInput;
        self.model_popover_prior_focus = PalettePriorFocus::Root;
        self.agent_setup_prior_focus = PalettePriorFocus::Root;
        self.motion_lab.reset_shell_overlays();
        self.composer_syncing = true;
        self.composer_input
            .update(cx, |input, cx| input.set_value(String::new(), window, cx));
        self.composer_syncing = false;
        self.panel_color.reset();
        self.sync_panel_color_hex_input(window, cx);
        self.sync_theme_hex_input(window, cx);
        self.sync_theme(cx);
        cx.notify();
    }

    fn sync_theme_hex_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.state.theme_studio.hex_input.clone();
        self.theme_hex_syncing = true;
        self.theme_hex_input
            .update(cx, |input, cx| input.set_value(value, window, cx));
        self.theme_hex_syncing = false;
    }

    fn sync_panel_color_hex_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.panel_color.hex_input.clone();
        self.panel_color_hex_syncing = true;
        self.panel_color_hex_input
            .update(cx, |input, cx| input.set_value(value, window, cx));
        self.panel_color_hex_syncing = false;
    }

    pub(crate) fn select_theme_surface(&mut self, theme: SurfaceTheme, cx: &mut Context<Self>) {
        if self.state.theme_studio.select_surface(theme) {
            self.state.last_feedback = format!("Theme draft surface: {}.", theme.label());
            cx.notify();
        }
    }

    pub(crate) fn select_theme_preset(
        &mut self,
        hex: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.theme_studio.select_preset(hex) {
            self.sync_theme_hex_input(window, cx);
            self.state.last_feedback = format!(
                "Theme draft accent: {} ({}).",
                self.state.theme_studio.draft_accent_label(),
                self.state.theme_studio.draft_accent_hex()
            );
            cx.notify();
        }
    }

    pub(crate) fn begin_theme_rgb_drag(
        &mut self,
        ch: RgbChannel,
        x_px: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(track) = self.theme_rgb_track_bounds.get()[ch.index()] else {
            return;
        };
        if self.state.theme_studio.begin_rgb_drag(ch, track, x_px) {
            self.sync_theme_hex_input(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn update_theme_rgb_drag(
        &mut self,
        x_px: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.state.theme_studio.active_rgb_drag else {
            return;
        };
        let latest_track = self.theme_rgb_track_bounds.get()[drag.channel.index()];
        if self.state.theme_studio.update_rgb_drag(x_px, latest_track) {
            self.sync_theme_hex_input(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn end_theme_rgb_drag(&mut self, cx: &mut Context<Self>) {
        if self.state.theme_studio.end_rgb_drag() {
            cx.notify();
        }
    }

    pub(crate) fn step_theme_rgb_channel(
        &mut self,
        ch: RgbChannel,
        delta: i16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.theme_studio.step_rgb_channel(ch, delta) {
            self.sync_theme_hex_input(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn revert_theme_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.revert_theme_studio();
        self.sync_theme_hex_input(window, cx);
        cx.notify();
    }

    pub(crate) fn apply_theme_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.apply_theme_studio() {
            self.sync_theme_hex_input(window, cx);
            self.sync_theme(cx);
            cx.notify();
        }
    }

    pub(crate) fn copy_theme_settings(&mut self, cx: &mut Context<Self>) {
        let Some(snippet) = self.state.theme_studio.toml_snippet() else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(snippet));
        let copy_gen = self.state.theme_studio.mark_copied();
        self.state.last_feedback = "Copied theme + accent lines for [appearance].".into();
        cx.notify();

        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1800))
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.state.theme_studio.clear_copied(copy_gen) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn switch_tab(&mut self, next: PlaygroundTab, window: &mut Window, cx: &mut Context<Self>) {
        self.motion_lab.full_window = false;
        self.motion_lab.reset_shell_overlays();
        let started_gen = self.state.switch_tab(next);
        if matches!(
            next,
            PlaygroundTab::Activity
                | PlaygroundTab::Conversation
                | PlaygroundTab::Components
                | PlaygroundTab::Theme
        ) {
            window.focus(&self.focus_handle, cx);
        }
        if let Some(started) = started_gen {
            match next {
                PlaygroundTab::Activity => self.spawn_activity_ticker(started, cx),
                PlaygroundTab::Conversation => {
                    self.pending_conv_auto_follow = true;
                    self.spawn_conversation_ticker(started, cx);
                }
                _ => {}
            }
        }
        cx.notify();
    }

    fn spawn_activity_ticker(&self, play_gen: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            loop {
                let tick_plan = weak.update(cx, |this, _| {
                    if this.state.tab != PlaygroundTab::Activity
                        || this.state.activity.playback_gen != play_gen
                        || this.state.activity.playback != PlaybackState::Playing
                    {
                        return None;
                    }
                    let spec = this.state.motion_spec();
                    let discrete = spec.is_reduced();
                    let delay_ms = if this.state.appearance.animation_feel == AnimationFeel::Instant
                    {
                        INSTANT_TICK_MS
                    } else if discrete {
                        REDUCED_TICK_MS
                    } else {
                        STANDARD_TICK_MS
                    };
                    Some(delay_ms)
                });
                let Ok(Some(delay_ms)) = tick_plan else {
                    break;
                };

                cx.background_executor()
                    .timer(Duration::from_millis(delay_ms as u64))
                    .await;

                let keep_running = weak.update(cx, |this, cx| {
                    if this.state.tab != PlaygroundTab::Activity {
                        this.state.activity.on_leave_tab();
                        return false;
                    }
                    let discrete = this.state.motion_spec().is_reduced();
                    match this.state.activity.tick(play_gen, delay_ms, discrete) {
                        TickOutcome::Advanced => {
                            cx.notify();
                            true
                        }
                        TickOutcome::Completed => {
                            this.state.last_feedback =
                                "Activity simulation completed (12.0s).".into();
                            cx.notify();
                            false
                        }
                        TickOutcome::Ignored => false,
                    }
                });
                if !matches!(keep_running, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn toggle_activity_playback(&mut self, cx: &mut Context<Self>) {
        if let Some(play_gen) = self.state.toggle_activity_playback() {
            self.state.last_feedback = "Resumed local activity simulation.".into();
            self.spawn_activity_ticker(play_gen, cx);
        } else {
            self.state.last_feedback = "Paused local activity simulation.".into();
        }
        cx.notify();
    }

    pub(crate) fn restart_activity_playback(&mut self, cx: &mut Context<Self>) {
        let play_gen = self.state.restart_activity();
        self.state.last_feedback = format!(
            "Replaying activity ({} lead).",
            self.state.activity.lead_model.display_name
        );
        self.spawn_activity_ticker(play_gen, cx);
        cx.notify();
    }

    pub(crate) fn step_activity_prev(&mut self, cx: &mut Context<Self>) {
        if self.state.activity.step_prev() {
            self.state.last_feedback = format!(
                "Stepped back to event {}/{}.",
                self.state.activity.current_milestone_index() + 1,
                crate::activity::EVENT_MILESTONES_MS.len()
            );
            cx.notify();
        }
    }

    pub(crate) fn step_activity_next(&mut self, cx: &mut Context<Self>) {
        if self.state.activity.step_next() {
            self.state.last_feedback = format!(
                "Stepped forward to event {}/{}.",
                self.state.activity.current_milestone_index() + 1,
                crate::activity::EVENT_MILESTONES_MS.len()
            );
            cx.notify();
        }
    }

    pub(crate) fn toggle_activity_tool(&mut self, tool_id: &str, cx: &mut Context<Self>) {
        let opened = self.state.activity.toggle_tool_expanded(tool_id);
        self.state.last_feedback = if opened {
            format!("Expanded mock tool output ({tool_id}).")
        } else {
            format!("Collapsed mock tool output ({tool_id}).")
        };
        cx.notify();
    }

    pub(crate) fn toggle_activity_checklist(&mut self, cx: &mut Context<Self>) {
        let collapsed = self.state.activity.toggle_checklist_collapsed();
        self.state.last_feedback = if collapsed {
            "Collapsed activity checklist.".into()
        } else {
            "Expanded activity checklist.".into()
        };
        cx.notify();
    }

    pub(crate) fn toggle_layout_sessions(&mut self, cx: &mut Context<Self>) {
        self.state.layout.toggle_left();
        self.state.last_feedback = if self.state.layout.left_visible {
            "Shown Sessions pane.".into()
        } else {
            "Hidden Sessions pane.".into()
        };
        cx.notify();
    }

    pub(crate) fn toggle_layout_inspector(&mut self, cx: &mut Context<Self>) {
        self.state.layout.toggle_right();
        self.state.last_feedback = if self.state.layout.right_visible {
            "Shown Inspector pane.".into()
        } else {
            "Hidden Inspector pane.".into()
        };
        cx.notify();
    }

    pub(crate) fn set_layout_density(&mut self, density: UiDensity, cx: &mut Context<Self>) {
        if self.state.layout.set_density(density) {
            self.state.last_feedback = format!("Layout density: {}.", density.label());
            cx.notify();
        }
    }

    pub(crate) fn toggle_layout_focus(&mut self, cx: &mut Context<Self>) {
        self.state.layout.toggle_focus();
        self.state.last_feedback = if self.state.layout.focus_mode {
            "Entered layout focus mode (Esc to exit).".into()
        } else {
            "Exited layout focus mode.".into()
        };
        cx.notify();
    }

    pub(crate) fn restore_layout_defaults(&mut self, cx: &mut Context<Self>) {
        self.state.restore_layout();
        cx.notify();
    }

    pub(crate) fn step_layout_pane(
        &mut self,
        side: DividerSide,
        delta_px: f32,
        viewport_w: f32,
        cx: &mut Context<Self>,
    ) {
        if self.state.layout.step_width(side, delta_px, viewport_w) {
            let eff = self.state.layout.effective_widths(viewport_w);
            let px_val = match side {
                DividerSide::Left => eff.left_px.round() as i32,
                DividerSide::Right => eff.right_px.round() as i32,
            };
            self.state.last_feedback = format!("{} width set to {px_val}px.", side.label());
            cx.notify();
        }
    }

    pub(crate) fn select_layout_session(&mut self, id: &'static str, cx: &mut Context<Self>) {
        if self.state.layout.select_session(id) {
            let session = self.state.layout.selected_session();
            self.state.last_feedback = format!("Sample session: {}.", session.title);
            cx.notify();
        }
    }

    fn spawn_conversation_ticker(&self, stream_gen: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            loop {
                let tick_plan = weak.update(cx, |this, _| {
                    if this.state.tab != PlaygroundTab::Conversation
                        || this.state.review.open
                        || this.state.conversation.stream_gen != stream_gen
                        || !this.state.conversation.is_streaming()
                    {
                        return None;
                    }
                    let spec = this.state.motion_spec();
                    let discrete_fast = spec.is_reduced()
                        || this.state.appearance.animation_feel == AnimationFeel::Instant;
                    let delay_ms =
                        if this.state.appearance.animation_feel == AnimationFeel::Instant {
                            STREAM_CHUNK_INSTANT_MS
                        } else if spec.is_reduced() {
                            STREAM_CHUNK_REDUCED_MS
                        } else {
                            STREAM_CHUNK_STANDARD_MS
                        };
                    Some((delay_ms, discrete_fast))
                });
                let Ok(Some((delay_ms, discrete_fast))) = tick_plan else {
                    break;
                };

                cx.background_executor()
                    .timer(Duration::from_millis(delay_ms))
                    .await;

                let keep_running = weak.update(cx, |this, cx| {
                    if this.state.tab != PlaygroundTab::Conversation || this.state.review.open {
                        this.state.conversation.on_leave_tab();
                        return false;
                    }
                    let offset_y: f32 = this.conversation_scroll_handle.offset().y.into();
                    let max_y: f32 = this.conversation_scroll_handle.max_offset().y.into();
                    let follow = should_auto_follow(
                        this.state.conversation.auto_follow_enabled,
                        offset_y,
                        max_y,
                    );
                    match this.state.conversation.tick(stream_gen, discrete_fast) {
                        ConversationTickOutcome::Advanced => {
                            if follow {
                                this.pending_conv_auto_follow = true;
                            }
                            cx.notify();
                            true
                        }
                        ConversationTickOutcome::ReachedApproval => {
                            if follow {
                                this.pending_conv_auto_follow = true;
                            }
                            this.state.last_feedback =
                                "Paused before simulated cargo test webhook_retry request.".into();
                            cx.notify();
                            false
                        }
                        ConversationTickOutcome::Completed => {
                            if follow {
                                this.pending_conv_auto_follow = true;
                            }
                            this.state.last_feedback = format!(
                                "Conversation simulation finished ({}).",
                                this.state.conversation.status_label()
                            );
                            cx.notify();
                            false
                        }
                        ConversationTickOutcome::Ignored => false,
                    }
                });
                if !matches!(keep_running, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn toggle_conversation_playback(&mut self, cx: &mut Context<Self>) {
        if let Some(stream_gen) = self.state.conversation.toggle_play_pause() {
            self.state.last_feedback = "Resumed conversation Markdown stream.".into();
            self.spawn_conversation_ticker(stream_gen, cx);
        } else {
            self.state.last_feedback = "Paused conversation Markdown stream.".into();
        }
        cx.notify();
    }

    pub(crate) fn replay_conversation(&mut self, cx: &mut Context<Self>) {
        let stream_gen = self.state.replay_conversation();
        self.pending_conv_auto_follow = true;
        self.state.last_feedback = format!(
            "Replaying conversation ({} lead).",
            self.state.conversation.lead_model.display_name
        );
        self.spawn_conversation_ticker(stream_gen, cx);
        cx.notify();
    }

    pub(crate) fn approve_conversation_command(&mut self, cx: &mut Context<Self>) {
        if let Some(stream_gen) = self.state.conversation.approve_command() {
            self.state.conversation.auto_follow_enabled = true;
            self.pending_conv_auto_follow = true;
            self.state.last_feedback =
                "Approved simulated cargo test webhook_retry (local preview only).".into();
            self.spawn_conversation_ticker(stream_gen, cx);
            cx.notify();
        }
    }

    pub(crate) fn deny_conversation_command(&mut self, cx: &mut Context<Self>) {
        if let Some(stream_gen) = self.state.conversation.deny_command() {
            self.state.conversation.auto_follow_enabled = true;
            self.pending_conv_auto_follow = true;
            self.state.last_feedback =
                "Denied simulated cargo test webhook_retry (local preview only).".into();
            self.spawn_conversation_ticker(stream_gen, cx);
            cx.notify();
        }
    }

    pub(crate) fn toggle_conversation_turn_folded(&mut self, turn_id: &str, cx: &mut Context<Self>) {
        let folded = self.state.conversation.toggle_turn_folded(turn_id);
        self.state.last_feedback = if folded {
            format!("Folded conversation turn ({turn_id}).")
        } else {
            format!("Expanded conversation turn ({turn_id}).")
        };
        cx.notify();
    }

    pub(crate) fn expand_conversation_older_turns(&mut self, cx: &mut Context<Self>) {
        self.state.conversation.expand_older_turns();
        self.state.last_feedback = "Expanded earlier conversation turns.".into();
        cx.notify();
    }

    pub(crate) fn toggle_conversation_code_folded(&mut self, code_id: &str, cx: &mut Context<Self>) {
        let folded = self.state.conversation.toggle_code_folded(code_id);
        self.state.last_feedback = if folded {
            "Collapsed src/webhook/retry.rs code block.".into()
        } else {
            "Expanded src/webhook/retry.rs code block.".into()
        };
        cx.notify();
    }

    pub(crate) fn copy_conversation_code(&mut self, code_id: &str, cx: &mut Context<Self>) {
        let Some(plain) = self.state.conversation.code_plain_text(code_id) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(plain.to_string()));
        let copy_gen = self.state.conversation.mark_code_copied(code_id);
        self.state.last_feedback = "Copied src/webhook/retry.rs to clipboard.".into();
        cx.notify();

        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1800))
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.state.conversation.clear_code_copied(copy_gen) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn scroll_conversation_to_earlier(&mut self, cx: &mut Context<Self>) {
        self.state.conversation.auto_follow_enabled = false;
        self.pending_conv_auto_follow = false;
        self.animate_conversation_scroll(false, cx);
        self.state.last_feedback = "Scrolled to earlier conversation turns.".into();
        cx.notify();
    }

    pub(crate) fn scroll_conversation_to_latest(&mut self, cx: &mut Context<Self>) {
        self.state.conversation.auto_follow_enabled = true;
        self.pending_conv_auto_follow = false;
        self.animate_conversation_scroll(true, cx);
        self.state.last_feedback = "Scrolled to latest conversation message.".into();
        cx.notify();
    }

    fn animate_conversation_scroll(&mut self, to_bottom: bool, cx: &mut Context<Self>) {
        let anim_gen = self.state.conversation.next_scroll_anim_gen();
        let animate = should_animate_scroll(
            self.state.motion_spec().is_reduced(),
            self.state.appearance.animation_feel == AnimationFeel::Instant,
        );

        let start_y: f32 = self.conversation_scroll_handle.offset().y.into();
        let max_y: f32 = self.conversation_scroll_handle.max_offset().y.into();
        let target_y = if to_bottom { -max_y.max(0.0) } else { 0.0 };

        if !animate || (target_y - start_y).abs() < 2.0 {
            if to_bottom {
                self.conversation_scroll_handle.scroll_to_bottom();
            }
            self.conversation_scroll_handle
                .set_offset(point(px(0.), px(target_y)));
            return;
        }

        const SCROLL_ANIM_DURATION: Duration = Duration::from_millis(160);
        const NEXT_FRAME_FALLBACK_TIMEOUT: Duration = Duration::from_millis(50);
        let refresh_policy = self.state.refresh_policy();
        let window_handle = cx.active_window();
        cx.spawn(async move |weak, cx| {
            let start = Instant::now();
            loop {
                match (refresh_policy, window_handle) {
                    (RefreshPolicy::DisplaySync, Some(handle)) => {
                        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
                        let scheduled = handle
                            .update(cx, |_, window, _| {
                                window.on_next_frame(move |_, _| {
                                    let _ = tx.send(());
                                });
                            })
                            .is_ok();
                        if scheduled {
                            let fallback = cx
                                .background_executor()
                                .timer(NEXT_FRAME_FALLBACK_TIMEOUT);
                            tokio::select! {
                                _ = rx => {}
                                _ = fallback => {}
                            }
                        } else {
                            cx.background_executor()
                                .timer(FRAME_INTERVAL_60_FPS)
                                .await;
                        }
                    }
                    _ => {
                        cx.background_executor()
                            .timer(FRAME_INTERVAL_60_FPS)
                            .await;
                    }
                }
                let progress = (start.elapsed().as_secs_f32()
                    / SCROLL_ANIM_DURATION.as_secs_f32())
                .min(1.0);
                let is_last_step = progress >= 1.0;
                let keep_going = weak.update(cx, |this, cx| {
                    if this.state.tab != PlaygroundTab::Conversation
                        || this.state.review.open
                        || this.state.conversation.scroll_anim_gen != anim_gen
                    {
                        return false;
                    }
                    let current_max_y: f32 = this.conversation_scroll_handle.max_offset().y.into();
                    let live_target = if to_bottom {
                        -current_max_y.max(0.0)
                    } else {
                        0.0
                    };
                    let next_y = interpolate_scroll_y(start_y, live_target, progress);
                    this.conversation_scroll_handle
                        .set_offset(point(px(0.), px(next_y)));
                    cx.notify();
                    true
                });
                if is_last_step || !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn open_changes_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.tab != PlaygroundTab::Conversation || self.state.review.open {
            return;
        }
        self.saved_conv_scroll_offset = Some(self.conversation_scroll_handle.offset());
        self.pending_conv_auto_follow = false;
        self.pending_conv_scroll_restore = None;
        if self.state.open_changes_review() {
            self.scroll_review_to_active_hunk(window);
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    pub(crate) fn close_changes_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.review.open {
            return;
        }
        let resumed_gen = self.state.close_changes_review();
        if let Some(saved) = self.saved_conv_scroll_offset.take() {
            self.conversation_scroll_handle.set_offset(saved);
            self.pending_conv_scroll_restore = Some(saved);
        }
        if let Some(stream_gen) = resumed_gen {
            self.spawn_conversation_ticker(stream_gen, cx);
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn toggle_changes_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.review.open {
            self.close_changes_review(window, cx);
        } else {
            self.open_changes_review(window, cx);
        }
    }

    pub(crate) fn select_review_file(
        &mut self,
        idx: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.review.select_file(idx) {
            let file_path = self.state.review.selected_file().diff.file_path;
            self.state.last_feedback = format!("Viewing diff: {file_path}.");
            self.scroll_review_to_active_hunk(window);
            cx.notify();
        }
    }

    pub(crate) fn select_review_hunk(
        &mut self,
        hunk_idx: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.review.select_hunk(hunk_idx) {
            let (pos, total) = self.state.review.global_hunk_position();
            self.state.last_feedback = format!("Active change {pos}/{total}.");
            self.scroll_review_to_active_hunk(window);
            cx.notify();
        }
    }

    pub(crate) fn review_next_change(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.state.review.next_change() {
            let (pos, total) = self.state.review.global_hunk_position();
            let path = self.state.review.selected_file().diff.file_path;
            self.state.last_feedback = format!("Change {pos}/{total} · {path}.");
            self.scroll_review_to_active_hunk(window);
            cx.notify();
        }
    }

    pub(crate) fn review_prev_change(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.state.review.prev_change() {
            let (pos, total) = self.state.review.global_hunk_position();
            let path = self.state.review.selected_file().diff.file_path;
            self.state.last_feedback = format!("Change {pos}/{total} · {path}.");
            self.scroll_review_to_active_hunk(window);
            cx.notify();
        }
    }

    pub(crate) fn toggle_selected_review_file_reviewed(&mut self, cx: &mut Context<Self>) {
        let marked = self.state.review.toggle_selected_reviewed();
        let path = self.state.review.selected_file().diff.file_path;
        let done = self.state.review.reviewed_count();
        let total = self.state.review.total_files();
        self.state.last_feedback = if marked {
            format!("Marked {path} reviewed ({done}/{total}).")
        } else {
            format!("Unmarked {path} ({done}/{total}).")
        };
        cx.notify();
    }

    pub(crate) fn set_review_view_mode(
        &mut self,
        mode: DiffViewMode,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.review.set_view_mode(mode) {
            self.state.last_feedback = format!("Diff layout: {}.", mode.label());
            self.scroll_review_to_active_hunk(window);
            cx.notify();
        }
    }

    fn scroll_review_to_active_hunk(&self, window: &Window) {
        let viewport_w: f32 = window.viewport_size().width.into();
        let mode = self.state.review.effective_view_mode(viewport_w);
        let diff = &self.state.review.selected_file().diff;
        let target_y = compute_hunk_scroll_y(diff, mode, self.state.review.active_hunk_idx);
        self.review_diff_scroll_handle
            .set_offset(point(px(0.), px(-target_y)));
    }

    fn render_header(&self, p: &OledPalette, cx: &mut Context<Self>) -> Div {
        let rad = px(6.);
        let is_composer = self.state.tab == PlaygroundTab::Composer;
        let is_activity = self.state.tab == PlaygroundTab::Activity;
        let is_conversation = self.state.tab == PlaygroundTab::Conversation;
        let is_components = self.state.tab == PlaygroundTab::Components;
        let is_layout = self.state.tab == PlaygroundTab::Layout;
        let is_theme = self.state.tab == PlaygroundTab::Theme;
        let selected_ink = accent_label_ink(p);

        div().w_full().bg(p.bg_0).child(
            TitleBar::new()
                .h(px(36.))
                .bg(p.bg_0)
                .border_color(p.line)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .pr_1p5()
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
                                .child(
                                    div()
                                        .id("playground-brand-mark")
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when(p.is_light, |d| {
                                            d.w(px(22.))
                                                .h(px(22.))
                                                .rounded(px(5.))
                                                .bg(rgb(0x1C1C20))
                                        })
                                        .child(
                                            img("icons/mu-logo.png")
                                                .size(px(18.))
                                                .rounded(px(3.)),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_semibold()
                                        .text_color(p.ink_1)
                                        .child("Playground"),
                                )
                                .child(div().w(px(1.)).h(px(13.)).bg(p.line).mx(px(2.)))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            chrome_pill("tab-composer", p, is_composer, rad)
                                                .h(px(24.))
                                                .px(px(7.))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, window, cx| {
                                                        window.prevent_default();
                                                        this.switch_tab(
                                                            PlaygroundTab::Composer,
                                                            window,
                                                            cx,
                                                        );
                                                    }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .when(is_composer, |d| d.font_medium())
                                                        .text_color(if is_composer {
                                                            selected_ink
                                                        } else {
                                                            p.ink_2
                                                        })
                                                        .child("Composer"),
                                                ),
                                        )
                                        .child(
                                            chrome_pill("tab-activity", p, is_activity, rad)
                                                .h(px(24.))
                                                .px(px(7.))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, window, cx| {
                                                        window.prevent_default();
                                                        this.switch_tab(
                                                            PlaygroundTab::Activity,
                                                            window,
                                                            cx,
                                                        );
                                                    }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .when(is_activity, |d| d.font_medium())
                                                        .text_color(if is_activity {
                                                            selected_ink
                                                        } else {
                                                            p.ink_2
                                                        })
                                                        .child("Activity"),
                                                ),
                                        )
                                        .child(
                                            chrome_pill(
                                                "tab-conversation",
                                                p,
                                                is_conversation,
                                                rad,
                                            )
                                            .h(px(24.))
                                            .px(px(7.))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, window, cx| {
                                                    window.prevent_default();
                                                    this.switch_tab(
                                                        PlaygroundTab::Conversation,
                                                        window,
                                                        cx,
                                                    );
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .when(is_conversation, |d| d.font_medium())
                                                    .text_color(if is_conversation {
                                                        selected_ink
                                                    } else {
                                                        p.ink_2
                                                    })
                                                    .child("Conversation"),
                                            ),
                                        )
                                        .child(
                                            chrome_pill("tab-components", p, is_components, rad)
                                                .h(px(24.))
                                                .px(px(7.))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, window, cx| {
                                                        window.prevent_default();
                                                        this.switch_tab(
                                                            PlaygroundTab::Components,
                                                            window,
                                                            cx,
                                                        );
                                                    }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .when(is_components, |d| d.font_medium())
                                                        .text_color(if is_components {
                                                            selected_ink
                                                        } else {
                                                            p.ink_2
                                                        })
                                                        .child("Components"),
                                                ),
                                        )
                                        .child(
                                            chrome_pill("tab-layout", p, is_layout, rad)
                                                .h(px(24.))
                                                .px(px(7.))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, window, cx| {
                                                        window.prevent_default();
                                                        this.switch_tab(
                                                            PlaygroundTab::Layout,
                                                            window,
                                                            cx,
                                                        );
                                                    }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .when(is_layout, |d| d.font_medium())
                                                        .text_color(if is_layout {
                                                            selected_ink
                                                        } else {
                                                            p.ink_2
                                                        })
                                                        .child("Layout"),
                                                ),
                                        )
                                        .child(
                                            chrome_pill("tab-theme", p, is_theme, rad)
                                                .h(px(24.))
                                                .px(px(7.))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, window, cx| {
                                                        window.prevent_default();
                                                        this.switch_tab(
                                                            PlaygroundTab::Theme,
                                                            window,
                                                            cx,
                                                        );
                                                    }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .when(is_theme, |d| d.font_medium())
                                                        .text_color(if is_theme {
                                                            selected_ink
                                                        } else {
                                                            p.ink_2
                                                        })
                                                        .child("Theme"),
                                                ),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    chrome_pill(
                                        "header-command-palette-btn",
                                        p,
                                        self.state.command_palette.open,
                                        rad,
                                    )
                                    .h(px(24.))
                                    .px(px(6.))
                                    .gap_1()
                                    .border_1()
                                    .border_color(if self.state.command_palette.open {
                                        p.signal
                                    } else {
                                        p.line
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            this.toggle_command_palette(window, cx);
                                        }),
                                    )
                                    .child(
                                        svg()
                                            .path("icons/search.svg")
                                            .size(px(12.))
                                            .text_color(if self.state.command_palette.open {
                                                selected_ink
                                            } else {
                                                p.ink_3
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_medium()
                                            .text_color(if self.state.command_palette.open {
                                                selected_ink
                                            } else {
                                                p.ink_2
                                            })
                                            .child("Ctrl K"),
                                    ),
                                )
                                .child(
                                    chrome_pill("header-reset-btn", p, false, rad)
                                        .h(px(24.))
                                        .px(px(7.))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                window.prevent_default();
                                                this.reset_all(window, cx);
                                            }),
                                        )
                                        .child(
                                            svg()
                                                .path("icons/revert.svg")
                                                .size(px(12.5))
                                                .text_color(p.ink_3),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(p.ink_2)
                                                .child("Reset"),
                                        ),
                                ),
                        ),
                ),
        )
    }

    fn render_composer_stage(
        &self,
        p: &OledPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_composer_stage_with_density(p, None, window, cx)
    }

    pub(crate) fn render_composer_stage_with_density(
        &self,
        p: &OledPalette,
        density: Option<LayoutDensityMetrics>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let draft = self.composer_input.read(cx).value().to_string();
        let can_send = self.state.can_send(&draft);
        let running = self.state.active_run.is_some();
        let composer_focused = self
            .composer_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let selected_model = self.state.selected_model().clone();
        let is_plan = self.state.composer_mode == ComposerMode::Plan;
        let selected_ink = accent_label_ink(p);
        let rad = px(6.);

        let (
            transcript_px,
            transcript_py,
            transcript_gap,
            msg_card_px,
            msg_card_py,
            composer_outer_px,
            composer_outer_pt,
            composer_outer_pb,
            composer_input_px,
            composer_input_pt,
            composer_input_pb,
            composer_min_h,
            composer_bar_py,
        ) = if let Some(m) = density {
            (
                m.transcript_px,
                m.transcript_py,
                m.transcript_gap,
                m.msg_card_px,
                m.msg_card_py,
                m.composer_outer_px,
                m.composer_outer_pt,
                m.composer_outer_pb,
                m.composer_input_px,
                m.composer_input_pt,
                m.composer_input_pb,
                m.composer_min_h,
                m.composer_bar_py,
            )
        } else {
            (
                16.0, 14.0, 12.0, 12.0, 10.0, 16.0, 6.0, 14.0, 12.0, 8.0, 6.0, 52.0, 6.0,
            )
        };

        let mut thread_col = div()
            .w_full()
            .max_w(px(680.))
            .mx_auto()
            .px(px(transcript_px))
            .py(px(transcript_py))
            .flex()
            .flex_col()
            .gap(px(transcript_gap));

        for (idx, msg) in self.state.messages.iter().enumerate() {
            match msg.role {
                MessageRole::User => {
                    thread_col = thread_col.child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!("msg-user-{idx}"))))
                            .w_full()
                            .rounded(px(9.))
                            .bg(p.bg_1)
                            .border_1()
                            .border_color(p.line)
                            .px(px(msg_card_px))
                            .py(px(msg_card_py))
                            .flex()
                            .flex_col()
                            .gap_1()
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
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .font_semibold()
                                                    .text_color(p.ink_1)
                                                    .child(msg.author.clone()),
                                            )
                                            .child(status_badge(
                                                p,
                                                msg.mode.label(),
                                                if msg.mode == ComposerMode::Plan {
                                                    BadgeTone::Accent
                                                } else {
                                                    BadgeTone::Neutral
                                                },
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(p.ink_3)
                                            .child(msg.meta.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .line_height(px(20.))
                                    .text_color(p.ink_1)
                                    .child(msg.body.clone()),
                            ),
                    );
                }
                MessageRole::Assistant => {
                    thread_col = thread_col.child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!("msg-asst-{idx}"))))
                            .w_full()
                            .px_1()
                            .py_0p5()
                            .flex()
                            .flex_col()
                            .gap_1()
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
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .font_semibold()
                                                    .text_color(p.ink_1)
                                                    .child(msg.author.clone()),
                                            )
                                            .when(msg.status == MessageStatus::Stopped, |d| {
                                                d.child(status_badge(
                                                    p,
                                                    "Stopped",
                                                    BadgeTone::Warning,
                                                ))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(p.ink_3)
                                            .child(msg.meta.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .line_height(px(21.))
                                    .text_color(p.ink_2)
                                    .child(msg.body.clone()),
                            ),
                    );
                }
            }
        }

        if let Some(run) = &self.state.active_run {
            thread_col = thread_col.child(
                div()
                    .id("active-simulated-run")
                    .w_full()
                    .rounded(px(9.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line_strong)
                    .px_3()
                    .py_2p5()
                    .flex()
                    .flex_col()
                    .gap_1()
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
                                    .gap_2()
                                    .child(
                                        svg()
                                            .path(provider_svg_path(run.provider))
                                            .size(px(13.))
                                            .text_color(p.provider_color(run.provider)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_semibold()
                                            .text_color(p.ink_1)
                                            .child(run.model_name.clone()),
                                    )
                                    .child(status_badge(p, "Simulating", BadgeTone::Accent)),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.ink_3)
                                    .child(format!("{} mode", run.mode.label())),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(19.5))
                            .text_color(p.ink_2)
                            .child(run.streaming_preview.clone()),
                    ),
            );
        }

        let model_menu = if self.state.model_menu_open {
            Some(self.render_model_menu_popover(p, cx))
        } else {
            None
        };
        let suggestions_popover = self.render_suggestions_popover(p, cx);

        let composer_textarea: AnyElement = if should_elevate_composer_textarea(
            self.state.suggestions.is_open(),
            self.state.model_menu_open,
            self.state.demo_menu_open,
        ) {
            deferred(
                div().w_full().occlude().child(
                    Textarea::new(&self.composer_input)
                        .appearance(false)
                        .bordered(false),
                ),
            )
            .with_priority(2)
            .into_any_element()
        } else {
            Textarea::new(&self.composer_input)
                .appearance(false)
                .bordered(false)
                .into_any_element()
        };

        let composer_box = div()
            .w_full()
            .max_w(px(680.))
            .mx_auto()
            .px(px(composer_outer_px))
            .pb(px(composer_outer_pb))
            .pt(px(composer_outer_pt))
            .child(
                div()
                    .relative()
                    .w_full()
                    .child(
                        div()
                            .w_full()
                            .rounded(px(10.))
                            .bg(p.bg_1)
                            .border_1()
                            .border_color(if composer_focused {
                                p.signal
                            } else {
                                p.line_strong
                            })
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .px(px(composer_input_px))
                                    .pt(px(composer_input_pt))
                                    .pb(px(composer_input_pb))
                                    .min_h(px(composer_min_h))
                                    .child(composer_textarea),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py(px(composer_bar_py))
                                    .border_t_1()
                                    .border_color(p.line)
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .flex_wrap()
                                            .child(
                                                chrome_pill(
                                                    "model-menu-trigger",
                                                    p,
                                                    self.state.model_menu_open,
                                                    rad,
                                                )
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, window, cx| {
                                                        window.prevent_default();
                                                        cx.stop_propagation();
                                                        this.state.toggle_model_menu();
                                                        cx.notify();
                                                    }),
                                                )
                                                .child(
                                                    svg()
                                                        .path(provider_svg_path(
                                                            selected_model.provider,
                                                        ))
                                                        .size(px(13.))
                                                        .text_color(p.provider_color(
                                                            selected_model.provider,
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .font_medium()
                                                        .text_color(p.ink_1)
                                                        .child(selected_model.display_name.clone()),
                                                )
                                                .child(
                                                    svg()
                                                        .path("icons/chevron-down.svg")
                                                        .size(px(11.5))
                                                        .text_color(p.ink_3),
                                                ),
                                            )
                                            .child(
                                                chrome_pill("mode-toggle-btn", p, is_plan, rad)
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, window, cx| {
                                                            window.prevent_default();
                                                            this.state.toggle_composer_mode();
                                                            cx.notify();
                                                        }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.))
                                                            .when(is_plan, |d| d.font_medium())
                                                            .text_color(if is_plan {
                                                                selected_ink
                                                            } else {
                                                                p.ink_2
                                                            })
                                                            .child(self.state.composer_mode.label()),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .when(!running, |d| d.child(kbd_chip(p, "Ctrl+Enter")))
                                            .when(running, |d| {
                                                d.child(kbd_chip(p, "Esc")).child(
                                                    div()
                                                        .id("composer-stop-btn")
                                                        .h(px(26.))
                                                        .px(px(9.))
                                                        .rounded(px(6.))
                                                        .bg(p.diff_del_bg)
                                                        .border_1()
                                                        .border_color(p.diff_del_fg)
                                                        .flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .cursor_pointer()
                                                        .hover(|s| s.opacity(0.88))
                                                        .active(|s| s.opacity(0.75))
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, window, cx| {
                                                                window.prevent_default();
                                                                this.stop_active_run(cx);
                                                            }),
                                                        )
                                                        .child(
                                                            svg()
                                                                .path("icons/stop.svg")
                                                                .size(px(11.))
                                                                .text_color(p.diff_del_fg),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(12.))
                                                                .font_medium()
                                                                .text_color(p.diff_del_fg)
                                                                .child("Stop"),
                                                        ),
                                                )
                                            })
                                            .when(!running, |d| {
                                                d.child(
                                                    div()
                                                        .id("composer-send-btn")
                                                        .w(px(26.))
                                                        .h(px(26.))
                                                        .rounded_full()
                                                        .bg(if can_send { p.ink_1 } else { p.bg_2 })
                                                        .when(!can_send, |s| {
                                                            s.border_1()
                                                                .border_color(p.line)
                                                                .opacity(0.55)
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .when(can_send, |s| {
                                                            s.cursor_pointer()
                                                                .hover(|h| h.opacity(0.88))
                                                                .active(|a| a.opacity(0.74))
                                                                .on_mouse_down(
                                                                    MouseButton::Left,
                                                                    cx.listener(
                                                                        |this, _, window, cx| {
                                                                            window.prevent_default();
                                                                            this.submit_composer(
                                                                                window, cx,
                                                                            );
                                                                        },
                                                                    ),
                                                                )
                                                        })
                                                        .child(
                                                            svg()
                                                                .path("icons/arrow-up.svg")
                                                                .size(px(14.))
                                                                .text_color(if can_send {
                                                                    p.bg_0
                                                                } else {
                                                                    p.ink_3
                                                                }),
                                                        ),
                                                )
                                            }),
                                    ),
                            ),
                    )
                    .children(model_menu)
                    .children(suggestions_popover),
            );

        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .px_4()
                    .py_1p5()
                    .border_b_1()
                    .border_color(p.line)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(status_badge(p, "Local preview", BadgeTone::Neutral))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.ink_3)
                                    .truncate()
                                    .child(self.state.last_feedback.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(p.ink_3)
                            .child(format!("{} messages", self.state.messages.len())),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("playground-transcript-scroll")
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .flex()
                            .flex_col()
                            .overflow_y_scroll()
                            .track_scroll(&self.transcript_scroll_handle)
                            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
                            .child(div().w_full().flex_none().child(thread_col)),
                    )
                    .vertical_scrollbar(&self.transcript_scroll_handle),
            )
            .child(composer_box)
            .into_any_element()
    }

    fn render_model_menu_popover(&self, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let motion = self.state.motion_spec();
        let dur = motion.popover_duration();
        let offset = motion.reveal_offset_px();
        let hover_bg = p.hover;
        let selected_ink = accent_label_ink(p);

        let mut scroll_list = div()
            .id("model-menu-scroll-list")
            .w_full()
            .max_h(px(244.))
            .overflow_y_scroll()
            .track_scroll(&self.model_menu_scroll_handle)
            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
            .flex()
            .flex_col()
            .gap_0p5();

        for (idx, model) in self.state.models.iter().enumerate() {
            let selected = idx == self.state.selected_model_idx;
            scroll_list = scroll_list.child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "model-option-{idx}"
                    ))))
                    .w_full()
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .rounded(px(5.))
                    .bg(if selected { p.signal_soft } else { p.bg_2 })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .active(|s| s.opacity(0.8))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.state.select_model(idx);
                            if matches!(
                                this.state.tab,
                                PlaygroundTab::Composer | PlaygroundTab::Layout
                            ) {
                                this.composer_input
                                    .update(cx, |input, cx| input.focus(window, cx));
                            }
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(
                                svg()
                                    .path(provider_svg_path(model.provider))
                                    .size(px(13.))
                                    .text_color(p.provider_color(model.provider)),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .when(selected, |d| d.font_medium())
                                    .text_color(if selected { selected_ink } else { p.ink_1 })
                                    .truncate()
                                    .child(model.display_name.clone()),
                            ),
                    )
                    .when(selected, |d| {
                        d.child(
                            svg()
                                .path("icons/check.svg")
                                .size(px(12.))
                                .text_color(selected_ink),
                        )
                    }),
            );
        }

        let popover = div()
            .id("model-menu-popover")
            .absolute()
            .bottom(px(42.))
            .left(px(8.))
            .w(px(236.))
            .rounded(px(8.))
            .bg(p.bg_2)
            .border_1()
            .border_color(p.line_strong)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .p_1()
            .child(
                div()
                    .relative()
                    .w_full()
                    .child(scroll_list)
                    .vertical_scrollbar(&self.model_menu_scroll_handle),
            );

        let content: AnyElement = if dur.is_zero() {
            popover.into_any_element()
        } else {
            let ease = ease_out_ui();
            popover
                .with_animation(
                    ElementId::Name(SharedString::from(format!(
                        "model-menu-anim-{}",
                        self.state.model_menu_anim_gen
                    ))),
                    self.state.motion_spec().animation(dur).with_easing(ease),
                    move |el, delta| {
                        let e = el.opacity(delta);
                        if offset > 0.0 {
                            e.mb(px(Lerp::lerp(&(-offset), &0.0_f32, delta)))
                        } else {
                            e
                        }
                    },
                )
                .into_any_element()
        };

        deferred(content).with_priority(2).into_any_element()
    }

    fn render_components_stage(
        &self,
        p: &OledPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rad = px(6.);
        let hover_bg = p.hover;
        let selected_ink = accent_label_ink(p);

        let demo_menu = if self.state.demo_menu_open {
            let motion = self.state.motion_spec();
            let dur = motion.popover_duration();
            let offset = motion.reveal_offset_px();
            let mut pop = div()
                .id("demo-menu-popover")
                .absolute()
                .top(px(29.))
                .left(px(0.))
                .w(px(192.))
                .rounded(px(8.))
                .bg(p.bg_2)
                .border_1()
                .border_color(p.line_strong)
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .p_1()
                .flex()
                .flex_col()
                .gap_0p5();

            for (idx, opt) in DEMO_MENU_OPTIONS.iter().enumerate() {
                let selected = *opt == self.state.demo_menu_choice;
                pop = pop.child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "demo-menu-opt-{idx}"
                        ))))
                        .w_full()
                        .px_2()
                        .py_1()
                        .rounded(px(5.))
                        .bg(if selected { p.signal_soft } else { p.bg_2 })
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_bg))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.state.select_demo_menu_option(idx);
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .when(selected, |d| d.font_medium())
                                .text_color(if selected { selected_ink } else { p.ink_1 })
                                .child(*opt),
                        )
                        .when(selected, |d| {
                            d.child(
                                svg()
                                    .path("icons/check.svg")
                                    .size(px(12.))
                                    .text_color(selected_ink),
                            )
                        }),
                );
            }

            let el: AnyElement = if dur.is_zero() {
                pop.into_any_element()
            } else {
                let ease = ease_out_ui();
                pop.with_animation(
                    ElementId::Name(SharedString::from(format!(
                        "demo-menu-anim-{}",
                        self.state.demo_menu_anim_gen
                    ))),
                    self.state.motion_spec().animation(dur).with_easing(ease),
                    move |el, delta| {
                        let e = el.opacity(delta);
                        if offset > 0.0 {
                            e.mt(px(Lerp::lerp(&offset, &0.0_f32, delta)))
                        } else {
                            e
                        }
                    },
                )
                .into_any_element()
            };
            Some(deferred(el).with_priority(2).into_any_element())
        } else {
            None
        };

        let icons: [(&str, &str); 4] = [
            ("icons/sidebar.svg", "Sidebar"),
            ("icons/terminal.svg", "Terminal"),
            ("icons/files.svg", "Files"),
            ("icons/settings.svg", "Settings"),
        ];
        let pills = ["Stream", "Diff", "Plan"];

        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scrollbar()
            .child(
                div()
                    .w_full()
                    .max_w(px(680.))
                    .mx_auto()
                    .px_4()
                    .py_3p5()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(self.render_motion_lab(p, window, cx))
                    .child(
                        surface_card(p, false, px(8.))
                            .px_3()
                            .py_2()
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
                                            .gap_2()
                                            .min_w_0()
                                            .child(status_badge(
                                                p,
                                                "Shared primitives",
                                                BadgeTone::Accent,
                                            ))
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(p.ink_2)
                                                    .truncate()
                                                    .child(self.state.demo_last_action.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(11.))
                                            .text_color(p.ink_3)
                                            .child(format_click_count(
                                                self.state.demo_action_clicks,
                                            )),
                                    ),
                            ),
                    )
                    // Action buttons
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(section_heading(p, "Action variants"))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .child(
                                        action_button(
                                            "demo-btn-primary",
                                            p,
                                            ButtonVariant::Primary,
                                            "Primary",
                                            px(12.),
                                            rad,
                                        )
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                window.prevent_default();
                                                this.state.trigger_demo_action("Primary");
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        action_button(
                                            "demo-btn-secondary",
                                            p,
                                            ButtonVariant::Secondary,
                                            "Secondary",
                                            px(12.),
                                            rad,
                                        )
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                window.prevent_default();
                                                this.state.trigger_demo_action("Secondary");
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        action_button(
                                            "demo-btn-ghost",
                                            p,
                                            ButtonVariant::Ghost,
                                            "Ghost",
                                            px(12.),
                                            rad,
                                        )
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                window.prevent_default();
                                                this.state.trigger_demo_action("Ghost");
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        action_button(
                                            "demo-btn-accent",
                                            p,
                                            ButtonVariant::AccentSoft,
                                            "Accent soft",
                                            px(12.),
                                            rad,
                                        )
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                window.prevent_default();
                                                this.state.trigger_demo_action("Accent soft");
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        action_button(
                                            "demo-btn-danger",
                                            p,
                                            ButtonVariant::Danger,
                                            "Danger",
                                            px(12.),
                                            rad,
                                        )
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                window.prevent_default();
                                                this.state.trigger_demo_action("Danger");
                                                cx.notify();
                                            }),
                                        ),
                                    ),
                            ),
                    )
                    .child(div().w_full().h(px(1.)).bg(p.line))
                    // Icon buttons
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(section_heading(p, "Icon buttons"))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .children(icons.into_iter().enumerate().map(
                                        |(idx, (path, label))| {
                                            let active = self.state.demo_icon_active[idx];
                                            icon_button(
                                                ElementId::Name(SharedString::from(format!(
                                                    "demo-icon-{idx}"
                                                ))),
                                                p,
                                                30.,
                                                active,
                                                rad,
                                            )
                                            .border_1()
                                            .border_color(if active {
                                                p.line_strong
                                            } else {
                                                p.line
                                            })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, window, cx| {
                                                    window.prevent_default();
                                                    this.state.toggle_demo_icon(idx, label);
                                                    cx.notify();
                                                }),
                                            )
                                            .child(
                                                svg()
                                                    .path(path)
                                                    .size(px(14.5))
                                                    .text_color(if active {
                                                        selected_ink
                                                    } else {
                                                        p.ink_2
                                                    }),
                                            )
                                        },
                                    )),
                            ),
                    )
                    .child(div().w_full().h(px(1.)).bg(p.line))
                    // Pills & anchored menu
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(section_heading(p, "Chrome pills & anchored menu"))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .children(pills.into_iter().enumerate().map(|(idx, label)| {
                                        let active = self.state.demo_pill_active[idx];
                                        chrome_pill(
                                            ElementId::Name(SharedString::from(format!(
                                                "demo-pill-{idx}"
                                            ))),
                                            p,
                                            active,
                                            rad,
                                        )
                                        .border_1()
                                        .border_color(if active { p.signal } else { p.line })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, window, cx| {
                                                window.prevent_default();
                                                this.state.toggle_demo_pill(idx, label);
                                                cx.notify();
                                            }),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .when(active, |d| d.font_medium())
                                                .text_color(if active {
                                                    selected_ink
                                                } else {
                                                    p.ink_2
                                                })
                                                .child(label),
                                        )
                                    }))
                                    .child(
                                        div()
                                            .relative()
                                            .child(
                                                chrome_pill(
                                                    "demo-menu-trigger",
                                                    p,
                                                    self.state.demo_menu_open,
                                                    rad,
                                                )
                                                .border_1()
                                                .border_color(if self.state.demo_menu_open {
                                                    p.signal
                                                } else {
                                                    p.line_strong
                                                })
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, window, cx| {
                                                        window.prevent_default();
                                                        cx.stop_propagation();
                                                        this.state.toggle_demo_menu();
                                                        cx.notify();
                                                    }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(p.ink_1)
                                                        .child(self.state.demo_menu_choice),
                                                )
                                                .child(
                                                    svg()
                                                        .path("icons/chevron-down.svg")
                                                        .size(px(11.5))
                                                        .text_color(p.ink_3),
                                                ),
                                            )
                                            .children(demo_menu),
                                    ),
                            ),
                    )
                    .child(div().w_full().h(px(1.)).bg(p.line))
                    // Status badges
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(section_heading(p, "Status tones"))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .child(status_badge(p, "Neutral", BadgeTone::Neutral))
                                    .child(status_badge(p, "Accent", BadgeTone::Accent))
                                    .child(status_badge(p, "Success", BadgeTone::Success))
                                    .child(status_badge(p, "Warning", BadgeTone::Warning))
                                    .child(status_badge(p, "Danger", BadgeTone::Danger)),
                            ),
                    )
                    .child(div().w_full().h(px(1.)).bg(p.line))
                    // Keyboard hints
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .pb_3()
                            .child(section_heading(p, "Keyboard hints"))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_3()
                                    .child(empty_state_hint("hint-submit", p, "Ctrl+Enter", "Send prompt"))
                                    .child(empty_state_hint("hint-newline", p, "Shift+Enter", "Insert newline"))
                                    .child(empty_state_hint("hint-close", p, "Esc", "Close menu / Stop")),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_motion_preview_overlay(
        &self,
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.state.motion_preview_open {
            return None;
        }
        let motion = self.state.motion_spec();
        let summary = self.state.motion_timing_summary();
        let rad = px(6.);

        match self.state.motion_preview_kind {
            MotionPreviewKind::Popover => {
                let dur = motion.popover_duration();
                let offset = motion.reveal_offset_px();
                let pop = div()
                    .id("motion-preview-popover")
                    .absolute()
                    .top(px(42.))
                    .right(px(14.))
                    .w(px(264.))
                    .rounded(px(9.))
                    .bg(p.bg_2)
                    .border_1()
                    .border_color(p.line_strong)
                    .p_3()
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
                                    .text_size(px(12.5))
                                    .font_semibold()
                                    .text_color(p.ink_1)
                                    .child("Popover transition"),
                            )
                            .child(status_badge(p, "MotionSpec", BadgeTone::Accent)),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(p.ink_2)
                            .child(summary),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .pt_1()
                            .child(kbd_chip(p, "Esc"))
                            .child(
                                action_button(
                                    "close-motion-preview",
                                    p,
                                    ButtonVariant::Secondary,
                                    "Close",
                                    px(11.5),
                                    rad,
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.prevent_default();
                                        this.state.close_motion_preview();
                                        cx.notify();
                                    }),
                                ),
                            ),
                    );

                if dur.is_zero() {
                    Some(pop.into_any_element())
                } else {
                    let ease = ease_out_ui();
                    Some(
                        pop.with_animation(
                            ElementId::Name(SharedString::from(format!(
                                "motion-pop-replay-{}",
                                self.state.motion_replay_gen
                            ))),
                            self.state.motion_spec().animation(dur).with_easing(ease),
                            move |el, delta| {
                                let e = el.opacity(delta);
                                if offset > 0.0 {
                                    e.mt(px(Lerp::lerp(&offset, &0.0_f32, delta)))
                                } else {
                                    e
                                }
                            },
                        )
                        .into_any_element(),
                    )
                }
            }
            MotionPreviewKind::Drawer => {
                let dur = motion.drawer_duration();
                let drawer = div()
                    .id("motion-preview-drawer")
                    .absolute()
                    .top_0()
                    .right_0()
                    .bottom_0()
                    .w(px(252.))
                    .bg(p.bg_2)
                    .border_l_1()
                    .border_color(p.line_strong)
                    .p_3()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_semibold()
                                            .text_color(p.ink_1)
                                            .child("Drawer transition"),
                                    )
                                    .child(status_badge(p, "MotionSpec", BadgeTone::Accent)),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .line_height(px(18.))
                                    .text_color(p.ink_2)
                                    .child(summary),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .line_height(px(17.5))
                                    .text_color(p.ink_3)
                                    .child("Uses ease_drawer() when standard motion is active and snaps to 0ms under Instant or OS reduced motion."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .pt_2()
                            .border_t_1()
                            .border_color(p.line)
                            .child(kbd_chip(p, "Esc"))
                            .child(
                                action_button(
                                    "close-motion-drawer",
                                    p,
                                    ButtonVariant::Secondary,
                                    "Close",
                                    px(11.5),
                                    rad,
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.prevent_default();
                                        this.state.close_motion_preview();
                                        cx.notify();
                                    }),
                                ),
                            ),
                    );

                if dur.is_zero() {
                    Some(drawer.into_any_element())
                } else {
                    let ease = ease_drawer();
                    Some(
                        drawer
                            .with_animation(
                                ElementId::Name(SharedString::from(format!(
                                    "motion-drawer-replay-{}",
                                    self.state.motion_replay_gen
                                ))),
                                self.state.motion_spec().animation(dur).with_easing(ease),
                                move |el, delta| {
                                    el.opacity(0.4 + 0.6 * delta)
                                        .mr(px(Lerp::lerp(&(-36.0_f32), &0.0_f32, delta)))
                                },
                            )
                            .into_any_element(),
                    )
                }
            }
        }
    }

    fn render_appearance_rail(&self, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let rad = px(6.);
        let hover_bg = p.hover;
        let selected_ink = accent_label_ink(p);
        let feels = [
            (AnimationFeel::Instant, "Instant"),
            (AnimationFeel::Fluid, "Fluid"),
        ];

        let reduced_mode_label = match self.state.reduced_motion_override {
            None => format!(
                "Honor OS ({})",
                if self.state.os_reduced_motion {
                    "On"
                } else {
                    "Off"
                }
            ),
            Some(true) => "Preview: Reduced".into(),
            Some(false) => "Preview: Standard".into(),
        };

        div()
            .w(px(248.))
            .flex_shrink_0()
            .h_full()
            .bg(p.bg_1)
            .border_l_1()
            .border_color(p.line)
            .overflow_y_scrollbar()
            .child(
                div()
                    .w_full()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    // Surface themes
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(section_heading(p, "Surface theme"))
                            .child(
                                div()
                                    .grid()
                                    .grid_cols(2)
                                    .gap_1()
                                    .children(SurfaceTheme::all().into_iter().map(|theme| {
                                        let active = self.state.appearance.theme == theme;
                                        let swatch_hex = match theme {
                                            SurfaceTheme::AmoledPureBlack => 0x000000,
                                            SurfaceTheme::ObsidianCharcoal => 0x111115,
                                            SurfaceTheme::MidnightSlate => 0x0f1726,
                                            SurfaceTheme::PaperLight => 0xf8f7f4,
                                        };
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "theme-{}",
                                                theme.label()
                                            ))))
                                            .px_2()
                                            .py_1p5()
                                            .rounded(rad)
                                            .bg(if active { p.bg_2 } else { p.bg_0 })
                                            .border_1()
                                            .border_color(if active { p.signal } else { p.line })
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(hover_bg))
                                            .active(|s| s.opacity(0.78))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, window, cx| {
                                                    window.prevent_default();
                                                    this.state.set_theme(theme);
                                                    this.sync_theme_hex_input(window, cx);
                                                    this.sync_theme(cx);
                                                    cx.notify();
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .w(px(12.))
                                                    .h(px(12.))
                                                    .rounded_full()
                                                    .bg(rgb(swatch_hex))
                                                    .border_1()
                                                    .border_color(p.line_strong),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .when(active, |d| d.font_medium())
                                                    .text_color(if active {
                                                        p.ink_1
                                                    } else {
                                                        p.ink_2
                                                    })
                                                    .child(theme.label()),
                                            )
                                    })),
                            ),
                    )
                    .child(div().w_full().h(px(1.)).bg(p.line))
                    // Accent swatches
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(section_heading(p, "Accent"))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .when(self.state.accent_label() == "Custom", |d| {
                                                d.child(
                                                    div()
                                                        .w(px(8.))
                                                        .h(px(8.))
                                                        .rounded_full()
                                                        .bg(p.signal)
                                                        .border_1()
                                                        .border_color(p.line_strong),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(p.ink_3)
                                                    .child(if self.state.accent_label() == "Custom" {
                                                        format!(
                                                            "Custom · {}",
                                                            self.state.appearance.accent_hex
                                                        )
                                                    } else {
                                                        self.state.accent_label().to_string()
                                                    }),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1p5()
                                    .children(ACCENT_PRESETS.into_iter().map(|(name, hex)| {
                                        let selected = self
                                            .state
                                            .appearance
                                            .accent_hex
                                            .eq_ignore_ascii_case(hex);
                                        let mut raw = parse_hex_rgb(hex).unwrap_or(0xf75275);
                                        if p.is_light && raw == 0xf3f2ee {
                                            raw = 0x18181b;
                                        }
                                        let check_color = contrast_ink_for_rgb(raw);
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "accent-{name}"
                                            ))))
                                            .w(px(26.))
                                            .h(px(26.))
                                            .rounded_full()
                                            .p(px(2.))
                                            .border_1()
                                            .border_color(if selected {
                                                p.ink_1
                                            } else {
                                                p.line
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.opacity(0.9))
                                            .active(|s| s.opacity(0.75))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, window, cx| {
                                                    window.prevent_default();
                                                    this.state.set_accent(hex);
                                                    this.sync_theme_hex_input(window, cx);
                                                    this.sync_theme(cx);
                                                    cx.notify();
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .h_full()
                                                    .rounded_full()
                                                    .bg(rgb(raw))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .when(selected, |d| {
                                                        d.child(
                                                            svg()
                                                                .path("icons/check.svg")
                                                                .size(px(11.))
                                                                .text_color(check_color),
                                                        )
                                                    }),
                                            )
                                    })),
                            ),
                    )
                    .when(self.state.tab == PlaygroundTab::Components, |d| {
                        d.child(div().w_full().h(px(1.)).bg(p.line))
                            .child(self.render_panel_color_section(p, cx))
                    })
                    .child(div().w_full().h(px(1.)).bg(p.line))
                    // Motion feel & reduced motion
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(section_heading(p, "Motion"))
                            .child(
                                div()
                                    .grid()
                                    .grid_cols(3)
                                    .gap_1()
                                    .children(feels.into_iter().map(|(feel, short)| {
                                        let active = self.state.appearance.animation_feel == feel;
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "feel-{short}"
                                            ))))
                                            .py_1()
                                            .rounded(rad)
                                            .bg(if active { p.signal_soft } else { p.bg_0 })
                                            .border_1()
                                            .border_color(if active { p.signal } else { p.line })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(hover_bg))
                                            .active(|s| s.opacity(0.78))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, window, cx| {
                                                    window.prevent_default();
                                                    this.state.set_animation_feel(feel);
                                                    cx.notify();
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .when(active, |d| d.font_medium())
                                                    .text_color(if active {
                                                        selected_ink
                                                    } else {
                                                        p.ink_2
                                                    })
                                                    .child(short),
                                            )
                                    })),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(p.ink_2)
                                            .child("Reduced motion"),
                                    )
                                    .child(
                                        chrome_pill(
                                            "reduced-motion-cycle",
                                            p,
                                            self.state.effective_reduced_motion(),
                                            rad,
                                        )
                                        .h(px(24.))
                                        .px(px(7.))
                                        .border_1()
                                        .border_color(if self.state.effective_reduced_motion() {
                                            p.signal
                                        } else {
                                            p.line
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                window.prevent_default();
                                                this.state.cycle_reduced_motion();
                                                cx.notify();
                                            }),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(
                                                    if self.state.effective_reduced_motion() {
                                                        selected_ink
                                                    } else {
                                                        p.ink_2
                                                    },
                                                )
                                                .child(reduced_mode_label),
                                        ),
                                    ),
                            ),
                    )
                    .child(div().w_full().h(px(1.)).bg(p.line))
                    // Motion replay
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(section_heading(p, "Transition preview"))
                            .child(
                                div()
                                    .grid()
                                    .grid_cols(2)
                                    .gap_1()
                                    .children([
                                        MotionPreviewKind::Popover,
                                        MotionPreviewKind::Drawer,
                                    ].into_iter().map(|kind| {
                                        let active = self.state.motion_preview_kind == kind;
                                        div()
                                            .id(ElementId::Name(SharedString::from(format!(
                                                "motion-kind-{}",
                                                kind.label()
                                            ))))
                                            .py_1()
                                            .rounded(rad)
                                            .bg(if active { p.bg_2 } else { p.bg_0 })
                                            .border_1()
                                            .border_color(if active { p.signal } else { p.line })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(hover_bg))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, window, cx| {
                                                    window.prevent_default();
                                                    this.state.set_motion_preview_kind(kind);
                                                    cx.notify();
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .when(active, |d| d.font_medium())
                                                    .text_color(if active {
                                                        p.ink_1
                                                    } else {
                                                        p.ink_2
                                                    })
                                                    .child(kind.label()),
                                            )
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.ink_3)
                                    .child(self.state.motion_timing_summary()),
                            )
                            .child(
                                action_button(
                                    "motion-replay-btn",
                                    p,
                                    ButtonVariant::Secondary,
                                    "Replay transition",
                                    px(12.),
                                    rad,
                                )
                                .w_full()
                                .py(px(5.))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.prevent_default();
                                        this.state.trigger_motion_replay();
                                        cx.notify();
                                    }),
                                ),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_panel_color_section(&self, p: &OledPalette, cx: &mut Context<Self>) -> Div {
        let rad = px(6.);
        let hover_bg = p.hover;
        let selected_ink = accent_label_ink(p);
        let is_custom = self.panel_color.is_custom();
        let effective_bg = self.workspace_panel_bg(p);
        let feedback = is_custom.then(|| self.panel_color.evaluate_feedback(p));
        let has_error = feedback
            .as_ref()
            .is_some_and(PanelColorFeedback::has_error);

        div()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(section_heading(p, "Panel color"))
                    .when(!is_custom, |d| {
                        d.child(
                            div()
                                .text_size(px(11.))
                                .text_color(p.ink_3)
                                .child("Theme"),
                        )
                    })
                    .when(is_custom, |d| {
                        d.child(
                            div()
                                .id("panel-color-reset")
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .bg(p.bg_0)
                                .border_1()
                                .border_color(p.line)
                                .text_size(px(10.5))
                                .text_color(p.ink_2)
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_bg))
                                .active(|s| s.opacity(0.78))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.prevent_default();
                                        this.panel_color.reset();
                                        this.sync_panel_color_hex_input(window, cx);
                                        cx.notify();
                                    }),
                                )
                                .child("Reset"),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("panel-color-match")
                            .flex_1()
                            .py_1()
                            .px(px(6.))
                            .rounded(rad)
                            .bg(if !is_custom { p.signal_soft } else { p.bg_0 })
                            .border_1()
                            .border_color(if !is_custom { p.signal } else { p.line })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .active(|s| s.opacity(0.78))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    this.panel_color.select_match_background();
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .when(!is_custom, |d| d.font_medium())
                                    .text_color(if !is_custom { selected_ink } else { p.ink_2 })
                                    .child("Match background"),
                            ),
                    )
                    .child(
                        div()
                            .id("panel-color-custom")
                            .py_1()
                            .px_2()
                            .rounded(rad)
                            .bg(if is_custom { p.signal_soft } else { p.bg_0 })
                            .border_1()
                            .border_color(if is_custom { p.signal } else { p.line })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .active(|s| s.opacity(0.78))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.prevent_default();
                                    let palette = this.palette();
                                    this.panel_color.select_custom(&palette);
                                    this.sync_panel_color_hex_input(window, cx);
                                    this.panel_color_hex_input
                                        .update(cx, |input, cx| input.focus(window, cx));
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .when(is_custom, |d| d.font_medium())
                                    .text_color(if is_custom { selected_ink } else { p.ink_2 })
                                    .child("Custom"),
                            ),
                    ),
            )
            .when(!is_custom, |d| {
                d.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(p.ink_3)
                        .child("Follows theme for sidebar & inspector."),
                )
            })
            .when(is_custom, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .id("panel-color-swatch")
                                .w(px(24.))
                                .h(px(24.))
                                .flex_shrink_0()
                                .rounded(rad)
                                .bg(effective_bg)
                                .border_1()
                                .border_color(p.line_strong),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .rounded(rad)
                                .border_1()
                                .border_color(if has_error {
                                    p.diff_del_fg
                                } else {
                                    p.line_strong
                                })
                                .bg(p.bg_0)
                                .child(Input::new(&self.panel_color_hex_input)),
                        ),
                )
                .when_some(feedback, |d, fb| match fb {
                    PanelColorFeedback::Valid { .. } => d.child(
                        div()
                            .id("panel-color-status")
                            .text_size(px(10.5))
                            .text_color(p.ink_3)
                            .child(fb.message()),
                    ),
                    PanelColorFeedback::InvalidHex(_) => d.child(
                        div()
                            .id("panel-color-error")
                            .px_2()
                            .py_1()
                            .rounded(px(5.))
                            .bg(p.diff_del_bg)
                            .text_size(px(10.5))
                            .line_height(px(14.5))
                            .text_color(p.diff_del_fg)
                            .child(fb.message()),
                    ),
                    PanelColorFeedback::LowContrast { .. } => d.child(
                        div()
                            .id("panel-color-contrast-warn")
                            .px_2()
                            .py_1()
                            .rounded(px(5.))
                            .bg(p.warn_bg)
                            .text_size(px(10.5))
                            .line_height(px(14.5))
                            .text_color(p.warn_fg)
                            .child(fb.message()),
                    ),
                })
            })
    }
}

/// Returns true when the composer textarea should be elevated above the priority-1
/// outside-click backdrop so a click inside the textarea places the caret on the first click
/// (letting `sync_suggestions_on_cursor` decide whether the popover stays open or closes),
/// while clicks anywhere else still hit the backdrop and dismiss without click-through.
fn should_elevate_composer_textarea(
    suggestions_open: bool,
    model_menu_open: bool,
    demo_menu_open: bool,
) -> bool {
    suggestions_open && !model_menu_open && !demo_menu_open
}

impl Render for PlaygroundApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.motion_lab.full_window && self.motion_lab.pending_shell_scroll_bottom {
            self.motion_lab.pending_shell_scroll_bottom = false;
            let h = self.motion_lab.shell_scroll_handle.clone();
            h.scroll_to_bottom();
            let weak = cx.weak_entity();
            window.defer(cx, move |_, cx| {
                h.scroll_to_bottom();
                let max_y = h.max_offset().y;
                if max_y > px(0.) {
                    h.set_offset(point(px(0.), -max_y));
                }
                let _ = weak.update(cx, |_, cx| cx.notify());
            });
        }

        if self.pending_scroll_bottom
            && matches!(self.state.tab, PlaygroundTab::Composer | PlaygroundTab::Layout)
        {
            self.pending_scroll_bottom = false;
            self.transcript_scroll_handle.scroll_to_bottom();
            let h = self.transcript_scroll_handle.clone();
            let weak = cx.weak_entity();
            window.defer(cx, move |_, cx| {
                h.scroll_to_bottom();
                let max_y = h.max_offset().y;
                if max_y > px(0.) {
                    h.set_offset(point(px(0.), -max_y));
                }
                let _ = weak.update(cx, |_, cx| cx.notify());
            });
        }

        if self.pending_conv_auto_follow
            && self.state.tab == PlaygroundTab::Conversation
            && !self.state.review.open
        {
            self.pending_conv_auto_follow = false;
            let h = self.conversation_scroll_handle.clone();
            let weak = cx.weak_entity();
            window.defer(cx, move |_, cx| {
                h.scroll_to_bottom();
                let max_y = h.max_offset().y;
                if max_y > px(0.) {
                    h.set_offset(point(px(0.), -max_y));
                }
                let _ = weak.update(cx, |_, cx| cx.notify());
            });
        }

        if let Some(saved_offset) = self.pending_conv_scroll_restore.take() {
            if self.state.tab == PlaygroundTab::Conversation && !self.state.review.open {
                let h = self.conversation_scroll_handle.clone();
                h.set_offset(saved_offset);
                let weak = cx.weak_entity();
                window.defer(cx, move |_, cx| {
                    h.set_offset(saved_offset);
                    let _ = weak.update(cx, |_, cx| cx.notify());
                });
            }
        }

        let p = self.palette();
        let command_palette_overlay = self.render_command_palette_overlay(&p, window, cx);
        let full_window_lab = self.motion_lab.full_window;
        let stage = if full_window_lab {
            None
        } else {
            Some(match self.state.tab {
                PlaygroundTab::Composer => self.render_composer_stage(&p, window, cx),
                PlaygroundTab::Activity => self.render_activity_stage(&p, cx),
                PlaygroundTab::Conversation => self.render_conversation_stage(&p, window, cx),
                PlaygroundTab::Components => self.render_components_stage(&p, window, cx),
                PlaygroundTab::Layout => self.render_layout_stage(&p, window, cx),
                PlaygroundTab::Theme => self.render_theme_stage(&p, window, cx),
            })
        };
        let motion_overlay = if full_window_lab {
            None
        } else {
            self.render_motion_preview_overlay(&p, cx)
        };
        let menu_dismiss_backdrop = if !full_window_lab
            && (self.state.model_menu_open
                || self.state.demo_menu_open
                || self.state.suggestions.is_open())
        {
            Some(
                deferred(
                    div()
                        .id("menu-dismiss-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                let closed_suggestions = this.dismiss_suggestions(window, cx);
                                if this.state.close_open_menus() && !closed_suggestions {
                                    if matches!(
                                        this.state.tab,
                                        PlaygroundTab::Composer | PlaygroundTab::Layout
                                    ) {
                                        this.composer_input
                                            .update(cx, |input, cx| input.focus(window, cx));
                                    }
                                    cx.notify();
                                }
                            }),
                        ),
                )
                .with_priority(1)
                .into_any_element(),
            )
        } else {
            None
        };

        div()
            .id("playground-root")
            .relative()
            .track_focus(&self.focus_handle)
            .key_context("Playground")
            .size_full()
            .bg(p.bg_0)
            .text_color(p.ink_1)
            .flex()
            .flex_col()
            .overflow_hidden()
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.motion_lab.full_window {
                    if let Some(feedback_intent) =
                        motion_lab::feedback::route_settings_dialog_keystroke(
                            &ev.keystroke,
                            this.state.command_palette.open,
                            this.motion_lab.is_settings_open(),
                        )
                    {
                        this.handle_feedback_key_intent(feedback_intent, window, cx);
                        return;
                    }
                    if let Some(agent_intent) = agent_setup_lab::route_agent_setup_keystroke(
                        &ev.keystroke,
                        this.state.command_palette.open,
                        this.motion_lab.is_agent_setup_open(),
                        this.motion_lab.agent_setup.nested,
                    ) {
                        this.handle_agent_setup_key_intent(agent_intent, window, cx);
                        return;
                    }
                    if let Some(shell_intent) =
                        motion_lab_popovers::route_full_window_keystroke_with_popovers(
                            &ev.keystroke,
                            this.state.command_palette.open,
                            this.motion_lab.is_model_popover_open(),
                        )
                    {
                        match shell_intent {
                            motion_lab::ShellKeyIntent::ToggleCommandPalette => {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.toggle_command_palette(window, cx);
                            }
                            motion_lab::ShellKeyIntent::ToggleSidebar => {
                                window.prevent_default();
                                cx.stop_propagation();
                                let vw: f32 = window.viewport_size().width.into();
                                if vw < motion_lab::NARROW_BREAKPOINT_PX
                                    && !this.motion_lab.sidebar_open
                                    && this.motion_lab.is_model_popover_open()
                                {
                                    this.motion_lab_dismiss_model_popover(window, cx);
                                }
                                this.motion_lab_toggle_sidebar(cx);
                            }
                            motion_lab::ShellKeyIntent::ModelPopoverMoveSelection(delta) => {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.motion_lab_move_model_popover_selection(delta, cx);
                            }
                            motion_lab::ShellKeyIntent::ModelPopoverConfirm => {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.motion_lab_confirm_model_popover(window, cx);
                            }
                            motion_lab::ShellKeyIntent::ModelPopoverDismiss => {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.motion_lab_dismiss_model_popover(window, cx);
                            }
                            motion_lab::ShellKeyIntent::HandleEscape => {
                                if this.handle_escape_action(window, cx) {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                }
                            }
                            motion_lab::ShellKeyIntent::Passthrough => {}
                        }
                        return;
                    }
                }
                let Some(intent) = route_capture_after_interceptor(
                    ev,
                    &this.state,
                    &mut this.suggestion_key_consumed,
                ) else {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                };
                match intent {
                    CapturedKeyIntent::ToggleCommandPalette => {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.toggle_command_palette(window, cx);
                    }
                    CapturedKeyIntent::PaletteDismiss => {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.dismiss_command_palette(window, cx);
                    }
                    CapturedKeyIntent::PaletteMoveSelection(delta) => {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.palette_move_selection(delta, window, cx);
                    }
                    CapturedKeyIntent::PaletteExecuteSelected => {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.palette_execute_selected(window, cx);
                    }
                    CapturedKeyIntent::PalettePassthrough | CapturedKeyIntent::Ignore => {}
                    CapturedKeyIntent::SuggestionsDismiss
                    | CapturedKeyIntent::SuggestionsMoveSelection(_)
                    | CapturedKeyIntent::SuggestionsAcceptSelected
                    | CapturedKeyIntent::SuggestionsBlockSubmit => {
                        // Already executed in intercept_keystrokes before Input keybindings.
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                    CapturedKeyIntent::HandleEscape => {
                        if this.handle_escape_action(window, cx) {
                            cx.stop_propagation();
                        }
                    }
                    CapturedKeyIntent::SubmitComposer => {
                        cx.stop_propagation();
                        this.submit_composer(window, cx);
                    }
                    CapturedKeyIntent::ToggleLayoutSessions => {
                        cx.stop_propagation();
                        this.toggle_layout_sessions(cx);
                    }
                    CapturedKeyIntent::ToggleLayoutInspector => {
                        cx.stop_propagation();
                        this.toggle_layout_inspector(cx);
                    }
                    CapturedKeyIntent::ToggleActivityPlayback => {
                        cx.stop_propagation();
                        this.toggle_activity_playback(cx);
                    }
                    CapturedKeyIntent::StepActivityPrev => {
                        cx.stop_propagation();
                        this.step_activity_prev(cx);
                    }
                    CapturedKeyIntent::StepActivityNext => {
                        cx.stop_propagation();
                        this.step_activity_next(cx);
                    }
                    CapturedKeyIntent::ToggleChangesReview => {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.toggle_changes_review(window, cx);
                    }
                    CapturedKeyIntent::ReviewNextChange => {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.review_next_change(window, cx);
                    }
                    CapturedKeyIntent::ReviewPrevChange => {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.review_prev_change(window, cx);
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &CloseOrStop, window, cx| {
                this.handle_escape_action(window, cx);
            }))
            .when(full_window_lab, |d| {
                d.child(self.render_full_window_motion_lab(&p, window, cx))
            })
            .when(!full_window_lab, |d| {
                d.child(self.render_header(&p, cx)).child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .flex()
                                .flex_col()
                                .children(stage)
                                .children(motion_overlay),
                        )
                        .when(
                            !matches!(self.state.tab, PlaygroundTab::Layout | PlaygroundTab::Theme)
                                && !(self.state.tab == PlaygroundTab::Conversation
                                    && self.state.review.open),
                            |d| d.child(self.render_appearance_rail(&p, cx)),
                        ),
                )
            })
            .children(menu_dismiss_backdrop)
            .children(command_palette_overlay)
    }
}

fn section_heading(p: &OledPalette, title: &'static str) -> Div {
    div()
        .text_size(px(12.))
        .font_semibold()
        .text_color(p.ink_1)
        .child(title)
}

fn format_click_count(count: u32) -> String {
    if count == 1 {
        "1 click".into()
    } else {
        format!("{count} clicks")
    }
}

fn srgb_to_linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(c: Rgba) -> f32 {
    0.2126 * srgb_to_linear(c.r) + 0.7152 * srgb_to_linear(c.g) + 0.0722 * srgb_to_linear(c.b)
}

pub(crate) fn blend_over(fg: Rgba, bg: Rgba) -> Rgba {
    let a = fg.a.clamp(0.0, 1.0);
    Rgba {
        r: fg.r * a + bg.r * (1.0 - a),
        g: fg.g * a + bg.g * (1.0 - a),
        b: fg.b * a + bg.b * (1.0 - a),
        a: 1.0,
    }
}

pub(crate) fn wcag_contrast(fg: Rgba, bg: Rgba) -> f32 {
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

/// Returns a legible foreground ink (>= 4.5:1) for selected labels on accent-tinted
/// or neutral surfaces, preserving the true accent swatch, border, and soft tint.
pub(crate) fn accent_label_ink(p: &OledPalette) -> Rgba {
    let tinted_bg_0 = blend_over(p.signal_soft, p.bg_0);
    let tinted_bg_2 = blend_over(p.signal_soft, p.bg_2);
    if !p.is_light
        && wcag_contrast(p.signal, tinted_bg_0) >= 4.5
        && wcag_contrast(p.signal, tinted_bg_2) >= 4.5
        && wcag_contrast(p.signal, p.bg_2) >= 4.5
    {
        p.signal
    } else if p.is_light
        && wcag_contrast(p.signal, tinted_bg_0) >= 4.5
        && wcag_contrast(p.signal, tinted_bg_2) >= 4.5
    {
        p.signal
    } else {
        p.ink_1
    }
}

fn contrast_ink_for_rgb(raw: u32) -> Rgba {
    let r = ((raw >> 16) & 0xff) as f32;
    let g = ((raw >> 8) & 0xff) as f32;
    let b = (raw & 0xff) as f32;
    let luma = 0.299 * r + 0.587 * g + 0.114 * b;
    if luma > 165.0 {
        rgb(0x161618)
    } else {
        rgb(0xffffff)
    }
}

#[cfg(test)]
mod ui_helper_tests {
    use super::*;
    use crate::config::AppearanceSettings;

    #[test]
    fn accent_label_ink_meets_aa_contrast_for_all_themes_and_accents() {
        for theme in SurfaceTheme::all() {
            for (name, hex) in ACCENT_PRESETS {
                let app = AppearanceSettings {
                    theme,
                    accent_hex: hex.into(),
                    ..AppearanceSettings::default()
                };
                let p = OledPalette::from_appearance(&app);
                let ink = accent_label_ink(&p);
                let tinted_0 = blend_over(p.signal_soft, p.bg_0);
                let tinted_2 = blend_over(p.signal_soft, p.bg_2);
                assert!(
                    wcag_contrast(ink, tinted_0) >= 4.5,
                    "low contrast on bg_0+tint for {theme:?} / {name}"
                );
                assert!(
                    wcag_contrast(ink, tinted_2) >= 4.5,
                    "low contrast on bg_2+tint for {theme:?} / {name}"
                );
                assert!(
                    wcag_contrast(ink, p.bg_2) >= 4.5,
                    "low contrast on bg_2 for {theme:?} / {name}"
                );
            }
        }
    }

    #[test]
    fn click_count_pluralization_handles_singular_and_plural() {
        assert_eq!(format_click_count(0), "0 clicks");
        assert_eq!(format_click_count(1), "1 click");
        assert_eq!(format_click_count(2), "2 clicks");
    }

    #[test]
    fn palette_selected_row_text_meets_aa_contrast_across_all_surfaces_and_accents() {
        let extra_custom = [
            ("Pure White", "#FFFFFF"),
            ("Pure Black", "#000000"),
            ("Bright Yellow", "#FDE047"),
            ("Teal Custom", "#14B8A6"),
        ];
        for theme in SurfaceTheme::all() {
            for (name, hex) in ACCENT_PRESETS.iter().chain(extra_custom.iter()) {
                let app = AppearanceSettings {
                    theme,
                    accent_hex: (*hex).into(),
                    ..AppearanceSettings::default()
                };
                let p = OledPalette::from_appearance(&app);
                let selected_row_bg = blend_over(p.signal_soft, p.bg_1);
                assert!(
                    wcag_contrast(p.ink_1, selected_row_bg) >= 4.5,
                    "selected palette title contrast low for {theme:?} / {name}"
                );
                assert!(
                    wcag_contrast(p.ink_2, selected_row_bg) >= 4.5,
                    "selected palette secondary text contrast low for {theme:?} / {name}"
                );
                let marker_ink = accent_label_ink(&p);
                let marker_bg = p.bg_2;
                assert!(
                    wcag_contrast(marker_ink, marker_bg) >= 4.5,
                    "selected palette Current badge contrast low for {theme:?} / {name}"
                );
            }
        }
    }

    fn key_down(spec: &'static str) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: gpui_kit::Keystroke::parse(spec).expect("valid keystroke"),
            is_held: false,
            prefer_character_input: false,
        }
    }

    #[test]
    fn ctrl_k_routes_to_toggle_palette_and_isolates_background_shortcuts() {
        let mut state = PlaygroundState::new(false);

        // Closed on Composer: Ctrl+K toggles palette; Ctrl+Shift+K / Alt+K / plain K do not.
        assert_eq!(
            route_captured_key_down(&key_down("ctrl-k"), &state),
            CapturedKeyIntent::ToggleCommandPalette
        );
        assert_eq!(
            route_captured_key_down(&key_down("ctrl-shift-k"), &state),
            CapturedKeyIntent::Ignore
        );
        assert_eq!(
            route_captured_key_down(&key_down("alt-k"), &state),
            CapturedKeyIntent::Ignore
        );
        assert_eq!(
            route_captured_key_down(&key_down("k"), &state),
            CapturedKeyIntent::Ignore
        );

        // Open on Layout in Focus Mode: Ctrl+K toggles closed, Esc dismisses palette (not layout),
        // arrows/enter navigate/run, and background shortcuts (Ctrl+B, Ctrl+I, Ctrl+Enter) do not leak.
        let _ = state.switch_tab(PlaygroundTab::Layout);
        state.layout.toggle_focus();
        state.open_command_palette();

        assert_eq!(
            route_captured_key_down(&key_down("ctrl-k"), &state),
            CapturedKeyIntent::ToggleCommandPalette
        );
        assert_eq!(
            route_captured_key_down(&key_down("escape"), &state),
            CapturedKeyIntent::PaletteDismiss
        );
        assert_eq!(
            route_captured_key_down(&key_down("down"), &state),
            CapturedKeyIntent::PaletteMoveSelection(1)
        );
        assert_eq!(
            route_captured_key_down(&key_down("up"), &state),
            CapturedKeyIntent::PaletteMoveSelection(-1)
        );
        assert_eq!(
            route_captured_key_down(&key_down("enter"), &state),
            CapturedKeyIntent::PaletteExecuteSelected
        );
        assert_eq!(
            route_captured_key_down(&key_down("ctrl-b"), &state),
            CapturedKeyIntent::PalettePassthrough
        );
        assert_eq!(
            route_captured_key_down(&key_down("ctrl-i"), &state),
            CapturedKeyIntent::PalettePassthrough
        );
        assert_eq!(
            route_captured_key_down(&key_down("ctrl-enter"), &state),
            CapturedKeyIntent::PalettePassthrough
        );
        assert_eq!(
            route_captured_key_down(&key_down("k"), &state),
            CapturedKeyIntent::PalettePassthrough
        );

        // Once palette closes, Layout Esc and Ctrl+B/Ctrl+I work normally again.
        assert!(state.close_command_palette());
        assert_eq!(
            route_captured_key_down(&key_down("escape"), &state),
            CapturedKeyIntent::HandleEscape
        );
        assert_eq!(
            route_captured_key_down(&key_down("ctrl-b"), &state),
            CapturedKeyIntent::ToggleLayoutSessions
        );
        assert_eq!(
            route_captured_key_down(&key_down("ctrl-i"), &state),
            CapturedKeyIntent::ToggleLayoutInspector
        );
    }

    #[test]
    fn conversation_changes_review_shortcuts_and_palette_precedence() {
        let mut state = PlaygroundState::new(false);

        // Ctrl+D and J/K do nothing on Composer
        assert_eq!(
            route_captured_key_down(&key_down("ctrl-d"), &state),
            CapturedKeyIntent::Ignore
        );
        assert_eq!(
            route_captured_key_down(&key_down("j"), &state),
            CapturedKeyIntent::Ignore
        );

        // On Conversation (transcript): Ctrl+D opens review; J/K are ignored until reviewing
        let _ = state.switch_tab(PlaygroundTab::Conversation);
        assert_eq!(
            route_captured_key_down(&key_down("ctrl-d"), &state),
            CapturedKeyIntent::ToggleChangesReview
        );
        assert_eq!(
            route_captured_key_down(&key_down("ctrl-shift-d"), &state),
            CapturedKeyIntent::Ignore
        );
        assert_eq!(
            route_captured_key_down(&key_down("j"), &state),
            CapturedKeyIntent::Ignore
        );
        assert_eq!(
            route_captured_key_down(&key_down("k"), &state),
            CapturedKeyIntent::Ignore
        );

        // Enter review: Ctrl+D toggles back, Esc handles escape, J/K navigate hunks
        assert!(state.open_changes_review());
        assert_eq!(
            route_captured_key_down(&key_down("ctrl-d"), &state),
            CapturedKeyIntent::ToggleChangesReview
        );
        assert_eq!(
            route_captured_key_down(&key_down("escape"), &state),
            CapturedKeyIntent::HandleEscape
        );
        assert_eq!(
            route_captured_key_down(&key_down("j"), &state),
            CapturedKeyIntent::ReviewNextChange
        );
        assert_eq!(
            route_captured_key_down(&key_down("k"), &state),
            CapturedKeyIntent::ReviewPrevChange
        );
        assert_eq!(
            route_captured_key_down(&key_down("ctrl-j"), &state),
            CapturedKeyIntent::Ignore
        );

        // Command palette open while reviewing: palette gets full priority
        state.open_command_palette();
        assert_eq!(
            route_captured_key_down(&key_down("escape"), &state),
            CapturedKeyIntent::PaletteDismiss
        );
        assert_eq!(
            route_captured_key_down(&key_down("ctrl-d"), &state),
            CapturedKeyIntent::PalettePassthrough
        );
        assert_eq!(
            route_captured_key_down(&key_down("j"), &state),
            CapturedKeyIntent::PalettePassthrough
        );
        assert_eq!(
            route_captured_key_down(&key_down("k"), &state),
            CapturedKeyIntent::PalettePassthrough
        );
    }

    #[test]
    fn composer_suggestions_key_routing_insertion_vs_send_and_overlay_isolation() {
        let mut state = PlaygroundState::new(false);

        // Closed on Composer: Ctrl+Enter submits, Enter/Tab/Up/Down pass through to textarea.
        assert!(!state.suggestions.is_open());
        assert_eq!(
            route_captured_key_down(&key_down("ctrl-enter"), &state),
            CapturedKeyIntent::SubmitComposer
        );
        assert_eq!(
            route_captured_key_down(&key_down("enter"), &state),
            CapturedKeyIntent::Ignore
        );
        assert_eq!(
            route_captured_key_down(&key_down("tab"), &state),
            CapturedKeyIntent::Ignore
        );
        assert_eq!(
            route_captured_key_down(&key_down("up"), &state),
            CapturedKeyIntent::Ignore
        );

        // Open @retry suggestions on Composer: Up/Down navigate, Tab/Enter accept,
        // Ctrl+Enter is blocked from sending behind menu, Shift+Enter preserves newline,
        // Esc dismisses only suggestions, and Ctrl+K takes precedence.
        assert!(state.suggestions.sync_on_edit("Check @retry", 12, true));
        assert_eq!(
            route_captured_key_down(&key_down("up"), &state),
            CapturedKeyIntent::SuggestionsMoveSelection(-1)
        );
        assert_eq!(
            route_captured_key_down(&key_down("down"), &state),
            CapturedKeyIntent::SuggestionsMoveSelection(1)
        );
        assert_eq!(
            route_captured_key_down(&key_down("tab"), &state),
            CapturedKeyIntent::SuggestionsAcceptSelected
        );
        assert_eq!(
            route_captured_key_down(&key_down("enter"), &state),
            CapturedKeyIntent::SuggestionsAcceptSelected
        );
        assert_eq!(
            route_captured_key_down(&key_down("ctrl-enter"), &state),
            CapturedKeyIntent::SuggestionsBlockSubmit
        );
        assert_eq!(
            route_captured_key_down(&key_down("shift-enter"), &state),
            CapturedKeyIntent::Ignore
        );
        assert_eq!(
            route_captured_key_down(&key_down("escape"), &state),
            CapturedKeyIntent::SuggestionsDismiss
        );
        assert_eq!(
            route_captured_key_down(&key_down("ctrl-k"), &state),
            CapturedKeyIntent::ToggleCommandPalette
        );

        // Opening Ctrl+K clears suggestions and takes full keyboard precedence.
        state.open_command_palette();
        assert!(!state.suggestions.is_open());
        assert_eq!(
            route_captured_key_down(&key_down("enter"), &state),
            CapturedKeyIntent::PaletteExecuteSelected
        );
        assert!(state.close_command_palette());

        // Esc during active simulated run dismisses only suggestions and keeps the run active.
        let _run_id = state.start_send("Existing run").unwrap();
        assert!(state.active_run.is_some());
        assert!(state.suggestions.sync_on_edit("@retry", 6, true));
        assert!(state.handle_escape());
        assert!(!state.suggestions.is_open());
        assert!(state.active_run.is_some());

        // Esc during Layout Focus mode dismisses only suggestions and preserves Focus mode.
        let _ = state.switch_tab(PlaygroundTab::Layout);
        state.layout.toggle_focus();
        assert!(state.layout.focus_mode);
        assert!(state.suggestions.sync_on_edit("/plan", 5, true));
        assert_eq!(
            route_captured_key_down(&key_down("escape"), &state),
            CapturedKeyIntent::SuggestionsDismiss
        );
        assert!(state.handle_escape());
        assert!(!state.suggestions.is_open());
        assert!(state.layout.focus_mode);

        // Opening model menu, switching tabs, sending, or resetting clears suggestions.
        assert!(state.suggestions.sync_on_edit("/model", 6, true));
        state.open_model_menu();
        assert!(!state.suggestions.is_open());
        assert!(state.model_menu_open);

        assert!(state.suggestions.sync_on_edit("@retry", 6, true));
        let _ = state.switch_tab(PlaygroundTab::Composer);
        assert!(!state.suggestions.is_open());

        assert!(state.suggestions.sync_on_edit("@retry", 6, true));
        state.reset();
        assert!(!state.suggestions.is_open());
    }

    #[test]
    fn suggestion_interceptor_prevents_capture_double_handling_on_esc_and_suggestion_keys() {
        let mut state = PlaygroundState::new(false);
        let mut consumed = false;

        // (a) Active run + "@ret" + Esc: first Esc closes only suggestions; run stays active.
        let _run_id = state.start_send("Existing run").unwrap();
        assert!(state.active_run.is_some());
        let draft = "@ret";
        assert!(state.suggestions.sync_on_edit(draft, draft.len(), true));

        let esc = key_down("escape");
        assert_eq!(
            route_suggestion_interceptor(&esc.keystroke, &state, &mut consumed),
            Some(CapturedKeyIntent::SuggestionsDismiss)
        );
        assert!(consumed);
        assert!(state.suggestions.dismiss(draft, draft.len()));
        assert!(!state.suggestions.is_open());

        // Same keypress enters capture_key_down next: must be skipped, not routed to HandleEscape.
        assert_eq!(
            route_capture_after_interceptor(&esc, &state, &mut consumed),
            None
        );
        assert!(!consumed);
        assert!(state.active_run.is_some());

        // Second Esc: interceptor ignores, capture routes HandleEscape and stops the run.
        assert_eq!(
            route_suggestion_interceptor(&esc.keystroke, &state, &mut consumed),
            None
        );
        assert!(!consumed);
        assert_eq!(
            route_capture_after_interceptor(&esc, &state, &mut consumed),
            Some(CapturedKeyIntent::HandleEscape)
        );
        assert!(state.handle_escape());
        assert!(state.active_run.is_none());

        // (b) Layout Focus mode + "/pl" + Esc: first Esc closes only suggestions; Focus stays on.
        let _ = state.switch_tab(PlaygroundTab::Layout);
        state.layout.toggle_focus();
        assert!(state.layout.focus_mode);
        let slash_draft = "/pl";
        assert!(state
            .suggestions
            .sync_on_edit(slash_draft, slash_draft.len(), true));

        assert_eq!(
            route_suggestion_interceptor(&esc.keystroke, &state, &mut consumed),
            Some(CapturedKeyIntent::SuggestionsDismiss)
        );
        assert!(state.suggestions.dismiss(slash_draft, slash_draft.len()));
        assert_eq!(
            route_capture_after_interceptor(&esc, &state, &mut consumed),
            None
        );
        assert!(!state.suggestions.is_open());
        assert!(state.layout.focus_mode);

        // Second Esc exits Focus mode.
        assert_eq!(
            route_suggestion_interceptor(&esc.keystroke, &state, &mut consumed),
            None
        );
        assert_eq!(
            route_capture_after_interceptor(&esc, &state, &mut consumed),
            Some(CapturedKeyIntent::HandleEscape)
        );
        assert!(state.handle_escape());
        assert!(!state.layout.focus_mode);

        // Guard also covers Up, Down, Ctrl+Enter, Tab, and Enter; and clears stale consumed flag.
        let _ = state.switch_tab(PlaygroundTab::Composer);
        assert!(state.suggestions.sync_on_edit("@retry", 6, true));
        for (spec, expected) in [
            ("down", CapturedKeyIntent::SuggestionsMoveSelection(1)),
            ("up", CapturedKeyIntent::SuggestionsMoveSelection(-1)),
            ("ctrl-enter", CapturedKeyIntent::SuggestionsBlockSubmit),
            ("tab", CapturedKeyIntent::SuggestionsAcceptSelected),
            ("enter", CapturedKeyIntent::SuggestionsAcceptSelected),
        ] {
            let ev = key_down(spec);
            assert_eq!(
                route_suggestion_interceptor(&ev.keystroke, &state, &mut consumed),
                Some(expected)
            );
            assert!(consumed);
            assert_eq!(
                route_capture_after_interceptor(&ev, &state, &mut consumed),
                None
            );
            assert!(!consumed);
        }

        // Even if consumed somehow remained true (e.g. a non-KeyDown event), the next
        // interceptor call clears it before routing an unrelated keystroke.
        assert!(state.suggestions.dismiss("@retry", 6));
        consumed = true;
        let ctrl_enter = key_down("ctrl-enter");
        assert_eq!(
            route_suggestion_interceptor(&ctrl_enter.keystroke, &state, &mut consumed),
            None
        );
        assert!(!consumed);
        assert_eq!(
            route_capture_after_interceptor(&ctrl_enter, &state, &mut consumed),
            Some(CapturedKeyIntent::SubmitComposer)
        );
    }

    #[test]
    fn no_match_enter_and_tab_dismiss_without_sending_and_next_enter_sends() {
        let mut state = PlaygroundState::new(false);
        let mut consumed = false;
        let initial_msgs = state.messages.len();

        // Zero-match @ mention + Enter closes popover, keeps draft untouched, does not send.
        let draft = "see @zzz";
        assert!(state.suggestions.sync_on_edit(draft, draft.len(), true));
        assert!(state.suggestions.selected_item().is_none());

        let enter = key_down("enter");
        assert_eq!(
            route_suggestion_interceptor(&enter.keystroke, &state, &mut consumed),
            Some(CapturedKeyIntent::SuggestionsAcceptSelected)
        );
        assert!(consumed);
        if state.suggestions.selected_item().is_none() {
            assert!(state.suggestions.dismiss(draft, draft.len()));
        }
        assert_eq!(
            route_capture_after_interceptor(&enter, &state, &mut consumed),
            None
        );
        assert!(!state.suggestions.is_open());
        assert_eq!(draft, "see @zzz");
        assert_eq!(state.messages.len(), initial_msgs);
        assert!(state.active_run.is_none());

        // Next Enter is not intercepted by suggestions and sends normally.
        assert_eq!(
            route_suggestion_interceptor(&enter.keystroke, &state, &mut consumed),
            None
        );
        assert_eq!(
            route_capture_after_interceptor(&enter, &state, &mut consumed),
            Some(CapturedKeyIntent::Ignore)
        );
        assert!(!state.suggestions.is_open());
        assert!(state.start_send(draft).is_some());
        assert_eq!(state.messages.len(), initial_msgs + 1);
        assert!(state.active_run.is_some());

        // Zero-match / command + Tab closes popover, keeps draft untouched, does not send.
        let _ = state.handle_escape(); // stop active run
        let msg_count_before_tab = state.messages.len();
        let slash_draft = "/foo";
        assert!(state
            .suggestions
            .sync_on_edit(slash_draft, slash_draft.len(), true));
        assert!(state.suggestions.selected_item().is_none());

        let tab = key_down("tab");
        assert_eq!(
            route_suggestion_interceptor(&tab.keystroke, &state, &mut consumed),
            Some(CapturedKeyIntent::SuggestionsAcceptSelected)
        );
        if state.suggestions.selected_item().is_none() {
            assert!(state.suggestions.dismiss(slash_draft, slash_draft.len()));
        }
        assert_eq!(
            route_capture_after_interceptor(&tab, &state, &mut consumed),
            None
        );
        assert!(!state.suggestions.is_open());
        assert_eq!(slash_draft, "/foo");
        assert_eq!(state.messages.len(), msg_count_before_tab);
        assert!(state.active_run.is_none());
    }

    #[test]
    fn composer_textarea_elevates_above_backdrop_only_for_suggestions() {
        // Suggestions open alone: elevate textarea above the priority-1 outside-click backdrop
        // so clicking inside the textarea places the caret on the first click.
        assert!(should_elevate_composer_textarea(true, false, false));

        // Closed suggestions or open model/demo menus: keep textarea below the backdrop so
        // clicking anywhere (including the textarea) still dismisses open menus as before.
        assert!(!should_elevate_composer_textarea(false, false, false));
        assert!(!should_elevate_composer_textarea(false, true, false));
        assert!(!should_elevate_composer_textarea(false, false, true));
        assert!(!should_elevate_composer_textarea(true, true, false));
        assert!(!should_elevate_composer_textarea(true, false, true));
    }
}

fn main() {
    let start_full_window_motion_lab = motion_lab::should_launch_full_window_from_env();
    gpui_kit::application()
        .with_assets(MuAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.bind_keys([KeyBinding::new("escape", CloseOrStop, None)]);

            let bounds = Bounds::centered(None, size(px(1160.), px(740.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..TitleBar::window_options()
            };

            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| PlaygroundApp::new(window, cx, start_full_window_motion_lab))
            })
            .expect("failed to open Mu Playground window");
        });
}
