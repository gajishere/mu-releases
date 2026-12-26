use std::ops::Range;

use gpui_kit::Keystroke;

use crate::config::{AnimationFeel, AppearanceSettings, Surface, SurfaceTheme, UiDensity};
use crate::model::{ModelTemplate, Provider};
use crate::ui::palette::{ACCENT_PRESETS, parse_hex_rgb};

/// Visual row pitch constants shared between the renderer and keyboard scroll-into-view math.
pub const PALETTE_ROW_HEIGHT_PX: f32 = 36.0;
pub const PALETTE_ROW_GAP_PX: f32 = 2.0;
pub const PALETTE_LIST_PAD_Y_PX: f32 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandCategory {
    Action,
    Template,
    Session,
    Theme,
    Accent,
    Density,
    Motion,
}

impl CommandCategory {
    /// Empty-query ordering tier:
    /// actions -> templates -> sessions -> surface theme -> accent -> density -> motion.
    pub fn empty_order_tier(self) -> u8 {
        match self {
            CommandCategory::Action => 0,
            CommandCategory::Template => 1,
            CommandCategory::Session => 2,
            CommandCategory::Theme => 3,
            CommandCategory::Accent => 4,
            CommandCategory::Density => 5,
            CommandCategory::Motion => 6,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    ApplyTemplate { template_id: String },
    ToggleInspector,
    ToggleActivityTimeline,
    SaveTemplate,
    ReviewDiff,
    NewResearch,
    OpenResearch,
    StartResearch,
    ToggleLiveView,
    ToggleFiles,
    ToggleVoice,
    ToggleBypassPermissions,
    ToggleTerminal,
    PasteImage,
    WorktreeFiles,
    CompactContext,
    ExportMarkdown,
    ResetContext,
    PickWorkdir,
    NewSession,
    NewChat,
    OpenSettings,
    OpenThemeStudio,
    OpenConfigFolder,
    OpenCrashLog,
    QuitApp,
    RestartApp,
    OpenBots,
    OpenSetup,
    ToggleLeanClaude,
    RenameSession,
    TogglePinSession,
    ToggleArchiveSession,
    ToggleShowArchived,
    SwitchSession { session_id: String },
    SetSurfaceTheme(SurfaceTheme),
    /// The user's own background color, with its picker in Settings.
    CustomSurface,
    SetAccentHex(String),
    SetDensity(UiDensity),
    ResetSessionsWidth,
    ToggleFocus,
    ResetInspectorWidth,
    SetAnimationFeel(AnimationFeel),
    StopRun,
    NextSession,
    NextWaiting,
    PrevSession,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    FindInChat,
    ShowShortcuts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandIcon {
    Action,
    Template,
    Session,
    Chat,
    Palette,
    AccentSwatch(u32),
    Layout,
    Motion,
    Terminal,
    Browser,
    Files,
    Mic,
    Image,
    Folder,
    Settings,
    Review,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteCommand {
    /// Stable identifier used to preserve selection across background updates.
    pub id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub category: CommandCategory,
    pub category_tag: &'static str,
    pub shortcut: Option<&'static str>,
    pub is_current: bool,
    pub accent_title: bool,
    pub icon: CommandIcon,
    pub keywords: Vec<String>,
    pub action: PaletteAction,
    /// Original deterministic order in the catalog.
    pub catalog_order: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaletteCatalogKey {
    pub session_count: usize,
    pub template_count: usize,
    pub active_session_idx: usize,
    pub active_session_pinned: bool,
    pub active_session_archived: bool,
    pub show_archived: bool,
}

/// Frozen palette content kept rendered during a Fluid close transition.
#[derive(Debug, Clone)]
pub struct PaletteCloseSnapshot {
    pub query: String,
    pub results: Vec<PaletteCommand>,
    pub selected_index: usize,
}

#[derive(Debug, Clone, Default)]
pub struct CommandPaletteState {
    pub query: String,
    pub selected_index: usize,
    pub selected_id: Option<String>,
    pub swallow_held_enter: bool,
    catalog_key: Option<PaletteCatalogKey>,
    cached_catalog: Vec<PaletteCommand>,
    cached_query: Option<String>,
    cached_results: Vec<PaletteCommand>,
}

impl CommandPaletteState {
    pub fn open(&mut self) {
        self.query.clear();
        self.selected_index = 0;
        self.selected_id = None;
        self.catalog_key = None;
        self.cached_catalog.clear();
        self.cached_query = None;
        self.cached_results.clear();
    }

    pub fn close(&mut self) {
        self.query.clear();
        self.selected_index = 0;
        self.selected_id = None;
        self.catalog_key = None;
        self.cached_catalog.clear();
        self.cached_query = None;
        self.cached_results.clear();
    }

    /// Captures the current filtered results and selection before [`close`](Self::close)
    /// clears them, so a Fluid exit animation can keep the last frame visible while fading out.
    pub fn close_snapshot(&mut self) -> PaletteCloseSnapshot {
        self.ensure_filtered();
        self.sync_cached_selection();
        PaletteCloseSnapshot {
            query: self.query.clone(),
            results: self.cached_results.clone(),
            selected_index: self.selected_index,
        }
    }

    pub fn clear_held_enter(&mut self) {
        self.swallow_held_enter = false;
    }

    pub fn release_held_enter_on_key_up(&mut self, ks: &Keystroke) {
        if ks.key.eq_ignore_ascii_case("enter") {
            self.swallow_held_enter = false;
        }
    }

    /// Clears the held-Enter latch on any non-Enter key-down so a missed Enter key-up
    /// (e.g. delivered to an OS dialog) cannot stick and swallow a future Enter.
    pub fn release_held_enter_on_non_enter_key_down(&mut self, ks: &Keystroke) {
        // A bare modifier must not clear it, or Ctrl pressed during a held Enter would submit.
        let modifier = ["control", "shift", "alt", "platform", "function"]
            .contains(&ks.key.to_ascii_lowercase().as_str());
        if self.swallow_held_enter && !modifier && !ks.key.eq_ignore_ascii_case("enter") {
            self.swallow_held_enter = false;
        }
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
        self.cached_query = None;
        true
    }

    pub fn needs_catalog_rebuild(&self, key: PaletteCatalogKey) -> bool {
        self.catalog_key != Some(key)
    }

    pub fn set_catalog(&mut self, key: PaletteCatalogKey, catalog: Vec<PaletteCommand>) {
        self.catalog_key = Some(key);
        self.cached_catalog = catalog;
        self.cached_query = None;
        self.ensure_filtered();
    }

    pub fn ensure_filtered(&mut self) {
        if self.cached_query.as_deref() == Some(self.query.as_str()) {
            return;
        }
        self.cached_results = filter_catalog(self.cached_catalog.clone(), &self.query);
        self.cached_query = Some(self.query.clone());
    }

    pub fn cached_results(&self) -> &[PaletteCommand] {
        &self.cached_results
    }

    pub fn sync_cached_selection(&mut self) {
        sync_selection_inner(
            &mut self.selected_index,
            &mut self.selected_id,
            &self.cached_results,
        );
    }

    pub fn move_cached_selection(&mut self, delta: isize) -> Option<usize> {
        move_selection_inner(
            &mut self.selected_index,
            &mut self.selected_id,
            delta,
            &self.cached_results,
        )
    }

    pub fn selected_cached_command(&mut self) -> Option<PaletteCommand> {
        self.sync_cached_selection();
        self.cached_results.get(self.selected_index).cloned()
    }

    /// Reconciles `selected_index` and `selected_id` against the current filtered results.
    /// Keeps selection pinned to the same stable `selected_id` if background state updates
    /// while the palette is open and the query has not changed.
    #[cfg(test)]
    pub fn sync_selection(&mut self, results: &[PaletteCommand]) {
        sync_selection_inner(&mut self.selected_index, &mut self.selected_id, results);
    }

    /// Moves selection up (`delta < 0`) or down (`delta > 0`) with wrap-around.
    /// Returns the newly selected index if results are non-empty.
    #[cfg(test)]
    pub fn move_selection(&mut self, delta: isize, results: &[PaletteCommand]) -> Option<usize> {
        move_selection_inner(
            &mut self.selected_index,
            &mut self.selected_id,
            delta,
            results,
        )
    }

    /// Returns the currently selected command after reconciling against `results`.
    #[cfg(test)]
    pub fn selected_command<'a>(
        &mut self,
        results: &'a [PaletteCommand],
    ) -> Option<&'a PaletteCommand> {
        self.sync_selection(results);
        results.get(self.selected_index)
    }
}

fn sync_selection_inner(
    selected_index: &mut usize,
    selected_id: &mut Option<String>,
    results: &[PaletteCommand],
) {
    if results.is_empty() {
        *selected_index = 0;
        *selected_id = None;
        return;
    }

    if let Some(ref wanted_id) = *selected_id {
        if let Some(pos) = results.iter().position(|cmd| &cmd.id == wanted_id) {
            *selected_index = pos;
            return;
        }
    }

    let clamped = (*selected_index).min(results.len() - 1);
    *selected_index = clamped;
    *selected_id = Some(results[clamped].id.clone());
}

fn move_selection_inner(
    selected_index: &mut usize,
    selected_id: &mut Option<String>,
    delta: isize,
    results: &[PaletteCommand],
) -> Option<usize> {
    let len = results.len();
    if len == 0 {
        *selected_index = 0;
        *selected_id = None;
        return None;
    }

    sync_selection_inner(selected_index, selected_id, results);
    let next = if delta >= 0 {
        (*selected_index + (delta as usize % len)) % len
    } else {
        let step = (-delta) as usize % len;
        (*selected_index + len - step) % len
    };
    *selected_index = next;
    *selected_id = Some(results[next].id.clone());
    Some(next)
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

/// The rows that can be seen at this scroll offset, and one more on either side. `pitch` is from one
/// row to the next as the screen has it: at 125 % that is 37.6 px, not 38.
pub fn palette_rows_in_view(total_rows: usize, offset_y: f32, viewport_height: f32, pitch: f32) -> Range<usize> {
    let max_scroll = (PALETTE_LIST_PAD_Y_PX * 2.0 + total_rows as f32 * pitch - viewport_height).max(0.0);
    let top = (-offset_y).clamp(0.0, max_scroll) - PALETTE_LIST_PAD_Y_PX;
    let first = ((top / pitch).floor() - 1.0).max(0.0) as usize;
    let last = ((top + viewport_height) / pitch).ceil() as usize + 1;
    first.min(total_rows)..last.min(total_rows)
}

/// Input flags for pure keystroke routing in `MuApp`'s `intercept_keystrokes`.
/// Additional overlay/popup features (such as composer suggestions) can add fields here
/// and handle them in `route_keystroke` without duplicating the interceptor wiring.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyRouteContext {
    pub palette_open: bool,
    pub suggestions_open: bool,
    pub composer_focused: bool,
    pub composer_composing: bool,
    pub is_held: bool,
    pub swallow_held_enter: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyRouteDecision {
    PassThrough,
    Swallow,
    PaletteDismiss,
    PaletteMoveSelection(isize),
    PaletteExecuteSelected,
    SuggestionsDismiss,
    SuggestionsMoveSelection(i32),
    SuggestionsAcceptWithEnter,
    SuggestionsCompleteWithTab,
    SuggestionsBlockSubmit,
}

fn is_palette_input_ctrl_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "a" | "c" | "v" | "x" | "z" | "y" | "backspace" | "delete" | "left" | "right"
    )
}

/// Pure keystroke routing decision used by `MuApp`'s `intercept_keystrokes` handler.
pub fn route_keystroke(ks: &Keystroke, ctx: KeyRouteContext) -> KeyRouteDecision {
    let mods = ks.modifiers;

    // While the held-Enter latch is armed (until Enter key-up), consume every Enter key-down
    // regardless of modifiers so holding Enter + pressing Ctrl cannot submit behind the scenes.
    if ctx.swallow_held_enter && ks.key.eq_ignore_ascii_case("enter") {
        return KeyRouteDecision::Swallow;
    }

    if ctx.palette_open {
        if mods.control
            && !mods.alt
            && !mods.platform
            && !mods.shift
            && ks.key.eq_ignore_ascii_case("k")
        {
            return KeyRouteDecision::PaletteDismiss;
        }
        if ks.key.eq_ignore_ascii_case("escape") {
            return KeyRouteDecision::PaletteDismiss;
        }
        if ks.key.eq_ignore_ascii_case("tab") {
            return KeyRouteDecision::Swallow;
        }
        if ks.key.eq_ignore_ascii_case("up") && !mods.control && !mods.alt && !mods.platform {
            return KeyRouteDecision::PaletteMoveSelection(-1);
        }
        if ks.key.eq_ignore_ascii_case("down") && !mods.control && !mods.alt && !mods.platform {
            return KeyRouteDecision::PaletteMoveSelection(1);
        }
        if ks.key.eq_ignore_ascii_case("enter") && !mods.control && !mods.alt && !mods.platform {
            if ctx.is_held {
                return KeyRouteDecision::Swallow;
            }
            return KeyRouteDecision::PaletteExecuteSelected;
        }
        if mods.control || mods.alt || mods.platform {
            let primary_mod = (mods.control ^ mods.platform) && !mods.alt;
            if primary_mod && is_palette_input_ctrl_key(&ks.key) {
                return KeyRouteDecision::PassThrough;
            }
            return KeyRouteDecision::Swallow;
        }
        return KeyRouteDecision::PassThrough;
    }

    // Composer inline suggestions (only when palette is closed, composer has focus,
    // and no IME composition is active).
    // Ctrl+K passes through so the command palette opens and closes suggestions.
    if ctx.suggestions_open && ctx.composer_focused && !ctx.composer_composing {
        if mods.control
            && !mods.alt
            && !mods.platform
            && !mods.shift
            && ks.key.eq_ignore_ascii_case("k")
        {
            return KeyRouteDecision::PassThrough;
        }
        if ks.key.eq_ignore_ascii_case("escape") {
            return KeyRouteDecision::SuggestionsDismiss;
        }
        if ks.key.eq_ignore_ascii_case("up")
            && !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.shift
        {
            return KeyRouteDecision::SuggestionsMoveSelection(-1);
        }
        if ks.key.eq_ignore_ascii_case("down")
            && !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.shift
        {
            return KeyRouteDecision::SuggestionsMoveSelection(1);
        }
        if ks.key.eq_ignore_ascii_case("tab")
            && !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.shift
        {
            return KeyRouteDecision::SuggestionsCompleteWithTab;
        }
        if ks.key.eq_ignore_ascii_case("enter") {
            if mods.shift && !mods.control && !mods.alt && !mods.platform {
                return KeyRouteDecision::PassThrough;
            }
            if mods.control && !mods.alt && !mods.platform {
                return KeyRouteDecision::SuggestionsBlockSubmit;
            }
            if !mods.control && !mods.alt && !mods.platform && !mods.shift {
                return KeyRouteDecision::SuggestionsAcceptWithEnter;
            }
        }
    }

    KeyRouteDecision::PassThrough
}

#[derive(Debug, Clone)]
pub struct PaletteSessionItem<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub working_dir: &'a str,
    pub branch: &'a str,
    pub is_current: bool,
}

pub struct PaletteCatalogContext<'a> {
    pub templates: &'a [ModelTemplate],
    pub sessions: Vec<PaletteSessionItem<'a>>,
    pub appearance: &'a AppearanceSettings,
    pub active_session_pinned: bool,
    pub active_session_archived: bool,
    pub show_archived: bool,
}

fn provider_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Anthropic => "Anthropic",
        Provider::Google => "Google",
        Provider::OpenAI => "OpenAI",
        Provider::XAi => "xAI",
    }
}

fn folder_basename(path: &str) -> Option<&str> {
    let trimmed = path.trim().trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return None;
    }
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|part| !part.is_empty())
}

/// Builds the full production command palette catalog.
pub fn build_catalog(ctx: &PaletteCatalogContext<'_>) -> Vec<PaletteCommand> {
    let mut cmds = Vec::new();
    let mut order: usize = 0;
    let mut push = |mut cmd: PaletteCommand| {
        cmd.catalog_order = order;
        order += 1;
        cmds.push(cmd);
    };

    // 1. Core workspace actions.
    let static_actions: [(&str, &str, Option<&str>, CommandIcon, bool, &[&str], PaletteAction);
        32] = [
        (
            "cmd:toggle-inspector",
            "Toggle Workspace Inspector",
            Some("Ctrl+I"),
            CommandIcon::Layout,
            false,
            &["inspector", "sidebar", "panel", "nodes", "models"],
            PaletteAction::ToggleInspector,
        ),
        (
            "cmd:toggle-activity",
            "Toggle Activity timeline",
            None,
            CommandIcon::Motion,
            false,
            &["activity", "timeline", "lanes", "tools", "workers", "trace"],
            PaletteAction::ToggleActivityTimeline,
        ),
        (
            "cmd:save-tpl",
            "Save current model chain as template…",
            Some("+ New"),
            CommandIcon::Template,
            false,
            &["save", "template", "chain", "preset", "setup"],
            PaletteAction::SaveTemplate,
        ),
        (
            "cmd:review-diff",
            "Run independent review on current git diff",
            Some("Reviewer"),
            CommandIcon::Review,
            false,
            &["review", "diff", "git", "changes", "audit"],
            PaletteAction::ReviewDiff,
        ),
        (
            "cmd:research-new",
            "New research…",
            Some("/research"),
            CommandIcon::Review,
            false,
            &["research", "investigate", "report", "sources", "deep"],
            PaletteAction::NewResearch,
        ),
        (
            "cmd:research-open",
            "Open this session's research",
            Some("/research view"),
            CommandIcon::Review,
            false,
            &["research", "report", "plan", "sources", "view"],
            PaletteAction::OpenResearch,
        ),
        (
            "cmd:research-start",
            "Start the research plan",
            Some("/research start"),
            CommandIcon::Review,
            false,
            &["research", "start", "plan", "run"],
            PaletteAction::StartResearch,
        ),
        (
            "cmd:toggle-live",
            "Toggle Live Browser & Desktop View",
            Some("Ctrl+Shift+L"),
            CommandIcon::Browser,
            false,
            &["live", "browser", "preview", "desktop", "web"],
            PaletteAction::ToggleLiveView,
        ),
        (
            "cmd:toggle-files",
            "Toggle File Explorer & Code Previewer",
            Some("Ctrl+E"),
            CommandIcon::Files,
            false,
            &["files", "explorer", "tree", "code", "preview"],
            PaletteAction::ToggleFiles,
        ),
        (
            "cmd:toggle-voice",
            "Start Voice-to-Prompt dictation",
            Some("Ctrl+Shift+M"),
            CommandIcon::Mic,
            false,
            &["voice", "mic", "dictation", "speech", "audio"],
            PaletteAction::ToggleVoice,
        ),
        (
            "cmd:toggle-bypass",
            "Toggle Bypass Permissions mode",
            Some("Safety"),
            CommandIcon::Action,
            false,
            &["bypass", "permissions", "safety", "approve", "auto"],
            PaletteAction::ToggleBypassPermissions,
        ),
        (
            "cmd:toggle-term",
            "Toggle interactive multi-tab terminal",
            Some("Ctrl+J"),
            CommandIcon::Terminal,
            false,
            &["terminal", "shell", "powershell", "console", "pty"],
            PaletteAction::ToggleTerminal,
        ),
        (
            "cmd:paste-img",
            "Attach image from clipboard",
            Some("Ctrl+Shift+V"),
            CommandIcon::Image,
            false,
            &["paste", "image", "clipboard", "screenshot", "attach"],
            PaletteAction::PasteImage,
        ),
        (
            "cmd:worktree-files",
            "Choose the files workers get in their worktrees",
            None,
            CommandIcon::Files,
            false,
            &["worktree", "include", "env", "node_modules", "ignored", "copy", "worker"],
            PaletteAction::WorktreeFiles,
        ),
        (
            "cmd:compact-ctx",
            "Compact conversation context (save tokens)",
            Some("/compact"),
            CommandIcon::Action,
            false,
            &["compact", "context", "tokens", "summarize", "memory"],
            PaletteAction::CompactContext,
        ),
        (
            "cmd:export-md",
            "Export session to Markdown & copy",
            Some("/export"),
            CommandIcon::Action,
            false,
            &["export", "markdown", "copy", "transcript", "share"],
            PaletteAction::ExportMarkdown,
        ),
        (
            "cmd:reset-ctx",
            "Reset conversation memory (fresh context window)",
            Some("Memory"),
            CommandIcon::Action,
            false,
            &["reset", "clear", "memory", "context", "fresh"],
            PaletteAction::ResetContext,
        ),
        (
            "cmd:workdir",
            "Pick session working folder (Explorer)…",
            Some("Repo"),
            CommandIcon::Folder,
            false,
            &["workdir", "folder", "directory", "repo", "workspace"],
            PaletteAction::PickWorkdir,
        ),
        (
            "cmd:new-sess",
            "Create new session (Folder or No Folder)",
            Some("Ctrl+N"),
            CommandIcon::Session,
            false,
            &["new", "session", "create", "chat", "thread"],
            PaletteAction::NewSession,
        ),
        (
            "cmd:new-chat",
            "New chat (one model, no project)",
            Some("Ctrl+Shift+N"),
            CommandIcon::Chat,
            false,
            &["new", "chat", "ask", "question", "math", "talk"],
            PaletteAction::NewChat,
        ),
        (
            "cmd:open-set",
            "Open Settings",
            Some("Ctrl+,"),
            CommandIcon::Settings,
            false,
            &["settings", "preferences", "config", "options"],
            PaletteAction::OpenSettings,
        ),
        (
            "cmd:theme-studio",
            "Open Theme Studio",
            None,
            CommandIcon::Settings,
            false,
            &["theme", "look", "background", "wallpaper", "colors", "font", "appearance"],
            PaletteAction::OpenThemeStudio,
        ),
        (
            "cmd:open-config-folder",
            "Open config folder",
            None,
            CommandIcon::Settings,
            false,
            &["config", "folder", "directory", "explorer", "files", "data"],
            PaletteAction::OpenConfigFolder,
        ),
        (
            "cmd:open-crash-log",
            "Open crash log",
            None,
            CommandIcon::Settings,
            false,
            &["crash", "log", "error", "report", "debug"],
            PaletteAction::OpenCrashLog,
        ),
        (
            "cmd:bots",
            "Bots",
            None,
            CommandIcon::Settings,
            false,
            &["bot", "bots", "cat", "neko", "pet", "mascot", "assistant", "desktop", "watch", "sleep", "routine"],
            PaletteAction::OpenBots,
        ),
        (
            "cmd:setup",
            "Set up mu again",
            None,
            CommandIcon::Settings,
            false,
            &["setup", "set up", "wizard", "first run", "welcome", "install", "sign in", "login", "plans", "providers"],
            PaletteAction::OpenSetup,
        ),
        (
            "cmd:lean-claude",
            "Switch Claude between Lean and Full",
            None,
            CommandIcon::Settings,
            false,
            &["lean", "full", "claude", "tokens", "skills", "mcp", "fast", "mode"],
            PaletteAction::ToggleLeanClaude,
        ),
        (
            "cmd:quit",
            "Quit mu",
            None,
            CommandIcon::Settings,
            false,
            &["quit", "exit", "close", "stop", "shut down", "background"],
            PaletteAction::QuitApp,
        ),
        (
            "cmd:restart",
            "Restart mu and continue",
            None,
            CommandIcon::Settings,
            false,
            &["restart", "relaunch", "reload", "update", "continue"],
            PaletteAction::RestartApp,
        ),
        (
            "cmd:reset-sessions-width",
            "Reset sessions pane width",
            None,
            CommandIcon::Layout,
            false,
            &["reset", "sessions", "pane", "sidebar", "rail", "width", "layout", "default"],
            PaletteAction::ResetSessionsWidth,
        ),
        (
            "cmd:toggle-focus",
            "Toggle Focus Mode",
            Some("Ctrl+Shift+F"),
            CommandIcon::Layout,
            false,
            &["focus", "zen", "distraction", "hide", "panes"],
            PaletteAction::ToggleFocus,
        ),
        (
            "cmd:reset-inspector-width",
            "Reset inspector width",
            None,
            CommandIcon::Layout,
            false,
            &["reset", "inspector", "pane", "sidebar", "right", "width", "layout", "default"],
            PaletteAction::ResetInspectorWidth,
        ),
    ];

    for (id, title, shortcut, icon, accent_title, kws, action) in static_actions {
        push(PaletteCommand {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            category: CommandCategory::Action,
            category_tag: "Action",
            shortcut,
            is_current: false,
            accent_title,
            icon,
            keywords: kws.iter().map(|s| (*s).to_string()).collect(),
            action,
            catalog_order: 0,
        });
    }

    // 1b. Session-rail actions whose labels follow active session / rail state.
    let rail_actions: [(&str, &str, Option<&str>, CommandIcon, &[&str], PaletteAction); 4] = [
        (
            "cmd:rename-sess",
            "Rename session…",
            Some("Session"),
            CommandIcon::Session,
            &["rename", "session", "title", "edit", "name"],
            PaletteAction::RenameSession,
        ),
        (
            "cmd:pin-sess",
            if ctx.active_session_pinned {
                "Unpin session"
            } else {
                "Pin session"
            },
            Some("Session"),
            CommandIcon::Session,
            &["pin", "unpin", "star", "favorite", "session"],
            PaletteAction::TogglePinSession,
        ),
        (
            "cmd:archive-sess",
            if ctx.active_session_archived {
                "Unarchive session"
            } else {
                "Archive session"
            },
            Some("Session"),
            CommandIcon::Session,
            &["archive", "unarchive", "hide", "restore", "session"],
            PaletteAction::ToggleArchiveSession,
        ),
        (
            "cmd:toggle-archived",
            if ctx.show_archived {
                "Hide archived sessions"
            } else {
                "Show archived sessions"
            },
            Some("Rail"),
            CommandIcon::Layout,
            &["archived", "show", "hide", "rail", "sessions"],
            PaletteAction::ToggleShowArchived,
        ),
    ];

    for (id, title, shortcut, icon, kws, action) in rail_actions {
        push(PaletteCommand {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            category: CommandCategory::Action,
            category_tag: "Action",
            shortcut,
            is_current: false,
            accent_title: false,
            icon,
            keywords: kws.iter().map(|s| (*s).to_string()).collect(),
            action,
            catalog_order: 0,
        });
    }

    // 1c. Everyday shortcuts that also live in the palette.
    let everyday: [(&str, &str, &'static str, CommandIcon, &[&str], PaletteAction); 9] = [
        ("cmd:stop-run", "Stop active run", "Ctrl+.", CommandIcon::Action, &["stop", "cancel", "abort", "interrupt"], PaletteAction::StopRun),
        ("cmd:next-session", "Next session", "Ctrl+Tab", CommandIcon::Session, &["next", "session", "switch", "cycle"], PaletteAction::NextSession),
        ("cmd:next-waiting", "Jump to a session waiting for you", "Ctrl+Shift+J", CommandIcon::Session, &["waiting", "approval", "question", "needs", "blocked", "jump"], PaletteAction::NextWaiting),
        ("cmd:prev-session", "Previous session", "Ctrl+Shift+Tab", CommandIcon::Session, &["previous", "prev", "session", "switch", "cycle"], PaletteAction::PrevSession),
        ("cmd:zoom-in", "Zoom in (larger text)", "Ctrl+=", CommandIcon::Settings, &["zoom", "text", "font", "bigger", "larger"], PaletteAction::ZoomIn),
        ("cmd:zoom-out", "Zoom out (smaller text)", "Ctrl+-", CommandIcon::Settings, &["zoom", "text", "font", "smaller"], PaletteAction::ZoomOut),
        ("cmd:zoom-reset", "Reset zoom", "Ctrl+0", CommandIcon::Settings, &["zoom", "text", "font", "reset", "default"], PaletteAction::ZoomReset),
        ("cmd:find-chat", "Find in chat", "Ctrl+F", CommandIcon::Action, &["find", "search", "chat", "transcript"], PaletteAction::FindInChat),
        ("cmd:shortcuts", "Keyboard shortcuts", "Ctrl+/", CommandIcon::Settings, &["keyboard", "shortcuts", "keys", "hotkeys", "bindings", "help"], PaletteAction::ShowShortcuts),
    ];
    for (id, title, shortcut, icon, kws, action) in everyday {
        push(PaletteCommand {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            category: CommandCategory::Action,
            category_tag: "Action",
            shortcut: Some(shortcut),
            is_current: false,
            accent_title: false,
            icon,
            keywords: kws.iter().map(|s| (*s).to_string()).collect(),
            action,
            catalog_order: 0,
        });
    }

    // 2. Templates (user templates followed by built-in starter setups).
    for tpl in ctx
        .templates
        .iter()
        .cloned()
        .chain(ModelTemplate::builtin_presets())
    {
        let is_builtin = tpl.id.starts_with("builtin-");
        let route = if tpl.nodes.len() <= 4 {
            tpl.nodes
                .iter()
                .map(|n| n.model.display_name.as_str())
                .collect::<Vec<_>>()
                .join(" → ")
        } else {
            format!("{} specialized roles", tpl.nodes.len())
        };
        let mut keywords = vec![
            if is_builtin { "setup" } else { "template" }.to_string(),
            "preset".into(),
            "model".into(),
            tpl.id.clone(),
        ];
        for node in &tpl.nodes {
            keywords.push(node.role.clone());
            keywords.push(node.model.display_name.clone());
            keywords.push(node.model.cli_model_id.clone());
            keywords.push(provider_name(node.model.provider).to_string());
        }
        push(PaletteCommand {
            id: format!("tpl:{}", tpl.id),
            title: format!(
                "{}: {}",
                if is_builtin { "Setup" } else { "Template" },
                tpl.name
            ),
            subtitle: Some(route),
            category: CommandCategory::Template,
            category_tag: if is_builtin { "Setup" } else { "Template" },
            shortcut: None,
            is_current: false,
            accent_title: false,
            icon: CommandIcon::Template,
            keywords,
            action: PaletteAction::ApplyTemplate {
                template_id: tpl.id,
            },
            catalog_order: 0,
        });
    }

    // 3. Existing sessions.
    for sess in &ctx.sessions {
        let mut sub_parts = Vec::new();
        if let Some(folder) = folder_basename(sess.working_dir) {
            sub_parts.push(folder.to_string());
        }
        if !sess.branch.trim().is_empty() {
            sub_parts.push(sess.branch.trim().to_string());
        }
        let subtitle = if sub_parts.is_empty() {
            None
        } else {
            Some(sub_parts.join(" · "))
        };
        let mut keywords = vec!["session".into(), "switch".into()];
        if let Some(folder) = folder_basename(sess.working_dir) {
            keywords.push(folder.to_string());
        }
        if !sess.branch.trim().is_empty() {
            keywords.push(sess.branch.trim().to_string());
        }
        push(PaletteCommand {
            id: format!("session:{}", sess.id),
            title: sess.title.to_string(),
            subtitle,
            category: CommandCategory::Session,
            category_tag: "Session",
            shortcut: None,
            is_current: sess.is_current,
            accent_title: false,
            icon: CommandIcon::Session,
            keywords,
            action: PaletteAction::SwitchSession {
                session_id: sess.id.to_string(),
            },
            catalog_order: 0,
        });
    }

    // 4. Surface themes.
    for theme in SurfaceTheme::all() {
        let (subtitle, extra_kw) = match theme {
            SurfaceTheme::AmoledPureBlack => ("AMOLED pure black", vec!["amoled", "black", "dark"]),
            SurfaceTheme::ObsidianCharcoal => {
                ("Charcoal dark surface", vec!["charcoal", "dark", "obsidian"])
            }
            SurfaceTheme::MidnightSlate => ("Cool slate dark", vec!["slate", "blue", "dark"]),
            SurfaceTheme::PaperLight => ("Warm paper light", vec!["light", "paper", "bright"]),
        };
        let mut keywords: Vec<String> = extra_kw.into_iter().map(String::from).collect();
        keywords.push("theme".into());
        keywords.push("surface".into());
        keywords.push("appearance".into());
        keywords.push(theme.label().to_lowercase());
        push(PaletteCommand {
            id: format!("theme:{}", theme.label().to_lowercase()),
            title: format!("Surface: {}", theme.label()),
            subtitle: Some(subtitle.into()),
            category: CommandCategory::Theme,
            category_tag: "Theme",
            shortcut: None,
            is_current: ctx.appearance.surface() == theme,
            accent_title: false,
            icon: CommandIcon::Palette,
            keywords,
            action: PaletteAction::SetSurfaceTheme(theme),
            catalog_order: 0,
        });
    }

    push(PaletteCommand {
        id: "theme:custom".into(),
        title: "Surface: Custom".into(),
        subtitle: Some("Any background color".into()),
        category: CommandCategory::Theme,
        category_tag: "Theme",
        shortcut: None,
        is_current: matches!(ctx.appearance.surface(), Surface::Custom(_)),
        accent_title: false,
        icon: CommandIcon::Palette,
        keywords: ["theme", "surface", "appearance", "custom", "background", "color", "hex"].map(String::from).to_vec(),
        action: PaletteAction::CustomSurface,
        catalog_order: 0,
    });

    // 5. Accent presets.
    for (name, hex) in ACCENT_PRESETS {
        let raw_rgb = parse_hex_rgb(hex).unwrap_or(0xf75275);
        push(PaletteCommand {
            id: format!("accent:{}", compact_alnum(name)),
            title: format!("Accent: {name}"),
            subtitle: Some(hex.to_string()),
            category: CommandCategory::Accent,
            category_tag: "Accent",
            shortcut: None,
            is_current: ctx.appearance.accent_hex.eq_ignore_ascii_case(hex),
            accent_title: false,
            icon: CommandIcon::AccentSwatch(raw_rgb),
            keywords: vec![
                "accent".into(),
                "color".into(),
                "swatch".into(),
                "appearance".into(),
                name.to_lowercase(),
                hex.to_lowercase(),
            ],
            action: PaletteAction::SetAccentHex(hex.to_string()),
            catalog_order: 0,
        });
    }

    // 6. UI density presets.
    for density in UiDensity::all() {
        let subtitle = match density {
            UiDensity::Compact | UiDensity::Ultra => "Tighter spacing and slimmer rails",
            UiDensity::Default => "Balanced default spacing",
            UiDensity::Relaxed | UiDensity::Spacious => "Roomier spacing and wider rails",
        };
        push(PaletteCommand {
            id: format!("density:{}", density.label().to_lowercase()),
            title: format!("Density: {}", density.label()),
            subtitle: Some(subtitle.into()),
            category: CommandCategory::Density,
            category_tag: "Density",
            shortcut: None,
            is_current: ctx.appearance.density == density,
            accent_title: false,
            icon: CommandIcon::Layout,
            keywords: vec![
                "density".into(),
                "spacing".into(),
                "layout".into(),
                "ui".into(),
                density.label().to_lowercase(),
            ],
            action: PaletteAction::SetDensity(density),
            catalog_order: 0,
        });
    }

    // 7. Animation feel presets.
    for feel in [
        AnimationFeel::Instant,
        AnimationFeel::Fluid,
    ] {
        let short = match feel {
            AnimationFeel::Instant => "instant",
            AnimationFeel::Fluid => "fluid",
        };
        push(PaletteCommand {
            id: format!("motion:{short}"),
            title: format!("Animation: {}", feel.label()),
            subtitle: Some(format!("{}ms transitions", feel.duration_ms())),
            category: CommandCategory::Motion,
            category_tag: "Motion",
            shortcut: None,
            is_current: ctx.appearance.animation_feel == feel,
            accent_title: false,
            icon: CommandIcon::Motion,
            keywords: vec![
                "animation".into(),
                "motion".into(),
                "speed".into(),
                "feel".into(),
                short.into(),
                format!("{}ms", feel.duration_ms()),
            ],
            action: PaletteAction::SetAnimationFeel(feel),
            catalog_order: 0,
        });
    }

    cmds
}

/// Filters and deterministically ranks the command catalog for `query`.
#[cfg(test)]
pub fn filter_commands(ctx: &PaletteCatalogContext<'_>, query: &str) -> Vec<PaletteCommand> {
    filter_catalog(build_catalog(ctx), query)
}

/// Filters and deterministically ranks a pre-built command catalog for `query`.
pub fn filter_catalog(mut catalog: Vec<PaletteCommand>, query: &str) -> Vec<PaletteCommand> {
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

    let mut keyword_lowers: Vec<String> = Vec::with_capacity(cmd.keywords.len() + 1);
    keyword_lowers.push(cmd.category_tag.to_lowercase());
    for kw in &cmd.keywords {
        keyword_lowers.push(kw.to_lowercase());
    }
    let keyword_compacts: Vec<String> = keyword_lowers.iter().map(|k| compact_alnum(k)).collect();
    let keyword_words: Vec<String> = keyword_lowers
        .iter()
        .flat_map(|k| extract_searchable_words(k))
        .collect();
    let allow_keyword_substring = query_lower.chars().count() >= 3;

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
        } else if allow_keyword_substring
            && (keyword_lowers.iter().any(|k| k.contains(tok_raw.as_str()))
                || (!tok_compact.is_empty()
                    && keyword_compacts
                        .iter()
                        .any(|k| k.contains(tok_compact.as_str()))))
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
        } else if allow_keyword_substring
            && (subtitle_lower.contains(tok_raw.as_str())
                || (!tok_compact.is_empty() && subtitle_compact.contains(tok_compact.as_str())))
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
        CommandCategory::Action => 18,
        CommandCategory::Template => 14,
        CommandCategory::Session => 10,
        CommandCategory::Theme => 6,
        CommandCategory::Accent => 4,
        CommandCategory::Density => 3,
        CommandCategory::Motion => 2,
    };

    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::Modifiers;

    fn sample_context<'a>(
        templates: &'a [ModelTemplate],
        appearance: &'a AppearanceSettings,
    ) -> PaletteCatalogContext<'a> {
        PaletteCatalogContext {
            templates,
            sessions: vec![
                PaletteSessionItem {
                    id: "sess-1",
                    title: "Webhook Retry Fix",
                    working_dir: "C:\\work\\mu",
                    branch: "feat/webhook-retry",
                    is_current: true,
                },
                PaletteSessionItem {
                    id: "sess-2",
                    title: "Release Notes Draft",
                    working_dir: "",
                    branch: "",
                    is_current: false,
                },
            ],
            appearance,
            active_session_pinned: false,
            active_session_archived: false,
            show_archived: false,
        }
    }

    fn keystroke(key: &str, control: bool, shift: bool, alt: bool) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                control,
                shift,
                alt,
                platform: false,
                function: false,
            },
            key: key.to_string(),
            key_char: None,
        }
    }

    #[test]
    fn palette_builds_every_row_that_shows() {
        for (total, pitch) in [(0usize, 38.0), (1, 38.0), (5, 37.6), (9, 38.0), (10, 38.4), (3000, 37.6)] {
            let content = PALETTE_LIST_PAD_Y_PX * 2.0 + total as f32 * pitch - PALETTE_ROW_GAP_PX;
            for step in 0..400 {
                let top = (step as f32 * 7.3).min((content - 340.0).max(0.0));
                let rows = palette_rows_in_view(total, -top, 340.0, pitch);
                assert!(rows.len() <= 13 && rows.end <= total);
                for i in 0..total {
                    let y = PALETTE_LIST_PAD_Y_PX + i as f32 * pitch - top;
                    assert!(rows.contains(&i) || y + PALETTE_ROW_HEIGHT_PX <= 0.0 || y >= 340.0, "{i} of {total} at {top}");
                }
            }
        }
        // Scrolled further than a list that just got shorter goes: its end shows.
        assert_eq!(palette_rows_in_view(20, -9000.0, 340.0, 38.0).end, 20);
    }

    #[test]
    fn empty_query_lists_actions_templates_sessions_and_appearance_in_order() {
        let appearance = AppearanceSettings::default();
        let ctx = sample_context(&[], &appearance);
        let results = filter_commands(&ctx, "");

        // 45 actions (41 static + 4 session-rail) + 5 built-in templates + 2 sessions + 4 themes and Custom + 7 accents + 3 densities + 2 motion
        assert_eq!(results.len(), 45 + 5 + 2 + 5 + 7 + 3 + 2);
        assert_eq!(results[0].category, CommandCategory::Action);
        assert_eq!(results[44].category, CommandCategory::Action);
        assert_eq!(results[45].category, CommandCategory::Template);
        assert_eq!(results[50].category, CommandCategory::Session);
        assert_eq!(results[52].category, CommandCategory::Theme);
        assert_eq!(results[57].category, CommandCategory::Accent);
        assert_eq!(results[64].category, CommandCategory::Density);
        assert_eq!(results[67].category, CommandCategory::Motion);

        // Current markers match active session & appearance
        assert!(results.iter().any(|c| c.id == "session:sess-1" && c.is_current));
        assert!(results.iter().any(|c| c.id == "session:sess-2" && !c.is_current));
        assert!(results.iter().any(|c| c.id == "theme:void" && c.is_current));
        assert!(results.iter().any(|c| c.id == "accent:cateyepink" && c.is_current));
        assert!(results.iter().any(|c| c.id == "density:default" && c.is_current));
        assert!(results.iter().any(|c| c.id == "motion:fluid" && c.is_current));
    }

    #[test]
    fn multi_token_and_punctuation_tolerant_matching_finds_gpt_6_3_astra() {
        let appearance = AppearanceSettings::default();
        let custom_tpl = ModelTemplate {
            id: "tpl-astra".into(),
            name: "GPT-6.3 Astra".into(),
            nodes: vec![],
        };
        let templates = [custom_tpl];
        let ctx = sample_context(&templates, &appearance);

        for query in ["astra 63", "6.3 astra", "gpt-6.3-astra", "GPT 6.3"] {
            let results = filter_commands(&ctx, query);
            assert!(!results.is_empty(), "expected match for query '{query}'");
            assert_eq!(
                results[0].action,
                PaletteAction::ApplyTemplate {
                    template_id: "tpl-astra".into()
                },
                "expected GPT-6.3 Astra to rank first for '{query}', got {:?}",
                results[0].title
            );
        }
    }

    #[test]
    fn matches_sessions_themes_accents_density_and_motion() {
        let appearance = AppearanceSettings::default();
        let ctx = sample_context(&[], &appearance);

        let paper = filter_commands(&ctx, "paper");
        assert_eq!(
            paper[0].action,
            PaletteAction::SetSurfaceTheme(SurfaceTheme::PaperLight)
        );

        let emerald = filter_commands(&ctx, "emerald");
        assert_eq!(
            emerald[0].action,
            PaletteAction::SetAccentHex("#10B981".into())
        );

        let relaxed = filter_commands(&ctx, "density relaxed");
        assert_eq!(
            relaxed[0].action,
            PaletteAction::SetDensity(UiDensity::Relaxed)
        );

        let reset_width = filter_commands(&ctx, "reset sessions pane width");
        assert_eq!(reset_width[0].action, PaletteAction::ResetSessionsWidth);

        let focus = filter_commands(&ctx, "focus");
        assert_eq!(focus[0].action, PaletteAction::ToggleFocus);

        let reset_inspector = filter_commands(&ctx, "reset inspector width");
        assert_eq!(
            reset_inspector[0].action,
            PaletteAction::ResetInspectorWidth
        );

        let activity = filter_commands(&ctx, "activity timeline");
        assert_eq!(activity[0].action, PaletteAction::ToggleActivityTimeline);


        let sess = filter_commands(&ctx, "webhook retry");
        assert_eq!(
            sess[0].action,
            PaletteAction::SwitchSession {
                session_id: "sess-1".into(),
            }
        );
    }

    #[test]
    fn empty_results_state_and_selection_navigation() {
        let appearance = AppearanceSettings::default();
        let ctx = sample_context(&[], &appearance);
        let mut pal = CommandPaletteState::default();
        pal.open();

        let empty = filter_commands(&ctx, "zzzz-no-such-command-999");
        assert!(empty.is_empty());
        assert!(pal.selected_command(&empty).is_none());
        assert_eq!(pal.move_selection(1, &empty), None);

        let all = filter_commands(&ctx, "");
        assert!(all.len() > 5);
        pal.move_selection(3, &all);
        assert_eq!(pal.selected_index, 3);

        assert!(pal.set_query("theme"));
        assert_eq!(pal.selected_index, 0);
        assert_eq!(pal.selected_id, None);
    }

    #[test]
    fn selection_wraps_and_scroll_math_keeps_row_in_view() {
        let appearance = AppearanceSettings::default();
        let ctx = sample_context(&[], &appearance);
        let all = filter_commands(&ctx, "");
        let mut pal = CommandPaletteState::default();
        pal.open();

        let last = pal.move_selection(-1, &all).unwrap();
        assert_eq!(last, all.len() - 1);
        let first = pal.move_selection(1, &all).unwrap();
        assert_eq!(first, 0);

        let viewport_h = 200.0;
        let scroll_bottom = compute_scroll_y_for_row(last, all.len(), 0.0, viewport_h);
        assert!(scroll_bottom < 0.0, "expected negative scroll offset for last row");

        let scroll_top = compute_scroll_y_for_row(0, all.len(), scroll_bottom, viewport_h);
        assert_eq!(scroll_top, 0.0);
    }

    #[test]
    fn key_routing_handles_palette_open_and_passes_through_when_closed() {
        let open = KeyRouteContext {
            palette_open: true,
            ..Default::default()
        };
        let closed = KeyRouteContext::default();

        assert_eq!(
            route_keystroke(&keystroke("escape", false, false, false), open),
            KeyRouteDecision::PaletteDismiss
        );
        assert_eq!(
            route_keystroke(&keystroke("k", true, false, false), open),
            KeyRouteDecision::PaletteDismiss
        );
        assert_eq!(
            route_keystroke(&keystroke("up", false, false, false), open),
            KeyRouteDecision::PaletteMoveSelection(-1)
        );
        assert_eq!(
            route_keystroke(&keystroke("down", false, false, false), open),
            KeyRouteDecision::PaletteMoveSelection(1)
        );
        assert_eq!(
            route_keystroke(&keystroke("enter", false, false, false), open),
            KeyRouteDecision::PaletteExecuteSelected
        );
        // Typing while palette is open passes through to the palette search field.
        assert_eq!(
            route_keystroke(&keystroke("a", false, false, false), open),
            KeyRouteDecision::PassThrough
        );

        // When palette is closed, every keystroke passes through.
        for ks in [
            keystroke("escape", false, false, false),
            keystroke("k", true, false, false),
            keystroke("up", false, false, false),
            keystroke("down", false, false, false),
            keystroke("enter", false, false, false),
            keystroke("a", false, false, false),
        ] {
            assert_eq!(route_keystroke(&ks, closed), KeyRouteDecision::PassThrough);
        }
    }

    #[test]
    fn key_routing_swallows_held_enter_while_open_and_after_close() {
        let enter = keystroke("enter", false, false, false);
        let open_held = KeyRouteContext {
            palette_open: true,
            is_held: true,
            ..Default::default()
        };
        assert_eq!(
            route_keystroke(&enter, open_held),
            KeyRouteDecision::Swallow
        );

        let open_swallowing = KeyRouteContext {
            palette_open: true,
            swallow_held_enter: true,
            ..Default::default()
        };
        assert_eq!(
            route_keystroke(&enter, open_swallowing),
            KeyRouteDecision::Swallow
        );

        let closed_swallowing = KeyRouteContext {
            is_held: true,
            swallow_held_enter: true,
            ..Default::default()
        };
        assert_eq!(
            route_keystroke(&enter, closed_swallowing),
            KeyRouteDecision::Swallow
        );
        // Non-Enter keystrokes still pass through while closed even if flag was set.
        assert_eq!(
            route_keystroke(&keystroke("a", false, false, false), closed_swallowing),
            KeyRouteDecision::PassThrough
        );
    }

    #[test]
    fn key_routing_swallows_global_shortcuts_and_tab_but_allows_search_input_editing() {
        let open = KeyRouteContext {
            palette_open: true,
            ..Default::default()
        };

        // Global shortcuts and Tab / Shift+Tab are swallowed while palette is open.
        for ks in [
            keystroke("b", true, false, false),
            keystroke("i", true, false, false),
            keystroke("d", true, false, false),
            keystroke("j", true, false, false),
            keystroke("l", true, false, false),
            keystroke("e", true, false, false),
            keystroke(",", true, false, false),
            keystroke("f", true, true, false),
            keystroke("m", true, true, false),
            keystroke("x", false, false, true),
            keystroke("tab", false, false, false),
            keystroke("tab", false, true, false),
            Keystroke {
                modifiers: Modifiers {
                    platform: true,
                    ..Modifiers::default()
                },
                key: "k".to_string(),
                key_char: None,
            },
        ] {
            assert_eq!(
                route_keystroke(&ks, open),
                KeyRouteDecision::Swallow,
                "expected {:?} to be swallowed while palette is open",
                ks
            );
        }

        // Standard text-editing shortcuts (and Shift variants) pass through to search input.
        for key in [
            "a",
            "c",
            "v",
            "x",
            "z",
            "y",
            "backspace",
            "delete",
            "left",
            "right",
        ] {
            assert_eq!(
                route_keystroke(&keystroke(key, true, false, false), open),
                KeyRouteDecision::PassThrough,
                "expected Ctrl+{key} to pass through"
            );
            assert_eq!(
                route_keystroke(&keystroke(key, true, true, false), open),
                KeyRouteDecision::PassThrough,
                "expected Ctrl+Shift+{key} to pass through"
            );
            let platform_ks = Keystroke {
                modifiers: Modifiers {
                    platform: true,
                    ..Modifiers::default()
                },
                key: key.to_string(),
                key_char: None,
            };
            assert_eq!(
                route_keystroke(&platform_ks, open),
                KeyRouteDecision::PassThrough,
                "expected Cmd/Platform+{key} to pass through"
            );
        }
    }

    #[test]
    fn matcher_excludes_command_and_session_ids_and_uses_word_prefix_for_short_queries() {
        let appearance = AppearanceSettings::default();
        let ctx = PaletteCatalogContext {
            templates: &[],
            sessions: vec![
                PaletteSessionItem {
                    id: "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
                    title: "Daily Notes",
                    working_dir: "C:\\Users\\dev\\mu",
                    branch: "feat/webhook-retry",
                    is_current: true,
                },
                PaletteSessionItem {
                    id: "zzzzzzzz-1111-2222-3333-444444444444",
                    title: "Inbox",
                    working_dir: "",
                    branch: "",
                    is_current: false,
                },
            ],
            appearance: &appearance,
            active_session_pinned: false,
            active_session_archived: false,
            show_archived: false,
        };

        // "cmd" should not match static actions by their internal "cmd:..." id.
        let cmd_results = filter_commands(&ctx, "cmd");
        assert!(
            cmd_results.iter().all(|c| c.category != CommandCategory::Action),
            "expected no static actions to match 'cmd', got {:?}",
            cmd_results.iter().map(|c| &c.id).collect::<Vec<_>>()
        );

        // Session UUID should not be searchable.
        assert!(
            filter_commands(&ctx, "eeeeeeeeeeee").is_empty(),
            "expected session UUID not to match"
        );
        let z_results = filter_commands(&ctx, "z");
        assert!(
            !z_results
                .iter()
                .any(|c| c.id == "session:zzzzzzzz-1111-2222-3333-444444444444"),
            "expected single-char query 'z' not to match session UUID"
        );

        // Folder basename and branch remain searchable.
        let mu_results = filter_commands(&ctx, "mu");
        assert!(mu_results
            .iter()
            .any(|c| c.id == "session:aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"));
        let retry_results = filter_commands(&ctx, "re");
        assert!(retry_results
            .iter()
            .any(|c| c.id == "session:aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"));

        // Short queries (< 3 chars) match keywords by word prefix, not arbitrary substring.
        let et_results = filter_commands(&ctx, "et");
        assert!(
            !et_results
                .iter()
                .any(|c| c.id == "session:aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"),
            "expected 'et' not to match 'retry' via keyword/subtitle substring"
        );
        let el_results = filter_commands(&ctx, "el");
        assert!(
            !el_results.iter().any(|c| c.id == "cmd:toggle-term"),
            "expected 'el' not to match 'shell'/'powershell' via keyword substring"
        );
        let sh_results = filter_commands(&ctx, "sh");
        assert!(
            sh_results.iter().any(|c| c.id == "cmd:toggle-term"),
            "expected 'sh' to match 'shell' by keyword word prefix"
        );
        // Full path parent directories ("Users") are not indexed as keywords.
        assert!(
            filter_commands(&ctx, "users").is_empty(),
            "expected parent directory in working_dir not to match"
        );
    }

    #[test]
    fn palette_state_caches_catalog_and_filtered_results() {
        let appearance = AppearanceSettings::default();
        let ctx = sample_context(&[], &appearance);
        let mut pal = CommandPaletteState::default();
        pal.open();

        let key1 = PaletteCatalogKey {
            session_count: 2,
            template_count: 0,
            active_session_idx: 0,
            active_session_pinned: false,
            active_session_archived: false,
            show_archived: false,
        };
        assert!(pal.needs_catalog_rebuild(key1));
        pal.set_catalog(key1, build_catalog(&ctx));
        assert!(!pal.needs_catalog_rebuild(key1));

        let all_len = pal.cached_results().len();
        assert!(all_len > 10);

        // Changing query re-filters without requiring a catalog rebuild.
        assert!(pal.set_query("paper"));
        assert!(!pal.needs_catalog_rebuild(key1));
        pal.ensure_filtered();
        assert!(!pal.cached_results().is_empty());
        assert!(pal.cached_results().len() < all_len);
        assert_eq!(
            pal.selected_cached_command().unwrap().action,
            PaletteAction::SetSurfaceTheme(SurfaceTheme::PaperLight)
        );

        // Changing session count, active session, or rail flags invalidates the catalog key.
        let key2 = PaletteCatalogKey {
            session_count: 2,
            template_count: 0,
            active_session_idx: 1,
            active_session_pinned: false,
            active_session_archived: false,
            show_archived: false,
        };
        assert!(pal.needs_catalog_rebuild(key2));
        let key_pinned = PaletteCatalogKey {
            active_session_pinned: true,
            ..key1
        };
        assert!(pal.needs_catalog_rebuild(key_pinned));
        let key_archived = PaletteCatalogKey {
            active_session_archived: true,
            ..key1
        };
        assert!(pal.needs_catalog_rebuild(key_archived));
        let key_show_archived = PaletteCatalogKey {
            show_archived: true,
            ..key1
        };
        assert!(pal.needs_catalog_rebuild(key_show_archived));
    }

    #[test]
    fn session_rail_commands_and_templates_are_in_catalog_and_follow_state() {
        let appearance = AppearanceSettings::default();
        let user_tpl = ModelTemplate {
            id: "tpl-zebra".into(),
            name: "Zebra Pipeline".into(),
            nodes: vec![],
        };
        let templates = [user_tpl];

        let mut ctx = sample_context(&templates, &appearance);
        let default_catalog = build_catalog(&ctx);
        assert!(default_catalog
            .iter()
            .any(|c| c.id == "tpl:tpl-zebra" && c.action == PaletteAction::ApplyTemplate {
                template_id: "tpl-zebra".into()
            }));
        assert!(default_catalog
            .iter()
            .any(|c| c.id == "cmd:rename-sess" && c.action == PaletteAction::RenameSession));
        assert!(default_catalog
            .iter()
            .any(|c| c.id == "cmd:pin-sess"
                && c.title == "Pin session"
                && c.action == PaletteAction::TogglePinSession));
        assert!(default_catalog
            .iter()
            .any(|c| c.id == "cmd:archive-sess"
                && c.title == "Archive session"
                && c.action == PaletteAction::ToggleArchiveSession));
        assert!(default_catalog
            .iter()
            .any(|c| c.id == "cmd:toggle-archived"
                && c.title == "Show archived sessions"
                && c.action == PaletteAction::ToggleShowArchived));

        assert_eq!(
            filter_commands(&ctx, "rename")[0].action,
            PaletteAction::RenameSession
        );
        assert_eq!(
            filter_commands(&ctx, "show archived")[0].action,
            PaletteAction::ToggleShowArchived
        );
        assert!(filter_commands(&ctx, "zebra")
            .iter()
            .any(|c| c.id == "tpl:tpl-zebra"));

        ctx.active_session_pinned = true;
        ctx.active_session_archived = true;
        ctx.show_archived = true;

        let active_catalog = build_catalog(&ctx);
        assert!(active_catalog
            .iter()
            .any(|c| c.id == "cmd:pin-sess" && c.title == "Unpin session"));
        assert!(active_catalog
            .iter()
            .any(|c| c.id == "cmd:archive-sess" && c.title == "Unarchive session"));
        assert!(active_catalog
            .iter()
            .any(|c| c.id == "cmd:toggle-archived" && c.title == "Hide archived sessions"));
        assert_eq!(
            filter_commands(&ctx, "unpin")[0].action,
            PaletteAction::TogglePinSession
        );
        assert_eq!(
            filter_commands(&ctx, "unarchive")[0].action,
            PaletteAction::ToggleArchiveSession
        );
        assert_eq!(
            filter_commands(&ctx, "hide archived")[0].action,
            PaletteAction::ToggleShowArchived
        );
    }

    #[test]
    fn key_routing_handles_composer_suggestions_and_palette_priority() {
        let suggest = KeyRouteContext {
            suggestions_open: true,
            composer_focused: true,
            ..Default::default()
        };

        assert_eq!(
            route_keystroke(&keystroke("up", false, false, false), suggest),
            KeyRouteDecision::SuggestionsMoveSelection(-1)
        );
        assert_eq!(
            route_keystroke(&keystroke("down", false, false, false), suggest),
            KeyRouteDecision::SuggestionsMoveSelection(1)
        );
        assert_eq!(
            route_keystroke(&keystroke("enter", false, false, false), suggest),
            KeyRouteDecision::SuggestionsAcceptWithEnter
        );
        assert_eq!(
            route_keystroke(&keystroke("tab", false, false, false), suggest),
            KeyRouteDecision::SuggestionsCompleteWithTab
        );
        assert_eq!(
            route_keystroke(&keystroke("escape", false, false, false), suggest),
            KeyRouteDecision::SuggestionsDismiss
        );
        assert_eq!(
            route_keystroke(&keystroke("enter", true, false, false), suggest),
            KeyRouteDecision::SuggestionsBlockSubmit
        );
        // Shift+Enter still passes through for newline insertion.
        assert_eq!(
            route_keystroke(&keystroke("enter", false, true, false), suggest),
            KeyRouteDecision::PassThrough
        );
        // Ctrl+K passes through so command palette opens.
        assert_eq!(
            route_keystroke(&keystroke("k", true, false, false), suggest),
            KeyRouteDecision::PassThrough
        );
        // Normal typing passes through.
        assert_eq!(
            route_keystroke(&keystroke("a", false, false, false), suggest),
            KeyRouteDecision::PassThrough
        );

        // When composer is NOT focused, suggestion keys pass through.
        let unfocused = KeyRouteContext {
            suggestions_open: true,
            composer_focused: false,
            ..Default::default()
        };
        assert_eq!(
            route_keystroke(&keystroke("enter", false, false, false), unfocused),
            KeyRouteDecision::PassThrough
        );
        assert_eq!(
            route_keystroke(&keystroke("escape", false, false, false), unfocused),
            KeyRouteDecision::PassThrough
        );

        // Palette takes priority over suggestions if both flags are set.
        let both = KeyRouteContext {
            palette_open: true,
            suggestions_open: true,
            composer_focused: true,
            ..Default::default()
        };
        assert_eq!(
            route_keystroke(&keystroke("escape", false, false, false), both),
            KeyRouteDecision::PaletteDismiss
        );
        assert_eq!(
            route_keystroke(&keystroke("up", false, false, false), both),
            KeyRouteDecision::PaletteMoveSelection(-1)
        );
        assert_eq!(
            route_keystroke(&keystroke("enter", false, false, false), both),
            KeyRouteDecision::PaletteExecuteSelected
        );

        // Active IME composition lets Enter, Tab, Up, Down go to the input instead of the popover.
        let composing = KeyRouteContext {
            suggestions_open: true,
            composer_focused: true,
            composer_composing: true,
            ..Default::default()
        };
        for key in ["enter", "tab", "up", "down"] {
            assert_eq!(
                route_keystroke(&keystroke(key, false, false, false), composing),
                KeyRouteDecision::PassThrough,
                "expected {key} to pass through during IME composition"
            );
        }

        // Held Enter after accepting a suggestion (popover closed, swallow_held_enter set) is swallowed.
        let held_enter = KeyRouteContext {
            suggestions_open: false,
            composer_focused: true,
            swallow_held_enter: true,
            ..Default::default()
        };
        assert_eq!(
            route_keystroke(&keystroke("enter", false, false, false), held_enter),
            KeyRouteDecision::Swallow
        );
    }

    #[test]
    fn held_enter_latch_swallows_modified_enter_repeats_and_clears_on_release_other_key_or_deactivate()
    {
        let mut pal = CommandPaletteState::default();
        pal.swallow_held_enter = true;

        let enter_variants = [
            keystroke("enter", false, false, false),
            keystroke("enter", true, false, false),
            keystroke("enter", false, true, false),
            keystroke("enter", false, false, true),
            keystroke("enter", true, true, false),
            Keystroke {
                modifiers: Modifiers {
                    platform: true,
                    ..Modifiers::default()
                },
                key: "enter".to_string(),
                key_char: None,
            },
        ];

        for ks in &enter_variants {
            // Enter key-downs (with any modifiers) must NOT clear the latch and must be swallowed.
            pal.release_held_enter_on_non_enter_key_down(ks);
            assert!(
                pal.swallow_held_enter,
                "expected {:?} key-down to keep held-Enter latch armed",
                ks
            );
            let ctx_closed = KeyRouteContext {
                composer_focused: true,
                swallow_held_enter: pal.swallow_held_enter,
                ..Default::default()
            };
            let ctx_open = KeyRouteContext {
                palette_open: true,
                swallow_held_enter: pal.swallow_held_enter,
                ..Default::default()
            };
            assert_eq!(
                route_keystroke(ks, ctx_closed),
                KeyRouteDecision::Swallow,
                "expected {:?} to be swallowed while latch is set (closed)",
                ks
            );
            assert_eq!(
                route_keystroke(ks, ctx_open),
                KeyRouteDecision::Swallow,
                "expected {:?} to be swallowed while latch is set (open)",
                ks
            );
        }

        // Non-Enter key-up does not release the latch.
        pal.release_held_enter_on_key_up(&keystroke("control", false, false, false));
        assert!(pal.swallow_held_enter);

        // Enter key-up releases the latch even if modifiers are still held.
        pal.release_held_enter_on_key_up(&keystroke("enter", true, false, false));
        assert!(!pal.swallow_held_enter);

        // Any non-Enter key-down clears a stuck latch so the next Enter routes normally.
        pal.swallow_held_enter = true;
        pal.release_held_enter_on_non_enter_key_down(&keystroke("a", false, false, false));
        assert!(!pal.swallow_held_enter);
        assert_eq!(
            route_keystroke(
                &keystroke("enter", false, false, false),
                KeyRouteContext {
                    composer_focused: true,
                    swallow_held_enter: pal.swallow_held_enter,
                    ..Default::default()
                }
            ),
            KeyRouteDecision::PassThrough
        );

        // Window deactivation clears a stuck latch (e.g. OS folder picker stole Enter key-up).
        pal.swallow_held_enter = true;
        pal.clear_held_enter();
        assert!(!pal.swallow_held_enter);
        assert_eq!(
            route_keystroke(
                &keystroke("enter", false, false, false),
                KeyRouteContext {
                    palette_open: true,
                    swallow_held_enter: pal.swallow_held_enter,
                    ..Default::default()
                }
            ),
            KeyRouteDecision::PaletteExecuteSelected
        );
    }
}
