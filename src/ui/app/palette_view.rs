use std::time::Instant;

use gpui_kit::{
    AnyElement, Context, ElementId, Focusable, InteractiveElement as _, IntoElement, Keystroke,
    MouseButton, ParentElement as _, Rgba, SharedString, StatefulInteractiveElement as _, Styled,
    Window,
    component::{StyledExt as _, input::Input},
    deferred, div, point, prelude::FluentBuilder as _, px, rgb, rgba, svg,
};

use super::MuApp;
use crate::ui::command_palette::{
    CommandIcon, KeyRouteContext, KeyRouteDecision, PALETTE_LIST_PAD_Y_PX, PALETTE_ROW_GAP_PX,
    PALETTE_ROW_HEIGHT_PX, PaletteAction, PaletteCatalogContext, PaletteCatalogKey, PaletteCommand,
    PaletteSessionItem, build_catalog, compute_scroll_y_for_row, palette_rows_in_view, route_keystroke,
};
use crate::ui::fluid_overlay::{OverlayKind, compute_overlay_shadow};
use crate::ui::palette::OledPalette;
use crate::ui::primitives::kbd_chip;

impl MuApp {
    pub(super) fn open_palette(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let palette_handle = self.palette_search_input.read(cx).focus_handle(cx);
        self.palette_restore_focus = window.focused(cx).filter(|h| h != &palette_handle);
        self.settings_open = false;
        self.selected_node_id = None;
        self.clear_suggestions();
        self.palette_open = true;
        self.palette_overlay
            .open(Instant::now(), self.motion(), OverlayKind::Palette);
        self.palette_state.open();
        self.ensure_palette_results();
        self.palette_scroll_handle.set_offset(point(px(0.), px(0.)));
        self.palette_search_input.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn begin_palette_close(&mut self) {
        if !self.palette_open {
            return;
        }
        let motion = self.motion();
        let snap = if motion.is_fluid_family() {
            self.ensure_palette_results();
            Some(self.palette_state.close_snapshot())
        } else {
            None
        };
        self.palette_overlay
            .close(snap, Instant::now(), motion, OverlayKind::Palette);
    }

    pub(super) fn dismiss_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.palette_open {
            return;
        }
        self.begin_palette_close();
        self.palette_open = false;
        self.palette_state.close();
        self.palette_scroll_handle.set_offset(point(px(0.), px(0.)));
        self.palette_search_input.update(cx, |s, cx| {
            s.set_value("", window, cx);
        });
        self.restore_palette_focus_on_dismiss(window, cx);
        cx.notify();
    }

    pub(super) fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette_open {
            self.dismiss_palette(window, cx);
        } else {
            self.open_palette(window, cx);
        }
    }

    fn restore_palette_focus_on_dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prev) = self.palette_restore_focus.take() {
            window.focus(&prev, cx);
        } else {
            window.focus(&self.focus_handle, cx);
        }
    }

    fn restore_palette_focus_after_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prev = self.palette_restore_focus.take();
        let palette_handle = self.palette_search_input.read(cx).focus_handle(cx);
        let current = window.focused(cx);
        let focus_stranded = current
            .as_ref()
            .map_or(true, |focused| focused == &palette_handle);
        if !focus_stranded {
            return;
        }
        let composer_handle = self.composer_input.read(cx).focus_handle(cx);
        if !self.new_session_modal_open && prev.as_ref() == Some(&composer_handle) {
            self.composer_input.update(cx, |s, cx| s.focus(window, cx));
        } else {
            window.focus(&self.focus_handle, cx);
        }
    }

    pub(super) fn handle_palette_key_up(&mut self, ks: &Keystroke) {
        self.palette_state.release_held_enter_on_key_up(ks);
    }

    /// Handles global keystrokes in `cx.intercept_keystrokes` before keybindings or input
    /// handlers run. Sets `interceptor_key_consumed` so the root `capture_key_down` listener
    /// skips any keystroke already handled here.
    pub(super) fn handle_intercepted_keystroke(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.interceptor_key_consumed = false;
        self.palette_state.release_held_enter_on_non_enter_key_down(ks);
        if self.studio_key(ks, window, cx) {
            self.interceptor_key_consumed = true;
            window.prevent_default();
            cx.stop_propagation();
            return true;
        }
        let composer_input = self.composer_input.read(cx);
        let composer_focused = composer_input.focus_handle(cx).is_focused(window);
        let composer_composing = composer_input.is_composing();
        // Tab on an empty composer takes the agent's suggested reply (popover Tab wins).
        if ks.key.eq_ignore_ascii_case("tab")
            && !ks.modifiers.shift
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.platform
            && composer_focused
            && !composer_composing
            && !self.palette_open
            && !self.suggestions.is_open()
            && self.accept_reply_suggestion(window, cx)
        {
            self.interceptor_key_consumed = true;
            window.prevent_default();
            cx.stop_propagation();
            return true;
        }
        let decision = route_keystroke(
            ks,
            KeyRouteContext {
                palette_open: self.palette_open,
                suggestions_open: self.suggestions.is_open(),
                composer_focused,
                composer_composing,
                is_held: false,
                swallow_held_enter: self.palette_state.swallow_held_enter,
            },
        );
        match decision {
            KeyRouteDecision::PassThrough => false,
            KeyRouteDecision::Swallow | KeyRouteDecision::SuggestionsBlockSubmit => {
                self.interceptor_key_consumed = true;
                window.prevent_default();
                cx.stop_propagation();
                true
            }
            KeyRouteDecision::PaletteDismiss => {
                self.interceptor_key_consumed = true;
                window.prevent_default();
                cx.stop_propagation();
                self.dismiss_palette(window, cx);
                true
            }
            KeyRouteDecision::PaletteMoveSelection(delta) => {
                self.interceptor_key_consumed = true;
                window.prevent_default();
                cx.stop_propagation();
                self.palette_move_selection(delta, window, cx);
                true
            }
            KeyRouteDecision::PaletteExecuteSelected => {
                self.palette_state.swallow_held_enter = true;
                self.interceptor_key_consumed = true;
                window.prevent_default();
                cx.stop_propagation();
                self.palette_execute_selected(window, cx);
                true
            }
            KeyRouteDecision::SuggestionsDismiss => {
                self.interceptor_key_consumed = true;
                window.prevent_default();
                cx.stop_propagation();
                self.dismiss_suggestions(window, cx);
                true
            }
            KeyRouteDecision::SuggestionsMoveSelection(delta) => {
                self.interceptor_key_consumed = true;
                window.prevent_default();
                cx.stop_propagation();
                self.move_suggestion_selection(delta, cx);
                true
            }
            KeyRouteDecision::SuggestionsAcceptWithEnter => {
                self.palette_state.swallow_held_enter = true;
                self.interceptor_key_consumed = true;
                window.prevent_default();
                cx.stop_propagation();
                self.accept_selected_suggestion(
                    crate::ui::suggestions::AcceptanceMode::Enter,
                    window,
                    cx,
                );
                true
            }
            KeyRouteDecision::SuggestionsCompleteWithTab => {
                self.interceptor_key_consumed = true;
                window.prevent_default();
                cx.stop_propagation();
                self.accept_selected_suggestion(
                    crate::ui::suggestions::AcceptanceMode::Tab,
                    window,
                    cx,
                );
                true
            }
        }
    }

    fn palette_catalog_key(&self) -> PaletteCatalogKey {
        let active = self.active_session();
        PaletteCatalogKey {
            session_count: self.sessions.len(),
            template_count: self.templates.len(),
            active_session_idx: self.active_session_idx,
            active_session_pinned: active.pinned,
            active_session_archived: active.archived,
            show_archived: self.show_archived,
        }
    }

    fn ensure_palette_results(&mut self) {
        let key = self.palette_catalog_key();
        if !self.palette_state.needs_catalog_rebuild(key) {
            self.palette_state.ensure_filtered();
            return;
        }
        let catalog = build_catalog(&self.palette_catalog_context());
        self.palette_state.set_catalog(key, catalog);
    }

    fn palette_catalog_context(&self) -> PaletteCatalogContext<'_> {
        let active = self.active_session();
        let sessions = self
            .sessions
            .iter()
            .enumerate()
            .map(|(index, sess)| PaletteSessionItem {
                id: sess.id.as_str(),
                title: sess.title.as_str(),
                working_dir: sess.working_dir.as_str(),
                branch: sess.branch.as_str(),
                is_current: index == self.active_session_idx,
            })
            .collect();
        PaletteCatalogContext {
            templates: &self.templates,
            sessions,
            appearance: &self.config.appearance,
            active_session_pinned: active.pinned,
            active_session_archived: active.archived,
            show_archived: self.show_archived,
        }
    }

    fn palette_list_viewport_height(&self, window: &Window) -> f32 {
        let viewport_h: f32 = window.viewport_size().height.into();
        let top_offset = if viewport_h < 620.0 { 46.0 } else { 64.0 };
        (viewport_h - top_offset - 136.0).clamp(150.0, 340.0)
    }

    fn palette_move_selection(&mut self, delta: isize, window: &Window, cx: &mut Context<Self>) {
        self.ensure_palette_results();
        let total = self.palette_state.cached_results().len();
        if let Some(next_idx) = self.palette_state.move_cached_selection(delta) {
            let viewport_h = self.palette_list_viewport_height(window);
            let current_y: f32 = self.palette_scroll_handle.offset().y.into();
            let next_y = compute_scroll_y_for_row(next_idx, total, current_y, viewport_h);
            self.palette_scroll_handle
                .set_offset(point(px(0.), px(next_y)));
            cx.notify();
        }
    }

    fn palette_execute_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_palette_results();
        let Some(cmd) = self.palette_state.selected_cached_command() else {
            return;
        };
        self.run_palette_action(cmd.action, window, cx);
    }

    pub(super) fn run_palette_action(
        &mut self,
        action: PaletteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.palette_open {
            return;
        }
        self.begin_palette_close();
        self.palette_open = false;
        self.palette_state.close();
        self.palette_scroll_handle.set_offset(point(px(0.), px(0.)));
        self.palette_search_input.update(cx, |s, cx| {
            s.set_value("", window, cx);
        });

        match action {
            PaletteAction::ApplyTemplate { template_id } => self.apply_template(&template_id, cx),
            PaletteAction::ToggleInspector => self.toggle_inspector(cx),
            PaletteAction::ToggleActivityTimeline => self.toggle_activity_timeline(cx),
            PaletteAction::SaveTemplate => self.start_save_template(window, cx),
            PaletteAction::OpenBots => self.open_bots(window, cx),
            PaletteAction::OpenSetup => self.open_setup(window, cx),
            PaletteAction::ToggleLeanClaude => self.toggle_lean_claude(cx),
            PaletteAction::QuitApp => crate::background::request_quit(),
            PaletteAction::RestartApp => crate::background::request_restart(),
            PaletteAction::ReviewDiff => self.trigger_diff_review(cx),
            PaletteAction::NewResearch => self.new_research(window, cx),
            PaletteAction::OpenResearch => self.open_research(cx),
            PaletteAction::StartResearch => {
                let sid = self.active_session().id.clone();
                self.start_research_or_notice(&sid, cx);
            }
            PaletteAction::ToggleLiveView => self.toggle_live_view(window, cx),
            PaletteAction::ToggleFiles => self.toggle_files(window, cx),
            PaletteAction::ToggleVoice => self.toggle_voice_input(window, cx),
            PaletteAction::ToggleBypassPermissions => self.toggle_bypass_from_palette(cx),
            PaletteAction::OpenConfigFolder => self.open_config_folder(cx),
            PaletteAction::OpenCrashLog => self.open_crash_log(cx),
            PaletteAction::ToggleTerminal => self.toggle_terminal(window, cx),
            PaletteAction::WorktreeFiles => self.edit_worktree_include(cx),
            PaletteAction::PasteImage => self.paste_image_from_clipboard(cx),
            PaletteAction::CompactContext => self.compact_session_context(cx),
            PaletteAction::ExportMarkdown => self.export_session_markdown(cx),
            PaletteAction::ResetContext => self.clear_session_context(cx),
            PaletteAction::PickWorkdir => self.pick_workspace_folder(false, cx),
            PaletteAction::NewSession => self.open_new_session_modal(window, cx),
            PaletteAction::NewChat => self.new_chat_focused(window, cx),
            PaletteAction::OpenSettings => self.open_settings(window, cx),
            PaletteAction::OpenThemeStudio => self.open_theme_studio(window, cx),
            PaletteAction::StopRun => self.stop_run_shortcut(cx),
            PaletteAction::NextWaiting => self.jump_to_waiting(cx),
            PaletteAction::NextSession => self.cycle_session(true, cx),
            PaletteAction::PrevSession => self.cycle_session(false, cx),
            PaletteAction::ZoomIn => self.zoom(Some(true), cx),
            PaletteAction::ZoomOut => self.zoom(Some(false), cx),
            PaletteAction::ZoomReset => self.zoom(None, cx),
            PaletteAction::FindInChat => self.open_find(window, cx),
            PaletteAction::ShowShortcuts => self.open_shortcuts(cx),
            PaletteAction::RenameSession => {
                let sid = self.active_session().id.clone();
                if !self.sessions.iter().any(|s| s.id == sid) {
                    self.status_notice = Some("No session to rename yet".into());
                } else {
                    // A search filter could hide the active row: clear it first.
                    self.session_search_gen = self.session_search_gen.wrapping_add(1);
                    self.session_search_hits.clear();
                    self.session_search_query.clear();
                    self.session_search_input
                        .update(cx, |s, cx| s.set_value("", window, cx));
                    if !self.sessions_open {
                        self.toggle_sessions(cx);
                    }
                    self.begin_session_rename(&sid, window, cx);
                }
            }
            PaletteAction::TogglePinSession => {
                let sid = self.active_session().id.clone();
                if !self.sessions.iter().any(|s| s.id == sid) {
                    self.status_notice = Some("No session to pin yet".into());
                } else {
                    self.toggle_session_pin(&sid, cx);
                }
            }
            PaletteAction::ToggleArchiveSession => {
                let sid = self.active_session().id.clone();
                if !self.sessions.iter().any(|s| s.id == sid) {
                    self.status_notice = Some("No session to archive yet".into());
                } else {
                    self.toggle_session_archive(&sid, cx);
                }
            }
            PaletteAction::ToggleShowArchived => {
                self.show_archived = !self.show_archived;
                cx.notify();
            }
            PaletteAction::SwitchSession { session_id } => {
                self.select_session_by_id(&session_id, cx);
            }
            PaletteAction::SetSurfaceTheme(theme) => {
                self.choose_surface(theme.into(), window, cx);
            }
            PaletteAction::CustomSurface => {
                self.choose_surface(self.custom_surface(), window, cx);
                self.open_settings(window, cx);
                self.settings_tab = super::SettingsTab::Appearance;
            }
            PaletteAction::SetAccentHex(hex) => {
                self.config.appearance.accent_hex = hex.clone();
                self.accent_hex_input
                    .update(cx, |s, cx| s.set_value(hex, window, cx));
                let _ = self.save_config();
            }
            PaletteAction::SetDensity(density) => {
                self.config.appearance.density = density;
                let _ = self.save_config();
            }
            PaletteAction::ResetSessionsWidth => {
                self.reset_sessions_pane_width(cx);
            }
            PaletteAction::ToggleFocus => {
                self.toggle_focus(cx);
            }
            PaletteAction::ResetInspectorWidth => {
                self.reset_inspector_pane_width(cx);
            }
            PaletteAction::SetAnimationFeel(feel) => {
                self.config.appearance.animation_feel = feel;
                let _ = self.save_config();
            }
        }

        self.restore_palette_focus_after_action(window, cx);
        cx.notify();
    }

    pub(super) fn render_command_palette(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Menus);
        let vis = self.palette_overlay.last_visuals();
        if !vis.visible {
            return None;
        }

        let p = self.palette();
        let max_list_h = self.palette_list_viewport_height(window);
        let scroll_y = f32::from(self.palette_scroll_handle.offset().y);
        let snap = |v: f32| f32::from(window.pixel_snap(px(v)));
        let (pad, pitch) = (snap(PALETTE_LIST_PAD_Y_PX), snap(PALETTE_ROW_HEIGHT_PX) + snap(PALETTE_ROW_GAP_PX));
        // Only the rows on screen are built; `total` and `in_view` leave room for the rest.
        let view_of = |results: &[PaletteCommand]| {
            let in_view = palette_rows_in_view(results.len(), scroll_y, max_list_h, pitch);
            (results.len(), results[in_view.clone()].to_vec(), in_view)
        };
        let (query, (total, results, in_view), selected_idx) = if vis.interactive {
            self.ensure_palette_results();
            self.palette_state.sync_cached_selection();
            (
                self.palette_state.query.clone(),
                view_of(self.palette_state.cached_results()),
                self.palette_state.selected_index,
            )
        } else if let Some(snap) = self.palette_overlay.close_snapshot() {
            (snap.query.clone(), view_of(&snap.results), snap.selected_index)
        } else {
            return None;
        };

        let viewport_w: f32 = self.workspace_w(window);
        let viewport_h: f32 = window.viewport_size().height.into();
        let panel_w = (viewport_w - 32.0).clamp(320.0, 540.0);
        let top_offset = if viewport_h < 620.0 { 46.0 } else { 64.0 };
        let anchored_top = (top_offset + vis.slide_y_px).max(0.0);

        let mut dim_bg = if p.is_light {
            rgba(0x16161838)
        } else {
            rgba(0x00000088)
        };
        dim_bg.a *= vis.backdrop_opacity_scale;

        let result_count_label = if query.trim().is_empty() {
            format!("{total} commands")
        } else if total == 1 {
            "1 match".into()
        } else {
            format!("{total} matches")
        };

        let list_body: AnyElement = if results.is_empty() {
            let trimmed = query.trim();
            div()
                .id("command-palette-empty")
                .w_full()
                .px_4()
                .py(px(28.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1p5()
                .child(
                    svg()
                        .path("icons/search.svg")
                        .size(px(16.))
                        .text_color(p.ink_3),
                )
                .child(
                    div()
                        .text_size(crate::ui::theme::ts(12.5))
                        .font_medium()
                        .text_color(p.ink_1)
                        .child(format!("No commands matching \"{trimmed}\"")),
                )
                .child(
                    div()
                        .text_size(crate::ui::theme::ts(11.5))
                        .text_color(p.ink_3)
                        .child("Try an action, template, session, surface theme, accent, or Esc to close."),
                )
                .into_any_element()
        } else {
            let hover_bg = p.hover;
            let selected_ink = accent_label_ink(&p);
            let rows: Vec<AnyElement> = in_view
                .clone()
                .zip(&results)
                .map(|(idx, cmd)| {
                    self.render_palette_row(
                        idx,
                        cmd,
                        idx == selected_idx,
                        vis.interactive,
                        &p,
                        hover_bg,
                        selected_ink,
                        cx,
                    )
                })
                .collect();

            div()
                .id("command-palette-list")
                .w_full()
                .max_h(px(max_list_h))
                .overflow_y_scroll()
                .track_scroll(&self.palette_scroll_handle)
                .child(
                    div()
                        .w_full()
                        .flex_none()
                        .px_1p5()
                        .pt(px(pad + in_view.start as f32 * pitch))
                        .pb(px(pad + (total - in_view.end) as f32 * pitch))
                        .flex()
                        .flex_col()
                        .gap(px(PALETTE_ROW_GAP_PX))
                        .children(rows),
                )
                .into_any_element()
        };

        let search_slot: AnyElement = if vis.interactive {
            Input::new(&self.palette_search_input)
                .appearance(false)
                .into_any_element()
        } else {
            div()
                .h(px(22.))
                .flex()
                .items_center()
                .text_size(crate::ui::theme::ts(13.))
                .text_color(if query.is_empty() { p.ink_3 } else { p.ink_1 })
                .truncate()
                .child(if query.is_empty() {
                    "Search commands, templates, sessions, themes…".to_string()
                } else {
                    query.clone()
                })
                .into_any_element()
        };

        let header = div()
            .id("command-palette-header")
            .w_full()
            .px_3()
            .py_2()
            .bg(p.bg_1)
            .border_b_1()
            .border_color(p.line)
            .when_some(crate::ui::theme::inner_corner(crate::ui::theme::tokens::Area::Menus, 10.), |d, r| d.rounded_t(r))
            .flex()
            .items_center()
            .gap_2()
            .child(
                svg()
                    .path("icons/search.svg")
                    .size(px(14.))
                    .text_color(p.ink_2)
                    .flex_shrink_0(),
            )
            .child(div().flex_1().min_w_0().child(search_slot))
            .child(kbd_chip(&p, "Esc"));

        let footer = div()
            .id("command-palette-footer")
            .w_full()
            .px_3()
            .py_1p5()
            .bg(p.bg_0)
            .border_t_1()
            .border_color(p.line)
            .when_some(crate::ui::theme::inner_corner(crate::ui::theme::tokens::Area::Menus, 10.), |d, r| d.rounded_b(r))
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(footer_hint(&p, "Up/Down", "Select"))
                    .child(footer_hint(&p, "Enter", "Run"))
                    .child(footer_hint(&p, "Esc", "Close")),
            )
            .child(
                div()
                    .text_size(crate::ui::theme::ts(10.5))
                    .text_color(p.ink_3)
                    .flex_shrink_0()
                    .child(result_count_label),
            );

        let palette_shadow = self.motion().is_fluid_family().then(|| {
            let shadow_color = if p.is_light {
                rgba(0x382e1f18)
            } else {
                rgba(0x00000078)
            };
            vec![compute_overlay_shadow(shadow_color, 8.0, 20.0, vis.progress)]
        });

        let overlay = div()
            .id("command-palette-backdrop")
            .absolute()
            .inset_0()
            .bg(dim_bg)
            .flex()
            .items_start()
            .justify_center()
            .pt(px(anchored_top))
            .when(vis.interactive, |d| {
                d.occlude().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.dismiss_palette(window, cx);
                    }),
                )
            })
            .child(
                div()
                    .id("command-palette-panel")
                    .w(px(panel_w))
                    .rounded(crate::ui::palette::corner(10.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line_strong)
                    .opacity(vis.opacity)
                    .when_some(palette_shadow, |d, s| d.shadow(s))
                    .relative()
                    .map(|d| crate::ui::theme::skin(d, crate::ui::theme::tokens::Area::Menus))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .when(vis.interactive, |d| {
                        d.on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                    })
                    .child(header)
                    .child(list_body)
                    .child(footer),
            );

        Some(deferred(overlay).with_priority(10).into_any_element())
    }

    #[allow(clippy::too_many_arguments)]
    fn render_palette_row(
        &self,
        idx: usize,
        cmd: &PaletteCommand,
        is_selected: bool,
        interactive: bool,
        p: &OledPalette,
        hover_bg: Rgba,
        selected_ink: Rgba,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let action = cmd.action.clone();
        let row_bg = if is_selected { p.signal_soft } else { p.bg_1 };
        let row_border = if is_selected {
            p.signal
        } else {
            rgba(0x00000000)
        };

        let leading_icon: AnyElement = match cmd.icon {
            CommandIcon::AccentSwatch(raw_rgb) => {
                let swatch = if p.is_light && raw_rgb == 0xf3f2ee {
                    rgb(0x18181b)
                } else {
                    rgb(raw_rgb)
                };
                div()
                    .w(px(12.))
                    .h(px(12.))
                    .rounded_full()
                    .bg(swatch)
                    .border_1()
                    .border_color(if is_selected { p.ink_1 } else { p.line_strong })
                    .flex_shrink_0()
                    .into_any_element()
            }
            icon => {
                let (icon_path, icon_color) = match icon {
                    CommandIcon::Action => ("icons/play.svg", if is_selected { p.ink_1 } else { p.ink_2 }),
                    CommandIcon::Template => ("icons/tools.svg", if is_selected { p.ink_1 } else { p.ink_2 }),
                    CommandIcon::Session => ("icons/compose.svg", if is_selected { p.ink_1 } else { p.ink_2 }),
                    CommandIcon::Chat => ("icons/chat.svg", if is_selected { p.ink_1 } else { p.ink_2 }),
                    CommandIcon::Palette => ("icons/palette.svg", if is_selected { p.ink_1 } else { p.ink_2 }),
                    CommandIcon::Layout => ("icons/sidebar.svg", if is_selected { p.ink_1 } else { p.ink_2 }),
                    CommandIcon::Motion => ("icons/bolt.svg", if is_selected { p.ink_1 } else { p.ink_2 }),
                    CommandIcon::Terminal => ("icons/terminal.svg", if is_selected { p.ink_1 } else { p.ink_2 }),
                    CommandIcon::Browser => ("icons/browser.svg", if is_selected { p.ink_1 } else { p.ink_2 }),
                    CommandIcon::Files => ("icons/files.svg", if is_selected { p.ink_1 } else { p.ink_2 }),
                    CommandIcon::Mic => ("icons/mic.svg", if is_selected { p.ink_1 } else { p.ink_2 }),
                    CommandIcon::Image => ("icons/image.svg", if is_selected { p.ink_1 } else { p.ink_2 }),
                    CommandIcon::Folder => ("icons/folder.svg", if is_selected { p.ink_1 } else { p.ink_2 }),
                    CommandIcon::Settings => ("icons/settings.svg", if is_selected { p.ink_1 } else { p.ink_2 }),
                    CommandIcon::Review => ("icons/branch.svg", if is_selected { selected_ink } else { selected_ink }),
                    CommandIcon::AccentSwatch(_) => unreachable!(),
                };
                svg()
                    .path(icon_path)
                    .size(px(13.))
                    .text_color(icon_color)
                    .flex_shrink_0()
                    .into_any_element()
            }
        };

        let title_color = if cmd.accent_title && !is_selected {
            selected_ink
        } else {
            p.ink_1
        };

        div()
            .id(ElementId::Name(SharedString::from(format!(
                "palette-row-{idx}-{}",
                cmd.id
            ))))
            .w_full()
            .h(px(PALETTE_ROW_HEIGHT_PX))
            .px_2p5()
            .rounded(crate::ui::palette::corner(6.))
            .bg(row_bg)
            .border_1()
            .border_color(row_border)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .when(interactive, |d| {
                d.cursor_pointer()
                    .when(!is_selected, |s| s.hover(move |h| h.bg(hover_bg)))
                    .active(|s| crate::ui::theme::press(s, 0.84))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.run_palette_action(action.clone(), window, cx);
                        }),
                    )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(leading_icon)
                    .child(
                        div()
                            .text_size(crate::ui::theme::ts(12.5))
                            .when(is_selected, |d| d.font_medium())
                            .text_color(title_color)
                            .truncate()
                            .child(cmd.title.clone()),
                    )
                    .when_some(cmd.subtitle.clone(), |d, sub| {
                        d.child(
                            div()
                                .text_size(crate::ui::theme::ts(11.))
                                .text_color(if is_selected { p.ink_2 } else { p.ink_3 })
                                .truncate()
                                .child(sub),
                        )
                    })
                    .when(cmd.is_current, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(crate::ui::palette::corner(4.))
                                .bg(if is_selected { p.bg_2 } else { p.signal_soft })
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    svg()
                                        .path("icons/check.svg")
                                        .size(px(9.5))
                                        .text_color(selected_ink),
                                )
                                .child(
                                    div()
                                        .text_size(crate::ui::theme::ts(10.))
                                        .font_medium()
                                        .text_color(selected_ink)
                                        .child("Current"),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .when_some(cmd.shortcut, |d, sc| d.child(kbd_chip(p, sc)))
                    .child(
                        div()
                            .text_size(crate::ui::theme::ts(10.5))
                            .text_color(if is_selected { p.ink_2 } else { p.ink_3 })
                            .child(cmd.category_tag),
                    ),
            )
            .into_any_element()
    }
}

fn footer_hint(p: &OledPalette, key: &str, label: &str) -> gpui_kit::Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(kbd_chip(p, key))
        .child(
            div()
                .text_size(crate::ui::theme::ts(10.5))
                .text_color(p.ink_3)
                .child(label.to_string()),
        )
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

fn blend_over(fg: Rgba, bg: Rgba) -> Rgba {
    let a = fg.a.clamp(0.0, 1.0);
    Rgba {
        r: fg.r * a + bg.r * (1.0 - a),
        g: fg.g * a + bg.g * (1.0 - a),
        b: fg.b * a + bg.b * (1.0 - a),
        a: 1.0,
    }
}

fn wcag_contrast(fg: Rgba, bg: Rgba) -> f32 {
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

/// Returns a legible foreground ink (>= 4.5:1) for accented labels and `Current` badges
/// across every surface theme and accent preset.
fn accent_label_ink(p: &OledPalette) -> Rgba {
    let tinted_bg_1 = blend_over(p.signal_soft, p.bg_1);
    let tinted_bg_2 = blend_over(p.signal_soft, p.bg_2);
    if !p.is_light
        && wcag_contrast(p.signal, tinted_bg_1) >= 4.5
        && wcag_contrast(p.signal, tinted_bg_2) >= 4.5
        && wcag_contrast(p.signal, p.bg_2) >= 4.5
    {
        p.signal
    } else if p.is_light
        && wcag_contrast(p.signal, tinted_bg_1) >= 4.5
        && wcag_contrast(p.signal, tinted_bg_2) >= 4.5
    {
        p.signal
    } else {
        p.ink_1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppearanceSettings, SurfaceTheme};
    use crate::ui::palette::ACCENT_PRESETS;

    #[test]
    fn accent_label_ink_meets_aa_contrast_for_all_surfaces_and_accents() {
        for theme in SurfaceTheme::all() {
            for (name, hex) in ACCENT_PRESETS {
                let mut appearance = AppearanceSettings::default();
                appearance.theme = theme;
                appearance.accent_hex = hex.into();
                let p = OledPalette::from_appearance(&appearance);
                let ink = accent_label_ink(&p);
                let row_bg = blend_over(p.signal_soft, p.bg_1);
                let ratio = wcag_contrast(ink, row_bg);
                assert!(
                    ratio >= 4.5,
                    "expected >= 4.5:1 contrast for {:?} / {} ({}), got {:.2}",
                    theme,
                    name,
                    hex,
                    ratio
                );
            }
        }
    }
}
