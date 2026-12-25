use crate::config::{AnimationFeel, SurfaceTheme};
use crate::model::Provider;
use crate::state::{ComposerMode, MotionPreviewKind, PlaygroundState, PlaygroundTab};

/// Visual row pitch constants shared between the renderer and keyboard scroll-into-view math.
pub const PALETTE_ROW_HEIGHT_PX: f32 = 36.0;
pub const PALETTE_ROW_GAP_PX: f32 = 2.0;
pub const PALETTE_LIST_PAD_Y_PX: f32 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandCategory {
    CurrentTab,
    Navigate,
    Model,
    Theme,
    Motion,
}

impl CommandCategory {
    /// Empty-query ordering tier: current-tab actions -> navigation -> models -> theme -> motion.
    pub fn empty_order_tier(self) -> u8 {
        match self {
            CommandCategory::CurrentTab => 0,
            CommandCategory::Navigate => 1,
            CommandCategory::Model => 2,
            CommandCategory::Theme => 3,
            CommandCategory::Motion => 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    SwitchTab(PlaygroundTab),
    SelectModel { cli_model_id: String },
    SetSurfaceTheme(SurfaceTheme),
    SetAnimationFeel(AnimationFeel),
    CycleReducedMotion,
    ToggleComposerMode,
    ToggleLayoutFocus,
    ToggleLayoutSessions,
    ToggleLayoutInspector,
    ToggleActivityPlayback,
    ToggleActivityChecklist,
    RestartActivity,
    ScrollConversationLatest,
    ScrollConversationEarlier,
    ToggleConversationCodeFold,
    ReplayConversation,
    ToggleChangesReview,
    ReplayMotionPreview,
    ToggleMotionPreviewKind,
    ApplyThemeDraft,
    RevertThemeDraft,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandIcon {
    Tab,
    Provider(Provider),
    Palette,
    Motion,
    Action,
    Layout,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteCommand {
    /// Stable identifier used to preserve selection across background demo ticks.
    pub id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub category: CommandCategory,
    pub category_tag: &'static str,
    pub shortcut: Option<&'static str>,
    pub is_current: bool,
    pub icon: CommandIcon,
    pub keywords: Vec<String>,
    pub action: PaletteAction,
    /// Original deterministic order in the catalog.
    pub catalog_order: usize,
}

#[derive(Debug, Clone, Default)]
pub struct CommandPaletteState {
    pub open: bool,
    pub query: String,
    pub selected_index: usize,
    pub selected_id: Option<String>,
}

impl CommandPaletteState {
    pub fn open(&mut self) {
        self.open = true;
        self.query.clear();
        self.selected_index = 0;
        self.selected_id = None;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.selected_index = 0;
        self.selected_id = None;
    }

    /// Updates the query text. Returns `true` if the query actually changed
    /// (signaling the caller to reset list scroll to top).
    pub fn set_query(&mut self, next: &str) -> bool {
        if self.query == next {
            return false;
        }
        self.query.clear();
        self.query.push_str(next);
        self.selected_index = 0;
        self.selected_id = None;
        true
    }

    /// Reconciles `selected_index` and `selected_id` against the current filtered results.
    /// Keeps selection pinned to the same stable `selected_id` if a background demo advances
    /// while the palette is open and the query has not changed.
    pub fn sync_selection(&mut self, results: &[PaletteCommand]) {
        if results.is_empty() {
            self.selected_index = 0;
            self.selected_id = None;
            return;
        }

        if let Some(ref wanted_id) = self.selected_id {
            if let Some(pos) = results.iter().position(|cmd| &cmd.id == wanted_id) {
                self.selected_index = pos;
                return;
            }
        }

        let clamped = self.selected_index.min(results.len() - 1);
        self.selected_index = clamped;
        self.selected_id = Some(results[clamped].id.clone());
    }

    /// Moves selection up (`delta < 0`) or down (`delta > 0`) with wrap-around.
    /// Returns the newly selected index if results are non-empty.
    pub fn move_selection(&mut self, delta: isize, results: &[PaletteCommand]) -> Option<usize> {
        let len = results.len();
        if len == 0 {
            self.selected_index = 0;
            self.selected_id = None;
            return None;
        }

        self.sync_selection(results);
        let next = if delta >= 0 {
            (self.selected_index + (delta as usize % len)) % len
        } else {
            let step = (-delta) as usize % len;
            (self.selected_index + len - step) % len
        };
        self.selected_index = next;
        self.selected_id = Some(results[next].id.clone());
        Some(next)
    }

    /// Returns the currently selected command after reconciling against `results`.
    pub fn selected_command<'a>(&mut self, results: &'a [PaletteCommand]) -> Option<&'a PaletteCommand> {
        self.sync_selection(results);
        results.get(self.selected_index)
    }
}

/// Computes the vertical scroll offset (`<= 0.0` in GPUI's scroll coordinate system, where
/// `0.0` is the top and `-max_scroll` is the bottom) needed to keep `row_index` fully visible.
pub fn compute_scroll_y_for_row(
    row_index: usize,
    total_rows: usize,
    current_offset_y: f32,
    viewport_height: f32,
) -> f32 {
    if total_rows == 0 || viewport_height <= 0.0 {
        return 0.0;
    }
    let pitch = PALETTE_ROW_HEIGHT_PX + PALETTE_ROW_GAP_PX;
    let total_content_h = PALETTE_LIST_PAD_Y_PX * 2.0
        + (total_rows as f32) * PALETTE_ROW_HEIGHT_PX
        + (total_rows.saturating_sub(1) as f32) * PALETTE_ROW_GAP_PX;
    let max_scroll = (total_content_h - viewport_height).max(0.0);
    if max_scroll <= 0.0 {
        return 0.0;
    }

    let row_top = PALETTE_LIST_PAD_Y_PX + (row_index as f32) * pitch;
    let row_bottom = row_top + PALETTE_ROW_HEIGHT_PX;

    let current_scroll = (-current_offset_y).clamp(0.0, max_scroll);
    let visible_top = current_scroll + PALETTE_LIST_PAD_Y_PX;
    let visible_bottom = current_scroll + viewport_height - PALETTE_LIST_PAD_Y_PX;

    let next_scroll = if row_top < visible_top {
        (row_top - PALETTE_LIST_PAD_Y_PX).max(0.0)
    } else if row_bottom > visible_bottom {
        (row_bottom + PALETTE_LIST_PAD_Y_PX - viewport_height).min(max_scroll)
    } else {
        current_scroll
    };

    -next_scroll.clamp(0.0, max_scroll)
}

/// Builds the full scoped list of genuinely functional local commands for the current playground state.
pub fn build_catalog(state: &PlaygroundState) -> Vec<PaletteCommand> {
    let mut cmds = Vec::new();
    let mut order: usize = 0;
    let mut push = |mut cmd: PaletteCommand| {
        cmd.catalog_order = order;
        order += 1;
        cmds.push(cmd);
    };

    let theme_dirty = state.theme_studio.is_dirty(&state.appearance);
    let theme_can_apply = state.theme_studio.can_apply(&state.appearance);

    // 1. Contextual actions (scoped to current tab; Theme apply/revert also surfaced whenever dirty)
    match state.tab {
        PlaygroundTab::Composer => {
            push(composer_mode_command(state.composer_mode, "Composer"));
        }
        PlaygroundTab::Activity => {
            let is_completed =
                state.activity.playback == crate::activity::PlaybackState::Completed;
            let (playback_title, playback_subtitle, playback_keywords) =
                match state.activity.playback {
                    crate::activity::PlaybackState::Playing => (
                        "Pause Activity Playback",
                        "Local agent timeline simulation",
                        vec![
                            "activity".into(),
                            "pause".into(),
                            "resume".into(),
                            "play".into(),
                            "playback".into(),
                            "timeline".into(),
                        ],
                    ),
                    crate::activity::PlaybackState::Completed => (
                        "Replay Activity Timeline",
                        "Restart deterministic 12.0s preview",
                        vec![
                            "activity".into(),
                            "replay".into(),
                            "restart".into(),
                            "play".into(),
                            "playback".into(),
                            "timeline".into(),
                        ],
                    ),
                    crate::activity::PlaybackState::Paused
                    | crate::activity::PlaybackState::Idle => (
                        "Resume Activity Playback",
                        "Local agent timeline simulation",
                        vec![
                            "activity".into(),
                            "pause".into(),
                            "resume".into(),
                            "play".into(),
                            "playback".into(),
                            "timeline".into(),
                        ],
                    ),
                };
            push(PaletteCommand {
                id: "activity:toggle-playback".into(),
                title: playback_title.into(),
                subtitle: Some(playback_subtitle.into()),
                category: CommandCategory::CurrentTab,
                category_tag: "Activity",
                shortcut: Some("Space"),
                is_current: false,
                icon: CommandIcon::Action,
                keywords: playback_keywords,
                action: PaletteAction::ToggleActivityPlayback,
                catalog_order: 0,
            });
            push(PaletteCommand {
                id: "activity:toggle-checklist".into(),
                title: if state.activity.checklist_collapsed {
                    "Expand Activity Checklist".into()
                } else {
                    "Collapse Activity Checklist".into()
                },
                subtitle: Some("Toggle synchronized Steps checklist".into()),
                category: CommandCategory::CurrentTab,
                category_tag: "Activity",
                shortcut: None,
                is_current: false,
                icon: CommandIcon::Action,
                keywords: vec![
                    "activity".into(),
                    "checklist".into(),
                    "steps".into(),
                    "collapse".into(),
                    "expand".into(),
                    "fold".into(),
                ],
                action: PaletteAction::ToggleActivityChecklist,
                catalog_order: 0,
            });
            if !is_completed {
                push(PaletteCommand {
                    id: "activity:replay".into(),
                    title: "Replay Activity Timeline".into(),
                    subtitle: Some("Restart deterministic 12.0s preview".into()),
                    category: CommandCategory::CurrentTab,
                    category_tag: "Activity",
                    shortcut: None,
                    is_current: false,
                    icon: CommandIcon::Action,
                    keywords: vec![
                        "activity".into(),
                        "replay".into(),
                        "restart".into(),
                        "timeline".into(),
                    ],
                    action: PaletteAction::RestartActivity,
                    catalog_order: 0,
                });
            }
        }
        PlaygroundTab::Conversation => {
            if state.review.open {
                push(PaletteCommand {
                    id: "conversation:back-to-conversation".into(),
                    title: "Back to conversation".into(),
                    subtitle: Some("Return to transcript (preserves review progress)".into()),
                    category: CommandCategory::CurrentTab,
                    category_tag: "Changes",
                    shortcut: Some("Ctrl+D"),
                    is_current: false,
                    icon: CommandIcon::Action,
                    keywords: vec![
                        "back".into(),
                        "conversation".into(),
                        "diff".into(),
                        "review".into(),
                        "changes".into(),
                        "return".into(),
                        "transcript".into(),
                    ],
                    action: PaletteAction::ToggleChangesReview,
                    catalog_order: 0,
                });
            } else {
                push(PaletteCommand {
                    id: "conversation:review-changes".into(),
                    title: "Review changes".into(),
                    subtitle: Some(format!(
                        "{} local files · {}/{} reviewed",
                        state.review.total_files(),
                        state.review.reviewed_count(),
                        state.review.total_files()
                    )),
                    category: CommandCategory::CurrentTab,
                    category_tag: "Conversation",
                    shortcut: Some("Ctrl+D"),
                    is_current: false,
                    icon: CommandIcon::Action,
                    keywords: vec![
                        "conversation".into(),
                        "diff".into(),
                        "review".into(),
                        "changes".into(),
                        "patch".into(),
                        "files".into(),
                    ],
                    action: PaletteAction::ToggleChangesReview,
                    catalog_order: 0,
                });
                push(PaletteCommand {
                    id: "conversation:jump-latest".into(),
                    title: "Jump to Latest Message".into(),
                    subtitle: Some("Scroll to bottom and re-enable follow".into()),
                    category: CommandCategory::CurrentTab,
                    category_tag: "Conversation",
                    shortcut: None,
                    is_current: false,
                    icon: CommandIcon::Action,
                    keywords: vec![
                        "conversation".into(),
                        "jump".into(),
                        "latest".into(),
                        "bottom".into(),
                        "scroll".into(),
                        "follow".into(),
                    ],
                    action: PaletteAction::ScrollConversationLatest,
                    catalog_order: 0,
                });
                push(PaletteCommand {
                    id: "conversation:jump-earlier".into(),
                    title: "Jump to Earlier Turns".into(),
                    subtitle: Some("Scroll to top of conversation".into()),
                    category: CommandCategory::CurrentTab,
                    category_tag: "Conversation",
                    shortcut: None,
                    is_current: false,
                    icon: CommandIcon::Action,
                    keywords: vec![
                        "conversation".into(),
                        "jump".into(),
                        "earlier".into(),
                        "top".into(),
                        "scroll".into(),
                    ],
                    action: PaletteAction::ScrollConversationEarlier,
                    catalog_order: 0,
                });
                let code_folded = state
                    .conversation
                    .is_code_folded(crate::conversation::WEBHOOK_RETRY_CODE_ID);
                push(PaletteCommand {
                    id: "conversation:toggle-code-fold".into(),
                    title: if code_folded {
                        "Expand Retry Code Block".into()
                    } else {
                        "Fold Retry Code Block".into()
                    },
                    subtitle: Some("src/webhook/retry.rs".into()),
                    category: CommandCategory::CurrentTab,
                    category_tag: "Conversation",
                    shortcut: None,
                    is_current: false,
                    icon: CommandIcon::Action,
                    keywords: vec![
                        "conversation".into(),
                        "code".into(),
                        "fold".into(),
                        "collapse".into(),
                        "expand".into(),
                        "retry".into(),
                        "rust".into(),
                    ],
                    action: PaletteAction::ToggleConversationCodeFold,
                    catalog_order: 0,
                });
                push(PaletteCommand {
                    id: "conversation:replay".into(),
                    title: "Replay Conversation Stream".into(),
                    subtitle: Some("Restart local Markdown streaming preview".into()),
                    category: CommandCategory::CurrentTab,
                    category_tag: "Conversation",
                    shortcut: None,
                    is_current: false,
                    icon: CommandIcon::Action,
                    keywords: vec![
                        "conversation".into(),
                        "replay".into(),
                        "stream".into(),
                        "markdown".into(),
                    ],
                    action: PaletteAction::ReplayConversation,
                    catalog_order: 0,
                });
            }
        }
        PlaygroundTab::Components => {
            push(PaletteCommand {
                id: "components:replay-motion".into(),
                title: "Replay Transition Preview".into(),
                subtitle: Some(state.motion_timing_summary()),
                category: CommandCategory::CurrentTab,
                category_tag: "Components",
                shortcut: None,
                is_current: false,
                icon: CommandIcon::Motion,
                keywords: vec![
                    "components".into(),
                    "motion".into(),
                    "preview".into(),
                    "transition".into(),
                    "replay".into(),
                    "popover".into(),
                    "drawer".into(),
                ],
                action: PaletteAction::ReplayMotionPreview,
                catalog_order: 0,
            });
            let next_kind = match state.motion_preview_kind {
                MotionPreviewKind::Popover => MotionPreviewKind::Drawer,
                MotionPreviewKind::Drawer => MotionPreviewKind::Popover,
            };
            push(PaletteCommand {
                id: "components:toggle-motion-kind".into(),
                title: format!("Switch Transition Target to {}", next_kind.label()),
                subtitle: Some(format!(
                    "Currently {}",
                    state.motion_preview_kind.label()
                )),
                category: CommandCategory::CurrentTab,
                category_tag: "Components",
                shortcut: None,
                is_current: false,
                icon: CommandIcon::Motion,
                keywords: vec![
                    "components".into(),
                    "motion".into(),
                    "popover".into(),
                    "drawer".into(),
                    "target".into(),
                    "preview".into(),
                ],
                action: PaletteAction::ToggleMotionPreviewKind,
                catalog_order: 0,
            });
        }
        PlaygroundTab::Layout => {
            push(PaletteCommand {
                id: "layout:toggle-focus".into(),
                title: if state.layout.focus_mode {
                    "Exit Layout Focus Mode".into()
                } else {
                    "Enter Layout Focus Mode".into()
                },
                subtitle: Some(if state.layout.focus_mode {
                    "Restore previous pane visibility".into()
                } else {
                    "Hide side panes, keep widths".into()
                }),
                category: CommandCategory::CurrentTab,
                category_tag: "Layout",
                shortcut: None,
                is_current: false,
                icon: CommandIcon::Layout,
                keywords: vec![
                    "layout".into(),
                    "focus".into(),
                    "zen".into(),
                    "distraction".into(),
                    "mode".into(),
                ],
                action: PaletteAction::ToggleLayoutFocus,
                catalog_order: 0,
            });
            push(PaletteCommand {
                id: "layout:toggle-sessions".into(),
                title: if state.layout.left_visible {
                    "Hide Sessions Pane".into()
                } else {
                    "Show Sessions Pane".into()
                },
                subtitle: Some("Toggle left navigation pane".into()),
                category: CommandCategory::CurrentTab,
                category_tag: "Layout",
                shortcut: Some("Ctrl+B"),
                is_current: false,
                icon: CommandIcon::Layout,
                keywords: vec![
                    "layout".into(),
                    "sessions".into(),
                    "sidebar".into(),
                    "left".into(),
                    "pane".into(),
                    "ctrl+b".into(),
                    "ctrl b".into(),
                ],
                action: PaletteAction::ToggleLayoutSessions,
                catalog_order: 0,
            });
            push(PaletteCommand {
                id: "layout:toggle-inspector".into(),
                title: if state.layout.right_visible {
                    "Hide Inspector Pane".into()
                } else {
                    "Show Inspector Pane".into()
                },
                subtitle: Some("Toggle right inspector pane".into()),
                category: CommandCategory::CurrentTab,
                category_tag: "Layout",
                shortcut: Some("Ctrl+I"),
                is_current: false,
                icon: CommandIcon::Layout,
                keywords: vec![
                    "layout".into(),
                    "inspector".into(),
                    "right".into(),
                    "pane".into(),
                    "ctrl+i".into(),
                    "ctrl i".into(),
                ],
                action: PaletteAction::ToggleLayoutInspector,
                catalog_order: 0,
            });
            push(composer_mode_command(state.composer_mode, "Layout"));
        }
        PlaygroundTab::Theme => {}
    }

    // Theme Studio apply/revert: only exposed when meaningful (dirty / valid draft)
    if theme_can_apply {
        let cat = if state.tab == PlaygroundTab::Theme {
            CommandCategory::CurrentTab
        } else {
            CommandCategory::Theme
        };
        push(PaletteCommand {
            id: "theme:apply-draft".into(),
            title: "Apply Theme Studio Draft".into(),
            subtitle: Some(format!(
                "{} · {}",
                state.theme_studio.draft_theme.label(),
                state.theme_studio.draft_accent_hex()
            )),
            category: cat,
            category_tag: "Theme",
            shortcut: None,
            is_current: false,
            icon: CommandIcon::Palette,
            keywords: vec![
                "theme".into(),
                "apply".into(),
                "draft".into(),
                "studio".into(),
                "accent".into(),
                "save".into(),
            ],
            action: PaletteAction::ApplyThemeDraft,
            catalog_order: 0,
        });
    }
    if theme_dirty {
        let cat = if state.tab == PlaygroundTab::Theme {
            CommandCategory::CurrentTab
        } else {
            CommandCategory::Theme
        };
        push(PaletteCommand {
            id: "theme:revert-draft".into(),
            title: "Revert Theme Studio Draft".into(),
            subtitle: Some(format!(
                "Back to {} · {}",
                state.appearance.theme.label(),
                state.appearance.accent_hex
            )),
            category: cat,
            category_tag: "Theme",
            shortcut: None,
            is_current: false,
            icon: CommandIcon::Palette,
            keywords: vec![
                "theme".into(),
                "revert".into(),
                "discard".into(),
                "draft".into(),
                "studio".into(),
            ],
            action: PaletteAction::RevertThemeDraft,
            catalog_order: 0,
        });
    }

    // 2. Navigation: all 6 playground tabs
    let tab_specs: [(PlaygroundTab, &str, &str, &[&str]); 6] = [
        (
            PlaygroundTab::Composer,
            "tab:composer",
            "Go to Composer",
            &["composer", "prompt", "chat", "input", "tab", "home"],
        ),
        (
            PlaygroundTab::Activity,
            "tab:activity",
            "Go to Activity",
            &["activity", "timeline", "steps", "workers", "tools", "tab"],
        ),
        (
            PlaygroundTab::Conversation,
            "tab:conversation",
            "Go to Conversation",
            &["conversation", "markdown", "diff", "code", "transcript", "tab"],
        ),
        (
            PlaygroundTab::Components,
            "tab:components",
            "Go to Components",
            &["components", "gallery", "buttons", "primitives", "ui", "tab"],
        ),
        (
            PlaygroundTab::Layout,
            "tab:layout",
            "Go to Layout",
            &["layout", "panes", "sessions", "inspector", "split", "studio", "tab"],
        ),
        (
            PlaygroundTab::Theme,
            "tab:theme",
            "Go to Theme",
            &["theme", "studio", "accent", "color", "contrast", "surface", "tab"],
        ),
    ];

    for (tab, id, title, aliases) in tab_specs {
        push(PaletteCommand {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            category: CommandCategory::Navigate,
            category_tag: "Tab",
            shortcut: None,
            is_current: state.tab == tab,
            icon: CommandIcon::Tab,
            keywords: aliases.iter().map(|s| (*s).to_string()).collect(),
            action: PaletteAction::SwitchTab(tab),
            catalog_order: 0,
        });
    }

    // 3. Models: all actual local playground models (including GPT-6.3 Astra)
    for (idx, model) in state.models.iter().enumerate() {
        let provider_name = provider_label(model.provider);
        let mut keywords = vec![
            "model".into(),
            provider_name.to_lowercase(),
            model.cli_model_id.clone(),
            model.pi_model_id.clone(),
        ];
        if model.provider == Provider::OpenAI {
            keywords.push("gpt".into());
        }
        push(PaletteCommand {
            id: format!("model:{}", model.cli_model_id),
            title: model.display_name.clone(),
            subtitle: Some(format!("{} · {}", provider_name, model.cli_model_id)),
            category: CommandCategory::Model,
            category_tag: "Model",
            shortcut: None,
            is_current: idx == state.selected_model_idx,
            icon: CommandIcon::Provider(model.provider),
            keywords,
            action: PaletteAction::SelectModel {
                cli_model_id: model.cli_model_id.clone(),
            },
            catalog_order: 0,
        });
    }

    // 4. Surface themes: omitted when Theme Studio has an unapplied draft so we never silently discard it.
    if !theme_dirty {
        for theme in SurfaceTheme::all() {
            let (id, aliases): (&str, &[&str]) = match theme {
                SurfaceTheme::AmoledPureBlack => (
                    "theme:void",
                    &["surface", "theme", "void", "amoled", "pure black", "black", "dark"],
                ),
                SurfaceTheme::ObsidianCharcoal => (
                    "theme:obsidian",
                    &["surface", "theme", "obsidian", "charcoal", "dark"],
                ),
                SurfaceTheme::MidnightSlate => (
                    "theme:midnight",
                    &["surface", "theme", "midnight", "slate", "blue", "dark"],
                ),
                SurfaceTheme::PaperLight => (
                    "theme:paper",
                    &["surface", "theme", "paper", "light", "white", "day"],
                ),
            };
            push(PaletteCommand {
                id: id.into(),
                title: format!("Surface: {}", theme.label()),
                subtitle: Some(format!("Preserves {} accent", state.accent_label())),
                category: CommandCategory::Theme,
                category_tag: "Theme",
                shortcut: None,
                is_current: state.appearance.theme == theme,
                icon: CommandIcon::Palette,
                keywords: aliases.iter().map(|s| (*s).to_string()).collect(),
                action: PaletteAction::SetSurfaceTheme(theme),
                catalog_order: 0,
            });
        }
    }

    // 5. Animation feel & reduced motion
    for feel in [
        AnimationFeel::Instant,
        AnimationFeel::Fluid,
    ] {
        let (id, aliases): (&str, &[&str]) = match feel {
            AnimationFeel::Instant => ("motion:instant", &["motion", "animation", "feel", "instant", "0ms", "off"]),
            AnimationFeel::Fluid => ("motion:fluid", &["motion", "animation", "feel", "fluid", "500ms"]),
        };
        push(PaletteCommand {
            id: id.into(),
            title: format!("Motion: {}", feel.label()),
            subtitle: None,
            category: CommandCategory::Motion,
            category_tag: "Motion",
            shortcut: None,
            is_current: state.appearance.animation_feel == feel,
            icon: CommandIcon::Motion,
            keywords: aliases.iter().map(|s| (*s).to_string()).collect(),
            action: PaletteAction::SetAnimationFeel(feel),
            catalog_order: 0,
        });
    }

    let reduced_summary = match state.reduced_motion_override {
        None => format!(
            "OS ({})",
            if state.os_reduced_motion { "On" } else { "Off" }
        ),
        Some(true) => "Forced On".into(),
        Some(false) => "Forced Off".into(),
    };
    push(PaletteCommand {
        id: "motion:cycle-reduced".into(),
        title: "Cycle Reduced Motion".into(),
        subtitle: Some(format!("Current: {reduced_summary}")),
        category: CommandCategory::Motion,
        category_tag: "Motion",
        shortcut: None,
        is_current: false,
        icon: CommandIcon::Motion,
        keywords: vec![
            "motion".into(),
            "reduced".into(),
            "accessibility".into(),
            "a11y".into(),
            "cycle".into(),
            "os".into(),
        ],
        action: PaletteAction::CycleReducedMotion,
        catalog_order: 0,
    });

    cmds
}

fn composer_mode_command(mode: ComposerMode, category_tag: &'static str) -> PaletteCommand {
    let next = mode.toggle();
    PaletteCommand {
        id: "composer:toggle-mode".into(),
        title: format!("Switch Composer to {} Mode", next.label()),
        subtitle: Some(format!("Currently {}", mode.label())),
        category: CommandCategory::CurrentTab,
        category_tag,
        shortcut: None,
        is_current: false,
        icon: CommandIcon::Action,
        keywords: vec![
            "composer".into(),
            "mode".into(),
            "build".into(),
            "plan".into(),
            "toggle".into(),
            "switch".into(),
        ],
        action: PaletteAction::ToggleComposerMode,
        catalog_order: 0,
    }
}

fn provider_label(provider: Provider) -> &'static str {
    match provider {
        Provider::Anthropic => "Anthropic",
        Provider::Google => "Google",
        Provider::OpenAI => "OpenAI",
        Provider::XAi => "xAI",
    }
}

/// Filters and deterministically ranks the command catalog for `query`.
pub fn filter_commands(state: &PlaygroundState, query: &str) -> Vec<PaletteCommand> {
    let mut catalog = build_catalog(state);
    let trimmed = query.trim();

    if trimmed.is_empty() {
        catalog.sort_by_key(|cmd| (cmd.category.empty_order_tier(), cmd.catalog_order));
        return catalog;
    }

    let query_lower = trimmed.to_lowercase();
    let query_compact = compact_alnum(&query_lower);
    let query_tokens: Vec<(String, String)> = query_lower
        .split_whitespace()
        .filter(|t| !t.is_empty())
        .map(|t| (t.to_string(), compact_alnum(t)))
        .collect();

    if query_tokens.is_empty() {
        catalog.sort_by_key(|cmd| (cmd.category.empty_order_tier(), cmd.catalog_order));
        return catalog;
    }

    let mut scored: Vec<(i32, PaletteCommand)> = catalog
        .into_iter()
        .filter_map(|cmd| {
            score_command(&cmd, &query_lower, &query_compact, &query_tokens).map(|s| (s, cmd))
        })
        .collect();

    scored.sort_by(|(sa, a), (sb, b)| {
        sb.cmp(sa)
            .then_with(|| a.category.empty_order_tier().cmp(&b.category.empty_order_tier()))
            .then_with(|| a.catalog_order.cmp(&b.catalog_order))
    });

    scored.into_iter().map(|(_, cmd)| cmd).collect()
}

/// Strip non-alphanumeric characters for punctuation-tolerant matching (e.g. `6.3` -> `63`).
fn compact_alnum(input: &str) -> String {
    input
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Split into lowercase words by whitespace and punctuation, plus hyphen/dot-joined compact words
/// so `"GPT-6.3 Astra"` yields words `["gpt", "6", "3", "astra", "gpt63", "63"]`.
fn extract_searchable_words(input: &str) -> Vec<String> {
    let lower = input.to_lowercase();
    let mut words = Vec::new();

    for raw_part in lower.split_whitespace() {
        let compact = compact_alnum(raw_part);
        if !compact.is_empty() {
            words.push(compact);
        }
        // Also split on '-' and '_' to preserve dotted versions like "6.3" -> "63"
        for sub in raw_part.split(|c: char| matches!(c, '-' | '_' | '/' | ':' | '(' | ')')) {
            let sub_compact = compact_alnum(sub);
            if !sub_compact.is_empty() {
                words.push(sub_compact);
            }
            for leaf in sub.split(|c: char| !c.is_ascii_alphanumeric()) {
                if !leaf.is_empty() {
                    words.push(leaf.to_string());
                }
            }
        }
    }

    words
}

fn score_command(
    cmd: &PaletteCommand,
    query_lower: &str,
    query_compact: &str,
    query_tokens: &[(String, String)],
) -> Option<i32> {
    let title_lower = cmd.title.to_lowercase();
    let title_compact = compact_alnum(&title_lower);
    let title_words = extract_searchable_words(&title_lower);

    let subtitle_lower = cmd
        .subtitle
        .as_deref()
        .unwrap_or("")
        .to_lowercase();
    let subtitle_compact = compact_alnum(&subtitle_lower);
    let subtitle_words = extract_searchable_words(&subtitle_lower);

    let mut keyword_lowers: Vec<String> = Vec::with_capacity(cmd.keywords.len() + 2);
    keyword_lowers.push(cmd.category_tag.to_lowercase());
    keyword_lowers.push(cmd.id.to_lowercase());
    for kw in &cmd.keywords {
        keyword_lowers.push(kw.to_lowercase());
    }
    let keyword_compacts: Vec<String> = keyword_lowers.iter().map(|k| compact_alnum(k)).collect();
    let keyword_words: Vec<String> = keyword_lowers
        .iter()
        .flat_map(|k| extract_searchable_words(k))
        .collect();

    let mut score: i32 = 0;

    // Whole-query exact or prefix boosts
    if title_lower == query_lower || (!query_compact.is_empty() && title_compact == query_compact) {
        score += 1200;
    } else if keyword_lowers.iter().any(|k| k == query_lower)
        || (!query_compact.is_empty() && keyword_compacts.iter().any(|k| k == query_compact))
    {
        score += 950;
    } else if title_lower.starts_with(query_lower)
        || (!query_compact.is_empty() && title_compact.starts_with(query_compact))
    {
        score += 750;
    } else if title_lower.contains(query_lower)
        || (!query_compact.is_empty() && title_compact.contains(query_compact))
    {
        score += 320;
    }

    // Every query token must match at least one field
    for (tok_raw, tok_compact) in query_tokens {
        let mut best_tok_score: i32 = 0;

        // Title word matching (highest priority)
        if title_words
            .iter()
            .any(|w| w == tok_raw || (!tok_compact.is_empty() && w == tok_compact))
        {
            best_tok_score = best_tok_score.max(240);
        } else if title_words.iter().any(|w| {
            w.starts_with(tok_raw.as_str())
                || (!tok_compact.is_empty() && w.starts_with(tok_compact.as_str()))
        }) {
            best_tok_score = best_tok_score.max(180);
        } else if title_lower.contains(tok_raw.as_str())
            || (!tok_compact.is_empty() && title_compact.contains(tok_compact.as_str()))
        {
            best_tok_score = best_tok_score.max(120);
        }

        // Keywords / provider / model ID / aliases matching
        if keyword_lowers.iter().any(|k| k == tok_raw)
            || (!tok_compact.is_empty() && keyword_compacts.iter().any(|k| k == tok_compact))
            || keyword_words
                .iter()
                .any(|w| w == tok_raw || (!tok_compact.is_empty() && w == tok_compact))
        {
            best_tok_score = best_tok_score.max(170);
        } else if keyword_words.iter().any(|w| {
            w.starts_with(tok_raw.as_str())
                || (!tok_compact.is_empty() && w.starts_with(tok_compact.as_str()))
        }) {
            best_tok_score = best_tok_score.max(130);
        } else if keyword_lowers.iter().any(|k| k.contains(tok_raw.as_str()))
            || (!tok_compact.is_empty()
                && keyword_compacts
                    .iter()
                    .any(|k| k.contains(tok_compact.as_str())))
        {
            best_tok_score = best_tok_score.max(85);
        }

        // Subtitle matching
        if subtitle_words
            .iter()
            .any(|w| w == tok_raw || (!tok_compact.is_empty() && w == tok_compact))
        {
            best_tok_score = best_tok_score.max(115);
        } else if subtitle_words.iter().any(|w| {
            w.starts_with(tok_raw.as_str())
                || (!tok_compact.is_empty() && w.starts_with(tok_compact.as_str()))
        }) {
            best_tok_score = best_tok_score.max(95);
        } else if subtitle_lower.contains(tok_raw.as_str())
            || (!tok_compact.is_empty() && subtitle_compact.contains(tok_compact.as_str()))
        {
            best_tok_score = best_tok_score.max(65);
        }

        if best_tok_score == 0 {
            return None;
        }
        score += best_tok_score;
    }

    // Small contextual preference tie-breaker
    score += match cmd.category {
        CommandCategory::CurrentTab => 18,
        CommandCategory::Navigate => 12,
        CommandCategory::Model => 8,
        CommandCategory::Theme => 4,
        CommandCategory::Motion => 2,
    };

    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::PlaygroundState;

    #[test]
    fn empty_query_prioritizes_current_tab_then_navigation_then_other_commands() {
        let mut state = PlaygroundState::new(false);
        state.tab = PlaygroundTab::Layout;

        let results = filter_commands(&state, "");
        assert!(!results.is_empty());

        // First group is CurrentTab (Layout Focus, Sessions, Inspector, Composer mode)
        let first_non_current = results
            .iter()
            .position(|c| c.category != CommandCategory::CurrentTab)
            .expect("has non-current commands");
        assert!(first_non_current >= 3);
        assert!(results[..first_non_current]
            .iter()
            .any(|c| c.action == PaletteAction::ToggleLayoutFocus));

        // Immediately followed by all 6 Navigate commands
        assert_eq!(results[first_non_current].category, CommandCategory::Navigate);
        let nav_count = results
            .iter()
            .filter(|c| c.category == CommandCategory::Navigate)
            .count();
        assert_eq!(nav_count, 6);
    }

    #[test]
    fn punctuation_tolerant_and_multi_token_aliases_find_gpt_6_3_astra() {
        let state = PlaygroundState::new(false);

        for query in [
            "astra 63",
            "6.3 astra",
            "gpt-6.3-astra",
            "GPT 6.3",
            "openai 63",
        ] {
            let results = filter_commands(&state, query);
            assert!(
                !results.is_empty(),
                "expected match for query '{query}'"
            );
            assert_eq!(
                results[0].action,
                PaletteAction::SelectModel {
                    cli_model_id: "gpt-6.3-astra".into()
                },
                "expected GPT-6.3 Astra to rank first for '{query}', got {:?}",
                results[0].title
            );
        }
    }

    #[test]
    fn exact_and_prefix_matches_outrank_substring_matches() {
        let state = PlaygroundState::new(false);
        let results = filter_commands(&state, "paper");
        assert!(!results.is_empty());
        assert_eq!(
            results[0].action,
            PaletteAction::SetSurfaceTheme(SurfaceTheme::PaperLight)
        );

        let nav_results = filter_commands(&state, "layout");
        assert!(!nav_results.is_empty());
        assert_eq!(
            nav_results[0].action,
            PaletteAction::SwitchTab(PlaygroundTab::Layout)
        );
    }

    #[test]
    fn empty_results_state_and_selection_navigation() {
        let state = PlaygroundState::new(false);
        let mut pal = CommandPaletteState::default();
        pal.open();

        let empty = filter_commands(&state, "zzzz-no-such-command-999");
        assert!(empty.is_empty());
        assert!(pal.selected_command(&empty).is_none());
        assert_eq!(pal.move_selection(1, &empty), None);

        // Changing query resets selection to 0
        let all = filter_commands(&state, "");
        assert!(all.len() > 5);
        pal.move_selection(3, &all);
        assert_eq!(pal.selected_index, 3);

        assert!(pal.set_query("theme"));
        assert_eq!(pal.selected_index, 0);
        assert_eq!(pal.selected_id, None);
    }

    #[test]
    fn selection_wraps_and_scroll_math_keeps_row_in_view() {
        let state = PlaygroundState::new(false);
        let all = filter_commands(&state, "");
        let mut pal = CommandPaletteState::default();
        pal.open();

        // Moving up from 0 wraps to last item
        let last = pal.move_selection(-1, &all).unwrap();
        assert_eq!(last, all.len() - 1);
        // Moving down from last wraps back to 0
        let first = pal.move_selection(1, &all).unwrap();
        assert_eq!(first, 0);

        // Scroll math keeps bottom row in view and scrolls back to top for row 0
        let viewport_h = 200.0;
        let scroll_bottom = compute_scroll_y_for_row(last, all.len(), 0.0, viewport_h);
        assert!(scroll_bottom < 0.0, "expected negative scroll offset for last row");

        let scroll_top = compute_scroll_y_for_row(0, all.len(), scroll_bottom, viewport_h);
        assert_eq!(scroll_top, 0.0);
    }

    #[test]
    fn selection_stays_stable_when_background_activity_demo_advances() {
        let mut state = PlaygroundState::new(false);
        let _ = state.switch_tab(PlaygroundTab::Activity);
        let mut pal = CommandPaletteState::default();
        pal.open();

        let before = filter_commands(&state, "");
        // Select "activity:toggle-playback" (Pause Activity Playback)
        let idx = before
            .iter()
            .position(|c| c.id == "activity:toggle-playback")
            .unwrap();
        pal.selected_index = idx;
        pal.selected_id = Some(before[idx].id.clone());

        // Advance activity all the way to completion (label changes Pause -> Replay)
        let play_gen = state.activity.playback_gen;
        for _ in 0..40 {
            let _ = state.activity.tick(play_gen, 500, false);
        }

        let after = filter_commands(&state, "");
        let selected = pal.selected_command(&after).expect("selection preserved");
        assert_eq!(selected.id, "activity:toggle-playback");
        assert_eq!(selected.title, "Replay Activity Timeline");
        assert_eq!(selected.shortcut, Some("Space"));
        assert_eq!(selected.action, PaletteAction::ToggleActivityPlayback);
    }

    #[test]
    fn layout_focus_mode_command_copy_has_no_conflicting_esc_or_current_badge() {
        let mut state = PlaygroundState::new(false);
        let _ = state.switch_tab(PlaygroundTab::Layout);

        let before = filter_commands(&state, "");
        let enter = before
            .iter()
            .find(|c| c.id == "layout:toggle-focus")
            .expect("focus command present");
        assert_eq!(enter.title, "Enter Layout Focus Mode");
        assert_eq!(enter.subtitle.as_deref(), Some("Hide side panes, keep widths"));
        assert_eq!(enter.shortcut, None);
        assert!(!enter.is_current);

        state.layout.toggle_focus();
        assert!(state.layout.focus_mode);

        let in_focus = filter_commands(&state, "");
        let exit = in_focus
            .iter()
            .find(|c| c.id == "layout:toggle-focus")
            .expect("exit focus command present");
        assert_eq!(exit.title, "Exit Layout Focus Mode");
        assert_eq!(
            exit.subtitle.as_deref(),
            Some("Restore previous pane visibility")
        );
        assert_eq!(exit.shortcut, None, "Esc must not contradict modal footer Esc Close");
        assert!(!exit.is_current, "toggle/exit action must not display Current badge");

        // Regular Layout Esc still exits Focus Mode when palette is closed.
        assert!(state.handle_escape());
        assert!(!state.layout.focus_mode);
        assert!(state.layout.left_visible);
        assert!(state.layout.right_visible);
    }

    #[test]
    fn activity_playback_command_label_tracks_playing_paused_and_completed() {
        let mut state = PlaygroundState::new(false);
        let _ = state.switch_tab(PlaygroundTab::Activity);

        let playing = filter_commands(&state, "");
        let cmd_playing = playing
            .iter()
            .find(|c| c.id == "activity:toggle-playback")
            .unwrap();
        assert_eq!(cmd_playing.title, "Pause Activity Playback");
        assert!(!cmd_playing.is_current);

        // Pause
        assert!(state.toggle_activity_playback().is_none());
        let paused = filter_commands(&state, "");
        let cmd_paused = paused
            .iter()
            .find(|c| c.id == "activity:toggle-playback")
            .unwrap();
        assert_eq!(cmd_paused.title, "Resume Activity Playback");
        assert!(!cmd_paused.is_current);

        // Resume and tick to completion
        let play_gen = state.toggle_activity_playback().expect("resumed");
        for _ in 0..40 {
            let _ = state.activity.tick(play_gen, 500, false);
        }
        assert_eq!(
            state.activity.playback,
            crate::activity::PlaybackState::Completed
        );
        let completed = filter_commands(&state, "");
        let cmd_completed = completed
            .iter()
            .find(|c| c.id == "activity:toggle-playback")
            .unwrap();
        assert_eq!(cmd_completed.title, "Replay Activity Timeline");
        assert_eq!(cmd_completed.shortcut, Some("Space"));
        assert!(!cmd_completed.is_current);
        assert!(
            !completed.iter().any(|c| c.id == "activity:replay"),
            "duplicate replay command must not appear at completion"
        );
        assert_eq!(
            completed
                .iter()
                .filter(|c| c.category == CommandCategory::CurrentTab
                    && c.title.contains("Replay"))
                .count(),
            1
        );
    }

    #[test]
    fn activity_replay_and_restart_queries_rank_restart_while_active_and_single_replay_when_completed() {
        let mut state = PlaygroundState::new(false);
        let _ = state.switch_tab(PlaygroundTab::Activity);

        // While playing: both Pause and explicit Replay/Restart exist; replay/restart rank RestartActivity first.
        let playing_all = filter_commands(&state, "");
        assert!(playing_all.iter().any(|c| c.id == "activity:toggle-playback"));
        assert!(playing_all.iter().any(|c| c.id == "activity:replay"));
        for query in ["replay", "restart"] {
            let results = filter_commands(&state, query);
            assert!(!results.is_empty(), "expected match for '{query}' while playing");
            assert_eq!(
                results[0].action,
                PaletteAction::RestartActivity,
                "expected RestartActivity to rank first for '{query}' while playing, got {:?}",
                results[0].title
            );
            assert_eq!(results[0].id, "activity:replay");
        }

        // While paused: both Resume and explicit Replay/Restart exist; replay/restart rank RestartActivity first.
        assert!(state.toggle_activity_playback().is_none());
        let paused_all = filter_commands(&state, "");
        assert!(paused_all.iter().any(|c| c.id == "activity:toggle-playback"));
        assert!(paused_all.iter().any(|c| c.id == "activity:replay"));
        for query in ["replay", "restart"] {
            let results = filter_commands(&state, query);
            assert!(!results.is_empty(), "expected match for '{query}' while paused");
            assert_eq!(
                results[0].action,
                PaletteAction::RestartActivity,
                "expected RestartActivity to rank first for '{query}' while paused, got {:?}",
                results[0].title
            );
            assert_eq!(results[0].id, "activity:replay");
        }

        // When completed: only a single 'Replay Activity Timeline' command with Space hint exists,
        // and both 'replay' and 'restart' rank it first.
        let play_gen = state.toggle_activity_playback().expect("resumed");
        for _ in 0..40 {
            let _ = state.activity.tick(play_gen, 500, false);
        }
        assert_eq!(
            state.activity.playback,
            crate::activity::PlaybackState::Completed
        );
        for query in ["replay", "restart"] {
            let results = filter_commands(&state, query);
            assert!(!results.is_empty(), "expected match for '{query}' when completed");
            assert_eq!(results[0].id, "activity:toggle-playback");
            assert_eq!(results[0].title, "Replay Activity Timeline");
            assert_eq!(results[0].shortcut, Some("Space"));
            assert_eq!(results[0].action, PaletteAction::ToggleActivityPlayback);
            assert!(
                !results.iter().any(|c| c.id == "activity:replay"),
                "no duplicate activity:replay when completed"
            );
        }
    }

    #[test]
    fn current_badge_reserved_for_selected_options_only() {
        let mut state = PlaygroundState::new(false);
        state.reduced_motion_override = Some(true);
        state.motion_preview_open = true;

        for tab in [
            PlaygroundTab::Composer,
            PlaygroundTab::Activity,
            PlaygroundTab::Conversation,
            PlaygroundTab::Components,
            PlaygroundTab::Layout,
            PlaygroundTab::Theme,
        ] {
            let _ = state.switch_tab(tab);
            if tab == PlaygroundTab::Layout {
                state.layout.toggle_focus();
            }
            if tab == PlaygroundTab::Conversation {
                state
                    .conversation
                    .toggle_code_folded(crate::conversation::WEBHOOK_RETRY_CODE_ID);
            }
            let cmds = filter_commands(&state, "");
            for cmd in &cmds {
                if cmd.is_current {
                    assert!(
                        matches!(
                            cmd.action,
                            PaletteAction::SwitchTab(_)
                                | PaletteAction::SelectModel { .. }
                                | PaletteAction::SetSurfaceTheme(_)
                                | PaletteAction::SetAnimationFeel(_)
                        ),
                        "unexpected Current badge on non-option command '{}' ({:?})",
                        cmd.title,
                        cmd.action
                    );
                }
            }
            // Verify each selected option family still gets exactly one Current badge (surface themes when not dirty)
            assert_eq!(
                cmds.iter()
                    .filter(|c| c.is_current && matches!(c.action, PaletteAction::SwitchTab(_)))
                    .count(),
                1
            );
            assert_eq!(
                cmds.iter()
                    .filter(|c| c.is_current && matches!(c.action, PaletteAction::SelectModel { .. }))
                    .count(),
                1
            );
            assert_eq!(
                cmds.iter()
                    .filter(|c| c.is_current && matches!(c.action, PaletteAction::SetSurfaceTheme(_)))
                    .count(),
                1
            );
            assert_eq!(
                cmds.iter()
                    .filter(|c| c.is_current && matches!(c.action, PaletteAction::SetAnimationFeel(_)))
                    .count(),
                1
            );
        }
    }

    #[test]
    fn scope_gates_contextual_actions_and_protects_dirty_theme_draft() {
        let mut state = PlaygroundState::new(false);

        // Clean state on Composer: surface themes present, Theme apply/revert absent, Layout actions absent
        let composer_cmds = filter_commands(&state, "");
        assert!(composer_cmds
            .iter()
            .any(|c| matches!(c.action, PaletteAction::SetSurfaceTheme(SurfaceTheme::PaperLight))));
        assert!(!composer_cmds
            .iter()
            .any(|c| matches!(c.action, PaletteAction::ApplyThemeDraft | PaletteAction::RevertThemeDraft)));
        assert!(!composer_cmds
            .iter()
            .any(|c| matches!(c.action, PaletteAction::ToggleLayoutFocus)));

        // Dirty Theme Studio draft: surface themes omitted, Apply & Revert exposed, Theme tab still present
        state.theme_studio.select_preset("#3B82F6");
        assert!(state.theme_studio.is_dirty(&state.appearance));

        let dirty_cmds = filter_commands(&state, "");
        assert!(
            !dirty_cmds
                .iter()
                .any(|c| matches!(c.action, PaletteAction::SetSurfaceTheme(_))),
            "surface theme commands must be omitted while Theme Studio draft is dirty"
        );
        assert!(dirty_cmds
            .iter()
            .any(|c| c.action == PaletteAction::ApplyThemeDraft));
        assert!(dirty_cmds
            .iter()
            .any(|c| c.action == PaletteAction::RevertThemeDraft));
        assert!(dirty_cmds
            .iter()
            .any(|c| c.action == PaletteAction::SwitchTab(PlaygroundTab::Theme)));

        // Invalid hex in Theme Studio: Apply hidden (not meaningful), Revert still available
        state.theme_studio.set_hex_input("#GGGGGG");
        let invalid_cmds = filter_commands(&state, "");
        assert!(!invalid_cmds
            .iter()
            .any(|c| c.action == PaletteAction::ApplyThemeDraft));
        assert!(invalid_cmds
            .iter()
            .any(|c| c.action == PaletteAction::RevertThemeDraft));
    }

    #[test]
    fn forbidden_actions_are_never_exposed() {
        let mut state = PlaygroundState::new(false);
        for tab in [
            PlaygroundTab::Composer,
            PlaygroundTab::Activity,
            PlaygroundTab::Conversation,
            PlaygroundTab::Components,
            PlaygroundTab::Layout,
            PlaygroundTab::Theme,
        ] {
            let _ = state.switch_tab(tab);
            let cmds = filter_commands(&state, "");
            for cmd in cmds {
                let lower = cmd.title.to_lowercase();
                assert!(!lower.contains("reset"), "no destructive reset in palette: {}", cmd.title);
                assert!(!lower.contains("send"), "no send in palette: {}", cmd.title);
                assert!(!lower.contains("approve"), "no approval in palette: {}", cmd.title);
                assert!(!lower.contains("copy"), "no clipboard in palette: {}", cmd.title);
            }
        }
    }

    #[test]
    fn conversation_review_commands_respect_aliases_and_hide_transcript_actions_while_reviewing() {
        let mut state = PlaygroundState::new(false);

        // Not exposed on Composer
        let composer_cmds = filter_commands(&state, "diff");
        assert!(!composer_cmds
            .iter()
            .any(|c| c.action == PaletteAction::ToggleChangesReview));

        // On Conversation (transcript view): "Review changes" found via diff/review/changes aliases
        let _ = state.switch_tab(PlaygroundTab::Conversation);
        for query in ["diff", "review", "changes"] {
            let matches = filter_commands(&state, query);
            assert!(
                matches
                    .iter()
                    .any(|c| c.title == "Review changes"
                        && c.action == PaletteAction::ToggleChangesReview),
                "query '{query}' should match 'Review changes'"
            );
        }

        // Open Changes review: "Back to conversation" replaces "Review changes",
        // and hidden transcript actions are excluded from the palette catalog.
        assert!(state.open_changes_review());
        let review_all = filter_commands(&state, "");
        assert!(review_all
            .iter()
            .any(|c| c.title == "Back to conversation"
                && c.action == PaletteAction::ToggleChangesReview));
        assert!(!review_all
            .iter()
            .any(|c| matches!(
                c.action,
                PaletteAction::ScrollConversationLatest
                    | PaletteAction::ScrollConversationEarlier
                    | PaletteAction::ToggleConversationCodeFold
                    | PaletteAction::ReplayConversation
            )));

        for query in ["diff", "review", "changes", "back"] {
            let matches = filter_commands(&state, query);
            assert!(
                matches
                    .iter()
                    .any(|c| c.title == "Back to conversation"
                        && c.action == PaletteAction::ToggleChangesReview),
                "query '{query}' should match 'Back to conversation' while reviewing"
            );
        }
    }
}
