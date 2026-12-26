use std::time::Instant;

use gpui_kit::{
    AnimationExt as _, AnyElement, Context, Div, ElementId,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled, Transformation, Window,
    base::animation::Lerp,
    component::{StyledExt as _, input::Input},
    deferred, div, point, prelude::FluentBuilder as _, px, radians, rgba, svg,
};

use super::{COMPACT_CHAIN_STAGES, MuApp, NodePopoverCloseSnapshot};
use crate::model::{AgentNode, EffortLevel, ModelSpec, Provider};
use crate::ui::a11y::{a11y_button, a11y_option, a11y_switch, a11y_tab, activation_key};
use crate::ui::agent_setup::{
    AgentSetupKeyIntent, AgentSetupNestedSurface, ModelPickerEntry, ModelProviderFilter,
    can_move_node, can_remove_node, can_step_worker, compute_agent_setup_geometry,
    effort_options_for_model, estimated_node_anchor_x, filter_agent_setup_models,
    grouped_role_presets, matched_role_preset, reorder_session_node, route_agent_setup_keystroke,
    sandbox_options, sandbox_short_label, step_effort, trigger_options, trigger_short_label,
    worker_range_label,
};
use crate::ui::fluid_controls::{lerp_rgba, transparent_of};
use crate::ui::motion::ease_out_ui;
use crate::ui::palette::OledPalette;
use crate::ui::primitives::{ButtonVariant, action_button, kbd_chip};

impl MuApp {
    /// Updates cached viewport/column geometry and prunes settled inner tracks for the
    /// Agent Setup panel. Returns `true` if any inner Fluid transition still needs frames.
    pub(super) fn sync_agent_setup_frame(&mut self, window: &Window) -> bool {
        let vw: f32 = self.workspace_w(window);
        let vh: f32 = window.viewport_size().height.into();
        let (col_w, col_left_x) = if let Some(slides) = self.layout.last_pane_slides {
            let center_left_x = slides.rail.clip_w;
            let available_w = vw
                - center_left_x
                - (slides.inspector.right_pad_px - slides.content_pad_x)
                - slides.diff.clip_w
                - slides.files.clip_w
                - slides.live_view.clip_w;
            let col_w = slides.column_w;
            let col_left_x = center_left_x + ((available_w - col_w) * 0.5).max(0.0);
            (col_w, col_left_x)
        } else {
            let col_w = vw.min(crate::ui::theme::column_width());
            let col_left_x = ((vw - col_w) * 0.5).max(0.0);
            (col_w, col_left_x)
        };

        self.agent_setup.last_viewport = (vw, vh);
        self.agent_setup.last_column_w = col_w;
        self.agent_setup.last_column_left_x = col_left_x;

        let now = Instant::now();
        let motion = self.motion();
        self.agent_setup.prune_settled(now, motion);
        self.agent_setup.is_animating(now, motion)
    }

    pub(super) fn open_agent_setup_for_node(
        &mut self,
        node_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(node) = self
            .active_session()
            .nodes
            .iter()
            .find(|n| n.id == node_id)
            .cloned()
        {
            self.agent_setup.inputs_syncing = true;
            self.node_role_input
                .update(cx, |s, cx| s.set_value(node.role.clone(), window, cx));
            self.node_brief_input
                .update(cx, |s, cx| s.set_value(node.brief.clone(), window, cx));
            self.custom_model_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            self.agent_setup.inputs_syncing = false;
            self.agent_setup.reset_for_node(&node);
            self.agent_setup_scroll_handle
                .set_offset(point(px(0.), px(0.)));
            self.agent_setup_role_list_scroll
                .set_offset(point(px(0.), px(0.)));
            self.agent_setup_model_list_scroll
                .set_offset(point(px(0.), px(0.)));
        }
        self.clear_suggestions();
        self.selected_node_id = Some(node_id);
        self.popover_anim_gen += 1;
        cx.notify();
    }

    pub(super) fn dismiss_agent_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_node_id.is_none() {
            return;
        }
        let now = Instant::now();
        let motion = self.motion();
        self.agent_setup
            .set_nested(AgentSetupNestedSurface::None, now, motion);
        self.agent_setup.inputs_syncing = true;
        self.custom_model_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.agent_setup.inputs_syncing = false;
        self.selected_node_id = None;
        if !self.has_modal_overlay_open() {
            self.composer_input.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    pub(super) fn dismiss_agent_setup_nested(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = Instant::now();
        let motion = self.motion();
        if self.agent_setup.close_nested(now, motion) {
            self.agent_setup.inputs_syncing = true;
            self.custom_model_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            self.agent_setup.inputs_syncing = false;
            window.focus(&self.focus_handle, cx);
            cx.notify();
            true
        } else {
            false
        }
    }

    pub(super) fn handle_agent_setup_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(intent) = route_agent_setup_keystroke(
            &ev.keystroke,
            self.has_modal_overlay_open(),
            self.selected_node_id.is_some(),
            self.agent_setup.nested,
        ) else {
            return false;
        };

        match intent {
            AgentSetupKeyIntent::DismissNested => {
                window.prevent_default();
                cx.stop_propagation();
                self.dismiss_agent_setup_nested(window, cx);
                true
            }
            AgentSetupKeyIntent::DismissPanel => {
                window.prevent_default();
                cx.stop_propagation();
                self.dismiss_agent_setup(window, cx);
                true
            }
            AgentSetupKeyIntent::RoleMoveSelection(delta) => {
                window.prevent_default();
                cx.stop_propagation();
                if self.agent_setup.move_role_highlight(delta) {
                    cx.notify();
                }
                true
            }
            AgentSetupKeyIntent::RoleConfirm => {
                window.prevent_default();
                cx.stop_propagation();
                self.apply_agent_setup_role_preset(self.agent_setup.highlighted_role_idx, window, cx);
                true
            }
            AgentSetupKeyIntent::ModelMoveSelection(delta) => {
                window.prevent_default();
                cx.stop_propagation();
                let count = self.agent_setup_filtered_models().entries.len();
                if self.agent_setup.move_model_highlight(delta, count) {
                    cx.notify();
                }
                true
            }
            AgentSetupKeyIntent::ModelConfirm => {
                window.prevent_default();
                cx.stop_propagation();
                self.confirm_agent_setup_model_highlight(window, cx);
                true
            }
            AgentSetupKeyIntent::Passthrough => false,
        }
    }

    pub(super) fn move_selected_node(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(target_id) = self.selected_node_id.clone() else {
            return;
        };
        let moved = reorder_session_node(&mut self.active_session_mut().nodes, &target_id, delta);
        if moved {
            self.persist_sessions(cx);
            cx.notify();
        }
    }

    fn apply_agent_setup_role_preset(
        &mut self,
        flat_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let presets = AgentNode::role_presets();
        let Some(preset) = presets.get(flat_idx) else {
            return;
        };
        let preset_id = preset.id;
        let next_effort = preset.effort;
        self.agent_setup.highlighted_role_idx = flat_idx;
        self.agent_setup.inputs_syncing = true;
        self.apply_role_preset(preset_id, window, cx);
        self.agent_setup.inputs_syncing = false;
        let now = Instant::now();
        let motion = self.motion();
        self.agent_setup.animate_effort(next_effort, now, motion);
        self.agent_setup
            .set_nested(AgentSetupNestedSurface::None, now, motion);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn agent_setup_selected_node(&self) -> Option<AgentNode> {
        let target_id = self.selected_node_id.as_ref()?;
        self.active_session()
            .nodes
            .iter()
            .find(|n| &n.id == target_id)
            .cloned()
    }

    fn agent_setup_filtered_models(&self) -> crate::ui::agent_setup::ModelPickerResult {
        let (active_id, fallback_prov) = self
            .agent_setup_selected_node()
            .map(|n| (n.model.cli_model_id, n.model.provider))
            .unwrap_or_else(|| (String::new(), Provider::Anthropic));
        filter_agent_setup_models(
            &self.provider_catalog.models,
            self.agent_setup.model_provider_filter,
            &self.agent_setup.model_search_query,
            &active_id,
            self.show_older_models_composer,
            fallback_prov,
        )
    }

    pub(super) fn select_agent_setup_model_entry(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = self.agent_setup_filtered_models();
        let Some(entry) = result.entries.get(idx).cloned() else {
            return;
        };
        match entry {
            ModelPickerEntry::Catalog(spec) => {
                self.mutate_selected_node(|n| n.model = spec, cx);
            }
            ModelPickerEntry::CustomId { id, provider } => {
                let resolved =
                    ModelSpec::resolve_from_catalog(&id, &self.provider_catalog.models);
                self.mutate_selected_node(
                    |n| {
                        if let Some(spec) = resolved.clone() {
                            n.model = spec;
                        } else {
                            n.model = ModelSpec::custom(id.clone(), provider);
                        }
                    },
                    cx,
                );
            }
        }
        self.agent_setup.highlighted_model_idx = idx;
        let now = Instant::now();
        let motion = self.motion();
        self.agent_setup
            .set_nested(AgentSetupNestedSurface::None, now, motion);
        self.agent_setup.inputs_syncing = true;
        self.custom_model_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.agent_setup.inputs_syncing = false;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn confirm_agent_setup_model_highlight(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.agent_setup_filtered_models().entries.len();
        if count == 0 {
            return;
        }
        let idx = self.agent_setup.highlighted_model_idx.min(count - 1);
        self.select_agent_setup_model_entry(idx, window, cx);
    }

    fn set_agent_setup_effort(&mut self, lvl: EffortLevel, cx: &mut Context<Self>) {
        self.mutate_selected_node(|n| n.effort = lvl, cx);
        self.agent_setup
            .animate_effort(lvl, Instant::now(), self.motion());
    }

    fn toggle_agent_setup_ultracode(&mut self, cx: &mut Context<Self>) {
        let mut next_ultra = false;
        let mut bumped_effort = false;
        self.mutate_selected_node(
            |n| {
                n.ultracode = !n.ultracode;
                next_ultra = n.ultracode;
                if n.ultracode {
                    n.effort = EffortLevel::Max;
                    bumped_effort = true;
                }
            },
            cx,
        );
        let now = Instant::now();
        let motion = self.motion();
        self.agent_setup.animate_ultracode(next_ultra, now, motion);
        if bumped_effort {
            self.agent_setup
                .animate_effort(EffortLevel::Max, now, motion);
        }
    }

    pub(super) fn render_agent_setup_dismiss_backdrop(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.selected_node_id.is_none() || self.has_modal_overlay_open() {
            return None;
        }
        Some(
            deferred(
                div()
                    .id("agent-setup-dismiss-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.dismiss_agent_setup(window, cx);
                        }),
                    ),
            )
            .with_priority(4)
            .into_any_element(),
        )
    }

    pub(super) fn render_agent_setup_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Menus);
        let motion = self.motion();
        let is_fluid = motion.is_fluid_family();
        let vis = self.node_popover_overlay.last_visuals();
        let interactive = if is_fluid {
            if !vis.visible {
                return None;
            }
            vis.interactive
        } else {
            true
        };

        let (node, node_idx, node_count, can_delete, can_move_left, can_move_right, role_text, brief_text) =
            if interactive {
                let target_id = self.selected_node_id.as_ref()?;
                let nodes = &self.active_session().nodes;
                let idx = nodes.iter().position(|n| &n.id == target_id)?;
                let node = nodes[idx].clone();
                let count = nodes.len();
                (
                    node,
                    idx,
                    count,
                    can_remove_node(nodes, target_id),
                    can_move_node(nodes, target_id, -1),
                    can_move_node(nodes, target_id, 1),
                    String::new(),
                    String::new(),
                )
            } else {
                let snap: &NodePopoverCloseSnapshot = self.node_popover_overlay.close_snapshot()?;
                (
                    snap.node.clone(),
                    snap.node_index,
                    snap.node_count,
                    snap.can_delete,
                    snap.can_move_left,
                    snap.can_move_right,
                    snap.role_text.clone(),
                    snap.brief_text.clone(),
                )
            };

        let p = self.palette();
        let now = Instant::now();
        let reduced = motion.is_reduced();

        let (vw, vh) = self.agent_setup.last_viewport;
        let compact_chain = node_count >= COMPACT_CHAIN_STAGES;
        let anchor_rel_x = estimated_node_anchor_x(node_idx, node_count, compact_chain);
        let geom = compute_agent_setup_geometry(
            vw,
            vh,
            self.agent_setup.last_column_w,
            self.agent_setup.last_column_left_x,
            anchor_rel_x,
        );

        let role_p = self.agent_setup.role_dropdown_progress(now, motion);
        let model_p = self.agent_setup.model_dropdown_progress(now, motion);
        let overflow_p = self.agent_setup.overflow_progress(now, motion);
        let effort_pos = self.agent_setup.effort_position(now, motion);
        let ultra_p = self.agent_setup.ultracode_progress(now, motion);
        let adv_p = self.agent_setup.advanced_progress(now, motion);

        let shadow_color = if p.is_light {
            rgba(0x382e1f18)
        } else {
            rgba(0x00000080)
        };

        // A chat has a model and an effort, and nothing else to set up.
        let chat = self.active_session().chat;
        let header = self.render_agent_setup_header(
            &p,
            &node,
            node_idx,
            node_count,
            interactive,
            &role_text,
            cx,
        );
        let role_section = self.render_agent_setup_role_and_job(
            &p,
            &node,
            interactive,
            role_p,
            reduced,
            &brief_text,
            cx,
        );
        let model_section =
            self.render_agent_setup_model_section(&p, &node, interactive, model_p, reduced, cx);
        let effort_section = self.render_agent_setup_effort_and_ultracode(
            &p,
            &node,
            geom.width_px,
            geom.compact_layout,
            interactive,
            effort_pos,
            ultra_p,
            cx,
        );
        let workers_section = self.render_agent_setup_workers_section(&p, &node, interactive, cx);
        let advanced_section =
            self.render_agent_setup_advanced_section(&p, &node, interactive, adv_p, reduced, cx);

        let esc_hint = if self.agent_setup.nested != AgentSetupNestedSurface::None {
            "Close menu"
        } else {
            "Close"
        };

        let footer = div()
            .w_full()
            .h(px(40.))
            .px(px(12.))
            .bg(p.bg_1)
            .border_t_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(kbd_chip(&p, "Esc"))
                    .child(
                        div()
                            .text_size(self.fs(10.5))
                            .text_color(p.ink_3)
                            .child(esc_hint),
                    ),
            )
            .child(
                a11y_button(
                    action_button(
                        "agent-setup-done-btn",
                        &p,
                        ButtonVariant::Primary,
                        "Done",
                        self.fs(11.5),
                        crate::ui::palette::corner(6.),
                    ),
                    p.signal,
                    "Done",
                    interactive,
                )
                    .h(px(26.))
                    .px(px(12.))
                    .when(interactive, |d| {
                        d.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.dismiss_agent_setup(window, cx);
                            }),
                        )
                        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                            if activation_key(&ev.keystroke).is_some() {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.dismiss_agent_setup(window, cx);
                            }
                        }))
                    }),
            );

        let overflow_menu = if overflow_p > 0.01 {
            let overflow_interactive =
                interactive && self.agent_setup.nested == AgentSetupNestedSurface::OverflowMenu;
            let hover_bg = p.hover;
            let move_left_btn = a11y_button(
                div().id("agent-setup-move-left-btn"),
                p.signal,
                "Move agent earlier in chain",
                overflow_interactive && can_move_left,
            )
            .w_full()
            .h(px(28.))
            .px_2()
            .rounded(crate::ui::palette::corner(5.))
            .flex()
            .items_center()
            .gap_2()
            .opacity(if can_move_left { 1.0 } else { 0.4 })
            .when(overflow_interactive && can_move_left, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .active(|s| crate::ui::theme::press(s, 0.84))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.move_selected_node(-1, cx);
                        }),
                    )
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                        if activation_key(&ev.keystroke).is_some() {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.move_selected_node(-1, cx);
                        }
                    }))
            })
            .child(
                svg()
                    .path("icons/chevron-right.svg")
                    .size(px(12.))
                    .text_color(if can_move_left { p.ink_2 } else { p.ink_3 })
                    .flex_shrink_0()
                    .with_transformation(Transformation::rotate(radians(
                        std::f32::consts::PI,
                    ))),
            )
            .child(
                div()
                    .text_size(self.fs(11.5))
                    .font_medium()
                    .text_color(if can_move_left { p.ink_1 } else { p.ink_3 })
                    .child("Move left"),
            );

            let move_right_btn = a11y_button(
                div().id("agent-setup-move-right-btn"),
                p.signal,
                "Move agent later in chain",
                overflow_interactive && can_move_right,
            )
            .w_full()
            .h(px(28.))
            .px_2()
            .rounded(crate::ui::palette::corner(5.))
            .flex()
            .items_center()
            .gap_2()
            .opacity(if can_move_right { 1.0 } else { 0.4 })
            .when(overflow_interactive && can_move_right, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .active(|s| crate::ui::theme::press(s, 0.84))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.move_selected_node(1, cx);
                        }),
                    )
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                        if activation_key(&ev.keystroke).is_some() {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.move_selected_node(1, cx);
                        }
                    }))
            })
            .child(
                svg()
                    .path("icons/chevron-right.svg")
                    .size(px(12.))
                    .text_color(if can_move_right { p.ink_2 } else { p.ink_3 })
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .text_size(self.fs(11.5))
                    .font_medium()
                    .text_color(if can_move_right { p.ink_1 } else { p.ink_3 })
                    .child("Move right"),
            );

            let divider = div().w_full().h(px(1.)).my(px(2.)).bg(p.line);

            let remove_btn = a11y_button(
                div().id("agent-setup-remove-btn"),
                p.signal,
                "Remove agent from chain",
                overflow_interactive && can_delete,
            )
            .w_full()
            .h(px(28.))
            .px_2()
            .rounded(crate::ui::palette::corner(5.))
            .flex()
            .items_center()
            .gap_2()
            .opacity(if can_delete { 1.0 } else { 0.4 })
            .when(overflow_interactive && can_delete, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(p.diff_del_bg))
                    .active(|s| crate::ui::theme::press(s, 0.84))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.remove_selected_node(cx);
                            if !this.has_modal_overlay_open() {
                                this.composer_input
                                    .update(cx, |s, cx| s.focus(window, cx));
                            }
                        }),
                    )
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                        if activation_key(&ev.keystroke).is_some() {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.remove_selected_node(cx);
                            if !this.has_modal_overlay_open() {
                                this.composer_input
                                    .update(cx, |s, cx| s.focus(window, cx));
                            }
                        }
                    }))
            })
            .child(
                svg()
                    .path("icons/trash.svg")
                    .size(px(12.))
                    .text_color(p.diff_del_fg)
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .text_size(self.fs(11.5))
                    .font_medium()
                    .text_color(p.diff_del_fg)
                    .child("Remove"),
            );

            let menu_shadow = vec![crate::ui::fluid_overlay::compute_overlay_shadow(
                shadow_color,
                4.0,
                12.0,
                overflow_p,
            )];

            Some(
                div()
                    .id("agent-setup-overflow-menu")
                    .absolute()
                    .top(px(36.))
                    .right(px(36.))
                    .w(px(156.))
                    .p_1()
                    .rounded(crate::ui::palette::corner(7.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line_strong)
                    .opacity(overflow_p)
                    .shadow(menu_shadow)
                    .map(|d| crate::ui::theme::skin(d, crate::ui::theme::tokens::Area::Menus))
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .when(overflow_interactive, |d| {
                        d.occlude()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    })
                    .child(move_left_btn)
                    .child(move_right_btn)
                    .child(divider)
                    .child(remove_btn),
            )
        } else {
            None
        };

        let base_mb = 8.0_f32;
        let scroll_body = div()
            .id("agent-setup-scroll-body")
            .w_full()
            .flex_1()
            .min_h_0()
            .max_h(px(geom.max_body_h_px))
            .overflow_y_scroll()
            .track_scroll(&self.agent_setup_scroll_handle)
            .child(
                div()
                    .w_full()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .when(!chat, |d| d.child(role_section))
                    .child(model_section)
                    .child(effort_section)
                    .when(!chat, |d| d.child(workers_section).child(advanced_section)),
            );
        let pop_shadow = vec![crate::ui::fluid_overlay::compute_overlay_shadow(
            shadow_color,
            8.0,
            22.0,
            vis.progress,
        )];

        let pop = div()
            .id("node-popover")
            .absolute()
            .bottom_full()
            .left(px(geom.offset_x_px))
            .mb(px(if is_fluid {
                (base_mb - vis.slide_y_px).max(0.0)
            } else {
                base_mb
            }))
            .w(px(geom.width_px))
            .max_h(px(geom.max_popover_h_px))
            .rounded(self.rad())
            .bg(p.bg_0)
            .border_1()
            .border_color(p.line_strong)
            .shadow(pop_shadow)
            .overflow_hidden()
            .flex()
            .flex_col()
            .when(interactive, |d| {
                d.occlude().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        if this.agent_setup.nested == AgentSetupNestedSurface::OverflowMenu {
                            this.dismiss_agent_setup_nested(window, cx);
                        }
                    }),
                )
            })
            .child(header)
            .child(scroll_body)
            .child(footer)
            .children(overflow_menu);

        let animated: AnyElement = if is_fluid {
            pop.opacity(vis.opacity).into_any_element()
        } else {
            let pop_dur = motion.popover_duration();
            let offset = motion.reveal_offset_px();
            if pop_dur.is_zero() {
                pop.into_any_element()
            } else {
                let ease = ease_out_ui();
                pop.with_animation(
                    ElementId::Name(SharedString::from(format!(
                        "pop-anim-{}",
                        self.popover_anim_gen
                    ))),
                    self.motion().animation(pop_dur).with_easing(ease),
                    move |el, delta| {
                        let e = el.opacity(delta);
                        if offset > 0.0 {
                            e.mb(px((base_mb - Lerp::lerp(&offset, &0.0_f32, delta)).max(0.0)))
                        } else {
                            e
                        }
                    },
                )
                .into_any_element()
            }
        };

        Some(deferred(animated).with_priority(5).into_any_element())
    }

    #[allow(clippy::too_many_arguments)]
    fn render_agent_setup_header(
        &self,
        p: &OledPalette,
        node: &AgentNode,
        node_idx: usize,
        node_count: usize,
        interactive: bool,
        role_text: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let overflow_open = self.agent_setup.nested == AgentSetupNestedSurface::OverflowMenu;
        let selected_ink = p.signal_soft_fg;
        let order_badge = format!("{}/{}", node_idx + 1, node_count.max(1));
        let chat = self.active_session().chat;

        let leading_icon: AnyElement = if self.config.appearance.show_provider_logos {
            self.render_provider_icon(node.model.provider, 13.)
        } else {
            div()
                .w(px(8.))
                .h(px(8.))
                .rounded_full()
                .bg(p.role_color(node.kind))
                .flex_shrink_0()
                .into_any_element()
        };

        let name_slot: AnyElement = if interactive {
            div()
                .flex_1()
                .min_w_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        if this.agent_setup.nested != AgentSetupNestedSurface::None {
                            let motion = this.motion();
                            this.agent_setup.close_nested(Instant::now(), motion);
                            cx.notify();
                        }
                    }),
                )
                .child(Input::new(&self.node_role_input).appearance(false))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .text_size(self.fs(13.))
                .font_medium()
                .text_color(p.ink_1)
                .truncate()
                .child(if role_text.is_empty() {
                    node.role.clone()
                } else {
                    role_text.to_string()
                })
                .into_any_element()
        };

        div()
            .w_full()
            .h(px(40.))
            .px(px(12.))
            .bg(p.bg_1)
            .border_b_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(leading_icon)
                    .child(name_slot),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(crate::ui::palette::corner(4.))
                            .bg(p.bg_2)
                            .text_size(self.fs(10.))
                            .text_color(p.ink_3)
                            .when(chat, |d| d.hidden())
                            .child(order_badge),
                    )
                    .child(
                        a11y_button(
                            div().id("agent-setup-overflow-btn"),
                            p.signal,
                            "Agent actions: reorder or remove",
                            interactive,
                        )
                        .size(px(24.))
                        .rounded(crate::ui::palette::corner(5.))
                        .bg(if overflow_open { p.signal_soft } else { p.bg_1 })
                        .border_1()
                        .border_color(if overflow_open {
                            p.signal
                        } else {
                            rgba(0x00000000)
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(2.))
                        .when(chat, |d| d.hidden())
                        .when(interactive, |d| {
                            d.cursor_pointer()
                                .when(!overflow_open, |s| s.hover(|h| h.bg(p.hover)))
                                .active(|s| crate::ui::theme::press(s, 0.8))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        let motion = this.motion();
                                        this.agent_setup.toggle_nested(
                                            AgentSetupNestedSurface::OverflowMenu,
                                            Instant::now(),
                                            motion,
                                        );
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    }),
                                )
                                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                                    if activation_key(&ev.keystroke).is_some() {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        let motion = this.motion();
                                        this.agent_setup.toggle_nested(
                                            AgentSetupNestedSurface::OverflowMenu,
                                            Instant::now(),
                                            motion,
                                        );
                                        cx.notify();
                                    }
                                }))
                        })
                        .child(
                            div()
                                .size(px(2.5))
                                .rounded_full()
                                .bg(if overflow_open { selected_ink } else { p.ink_3 }),
                        )
                        .child(
                            div()
                                .size(px(2.5))
                                .rounded_full()
                                .bg(if overflow_open { selected_ink } else { p.ink_3 }),
                        )
                        .child(
                            div()
                                .size(px(2.5))
                                .rounded_full()
                                .bg(if overflow_open { selected_ink } else { p.ink_3 }),
                        ),
                    )
                    .child(
                        a11y_button(
                            div().id("agent-setup-close-btn"),
                            p.signal,
                            "Close agent setup",
                            interactive,
                        )
                        .size(px(24.))
                        .rounded(crate::ui::palette::corner(5.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(interactive, |d| {
                            d.cursor_pointer()
                                .hover(|s| s.bg(p.hover))
                                .active(|s| crate::ui::theme::press(s, 0.8))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        this.dismiss_agent_setup(window, cx);
                                    }),
                                )
                                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                                    if activation_key(&ev.keystroke).is_some() {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        this.dismiss_agent_setup(window, cx);
                                    }
                                }))
                        })
                        .child(
                            svg()
                                .path("icons/close.svg")
                                .size(px(12.))
                                .text_color(p.ink_3),
                        ),
                    ),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_agent_setup_role_and_job(
        &self,
        p: &OledPalette,
        node: &AgentNode,
        interactive: bool,
        role_p: f32,
        reduced: bool,
        brief_text: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let role_open = self.agent_setup.nested == AgentSetupNestedSurface::RoleDropdown;
        let selected_ink = p.signal_soft_fg;
        let active_preset = matched_role_preset(node);
        let role_label = active_preset
            .as_ref()
            .map(|(_, entry)| entry.role)
            .unwrap_or("Custom role");
        let role_group_tag = active_preset.as_ref().map(|(_, entry)| entry.category.label());
        let chevron_rot = if reduced {
            0.0
        } else {
            std::f32::consts::PI * role_p
        };

        let dropdown = if role_p > 0.01 {
            let dd_interactive = interactive && role_open;
            let groups = grouped_role_presets();
            let highlighted_idx = self.agent_setup.highlighted_role_idx;
            let active_id = active_preset.as_ref().map(|(_, p)| p.id);
            let hover_bg = p.hover;

            let mut group_blocks: Vec<AnyElement> = Vec::new();
            for (group_idx, (category, items)) in groups.into_iter().enumerate() {
                let mut rows: Vec<AnyElement> = Vec::new();
                for (flat_idx, entry) in items {
                    let is_selected = active_id == Some(entry.id);
                    let is_highlighted = flat_idx == highlighted_idx;
                    let row_bg = if is_highlighted {
                        p.signal_soft
                    } else if is_selected {
                        p.bg_2
                    } else {
                        rgba(0x00000000)
                    };

                    rows.push(
                        a11y_option(
                            div().id(ElementId::Name(SharedString::from(format!(
                                "agent-setup-role-opt-{flat_idx}-{}",
                                entry.id
                            )))),
                            p.signal,
                            format!("{} ({})", entry.role, category.label()),
                            is_selected,
                            dd_interactive,
                        )
                        .w_full()
                        .px(px(8.))
                        .py(px(5.))
                        .rounded(crate::ui::palette::corner(5.))
                        .bg(row_bg)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .when(dd_interactive, |d| {
                            d.cursor_pointer()
                                .when(!is_highlighted, |s| s.hover(move |h| h.bg(hover_bg)))
                                .active(|s| crate::ui::theme::press(s, 0.84))
                                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                                    if *over && this.agent_setup.highlighted_role_idx != flat_idx {
                                        this.agent_setup.highlighted_role_idx = flat_idx;
                                        cx.notify();
                                    }
                                }))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        this.apply_agent_setup_role_preset(flat_idx, window, cx);
                                    }),
                                )
                                .on_key_down(cx.listener(
                                    move |this, ev: &KeyDownEvent, window, cx| {
                                        if activation_key(&ev.keystroke).is_some() {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            this.apply_agent_setup_role_preset(
                                                flat_idx, window, cx,
                                            );
                                        }
                                    },
                                ))
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_2()
                                .when(self.config.appearance.show_provider_logos, |d| {
                                    d.child(self.render_provider_icon(entry.model.provider, 11.5))
                                })
                                .child(
                                    div()
                                        .text_size(self.fs(12.))
                                        .when(is_selected || is_highlighted, |d| d.font_medium())
                                        .text_color(if is_highlighted {
                                            selected_ink
                                        } else {
                                            p.ink_1
                                        })
                                        .truncate()
                                        .child(entry.role),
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
                                        .text_size(self.fs(10.))
                                        .text_color(p.ink_3)
                                        .child(entry.model.display_name.clone()),
                                )
                                .child(
                                    div()
                                        .w(px(12.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when(is_selected, |d| {
                                            d.child(
                                                svg()
                                                    .path("icons/check.svg")
                                                    .size(px(11.))
                                                    .text_color(selected_ink),
                                            )
                                        }),
                                ),
                        )
                        .into_any_element(),
                    );
                }

                group_blocks.push(
                    div()
                        .w_full()
                        .when(group_idx > 0, |d| {
                            d.mt_1().pt_1().border_t_1().border_color(p.line)
                        })
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .px(px(8.))
                                .py(px(2.))
                                .text_size(self.fs(9.5))
                                .font_medium()
                                .text_color(p.ink_3)
                                .child(category.label().to_ascii_uppercase()),
                        )
                        .children(rows)
                        .into_any_element(),
                );
            }

            Some(
                div()
                    .w_full()
                    .max_h(px(214.0 * role_p))
                    .opacity(role_p)
                    .overflow_hidden()
                    .child(
                        div()
                            .id("agent-setup-role-dropdown")
                            .mt(px(4.))
                            .w_full()
                            .max_h(px(208.))
                            .rounded(crate::ui::palette::corner(7.))
                            .bg(p.bg_1)
                            .border_1()
                            .border_color(p.line_strong)
                            .overflow_y_scroll()
                            .track_scroll(&self.agent_setup_role_list_scroll)
                            .child(
                                div()
                                    .w_full()
                                    .flex_none()
                                    .p_1()
                                    .flex()
                                    .flex_col()
                                    .children(group_blocks),
                            ),
                    ),
            )
        } else {
            None
        };

        let job_slot: AnyElement = if interactive {
            div()
                .w_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        if this.agent_setup.nested != AgentSetupNestedSurface::None {
                            let motion = this.motion();
                            this.agent_setup.close_nested(Instant::now(), motion);
                            cx.notify();
                        }
                    }),
                )
                .child(Input::new(&self.node_brief_input).appearance(false))
                .into_any_element()
        } else {
            let text = if brief_text.is_empty() {
                node.brief.as_str()
            } else {
                brief_text
            };
            div()
                .w_full()
                .text_size(self.fs(12.))
                .text_color(if text.trim().is_empty() { p.ink_3 } else { p.ink_1 })
                .truncate()
                .child(if text.trim().is_empty() {
                    "What this agent owns…".to_string()
                } else {
                    text.to_string()
                })
                .into_any_element()
        };

        div()
            .w_full()
            .px(px(12.))
            .py(px(9.))
            .border_b_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(self.fs(10.5))
                            .font_medium()
                            .text_color(p.ink_3)
                            .child("Role"),
                    )
                    .child(
                        a11y_button(
                            div().id("agent-setup-role-trigger"),
                            p.signal,
                            format!("Role preset: {role_label}"),
                            interactive,
                        )
                        .w_full()
                        .h(px(28.))
                        .px(px(8.))
                        .rounded(crate::ui::palette::corner(6.))
                        .bg(if role_open { p.signal_soft } else { p.bg_1 })
                        .border_1()
                        .border_color(if role_open { p.signal } else { p.line })
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .when(interactive, |d| {
                            d.cursor_pointer()
                                .when(!role_open, |s| s.hover(|h| h.bg(p.hover)))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        let motion = this.motion();
                                        this.agent_setup.toggle_nested(
                                            AgentSetupNestedSurface::RoleDropdown,
                                            Instant::now(),
                                            motion,
                                        );
                                        this.agent_setup_role_list_scroll
                                            .set_offset(point(px(0.), px(0.)));
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    }),
                                )
                                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                                    if activation_key(&ev.keystroke).is_some() {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        let motion = this.motion();
                                        this.agent_setup.toggle_nested(
                                            AgentSetupNestedSurface::RoleDropdown,
                                            Instant::now(),
                                            motion,
                                        );
                                        this.agent_setup_role_list_scroll
                                            .set_offset(point(px(0.), px(0.)));
                                        cx.notify();
                                    }
                                }))
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_size(self.fs(12.))
                                        .font_medium()
                                        .text_color(if role_open { selected_ink } else { p.ink_1 })
                                        .truncate()
                                        .child(role_label),
                                )
                                .when_some(role_group_tag, |d, tag| {
                                    d.child(
                                        div()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(crate::ui::palette::corner(4.))
                                            .bg(p.bg_2)
                                            .text_size(self.fs(9.5))
                                            .text_color(p.ink_3)
                                            .child(tag),
                                    )
                                }),
                        )
                        .child(
                            svg()
                                .path("icons/chevron-down.svg")
                                .size(px(11.))
                                .text_color(if role_open { selected_ink } else { p.ink_3 })
                                .flex_shrink_0()
                                .with_transformation(Transformation::rotate(radians(chevron_rot))),
                        ),
                    )
                    .children(dropdown),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(self.fs(10.5))
                            .font_medium()
                            .text_color(p.ink_3)
                            .child("Job"),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_h(px(28.))
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(crate::ui::palette::corner(6.))
                            .bg(p.bg_1)
                            .border_1()
                            .border_color(p.line)
                            .flex()
                            .items_center()
                            .child(job_slot),
                    ),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_agent_setup_model_section(
        &self,
        p: &OledPalette,
        node: &AgentNode,
        interactive: bool,
        model_p: f32,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let model_open = self.agent_setup.nested == AgentSetupNestedSurface::ModelDropdown;
        let selected_ink = p.signal_soft_fg;
        let is_custom_model = !self
            .provider_catalog
            .models
            .iter()
            .any(|m| m.matches_id(&node.model.cli_model_id));
        let chevron_rot = if reduced {
            0.0
        } else {
            std::f32::consts::PI * model_p
        };

        let dropdown = if model_p > 0.01 {
            let dd_interactive = interactive && model_open;
            let picker = filter_agent_setup_models(
                &self.provider_catalog.models,
                self.agent_setup.model_provider_filter,
                &self.agent_setup.model_search_query,
                &node.model.cli_model_id,
                self.show_older_models_composer,
                node.model.provider,
            );
            let entries = picker.entries;
            let highlighted_idx = if entries.is_empty() {
                0
            } else {
                self.agent_setup.highlighted_model_idx.min(entries.len() - 1)
            };
            let hover_bg = p.hover;
            let motion = self.motion();
            let now = Instant::now();

            let filter_chips = ModelProviderFilter::all_options().into_iter().map(|opt| {
                let active = self.agent_setup.model_provider_filter == opt;
                let chip_key = format!("model-filter-{}", opt.label().to_ascii_lowercase());
                let chip_t = self
                    .agent_setup_model_tracks
                    .borrow_mut()
                    .sample_or_sync(&chip_key, active, now, motion);
                let chip_bg = lerp_rgba(p.bg_0, p.signal_soft, chip_t);
                let chip_border = lerp_rgba(p.line, p.signal, chip_t);
                let chip_fg = lerp_rgba(p.ink_2, selected_ink, chip_t);
                a11y_tab(
                    div().id(ElementId::Name(SharedString::from(format!(
                        "agent-setup-provider-filter-{}",
                        opt.label().to_ascii_lowercase()
                    )))),
                    p.signal,
                    format!("Filter models by {}", opt.label()),
                    active,
                    dd_interactive,
                )
                .h(px(22.))
                .px(px(7.))
                .rounded(crate::ui::palette::corner(5.))
                .bg(chip_bg)
                .border_1()
                .border_color(chip_border)
                .flex()
                .items_center()
                .gap_1()
                .when(dd_interactive, |d| {
                    d.cursor_pointer()
                        .when(!active, |s| s.hover(move |h| h.bg(hover_bg)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if this.agent_setup.model_provider_filter != opt {
                                    this.agent_setup.model_provider_filter = opt;
                                    this.agent_setup.highlighted_model_idx = 0;
                                    this.agent_setup_model_list_scroll
                                        .set_offset(point(px(0.), px(0.)));
                                    cx.notify();
                                }
                            }),
                        )
                        .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                            if activation_key(&ev.keystroke).is_some() {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.agent_setup.model_provider_filter = opt;
                                this.agent_setup.highlighted_model_idx = 0;
                                this.agent_setup_model_list_scroll
                                    .set_offset(point(px(0.), px(0.)));
                                cx.notify();
                            }
                        }))
                })
                .when_some(
                    match opt {
                        ModelProviderFilter::Only(prov) if self.config.appearance.show_provider_logos => {
                            Some(prov)
                        }
                        _ => None,
                    },
                    |d, prov| d.child(self.render_provider_icon(prov, 10.5)),
                )
                .child(
                    div()
                        .text_size(self.fs(10.5))
                        .when(active, |d| d.font_medium())
                        .text_color(chip_fg)
                        .child(opt.label()),
                )
            });

            let older_toggle = if picker.can_toggle_older {
                let expanded = self.show_older_models_composer;
                let toggle_label = picker.toggle_label;
                let older_t = self
                    .agent_setup_model_tracks
                    .borrow_mut()
                    .sample_or_sync("model-older-toggle", expanded, now, motion);
                let older_bg = lerp_rgba(p.bg_0, p.signal_soft, older_t);
                let older_border = lerp_rgba(p.line, p.signal, older_t);
                let older_fg = lerp_rgba(p.ink_3, selected_ink, older_t);
                Some(
                    a11y_button(
                        div().id("agent-setup-toggle-older-models"),
                        p.signal,
                        toggle_label.clone(),
                        dd_interactive,
                    )
                    .h(px(22.))
                    .px(px(6.5))
                    .rounded(crate::ui::palette::corner(5.))
                    .bg(older_bg)
                    .border_1()
                    .border_color(older_border)
                    .flex()
                    .items_center()
                    .when(dd_interactive, |d| {
                        d.cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.show_older_models_composer =
                                        !this.show_older_models_composer;
                                    this.agent_setup.highlighted_model_idx = 0;
                                    cx.notify();
                                }),
                            )
                            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                                if activation_key(&ev.keystroke).is_some() {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    this.show_older_models_composer =
                                        !this.show_older_models_composer;
                                    this.agent_setup.highlighted_model_idx = 0;
                                    cx.notify();
                                }
                            }))
                    })
                    .child(
                        div()
                            .text_size(self.fs(10.))
                            .text_color(older_fg)
                            .child(toggle_label),
                    ),
                )
            } else {
                None
            };

            let rows: Vec<AnyElement> = entries
                .iter()
                .enumerate()
                .map(|(idx, entry)| {
                    let is_highlighted = idx == highlighted_idx;
                    let is_selected = match entry {
                        ModelPickerEntry::Catalog(spec) => {
                            !is_custom_model
                                && (spec.matches_id(&node.model.cli_model_id)
                                    || spec.display_name == node.model.display_name)
                        }
                        ModelPickerEntry::CustomId { id, .. } => {
                            is_custom_model && node.model.cli_model_id.eq_ignore_ascii_case(id)
                        }
                    };
                    let row_key = format!("model-row-{idx}");
                    let hl_t = self
                        .agent_setup_model_tracks
                        .borrow_mut()
                        .sample_or_sync(&row_key, is_highlighted, now, motion);
                    let base_bg = if is_selected {
                        p.bg_2
                    } else {
                        transparent_of(p.signal_soft)
                    };
                    let row_bg = lerp_rgba(base_bg, p.signal_soft, hl_t);
                    let row_fg = lerp_rgba(p.ink_1, selected_ink, hl_t);

                    let secondary = match entry {
                        ModelPickerEntry::Catalog(spec) => spec.effective_pi_model().to_string(),
                        ModelPickerEntry::CustomId { .. } => "Custom ID".to_string(),
                    };
                    let primary = if entry.is_custom() {
                        format!("Use \"{}\"", entry.display_name())
                    } else {
                        entry.display_name().to_string()
                    };

                    a11y_option(
                        div().id(ElementId::Name(SharedString::from(format!(
                            "agent-setup-model-opt-{idx}"
                        )))),
                        p.signal,
                        format!("{primary} ({secondary})"),
                        is_selected,
                        dd_interactive,
                    )
                    .w_full()
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(crate::ui::palette::corner(5.))
                    .bg(row_bg)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .when(dd_interactive, |d| {
                        d.cursor_pointer()
                            .when(!is_highlighted, |s| s.hover(move |h| h.bg(hover_bg)))
                            .active(|s| crate::ui::theme::press(s, 0.84))
                            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                                if *over && this.agent_setup.highlighted_model_idx != idx {
                                    this.agent_setup.highlighted_model_idx = idx;
                                    cx.notify();
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    this.select_agent_setup_model_entry(idx, window, cx);
                                }),
                            )
                            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                                if activation_key(&ev.keystroke).is_some() {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    this.select_agent_setup_model_entry(idx, window, cx);
                                }
                            }))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .when(entry.is_custom(), |d| {
                                d.child(
                                    svg()
                                        .path("icons/plus.svg")
                                        .size(px(11.))
                                        .text_color(selected_ink)
                                        .flex_shrink_0(),
                                )
                            })
                            .when(self.config.appearance.show_provider_logos, |d| {
                                d.child(self.render_provider_icon(entry.provider(), 11.5))
                            })
                            .child(
                                div()
                                    .text_size(self.fs(12.))
                                    .when(is_selected || is_highlighted, |d| d.font_medium())
                                    .text_color(row_fg)
                                    .truncate()
                                    .child(primary),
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
                                    .max_w(px(118.))
                                    .text_size(self.fs(10.))
                                    .text_color(p.ink_3)
                                    .truncate()
                                    .child(secondary),
                            )
                            .child(
                                div()
                                    .w(px(12.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(is_selected, |d| {
                                        d.child(
                                            svg()
                                                .path("icons/check.svg")
                                                .size(px(11.))
                                                .text_color(selected_ink),
                                        )
                                    }),
                            ),
                    )
                    .into_any_element()
                })
                .collect();

            let search_slot: AnyElement = if dd_interactive {
                div()
                    .flex_1()
                    .min_w_0()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(Input::new(&self.custom_model_input).appearance(false))
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(self.fs(12.))
                    .text_color(p.ink_3)
                    .truncate()
                    .child(if self.agent_setup.model_search_query.is_empty() {
                        "Search models or type custom ID…".to_string()
                    } else {
                        self.agent_setup.model_search_query.clone()
                    })
                    .into_any_element()
            };

            Some(
                div()
                    .w_full()
                    .max_h(px(256.0 * model_p))
                    .opacity(model_p)
                    .overflow_hidden()
                    .child(
                        div()
                            .id("agent-setup-model-dropdown")
                            .mt(px(4.))
                            .w_full()
                            .rounded(crate::ui::palette::corner(7.))
                            .bg(p.bg_1)
                            .border_1()
                            .border_color(p.line_strong)
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .w_full()
                                    .h(px(30.))
                                    .px(px(8.))
                                    .border_b_1()
                                    .border_color(p.line)
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        svg()
                                            .path("icons/search.svg")
                                            .size(px(12.))
                                            .text_color(p.ink_3)
                                            .flex_shrink_0(),
                                    )
                                    .child(search_slot)
                                    .when(
                                        dd_interactive
                                            && !self.agent_setup.model_search_query.is_empty(),
                                        |d| {
                                            d.child(
                                                a11y_button(
                                                    div().id("agent-setup-model-search-clear"),
                                                    p.signal,
                                                    "Clear model search",
                                                    dd_interactive,
                                                )
                                                .size(px(18.))
                                                .rounded(crate::ui::palette::corner(4.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(p.hover))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, window, cx| {
                                                        window.prevent_default();
                                                        cx.stop_propagation();
                                                        this.agent_setup.model_search_query.clear();
                                                        this.agent_setup.highlighted_model_idx = 0;
                                                        this.agent_setup.inputs_syncing = true;
                                                        this.custom_model_input.update(cx, |s, cx| {
                                                            s.set_value("", window, cx)
                                                        });
                                                        this.agent_setup.inputs_syncing = false;
                                                        cx.notify();
                                                    }),
                                                )
                                                .child(
                                                    svg()
                                                        .path("icons/close.svg")
                                                        .size(px(10.))
                                                        .text_color(p.ink_3),
                                                ),
                                            )
                                        },
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .px(px(6.))
                                    .py(px(5.))
                                    .border_b_1()
                                    .border_color(p.line)
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_1()
                                            .children(filter_chips),
                                    )
                                    .children(older_toggle),
                            )
                            .child(
                                div()
                                    .id("agent-setup-model-list")
                                    .w_full()
                                    .max_h(px(172.))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.agent_setup_model_list_scroll)
                                    .child(
                                        div()
                                            .w_full()
                                            .flex_none()
                                            .p_1()
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .children(rows),
                                    ),
                            ),
                    ),
            )
        } else {
            None
        };

        let trigger_t = if reduced {
            if model_open { 1.0 } else { 0.0 }
        } else {
            model_p
        };
        let trigger_bg = lerp_rgba(p.bg_1, p.signal_soft, trigger_t);
        let trigger_border = lerp_rgba(p.line, p.signal, trigger_t);
        let trigger_fg = lerp_rgba(p.ink_1, selected_ink, trigger_t);
        let trigger_chevron_fg = lerp_rgba(p.ink_3, selected_ink, trigger_t);

        div()
            .w_full()
            .px(px(12.))
            .py(px(9.))
            .border_b_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(self.fs(10.5))
                            .font_medium()
                            .text_color(p.ink_3)
                            .child("Model"),
                    )
                    .child(
                        div()
                            .text_size(self.fs(10.))
                            .text_color(p.ink_3)
                            .child(if is_custom_model {
                                "Custom ID"
                            } else {
                                node.model.provider.label()
                            }),
                    ),
            )
            .child(
                a11y_button(
                    div().id("agent-setup-model-trigger"),
                    p.signal,
                    format!("Model: {}", node.model.display_name),
                    interactive,
                )
                .w_full()
                .h(px(28.))
                .px(px(8.))
                .rounded(crate::ui::palette::corner(6.))
                .bg(trigger_bg)
                .border_1()
                .border_color(trigger_border)
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .when(interactive, |d| {
                    d.cursor_pointer()
                        .when(!model_open, |s| s.hover(|h| h.bg(p.hover)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                let motion = this.motion();
                                this.agent_setup.toggle_nested(
                                    AgentSetupNestedSurface::ModelDropdown,
                                    Instant::now(),
                                    motion,
                                );
                                this.agent_setup.inputs_syncing = true;
                                this.custom_model_input
                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                this.agent_setup.inputs_syncing = false;
                                this.agent_setup_model_list_scroll
                                    .set_offset(point(px(0.), px(0.)));
                                if this.agent_setup.nested == AgentSetupNestedSurface::ModelDropdown
                                {
                                    this.custom_model_input
                                        .update(cx, |s, cx| s.focus(window, cx));
                                } else {
                                    window.focus(&this.focus_handle, cx);
                                }
                                cx.notify();
                            }),
                        )
                        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                            if activation_key(&ev.keystroke).is_some() {
                                window.prevent_default();
                                cx.stop_propagation();
                                let motion = this.motion();
                                this.agent_setup.toggle_nested(
                                    AgentSetupNestedSurface::ModelDropdown,
                                    Instant::now(),
                                    motion,
                                );
                                this.agent_setup.inputs_syncing = true;
                                this.custom_model_input
                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                this.agent_setup.inputs_syncing = false;
                                this.agent_setup_model_list_scroll
                                    .set_offset(point(px(0.), px(0.)));
                                if this.agent_setup.nested == AgentSetupNestedSurface::ModelDropdown
                                {
                                    this.custom_model_input
                                        .update(cx, |s, cx| s.focus(window, cx));
                                }
                                cx.notify();
                            }
                        }))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when(self.config.appearance.show_provider_logos, |d| {
                            d.child(self.render_provider_icon(node.model.provider, 12.5))
                        })
                        .child(
                            div()
                                .text_size(self.fs(12.))
                                .font_medium()
                                .text_color(trigger_fg)
                                .truncate()
                                .child(node.model.display_name.clone()),
                        ),
                )
                .child(
                    svg()
                        .path("icons/chevron-down.svg")
                        .size(px(11.))
                        .text_color(trigger_chevron_fg)
                        .flex_shrink_0()
                        .with_transformation(Transformation::rotate(radians(chevron_rot))),
                ),
            )
            .children(dropdown)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_agent_setup_effort_and_ultracode(
        &self,
        p: &OledPalette,
        node: &AgentNode,
        panel_width_px: f32,
        compact_layout: bool,
        interactive: bool,
        effort_pos: f32,
        ultra_p: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let chat = self.active_session().chat;
        let selected_ink = p.signal_soft_fg;
        let ultra_bg = lerp_rgba(p.bg_1, p.signal_soft, ultra_p);
        let ultra_border = lerp_rgba(p.line, p.signal, ultra_p);
        let ultra_ink = lerp_rgba(p.ink_2, selected_ink, ultra_p);
        let ultra_icon = lerp_rgba(p.ink_3, p.signal, ultra_p);

        let levels = effort_options_for_model(&node.model);
        let inner_content_w = (panel_width_px - 24.0).max(220.0);
        let effort_bar_w = if compact_layout {
            inner_content_w
        } else {
            (inner_content_w - 108.0).clamp(210.0, 290.0)
        };
        let seg_inner_w = (effort_bar_w - 4.0).max(180.0);
        let seg_w = seg_inner_w / (levels.len() as f32);
        let pill_x = 2.0 + effort_pos.clamp(0.0, (levels.len() - 1) as f32) * seg_w;

        let effort_bar = div()
            .relative()
            .w(px(effort_bar_w))
            .h(px(28.))
            .p(px(2.))
            .rounded(crate::ui::palette::corner(6.))
            .bg(p.bg_1)
            .border_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .child(
                div()
                    .absolute()
                    .top(px(2.))
                    .left(px(pill_x))
                    .w(px(seg_w))
                    .h(px(22.))
                    .rounded(crate::ui::palette::corner(4.5))
                    .bg(p.bg_3)
                    .border_1()
                    .border_color(p.line_strong),
            )
            .children(levels.into_iter().map(|lvl| {
                let active = node.effort == lvl;
                a11y_option(
                    div().id(ElementId::Name(SharedString::from(format!(
                        "agent-setup-effort-{}",
                        lvl.cli_value()
                    )))),
                    p.signal,
                    format!("Effort {}", lvl.label()),
                    active,
                    interactive,
                )
                .relative()
                .w(px(seg_w))
                .h(px(22.))
                .rounded(crate::ui::palette::corner(4.5))
                .flex()
                .items_center()
                .justify_center()
                .when(interactive, |d| {
                    d.cursor_pointer()
                        .when(!active, |s| s.hover(|h| h.opacity(0.9)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.set_agent_setup_effort(lvl, cx);
                            }),
                        )
                        .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                            if activation_key(&ev.keystroke).is_some() {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.set_agent_setup_effort(lvl, cx);
                            } else if ev.keystroke.key.eq_ignore_ascii_case("left") {
                                window.prevent_default();
                                cx.stop_propagation();
                                if let Some(cur) = this.agent_setup_selected_node() {
                                    let next = step_effort(cur.effort, -1);
                                    this.set_agent_setup_effort(next, cx);
                                }
                            } else if ev.keystroke.key.eq_ignore_ascii_case("right") {
                                window.prevent_default();
                                cx.stop_propagation();
                                if let Some(cur) = this.agent_setup_selected_node() {
                                    let next = step_effort(cur.effort, 1);
                                    this.set_agent_setup_effort(next, cx);
                                }
                            }
                        }))
                })
                .child(
                    div()
                        .text_size(self.fs(11.))
                        .when(active, |d| d.font_medium())
                        .text_color(if active { selected_ink } else { p.ink_2 })
                        .child(lvl.label()),
                )
            }));

        let ultracode_btn = a11y_switch(
            div().id("agent-setup-ultracode-toggle"),
            p.signal,
            "Ultracode deep boost",
            node.ultracode,
            interactive,
        )
        .h(px(28.))
        .px(px(9.))
        .rounded(crate::ui::palette::corner(6.))
        .bg(ultra_bg)
        .border_1()
        .border_color(ultra_border)
        .flex()
        .items_center()
        .justify_center()
        .gap_1p5()
        .when(interactive, |d| {
            d.cursor_pointer()
                .when(!node.ultracode, |s| s.hover(|h| h.bg(p.hover)))
                .active(|s| crate::ui::theme::press(s, 0.84))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_agent_setup_ultracode(cx);
                    }),
                )
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    if activation_key(&ev.keystroke).is_some() {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.toggle_agent_setup_ultracode(cx);
                    }
                }))
        })
        .child(
            svg()
                .path("icons/bolt.svg")
                .size(px(11.))
                .text_color(ultra_icon)
                .flex_shrink_0(),
        )
        .child(
            div()
                .text_size(self.fs(11.5))
                .font_medium()
                .text_color(ultra_ink)
                .child("Ultracode"),
        );

        div()
            .w_full()
            .px(px(12.))
            .py(px(9.))
            .border_b_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(self.fs(10.5))
                            .font_medium()
                            .text_color(p.ink_3)
                            .child("Effort"),
                    )
                    .when(!compact_layout && !chat, |d| {
                        d.child(
                            div()
                                .text_size(self.fs(10.))
                                .text_color(if node.ultracode { selected_ink } else { p.ink_3 })
                                .child(if node.ultracode {
                                    "Ultracode on"
                                } else {
                                    "Deep boost"
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .when(compact_layout, |d| d.flex_col().items_stretch())
                    .when(!compact_layout, |d| d.items_center().justify_between())
                    .gap(px(8.))
                    .child(effort_bar)
                    .when(!chat, |d| d.child(ultracode_btn)),
            )
    }

    fn render_agent_setup_workers_section(
        &self,
        p: &OledPalette,
        node: &AgentNode,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let min_stepper = self.render_agent_worker_stepper(
            p,
            "Min",
            node.min_workers,
            "agent-setup-min-dec",
            "agent-setup-min-inc",
            true,
            interactive,
            cx,
        );
        let max_stepper = self.render_agent_worker_stepper(
            p,
            "Max",
            node.max_workers,
            "agent-setup-max-dec",
            "agent-setup-max-inc",
            false,
            interactive,
            cx,
        );

        div()
            .w_full()
            .px(px(12.))
            .py(px(9.))
            .border_b_1()
            .border_color(p.line)
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(self.fs(11.5))
                            .font_medium()
                            .text_color(p.ink_2)
                            .child("Workers"),
                    )
                    .child(
                        div()
                            .text_size(self.fs(10.5))
                            .text_color(p.ink_3)
                            .child(worker_range_label(node.min_workers, node.max_workers)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(min_stepper)
                    .child(max_stepper),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_agent_worker_stepper(
        &self,
        p: &OledPalette,
        label: &'static str,
        value: u8,
        dec_id: &'static str,
        inc_id: &'static str,
        is_min: bool,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let can_dec = can_step_worker(value, -1);
        let can_inc = can_step_worker(value, 1);

        div()
            .flex()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .text_size(self.fs(10.5))
                    .text_color(p.ink_3)
                    .child(label),
            )
            .child(
                div()
                    .h(px(26.))
                    .rounded(crate::ui::palette::corner(6.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line)
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .child(
                        a11y_button(
                            div().id(dec_id),
                            p.signal,
                            format!("Decrease {label} workers"),
                            interactive && can_dec,
                        )
                        .w(px(24.))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(self.fs(12.5))
                        .text_color(if can_dec { p.ink_1 } else { p.ink_3 })
                        .opacity(if can_dec { 1.0 } else { 0.4 })
                        .when(interactive && can_dec, |d| {
                            d.cursor_pointer()
                                .hover(|s| s.bg(p.hover))
                                .active(|s| crate::ui::theme::press(s, 0.75))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.mutate_selected_node(
                                            |n| {
                                                if is_min {
                                                    n.step_min_workers(-1);
                                                } else {
                                                    n.step_max_workers(-1);
                                                }
                                            },
                                            cx,
                                        );
                                    }),
                                )
                                .on_key_down(cx.listener(
                                    move |this, ev: &KeyDownEvent, window, cx| {
                                        if activation_key(&ev.keystroke).is_some() {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            this.mutate_selected_node(
                                                |n| {
                                                    if is_min {
                                                        n.step_min_workers(-1);
                                                    } else {
                                                        n.step_max_workers(-1);
                                                    }
                                                },
                                                cx,
                                            );
                                        }
                                    },
                                ))
                        })
                        .child("−"),
                    )
                    .child(
                        div()
                            .w(px(24.))
                            .h_full()
                            .border_l_1()
                            .border_r_1()
                            .border_color(p.line)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(self.fs(11.5))
                            .font_medium()
                            .text_color(p.ink_1)
                            .child(format!("{value}")),
                    )
                    .child(
                        a11y_button(
                            div().id(inc_id),
                            p.signal,
                            format!("Increase {label} workers"),
                            interactive && can_inc,
                        )
                        .w(px(24.))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(self.fs(12.5))
                        .text_color(if can_inc { p.ink_1 } else { p.ink_3 })
                        .opacity(if can_inc { 1.0 } else { 0.4 })
                        .when(interactive && can_inc, |d| {
                            d.cursor_pointer()
                                .hover(|s| s.bg(p.hover))
                                .active(|s| crate::ui::theme::press(s, 0.75))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.mutate_selected_node(
                                            |n| {
                                                if is_min {
                                                    n.step_min_workers(1);
                                                } else {
                                                    n.step_max_workers(1);
                                                }
                                            },
                                            cx,
                                        );
                                    }),
                                )
                                .on_key_down(cx.listener(
                                    move |this, ev: &KeyDownEvent, window, cx| {
                                        if activation_key(&ev.keystroke).is_some() {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                            this.mutate_selected_node(
                                                |n| {
                                                    if is_min {
                                                        n.step_min_workers(1);
                                                    } else {
                                                        n.step_max_workers(1);
                                                    }
                                                },
                                                cx,
                                            );
                                        }
                                    },
                                ))
                        })
                        .child("+"),
                    ),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_agent_setup_advanced_section(
        &self,
        p: &OledPalette,
        node: &AgentNode,
        interactive: bool,
        adv_p: f32,
        reduced: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let selected_ink = p.signal_soft_fg;
        let chevron_rot = if reduced {
            if self.agent_setup.advanced_open {
                std::f32::consts::FRAC_PI_2
            } else {
                0.0
            }
        } else {
            std::f32::consts::FRAC_PI_2 * adv_p
        };

        let summary = format!("{} · {}", node.sandbox.label(), node.trigger.label());

        let expanded = if adv_p > 0.01 {
            let adv_interactive = interactive && self.agent_setup.advanced_open;
            let hover_bg = p.hover;

            let sandbox_chips = sandbox_options().into_iter().map(|opt| {
                let active = node.sandbox == opt;
                a11y_option(
                    div().id(ElementId::Name(SharedString::from(format!(
                        "agent-setup-sandbox-{}",
                        opt.label()
                    )))),
                    p.signal,
                    format!("Sandbox {}", sandbox_short_label(opt)),
                    active,
                    adv_interactive,
                )
                .h(px(24.))
                .px(px(8.))
                .rounded(crate::ui::palette::corner(5.))
                .bg(if active { p.signal_soft } else { p.bg_1 })
                .border_1()
                .border_color(if active { p.signal } else { p.line })
                .flex()
                .items_center()
                .when(adv_interactive, |d| {
                    d.cursor_pointer()
                        .when(!active, |s| s.hover(move |h| h.bg(hover_bg)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.mutate_selected_node(|n| n.sandbox = opt, cx);
                            }),
                        )
                        .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                            if activation_key(&ev.keystroke).is_some() {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.mutate_selected_node(|n| n.sandbox = opt, cx);
                            }
                        }))
                })
                .child(
                    div()
                        .text_size(self.fs(11.))
                        .when(active, |d| d.font_medium())
                        .text_color(if active { selected_ink } else { p.ink_2 })
                        .child(sandbox_short_label(opt)),
                )
            });

            let trigger_chips = trigger_options().into_iter().map(|opt| {
                let active = node.trigger == opt;
                a11y_option(
                    div().id(ElementId::Name(SharedString::from(format!(
                        "agent-setup-trigger-{}",
                        opt.label().replace(' ', "-")
                    )))),
                    p.signal,
                    format!("Trigger {}", trigger_short_label(opt)),
                    active,
                    adv_interactive,
                )
                .h(px(24.))
                .px(px(8.))
                .rounded(crate::ui::palette::corner(5.))
                .bg(if active { p.signal_soft } else { p.bg_1 })
                .border_1()
                .border_color(if active { p.signal } else { p.line })
                .flex()
                .items_center()
                .when(adv_interactive, |d| {
                    d.cursor_pointer()
                        .when(!active, |s| s.hover(move |h| h.bg(hover_bg)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.mutate_selected_node(|n| n.trigger = opt, cx);
                            }),
                        )
                        .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                            if activation_key(&ev.keystroke).is_some() {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.mutate_selected_node(|n| n.trigger = opt, cx);
                            }
                        }))
                })
                .child(
                    div()
                        .text_size(self.fs(11.))
                        .when(active, |d| d.font_medium())
                        .text_color(if active { selected_ink } else { p.ink_2 })
                        .child(trigger_short_label(opt)),
                )
            });

            Some(
                div()
                    .w_full()
                    .max_h(px(136.0 * adv_p))
                    .opacity(adv_p)
                    .overflow_hidden()
                    .child(
                        div()
                            .pt(px(8.))
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(self.fs(10.5))
                                            .font_medium()
                                            .text_color(p.ink_3)
                                            .child("Sandbox"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_1p5()
                                            .children(sandbox_chips),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(self.fs(10.5))
                                            .font_medium()
                                            .text_color(p.ink_3)
                                            .child("Trigger"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_1p5()
                                            .children(trigger_chips),
                                    ),
                            ),
                    ),
            )
        } else {
            None
        };

        div()
            .w_full()
            .px(px(12.))
            .py(px(8.))
            .flex()
            .flex_col()
            .child(
                a11y_button(
                    div().id("agent-setup-advanced-toggle"),
                    p.signal,
                    "Toggle advanced settings",
                    interactive,
                )
                .w_full()
                .h(px(24.))
                .px(px(4.))
                .rounded(crate::ui::palette::corner(5.))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .when(interactive, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                let motion = this.motion();
                                this.agent_setup.toggle_advanced(Instant::now(), motion);
                                cx.notify();
                            }),
                        )
                        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                            if activation_key(&ev.keystroke).is_some() {
                                window.prevent_default();
                                cx.stop_propagation();
                                let motion = this.motion();
                                this.agent_setup.toggle_advanced(Instant::now(), motion);
                                cx.notify();
                            }
                        }))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            svg()
                                .path("icons/chevron-right.svg")
                                .size(px(11.))
                                .text_color(p.ink_3)
                                .with_transformation(Transformation::rotate(radians(chevron_rot))),
                        )
                        .child(
                            div()
                                .text_size(self.fs(11.5))
                                .font_medium()
                                .text_color(p.ink_2)
                                .child("Advanced settings"),
                        ),
                )
                .when(adv_p < 0.85, |d| {
                    d.child(
                        div()
                            .text_size(self.fs(10.5))
                            .text_color(p.ink_3)
                            .opacity((1.0 - adv_p).clamp(0.0, 1.0))
                            .truncate()
                            .child(summary),
                    )
                }),
            )
            .children(expanded)
    }
}
