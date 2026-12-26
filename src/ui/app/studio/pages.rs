//! What is on each page of the Studio, and the frame around them.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::{
    AnimationExt as _, AnyElement, Bounds, Context, InteractiveElement as _, IntoElement as _, KeyDownEvent, MouseButton, MouseDownEvent, ObjectFit, ParentElement as _, PathPromptOptions,
    RenderImage, SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window,
    component::{
        StyledExt as _,
        input::Textarea,
        scroll::{Scrollbar, ScrollbarMode},
    },
    div, img, linear_color_stop, linear_gradient, prelude::FluentBuilder as _, px, relative, rgb, svg,
};

use super::parts::swatch;
use super::{Ask, Grip, MuApp, Page, Studio, Target};
use crate::ui::a11y::{a11y_button, a11y_option, a11y_tab};
use crate::ui::palette::OledPalette;
use crate::ui::theme::document::{Backdrop, Fit, MAX_STOPS, MIN_STOPS, Paint, Place, Stop, ThemeDocument, Variant};
use crate::ui::theme::resolve::{self, AreaStyle, Quality};
use crate::ui::theme::tokens::{self, Area, Color, Role, Token, Value};
use crate::ui::theme::{self, ai, assets, library, share, signature};

/// Everything about sizes and distances, in one place, grouped by what it changes.
pub(super) const LAYOUT: [(Area, Role); 14] = [
    (Area::Chat, Role::Style),
    (Area::Chat, Role::Width),
    (Area::Chat, Role::Align),
    (Area::Chat, Role::PadX),
    (Area::Chat, Role::Gap),
    (Area::Chat, Role::Avatars),
    (Area::App, Role::Density),
    (Area::App, Role::Radius),
    (Area::Sidebar, Role::RowHeight),
    (Area::Sidebar, Role::Dividers),
    (Area::UserMessage, Role::PadX),
    (Area::UserMessage, Role::PadY),
    (Area::Composer, Role::PadX),
    (Area::Composer, Role::PadY),
];

/// The parts, as they are listed for choosing one.
const PARTS: [(&str, &[Area]); 3] = [
    ("Window", &[Area::TopBar, Area::Sidebar, Area::Inspector, Area::Menus, Area::Dialogs, Area::Scrollbars, Area::Notices, Area::NewSession]),
    ("Conversation", &[Area::Chat, Area::UserMessage, Area::AgentMessage, Area::Headings, Area::Thinking, Area::Tools, Area::Composer, Area::Buttons]),
    ("Work", &[Area::Workers, Area::Questions, Area::Checklists, Area::Code, Area::Terminal, Area::Review, Area::Map]),
];

pub(super) fn is_syntax(t: Token) -> bool {
    t.0 == Area::Code && matches!(t.1, Role::Keyword | Role::Type | Role::Str | Role::Number | Role::Comment | Role::Macro)
}

pub(super) fn is_surface(r: Role) -> bool {
    matches!(
        r,
        Role::Material | Role::Background | Role::Background2 | Role::Angle | Role::Opacity | Role::Border | Role::BorderWidth | Role::Radius | Role::Shadow
    )
}

fn has(area: Area, role: Role) -> bool {
    Token(area, role).kind().is_some()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Filter {
    #[default]
    All,
    Favorites,
    Recent,
    Mine,
}

/// The picture of the open background, small, for choosing what stays in view.
pub(super) struct Thumb {
    pub(super) name: String,
    pub(super) image: Arc<RenderImage>,
    pub(super) size: (u32, u32),
}

type Rows = Vec<AnyElement>;

const RAIL_W: f32 = 82.;
/// A page is no wider than this, and stands in the middle of a wider sheet.
const PAGE_W: f32 = 560.;

fn column() -> gpui_kit::Div {
    div().w_full().max_w(px(PAGE_W)).mx_auto().px(px(16.))
}

impl MuApp {
    /// The panel. `docked` is false in a narrow window, where it covers the workspace.
    pub(in crate::ui::app) fn render_studio(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.studio.as_ref()?;
        let _plain = theme::plain();
        let docked = Self::studio_docks(window);
        let p = &self.palette();
        let grip = self.render_grip(cx);
        if !docked && s.peek {
            return Some(self.render_peek_bar(s, p, cx));
        }
        let changed = s.is_changed(self);
        let name = if s.draft.name.is_empty() { "Your look" } else { &s.draft.name };
        let state = if s.comparing {
            "Showing what is on now"
        } else if self.is_painting() {
            "Drawing the background…"
        } else if changed {
            "Preview, not applied yet"
        } else if (!s.was.0 || s.was.1) && !s.draft.is_plain() {
            // Opened while the standard look was on: the theme is only shown, closing takes it away.
            "Themes are off. Apply to use it"
        } else {
            "This is on now"
        };
        let head = div()
            .flex_shrink_0()
            .h(px(54.))
            .pl(px(16.))
            .pr(px(10.))
            .flex()
            .items_center()
            .gap(px(2.))
            .border_b_1()
            .border_color(p.line)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().text_size(px(14.)).font_semibold().text_color(p.ink_1).child(SharedString::from(name.to_string())))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .when(changed && !s.comparing, |d| d.child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(p.signal)))
                            .child(div().min_w_0().truncate().text_size(px(11.5)).text_color(p.ink_3).child(state)),
                    ),
            )
            .child(self.st_icon("studio-undo", "icons/undo-2.svg", "Undo (Ctrl+Z)", false, s.history.can_undo(), p).on_click(cx.listener(|this, _, window, cx| this.undo_studio(true, window, cx))))
            .child(self.st_icon("studio-redo", "icons/redo-2.svg", "Redo (Ctrl+Y)", false, s.history.can_redo(), p).on_click(cx.listener(|this, _, window, cx| this.undo_studio(false, window, cx))))
            .child(
                self.st_icon("studio-compare", "icons/eye.svg", "Hold to compare with what is on now (F4)", s.comparing, true, p)
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.studio(cx, |s| s.comparing = true)))
                    .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.studio(cx, |s| s.comparing = false)))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        if this.studio.as_ref().is_some_and(|s| s.comparing) {
                            this.studio(cx, |s| s.comparing = false);
                        }
                    })),
            )
            .child(self.st_icon("studio-inspect", "icons/crosshair.svg", "Point at a part of mu to change it", s.inspecting, true, p).on_click(cx.listener(|this, _, window, cx| this.toggle_inspecting(window, cx))))
            .child(
                self.st_icon("studio-sample", "icons/messages-square.svg", "Show a sample chat", s.has_sample(), true, p)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_sample(cx))),
            )
            .when(!docked, |d| {
                d.child(self.st_icon("studio-peek", "icons/panel-left.svg", "See the window", false, true, p).on_click(cx.listener(|this, _, _, cx| this.studio(cx, |s| s.peek = true))))
            })
            .child(self.st_icon("studio-close", "icons/x.svg", "Close (Esc)", false, true, p).on_click(cx.listener(|this, _, window, cx| this.leave_studio(window, cx))));

        let rail = div().id("studio-pages").w(px(RAIL_W)).flex_shrink_0().h_full().overflow_y_scroll().py(px(8.)).px(px(6.)).border_r_1().border_color(p.line).flex().flex_col().gap(px(2.)).children(
            Page::ALL.into_iter().flat_map(|page| {
                let on = s.page == page;
                // Ready-made, the look in general, and the fine work.
                let gap = matches!(page, Page::Colors | Page::Components).then(|| div().flex_shrink_0().mx(px(14.)).my(px(3.)).h(px(1.)).bg(p.line_strong).into_any_element());
                gap.into_iter().chain([a11y_tab(div().id(page.label()), p.signal, page.label(), on, true)
                    .w_full()
                    .flex_shrink_0()
                    .h(px(48.))
                    .rounded(px(8.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(4.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(p.bg_3))
                    .when(!on, |d| d.hover(|s| s.bg(p.hover)))
                    .on_click(cx.listener(move |this, _, window, cx| this.go_to(page, window, cx)))
                    .child(svg().path(page.icon()).size(px(16.)).text_color(if on { p.ink_1 } else { p.ink_2 }))
                    .child(div().text_size(px(10.5)).text_color(if on { p.ink_1 } else { p.ink_2 }).when(on, |d| d.font_medium()).child(page.label()))
                    .into_any_element()])
            }),
        );

        let rows = match s.page {
            Page::Themes => self.page_themes(s, p, window, cx),
            Page::Quick => self.page_quick(s, p, cx),
            Page::Colors => self.page_colors(s, p, cx),
            Page::Background => self.page_background(s, p, window, cx),
            Page::Materials => self.page_materials(s, p, cx),
            Page::Typography => self.page_typography(s, p, cx),
            Page::Layout => self.page_layout(s, p, cx),
            Page::Components => self.page_components(s, p, cx),
            Page::Motion => self.page_motion(s, p, window, cx),
            Page::Advanced => self.page_advanced(s, p, cx),
        };
        let resettable = !matches!(s.page, Page::Themes | Page::Advanced) && s.page_reset() != *s.draft;
        let title = div().w_full().flex_shrink_0().border_b_1().border_color(p.line).child(
            column()
                .h(px(40.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().min_w_0().text_size(px(15.)).font_semibold().child(s.page.label()))
                .when(resettable, |d| {
                    let label = match s.page {
                        Page::Background => "Reset this background",
                        Page::Materials | Page::Components => "Reset this part",
                        _ => "Reset",
                    };
                    d.child(self.st_button("reset-page", label, false, p).h(px(26.)).on_click(cx.listener(|this, _, window, cx| this.reset_scope(window, cx))))
                }),
        );
        let content = column().pt(px(12.)).pb(px(24.)).flex().flex_col().gap(px(6.)).children(rows);
        let motion = self.motion();
        let content = if motion.popover_duration().is_zero() {
            content.into_any_element()
        } else {
            content
                .with_animation(SharedString::from(s.page.label()), motion.animation(crate::ui::motion::ms(160)).with_easing(crate::ui::motion::ease_out_ui()), |d, t| d.opacity(t))
                .into_any_element()
        };
        let page = div().flex_1().min_w_0().h_full().flex().flex_col().child(title).child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(div().id("studio-page").size_full().overflow_y_scroll().track_scroll(&s.scroll).child(content))
                .child(div().absolute().inset_0().child(Scrollbar::vertical(&s.scroll).id("studio-scrollbar").mode(ScrollbarMode::Always).viewport_from_layout())),
        );

        let note = s.note.as_ref().map(|n| {
            div()
                .flex_shrink_0()
                .px(px(16.))
                .py(px(8.))
                .border_t_1()
                .border_color(p.line)
                .flex()
                .gap(px(8.))
                .child(svg().path(if n.bad { "icons/triangle-alert.svg" } else { "icons/check.svg" }).size(px(13.)).mt(px(2.)).flex_shrink_0().text_color(if n.bad { p.warn_fg } else { p.diff_add_fg }))
                .child(div().flex_1().min_w_0().text_size(px(12.)).line_height(px(17.)).text_color(p.ink_1).child(SharedString::from(n.text.clone())))
        });
        let foot = div().flex_shrink_0().px(px(16.)).py(px(11.)).border_t_1().border_color(p.line).flex().items_center().gap(px(8.)).map(|d| match (&s.ask, &s.naming) {
            (Some(ask), _) => {
                let ask = ask.clone();
                let (text, yes) = match &ask {
                    Ask::Leave => ("Your changes are not applied yet.", "Discard"),
                    Ask::Delete(_) => ("Delete this theme for good?", "Delete"),
                    Ask::ResetAll => ("Back to mu's standard look?", "Reset"),
                };
                let leaving = ask == Ask::Leave;
                d.child(div().flex_1().min_w_0().text_size(px(12.5)).text_color(p.ink_1).child(text))
                    .child(self.st_button("studio-ask-no", "Back", false, p).on_click(cx.listener(|this, _, _, cx| this.studio(cx, |s| s.ask = None))))
                    .child(self.st_button("studio-ask-yes", yes, !leaving, p).on_click(cx.listener(move |this, _, window, cx| this.answer(ask.clone(), window, cx))))
                    .when(leaving, |d| d.child(self.st_button("studio-ask-apply", "Apply", true, p).on_click(cx.listener(|this, _, window, cx| this.apply_studio(window, cx)))))
            }
            (None, Some(_)) => d
                .child(div().flex_1().min_w_0().child(self.st_field(&s.name_text, false, p)))
                .child(self.st_button("studio-name-no", "Back", false, p).on_click(cx.listener(|this, _, _, cx| this.studio(cx, |s| s.naming = None))))
                .child(self.st_button("studio-name-yes", "Save", true, p).on_click(cx.listener(|this, _, window, cx| this.finish_naming(window, cx)))),
            (None, None) => d
                .child(self.st_button("studio-save-as", "Save as…", false, p).on_click(cx.listener(|this, _, window, cx| this.start_naming(None, window, cx))))
                .child(div().flex_1())
                .child(self.st_button("studio-cancel", "Cancel", false, p).on_click(cx.listener(|this, _, window, cx| this.discard_studio(window, cx))))
                .child(self.st_button("studio-apply", "Apply", changed, p).on_click(cx.listener(|this, _, window, cx| this.apply_studio(window, cx)))),
        });
        Some(
            div()
                .id("theme-studio")
                .track_focus(&s.focus)
                .role(gpui_kit::Role::Dialog)
                .aria_label("Theme Studio")
                .occlude()
                .map(|d| if docked { d.w(px(super::DOCK_W)).flex_shrink_0().border_l_1() } else { d.absolute().inset_0().top(px(40.)) })
                .when(docked, |d| d.mt(px(40.)))
                .border_color(p.line_strong)
                .bg(p.ui.base)
                .font_family(crate::config::UI_FONT)
                .font_weight(gpui_kit::FontWeight::NORMAL)
                .text_color(p.ink_1)
                .flex()
                .flex_col()
                .child(head)
                .children(s.sample.as_ref().map(|sample| {
                    div()
                        .flex_shrink_0()
                        .px(px(16.))
                        .py(px(8.))
                        .border_b_1()
                        .border_color(p.line)
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(div().flex_1().min_w_0().truncate().text_size(px(11.5)).text_color(p.ink_3).child("Sample chat"))
                        .children(super::sample::Dock::ALL.map(|(at, label)| {
                            self.st_chip(SharedString::from(format!("sample-{label}")), label, at == sample.dock, p).on_click(cx.listener(move |this, _, _, cx| {
                                this.studio(cx, |s| {
                                    if let Some(s) = &mut s.sample {
                                        s.dock = at;
                                    }
                                })
                            }))
                        }))
                }))
                .child(div().flex_1().min_h_0().w_full().flex().child(rail).child(page))
                .children(note)
                .child(foot)
                .children(grip)
                .into_any_element(),
        )
    }

    fn render_peek_bar(&self, s: &Studio, p: &OledPalette, cx: &Context<Self>) -> AnyElement {
        div()
            .id("studio-peek-bar")
            .track_focus(&s.focus)
            .absolute()
            // Under the title bar: at the foot it would cover the chat box.
            .top(px(48.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .occlude()
                    .font_family(crate::config::UI_FONT)
                    .p(px(6.))
                    .rounded(px(12.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line_strong)
                    .shadow_lg()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(s.inspecting, |d| d.child(div().px(px(8.)).text_size(px(12.)).text_color(p.ink_2).child("Click a part of mu. Esc stops.")))
                    .child(self.st_button("studio-back", "Back to the Studio", true, p).on_click(cx.listener(|this, _, _, cx| {
                        theme::set_inspecting(false);
                        this.studio(cx, |s| (s.peek, s.inspecting) = (false, false));
                    }))),
            )
            .into_any_element()
    }

    fn answer(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        match ask {
            Ask::Leave => self.discard_studio(window, cx),
            Ask::Delete(id) => {
                let done = library::remove(&id);
                self.look.settings.projects.retain(|_, t| *t != id);
                self.look.settings.favorites.retain(|t| *t != id);
                self.look.settings.recent.retain(|t| *t != id);
                if self.look.settings.current.as_ref() == Some(&id) {
                    self.look.settings.current = None;
                }
                self.save_theme_settings();
                self.reload_library();
                self.studio(cx, |s| {
                    s.ask = None;
                    if s.current.as_ref() == Some(&id) {
                        s.current = None;
                    }
                    match done {
                        Ok(()) => s.say("The theme is deleted. The preview stays until you leave."),
                        Err(e) => s.warn(e),
                    }
                });
            }
            Ask::ResetAll => self.reset_look(window, cx),
        }
    }

    // ---------------------------------------------------------------- themes

    fn page_themes(&self, s: &Studio, p: &OledPalette, window: &Window, cx: &Context<Self>) -> Rows {
        let mut rows: Rows = Vec::new();
        if let Some(import) = &s.import {
            rows.push(self.import_card(import, s, p, cx));
        }
        let library = &self.look.library;
        let settings = &self.look.settings;
        let now = s.current.as_ref().and_then(|id| library.iter().find(|t| t.id == *id));
        // Always the same block in the same place, so that choosing a theme moves nothing under the pointer.
        let card = || div().w_full().min_h(px(92.)).p(px(12.)).rounded(px(10.)).bg(p.bg_1).border_1().border_color(p.line).flex().flex_col().gap(px(6.));
        if now.is_none() {
            rows.push(
                card()
                    .child(div().h(px(28.)).flex().items_center().text_size(px(13.)).font_semibold().child(if s.draft.name.is_empty() { "Your own look".to_string() } else { s.draft.name.clone() }))
                    .child(self.st_hint("Click a theme to try it. Nothing is saved until you press Apply.", p))
                    .into_any_element(),
            );
        }
        if let Some(t) = now {
            let id = t.id.clone();
            let same = t.doc == *s.draft;
            let star = settings.favorites.contains(&t.id);
            let icon = |key: &'static str, icon: &'static str, label: &'static str, on: bool| self.st_icon(key, icon, label, on, true, p);
            let (a, b, c, d) = (id.clone(), id.clone(), id.clone(), id.clone());
            rows.push(
                card()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).font_semibold().child(SharedString::from(t.doc.name.clone())))
                            .child(icon("theme-star", "icons/star.svg", if star { "Remove from favorites" } else { "Add to favorites" }, star).on_click(cx.listener(move |this, _, _, cx| {
                                let list = &mut this.look.settings.favorites;
                                if star { list.retain(|t| *t != a) } else { list.push(a.clone()) }
                                this.save_theme_settings();
                                cx.notify();
                            })))
                            .child(icon("theme-copy", "icons/copy.svg", "Duplicate", false).on_click(cx.listener(move |this, _, window, cx| this.duplicate_theme(&b, window, cx))))
                            .when(!t.built_in, |el| {
                                el.child(icon("theme-rename", "icons/pencil.svg", "Rename", false).on_click(cx.listener(move |this, _, window, cx| this.start_naming(Some(c.clone()), window, cx))))
                                    .child(icon("theme-delete", "icons/trash.svg", "Delete", false).on_click(cx.listener(move |this, _, _, cx| {
                                        let id = d.clone();
                                        this.studio(cx, |s| s.ask = Some(Ask::Delete(id)));
                                    })))
                            }),
                    )
                    .when(!t.about.is_empty(), |d| d.child(self.st_hint(t.about.clone(), p)))
                    .when(!same, |d| {
                        d.child(self.st_hint("You changed it since. The theme in the library is as it was.", p)).when(!t.built_in, |d| {
                            d.child(div().flex().child(self.st_button("theme-update", "Save the changes to this theme", false, p).on_click(cx.listener(move |this, _, _, cx| {
                                let Some(s) = &this.studio else { return };
                                let mut doc = (*s.draft).clone();
                                if let Some(t) = this.look.library.iter().find(|t| t.id == id) {
                                    doc.name = t.doc.name.clone();
                                }
                                let done = library::put(&id, &doc);
                                this.reload_library();
                                this.draw_cards(cx);
                                this.studio(cx, |s| match done {
                                    Ok(()) => s.say("Saved in the library."),
                                    Err(e) => s.warn(e),
                                });
                            }))))
                        })
                    })
                    .into_any_element(),
            );
        }
        rows.push(
            div()
                .pt(px(6.))
                .flex()
                .flex_wrap()
                .gap(px(5.))
                .children([(Filter::All, "All"), (Filter::Favorites, "Favorites"), (Filter::Recent, "Recent"), (Filter::Mine, "Mine")].map(|(f, label)| {
                    self.st_chip(SharedString::from(format!("filter-{label}")), label, s.filter == f, p).on_click(cx.listener(move |this, _, _, cx| this.studio(cx, |s| s.filter = f)))
                }))
                .into_any_element(),
        );
        let mut list: Vec<&library::Theme> = library
            .iter()
            .filter(|t| match s.filter {
                Filter::All => true,
                Filter::Favorites => settings.favorites.contains(&t.id),
                Filter::Recent => settings.recent.contains(&t.id),
                Filter::Mine => !t.built_in,
            })
            .collect();
        if s.filter == Filter::Recent {
            list.sort_by_key(|t| settings.recent.iter().position(|r| *r == t.id));
        }
        if list.is_empty() {
            rows.push(self.st_hint(match s.filter {
                Filter::Favorites => "No favorites yet. Choose a theme and press the star.",
                Filter::Recent => "Themes you applied show up here.",
                _ => "Nothing of your own yet. “Save as…” below keeps the look you have now.",
            }, p).py(px(12.)).into_any_element());
        }
        // As many columns as fit, filled to the edge.
        let room = if Self::studio_docks(window) { super::DOCK_W - RAIL_W - 1. } else { (f32::from(window.viewport_size().width) - RAIL_W).min(PAGE_W) } - 32.;
        let cols = ((room + 10.) / 144.).floor().max(1.);
        let w = ((room + 10.) / cols - 10.).floor();
        rows.push(
            div()
                .flex()
                .flex_wrap()
                .gap(px(10.))
                .children(list.into_iter().map(|t| {
                    let id = t.id.clone();
                    let on = s.current.as_ref() == Some(&t.id);
                    let star = settings.favorites.contains(&t.id);
                    a11y_button(div().id(SharedString::from(format!("theme-{id}"))), p.signal, format!("Preview the theme {}", t.doc.name), true)
                        .w(px(w))
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .cursor_pointer()
                        .rounded(px(9.))
                        .on_click(cx.listener(move |this, _, window, cx| this.try_theme(&id, window, cx)))
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .h(px((w * 0.626).round()))
                                .rounded(px(9.))
                                .overflow_hidden()
                                .border_2()
                                .border_color(if on { p.signal } else { p.line })
                                .bg(p.bg_2)
                                .when_some(s.cards.get(&t.id), |d, i| d.child(img(i.clone()).size_full().object_fit(ObjectFit::Fill).rounded(px(7.))))
                                .when(on, |d| {
                                    d.child(div().absolute().top(px(5.)).right(px(5.)).size(px(18.)).rounded_full().bg(p.signal).flex().items_center().justify_center().child(svg().path("icons/check.svg").size(px(12.)).text_color(p.signal_fg)))
                                }),
                        )
                        .child(
                            div()
                                .px(px(2.))
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).when(on, |d| d.font_medium()).text_color(if on { p.ink_1 } else { p.ink_2 }).child(SharedString::from(t.doc.name.clone())))
                                .when(star, |d| d.child(svg().path("icons/star.svg").size(px(11.)).text_color(p.signal))),
                        )
                }))
                .into_any_element(),
        );
        rows.push(
            div()
                .pt(px(10.))
                .flex()
                .gap(px(8.))
                .child(self.st_button("theme-import", "Import…", false, p).on_click(cx.listener(|this, _, window, cx| this.choose_import(window, cx))))
                .child(self.st_button("theme-export", "Export…", false, p).on_click(cx.listener(|this, _, window, cx| this.export_theme(window, cx))))
                .into_any_element(),
        );
        rows.push(self.st_hint("A .mutheme file holds the colors, sizes and pictures of a theme, never programs or fonts. Export writes what you see now.", p).into_any_element());
        rows.push(self.project_row(s, p, cx));
        rows
    }

    fn project_row(&self, s: &Studio, p: &OledPalette, cx: &Context<Self>) -> AnyElement {
        let session = self.active_session();
        if !session.has_folder() || session.chat {
            return div().into_any_element();
        }
        let key = self.project_key();
        let set = self.look.settings.projects.get(&key).cloned();
        let on = set.is_some();
        let project = session.project_name().to_string();
        let current = s.current.clone();
        let name = set.as_ref().and_then(|id| self.look.library.iter().find(|t| t.id == *id)).map(|t| t.doc.name.clone());
        div()
            .w_full()
            .mt(px(10.))
            .pt(px(10.))
            .border_t_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_size(px(12.5)).child(SharedString::from(format!("Only for the project {project}"))))
                    .child(self.st_hint(
                        match name {
                            Some(n) => format!("It shows “{n}”. Other projects keep your look."),
                            None => "Gives this project a theme of its own.".into(),
                        },
                        p,
                    )),
            )
            .child(self.st_switch("project-theme", format!("A theme only for the project {project}"), on, p).on_click(cx.listener(move |this, _, _, cx| {
                if on {
                    this.look.settings.projects.remove(&key);
                    this.save_theme_settings();
                    this.studio(cx, |s| s.say("This project shows your own look again once you apply."));
                } else if let Some(id) = &current {
                    this.look.settings.projects.insert(key.clone(), id.clone());
                    this.save_theme_settings();
                    this.studio(cx, |s| s.say("“Apply” now changes the look of this project only."));
                } else {
                    this.studio(cx, |s| s.warn("Choose a theme below first, or save your look with “Save as…”."));
                }
            })))
            .into_any_element()
    }

    fn try_theme(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.look.library.iter().find(|t| t.id == id).cloned() else { return };
        self.studio(cx, |s| {
            let lost = library::lost_pictures(&t.doc);
            let missing = if s.fonts.is_empty() { vec![] } else { library::missing_fonts(&t.doc, &s.fonts) };
            s.change("theme", |doc| *doc = t.doc.clone());
            s.history.finish();
            s.current = Some(t.id.clone());
            s.picker = None;
            if lost > 0 {
                s.warn("A picture of this theme is missing. Its background color is shown instead.");
            } else if !missing.is_empty() {
                s.warn(format!("Not on this computer: {}. The standard font is shown instead.", missing.join(", ")));
            }
        });
        self.find_picture_colors(cx);
        self.fill_raw(window, cx);
    }

    fn duplicate_theme(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.look.library.iter().find(|t| t.id == id).cloned() else { return };
        let mut doc = t.doc;
        doc.name = library::free_name(&doc.name, &self.look.library);
        match library::add(&doc) {
            Ok(id) => {
                self.reload_library();
                self.draw_cards(cx);
                self.try_theme(&id, window, cx);
                self.studio(cx, |s| s.say(format!("“{}” is yours to change.", doc.name)));
            }
            Err(e) => self.studio(cx, |s| s.warn(e)),
        }
    }

    /// `None`: a new theme from the draft.
    pub(super) fn start_naming(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.studio else { return };
        let name = match &id {
            Some(id) => self.look.library.iter().find(|t| t.id == *id).map(|t| t.doc.name.clone()).unwrap_or_default(),
            None => library::free_name(&s.draft.name, &self.look.library),
        };
        s.ask = None;
        s.peek = false;
        s.naming = Some(id.unwrap_or_default());
        let input = s.name_text.clone();
        input.update(cx, |i, cx| {
            i.set_value(name, window, cx);
            i.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn finish_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.studio else { return };
        let Some(id) = s.naming.clone() else { return };
        let name = s.name_text.read(cx).value().trim().to_string();
        if name.is_empty() {
            s.warn("Give the theme a name.");
            cx.notify();
            return;
        }
        let others: Vec<library::Theme> = self.look.library.iter().filter(|t| t.id != id).cloned().collect();
        let name = library::free_name(&name, &others);
        let done = if id.is_empty() {
            let mut doc = (*s.draft).clone();
            doc.name = name.clone();
            library::add(&doc)
        } else {
            match self.look.library.iter().find(|t| t.id == id) {
                Some(t) => library::put(&id, &ThemeDocument { name: name.clone(), ..t.doc.clone() }).map(|()| id.clone()),
                None => Err("This theme is gone.".into()),
            }
        };
        match done {
            Ok(id) => {
                self.reload_library();
                self.draw_cards(cx);
                self.studio(cx, |s| {
                    s.naming = None;
                    let mut doc = (*s.draft).clone();
                    doc.name = name.clone();
                    s.draft = Rc::new(doc);
                    s.current = Some(id);
                    s.say(format!("“{name}” is in your library."));
                });
                if let Some(s) = &self.studio {
                    s.focus.focus(window, cx);
                }
            }
            Err(e) => self.studio(cx, |s| s.warn(e)),
        }
        self.fill_raw(window, cx);
    }

    /// Small pictures of all themes, drawn aside.
    pub(super) fn draw_cards(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &mut self.studio else { return };
        if std::mem::replace(&mut s.drawing_cards, true) {
            return;
        }
        let library = self.look.library.clone();
        let list: Vec<(String, ThemeDocument)> = library.iter().map(|t| (t.id.clone(), t.doc.clone())).collect();
        cx.spawn(async move |this, cx| {
            for (id, doc) in list {
                let fresh = this.update(cx, |this, _| {
                    let was = this.studio.as_ref().and_then(|s| s.card_of.get(&id));
                    this.studio.is_some() && was != Some(&doc)
                });
                if !fresh.unwrap_or(false) {
                    continue;
                }
                let drawn = doc.clone();
                let mut picture = cx.background_executor().spawn(async move { library::preview(&drawn, 278, 174) }).await;
                picture.pixels_mut().for_each(|p| p.0.swap(0, 2));
                let image = Arc::new(RenderImage::new(vec![image::Frame::new(picture)]));
                let _ = this.update(cx, |this, cx| {
                    let Some(s) = &mut this.studio else { return };
                    s.card_of.insert(id.clone(), doc);
                    if let Some(old) = s.cards.insert(id, image) {
                        this.look.retired.push(old);
                    }
                    cx.notify();
                });
            }
            let _ = this.update(cx, |this, cx| {
                let again = this.studio.as_mut().is_some_and(|s| {
                    s.drawing_cards = false;
                    this.look.library.iter().any(|t| s.card_of.get(&t.id) != Some(&t.doc))
                });
                if again {
                    this.draw_cards(cx);
                }
            });
        })
        .detach();
    }

    // ---------------------------------------------------------------- sharing

    fn choose_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Import a theme".into()) });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |this, cx| this.stage_import(path, cx));
        })
        .detach();
    }

    /// Reads and checks the file; nothing is installed before the user says so.
    pub(in crate::ui::app) fn stage_import(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async move {
                    let size = std::fs::metadata(&path).map_err(|e| format!("The file could not be read: {e}"))?.len();
                    if size > share::MAX_FILE as u64 {
                        return Err("The file is too large for a theme.".to_string());
                    }
                    share::read(&std::fs::read(&path).map_err(|e| format!("The file could not be read: {e}"))?)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.studio(cx, |s| match read {
                    Ok(i) => {
                        s.page = Page::Themes;
                        s.note = None;
                        s.scroll.set_offset(Default::default());
                        s.import = Some(i);
                    }
                    Err(e) => s.warn(e),
                })
            });
        })
        .detach();
    }

    fn import_card(&self, i: &share::Import, s: &Studio, p: &OledPalette, cx: &Context<Self>) -> AnyElement {
        let mut facts = vec![format!("{} values, {} picture{}", i.doc.tokens.len(), i.pictures.len(), if i.pictures.len() == 1 { "" } else { "s" })];
        if !i.doc.author.is_empty() {
            facts.push(format!("By {}", i.doc.author));
        }
        if !i.doc.license.is_empty() {
            facts.push(format!("License: {}", i.doc.license));
        }
        let mut warnings = i.warnings.clone();
        let missing = library::missing_fonts(&i.doc, &s.fonts);
        if !s.fonts.is_empty() && !missing.is_empty() {
            warnings.push(format!("Not on this computer: {}. The standard font is shown instead.", missing.join(", ")));
        }
        div()
            .w_full()
            .p(px(12.))
            .mb(px(6.))
            .rounded(px(10.))
            .bg(p.bg_1)
            .border_1()
            .border_color(p.signal)
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(div().text_size(px(13.)).font_semibold().child(SharedString::from(format!("Add “{}” to your library?", i.doc.name))))
            .children(facts.into_iter().map(|f| self.st_hint(f, p)))
            .children(warnings.into_iter().map(|w| {
                div()
                    .flex()
                    .gap(px(6.))
                    .child(svg().path("icons/triangle-alert.svg").size(px(12.)).mt(px(3.)).flex_shrink_0().text_color(p.warn_fg))
                    .child(div().flex_1().min_w_0().text_size(px(12.)).line_height(px(17.)).text_color(p.ink_2).child(SharedString::from(w)))
            }))
            .child(
                div()
                    .pt(px(4.))
                    .flex()
                    .gap(px(8.))
                    .child(self.st_button("import-yes", "Add and preview", true, p).on_click(cx.listener(|this, _, window, cx| {
                        let Some(i) = this.studio.as_mut().and_then(|s| s.import.take()) else { return };
                        match library::install(&i) {
                            Ok(id) => {
                                this.reload_library();
                                this.draw_cards(cx);
                                this.try_theme(&id, window, cx);
                            }
                            Err(e) => this.studio(cx, |s| s.warn(e)),
                        }
                    })))
                    .child(self.st_button("import-no", "Don't add", false, p).on_click(cx.listener(|this, _, _, cx| this.studio(cx, |s| s.import = None)))),
            )
            .into_any_element()
    }

    fn export_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &self.studio else { return };
        let mut doc = (*s.draft).clone();
        if doc.name.is_empty() {
            doc.name = "My theme".into();
        }
        let name: String = doc.name.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
        let home = directories::UserDirs::new().map(|d| d.document_dir().unwrap_or(d.home_dir()).to_path_buf()).unwrap_or_default();
        let rx = cx.prompt_for_new_path(&home, Some(&format!("{}.mutheme", name.trim_matches('-'))));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut path))) = rx.await else { return };
            if path.extension().is_none() {
                path.set_extension("mutheme");
            }
            let to = path.clone();
            let done = cx
                .background_executor()
                .spawn(async move {
                    let data = share::write(&doc, library::preview_webp(&doc)?)?;
                    std::fs::write(&to, data).map_err(|e| format!("The file could not be written: {e}"))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.studio(cx, |s| match done {
                    Ok(()) => s.say(format!("Exported to {}.", path.display())),
                    Err(e) => s.warn(e),
                })
            });
        })
        .detach();
    }

    // ---------------------------------------------------------------- quick style

    fn page_quick(&self, s: &Studio, p: &OledPalette, cx: &Context<Self>) -> Rows {
        let mut rows: Rows = vec![self.st_hint("Five colors make the whole palette. Everything else is worked out from them and can be changed on the other pages.", p).into_any_element()];
        let mut five = s.five();
        let tiles = std::array::from_fn::<_, 5, _>(|i| {
            let c = *super::quick_mut(&mut five, i);
            let label = Self::quick_label(i);
            let open = s.picker.as_ref().is_some_and(|k| k.target == Target::Quick(i));
            a11y_button(div().id(label), p.signal, format!("{label}: {c}. Change the color"), true)
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(3.))
                .rounded(px(8.))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| this.open_picker(Target::Quick(i), window, cx)))
                .child(
                    div()
                        .w_full()
                        .h(px(46.))
                        .p(px(2.))
                        .rounded(px(9.))
                        .border_2()
                        .border_color(if open { p.signal } else { gpui_kit::rgba(0) })
                        .hover(|s| s.border_color(p.line_strong))
                        .child(div().size_full().rounded(px(6.)).border_1().border_color(p.line_strong).bg(c.rgba())),
                )
                .child(div().w_full().text_center().text_size(px(10.)).line_height(px(13.)).text_color(if open { p.ink_1 } else { p.ink_2 }).child(label))
                .child(div().text_size(px(10.)).text_color(p.ink_3).child(c.to_string()))
        });
        rows.push(div().w_full().pt(px(4.)).flex().items_start().gap(px(2.)).children(tiles).into_any_element());
        rows.extend((0..5).filter_map(|i| self.st_picker(s, Target::Quick(i), p, cx)));
        rows.push(self.st_title("Variant", p).into_any_element());
        rows.push(
            div()
                .grid()
                .grid_cols(3)
                .gap(px(6.))
                .children(Variant::ALL.map(|v| {
                    let on = s.draft.generated.is_some_and(|g| g.variant == v);
                    let made = resolve::generate(&crate::ui::theme::document::Generated { variant: v, ..five });
                    let c = |r: Role| made.get(&Token(Area::App, r)).and_then(Value::color).unwrap_or(five.background);
                    let dots = [Role::Background, Role::Raised, Role::Text, Role::Accent, Role::Worker].map(c);
                    a11y_button(div().id(v.label()), p.signal, format!("Variant {}", v.label()), true)
                        .p(px(6.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(if on { p.signal } else { p.line })
                        .bg(p.bg_1)
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.studio(cx, |s| {
                                let five = crate::ui::theme::document::Generated { variant: v, ..s.five() };
                                s.generate("variant", five);
                                s.history.finish();
                            });
                            this.fill_raw(window, cx);
                        }))
                        .child(div().h(px(20.)).rounded(px(4.)).overflow_hidden().flex().children(dots.map(|c| div().flex_1().h_full().bg(c.rgba()))))
                        .child(div().text_size(px(11.5)).text_color(if on { p.ink_1 } else { p.ink_2 }).child(v.label()))
                }))
                .into_any_element(),
        );
        rows.push(self.st_title("From a picture", p).into_any_element());
        rows.push(self.st_hint("Becomes the background, and its colors become the palette. It is read on this computer and sent nowhere.", p).into_any_element());
        rows.push(
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .child(self.st_button("quick-picture", "Choose a picture…", false, p).on_click(cx.listener(|this, _, window, cx| this.choose_picture(Place::App, true, window, cx))))
                .when_some(s.found.as_ref().map(|f| f.1), |d, g| {
                    d.child(self.st_button("quick-found", "Use the colors of the picture", false, p).on_click(cx.listener(move |this, _, window, cx| {
                        this.studio(cx, |s| {
                            let v = s.draft.generated.map_or(Variant::Faithful, |g| g.variant);
                            s.generate("from picture", crate::ui::theme::document::Generated { variant: v, ..g });
                            s.history.finish();
                        });
                        this.fill_raw(window, cx);
                    })))
                })
                .into_any_element(),
        );
        rows.push(self.st_title("Basics", p).into_any_element());
        let app = theme::style_now(Area::App);
        for r in [Role::TextSize, Role::Radius, Role::Density] {
            rows.push(self.st_row(s, &app, Token(Area::App, r), p, cx));
        }
        rows.extend(self.style_by_words(s, p, cx));
        rows
    }

    fn style_by_words(&self, s: &Studio, p: &OledPalette, cx: &Context<Self>) -> Rows {
        let mut rows: Rows = vec![self.st_title("Describe it", p).into_any_element()];
        let Some(who) = ai::stylist(&self.config.providers) else {
            rows.push(self.st_hint("With Claude or Codex installed, an agent can make a theme from your words or from a screenshot.", p).into_any_element());
            return rows;
        };
        let picture = s.asking.picture.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        rows.push(self.st_field(&s.ask_text, false, p).into_any_element());
        rows.push(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .child(if s.asking.running {
                    self.st_button("style-stop", "Stop", false, p).on_click(cx.listener(|this, _, _, cx| {
                        this.studio(cx, |s| {
                            s.asking.round += 1;
                            s.asking.running = false;
                            if let Some(t) = s.asking.task.take() {
                                t.abort();
                            }
                            s.say("Stopped. Nothing was changed.");
                        })
                    }))
                } else {
                    self.st_button("style-ask", format!("Ask {}", who.label()), true, p).on_click(cx.listener(|this, _, _, cx| this.ask_for_style(cx)))
                })
                .child(match &picture {
                    Some(name) => {
                        let short: String = if name.chars().count() > 22 { name.chars().take(20).chain("…".chars()).collect() } else { name.clone() };
                        self.st_button("style-picture-off", format!("{short}  ×"), false, p).on_click(cx.listener(|this, _, _, cx| this.studio(cx, |s| s.asking.picture = None)))
                    }
                    None => self.st_button("style-picture", "Add a screenshot…", false, p).on_click(cx.listener(|_, _, window, cx| {
                        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Choose a screenshot".into()) });
                        cx.spawn_in(window, async move |this, cx| {
                            let Ok(Ok(Some(paths))) = rx.await else { return };
                            let _ = this.update(cx, |this, cx| {
                                this.studio(cx, |s| {
                                    let path = paths.into_iter().next();
                                    if path.as_ref().is_some_and(|p| crate::media::kind_of(p) == Some(crate::media::Kind::Picture)) {
                                        s.asking.picture = path;
                                    } else {
                                        s.warn("Choose a PNG, JPEG or WebP picture.");
                                    }
                                })
                            });
                        })
                        .detach();
                    })),
                })
                .when(s.asking.running, |d| d.child(div().text_size(px(12.)).text_color(p.ink_2).child(format!("{} is working on it…", who.label()))))
                .when(s.asking.before.is_some() && !s.asking.running, |d| {
                    d.child(self.st_button("style-before", "Before / after", false, p).on_click(cx.listener(|this, _, window, cx| {
                        this.studio(cx, |s| {
                            if let Some(before) = s.asking.before.take() {
                                let after = s.draft.clone();
                                s.change("before", |d| *d = (*before).clone());
                                s.history.finish();
                                s.asking.before = Some(after);
                            }
                        });
                        this.fill_raw(window, cx);
                    })))
                })
                .into_any_element(),
        );
        rows.push(
            self.st_hint(
                format!("Sends your words{} the values of this theme{} to {}, on your own plan. No project, no chat and no other file. The answer can only change theme values, and Undo takes it back.", if picture.is_some() { "," } else { " and" }, if picture.is_some() { " and this picture" } else { "" }, who.label()),
                p,
            )
            .into_any_element(),
        );
        rows
    }

    pub(super) fn ask_for_style(&mut self, cx: &mut Context<Self>) {
        let Some(who) = ai::stylist(&self.config.providers) else { return };
        let providers = self.config.providers.clone();
        let runtime = self.runtime.clone();
        let Some(s) = &mut self.studio else { return };
        let wish = s.ask_text.read(cx).value().trim().to_string();
        if s.asking.running {
            return;
        }
        if wish.is_empty() && s.asking.picture.is_none() {
            s.warn("Say what it should look like, or add a screenshot.");
            cx.notify();
            return;
        }
        let wish = if wish.is_empty() { "Make it look like the picture.".into() } else { wish };
        s.asking.round += 1;
        s.asking.running = true;
        s.note = None;
        let round = s.asking.round;
        let task = runtime.spawn(ai::ask(who, wish, (*s.draft).clone(), s.asking.picture.clone(), providers));
        s.asking.task = Some(task.abort_handle());
        cx.spawn(async move |this, cx| {
            let said = task.await.unwrap_or_else(|_| Err("Stopped.".into()));
            let _ = this.update(cx, |this, cx| {
                this.studio(cx, |s| {
                    if s.asking.round != round {
                        return;
                    }
                    s.asking.running = false;
                    s.asking.task = None;
                    match said.and_then(|text| ai::apply(&text, &s.draft)) {
                        Ok((doc, left_out)) => {
                            let before = s.draft.clone();
                            s.history.finish();
                            s.change("words", |d| *d = doc);
                            s.history.finish();
                            s.asking.before = Some(before);
                            s.say(match left_out {
                                0 => "Here is the new look. Undo takes it back.".to_string(),
                                n => format!("Here is the new look. {n} value{} mu does not know {} left out.", if n == 1 { "" } else { "s" }, if n == 1 { "was" } else { "were" }),
                            });
                        }
                        Err(e) => s.warn(e),
                    }
                })
            });
        })
        .detach();
        cx.notify();
    }

    // ---------------------------------------------------------------- colors

    fn page_colors(&self, s: &Studio, p: &OledPalette, cx: &Context<Self>) -> Rows {
        let mut rows: Rows = Vec::new();
        let weak = resolve::weak_spots(&s.draft, self.appearance(), &theme::spots());
        let readable = s.readable;
        rows.push(
            div()
                .w_full()
                .min_h(px(44.))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().flex_1().min_w_0().child(div().text_size(px(12.5)).child("Keep text readable")).child(self.st_hint(
                    if readable { "mu shifts colors that are hard to read on their background." } else { "Colors are shown exactly as set, even when they are hard to read." },
                    p,
                )))
                .child(self.st_switch("readable", "Keep text readable", readable, p).on_click(cx.listener(move |this, _, _, cx| this.studio(cx, |s| s.readable = !readable))))
                .into_any_element(),
        );
        if !weak.is_empty() {
            let all = weak.clone();
            let count = weak.len();
            rows.push(
                div()
                    .w_full()
                    .p(px(10.))
                    .rounded(px(9.))
                    .bg(p.bg_1)
                    .border_1()
                    .border_color(p.line)
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(svg().path("icons/triangle-alert.svg").size(px(13.)).text_color(p.warn_fg))
                            .child(div().flex_1().text_size(px(12.5)).font_medium().child(format!("{} color{} hard to read", weak.len(), if weak.len() == 1 { " is" } else { "s are" })))
                            .child(self.st_button("weak-all", "Fix all", false, p).h(px(26.)).on_click(cx.listener(move |this, _, _, cx| {
                                let all = all.clone();
                                this.studio(cx, |s| {
                                    s.change("fix", |d| {
                                        for w in all.iter().filter(|w| !d.locked.contains(&w.token)).cloned().collect::<Vec<_>>() {
                                            d.tokens.insert(w.token, Value::Color(w.better));
                                        }
                                    });
                                    s.history.finish();
                                })
                            }))),
                    )
                    .children(weak.into_iter().take(if s.all_weak { usize::MAX } else { 3 }).map(|w| {
                        let locked = s.draft.locked.contains(&w.token);
                        let now = s.color(Target::Token(w.token));
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .min_h(px(28.))
                            .child(swatch(now, 14., 4., p))
                            .child(svg().path("icons/chevron-right.svg").size(px(10.)).text_color(p.ink_3))
                            .child(swatch(w.better, 14., 4., p))
                            .child(div().flex_1().min_w_0().py(px(3.)).text_size(px(12.)).line_height(px(16.)).text_color(p.ink_2).child(format!("{}: {} ({:.1}, needs {})", w.token.0.label(), w.token.1.label(), w.ratio, w.need)))
                            .child(if locked {
                                svg().path("icons/lock.svg").size(px(12.)).text_color(p.ink_3).into_any_element()
                            } else {
                                self.st_button(SharedString::from(format!("weak-{}", w.token)), "Fix", false, p)
                                    .h(px(24.))
                                    .px(px(8.))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.studio(cx, |s| {
                                            s.set(w.token, Value::Color(w.better));
                                            s.history.finish();
                                        })
                                    }))
                                    .into_any_element()
                            })
                    }))
                    .when(count > 3, |d| {
                        let label = if s.all_weak { "Show fewer".to_string() } else { format!("Show all {count}") };
                        d.child(self.st_button("weak-more", label, false, p).h(px(26.)).on_click(cx.listener(|this, _, _, cx| this.studio(cx, |s| s.all_weak = !s.all_weak))))
                    })
                    .into_any_element(),
            );
        }
        let app = theme::style_now(Area::App);
        let code = theme::style_now(Area::Code);
        use Role::*;
        for (title, roles) in [
            ("Surfaces", &[Background, Raised, Border, BorderStrong][..]),
            ("Text", &[Text, TextSecondary, TextMuted]),
            ("Accent", &[Accent, AccentText, Focus]),
            ("States", &[Hover, Pressed, Selected, Disabled]),
            ("Signals", &[Success, Warning, Error]),
            ("Agents", &[Lead, Worker, Reviewer]),
        ] {
            rows.push(self.st_title(title, p).into_any_element());
            rows.extend(roles.iter().map(|&r| self.st_row(s, &app, Token(Area::App, r), p, cx)));
        }
        rows.push(self.st_title("Code", p).into_any_element());
        rows.extend([Keyword, Type, Str, Number, Comment, Macro].map(|r| self.st_row(s, &code, Token(Area::Code, r), p, cx)));
        rows.push(self.st_hint("Colors for a single part, such as the chat box or the sidebar, are under Components.", p).pt(px(8.)).into_any_element());
        rows
    }

    // ---------------------------------------------------------------- background

    fn page_background(&self, s: &Studio, p: &OledPalette, window: &Window, cx: &Context<Self>) -> Rows {
        let place = s.place;
        let mut rows: Rows = vec![
            div()
                .w_full()
                .p(px(2.))
                .rounded(px(9.))
                .bg(p.bg_1)
                .border_1()
                .border_color(p.line)
                .flex()
                .gap(px(2.))
                .children(Place::ALL.map(|pl| {
                    let set = s.draft.backgrounds.contains_key(&pl);
                    let on = place == pl;
                    let label = if set && !on { format!("{} •", pl.label()) } else { pl.label().into() };
                    a11y_option(div().id(SharedString::from(format!("place-{pl:?}"))), p.signal, label.clone(), on, true)
                        .flex_auto()
                        .h(px(28.))
                        .rounded(px(7.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_size(px(11.5))
                        .map(|d| if on { d.bg(p.bg_3).text_color(p.ink_1).font_medium() } else { d.text_color(p.ink_2).hover(|s| s.bg(p.hover)) })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.studio(cx, |s| {
                                (s.place, s.stop, s.picker) = (pl, 0, None);
                            });
                            this.find_picture_colors(cx);
                        }))
                        .child(SharedString::from(label))
                }))
                .into_any_element(),
        ];
        let b = s.draft.backgrounds.get(&place);
        let none = if place == Place::App { "Plain" } else { "Like everywhere" };
        rows.push(
            div()
                .pt(px(4.))
                .grid()
                .grid_cols(4)
                .gap(px(6.))
                .child(self.paint_tile("paint-none", None, none, b.is_none(), p).on_click(cx.listener(move |this, _, _, cx| {
                    this.studio(cx, |s| {
                        s.change("no background", |d| drop(d.backgrounds.remove(&place)));
                        s.history.finish();
                        s.picker = None;
                    })
                })))
                .children(Paint::ALL.map(|paint| {
                    self.paint_tile(SharedString::from(format!("paint-{paint:?}")), Some(paint), paint.label(), b.is_some_and(|b| b.paint == paint), p).on_click(cx.listener(move |this, _, window, cx| {
                        let has = this.studio.as_ref().is_some_and(|s| s.draft.backgrounds.get(&place).is_some_and(|b| b.picture.is_some()));
                        if paint == Paint::Picture && !has {
                            this.choose_picture(place, false, window, cx);
                            return;
                        }
                        this.studio(cx, |s| {
                            let fresh = !s.draft.backgrounds.contains_key(&place);
                            let base = Color::of(theme::style_now(Area::App).palette.ui.base);
                            s.backdrop("paint", place, |b| {
                                b.paint = paint;
                                if fresh {
                                    b.color = base;
                                }
                            });
                            s.history.finish();
                            s.picker = None;
                        });
                        this.find_picture_colors(cx);
                    }))
                }))
                .into_any_element(),
        );
        let Some(b) = b else {
            rows.push(self.st_hint(if place == Place::App { "The background is the background color of the theme. A gradient, a pattern or a picture lies under the whole window." } else { "This part shows what lies under the whole window." }, p).pt(px(6.)).into_any_element());
            return rows;
        };
        let color = |target: Target, label: &'static str, c: Color| {
            div()
                .w_full()
                .flex()
                .flex_col()
                .child(div().w_full().h(px(36.)).flex().items_center().child(div().flex_1().text_size(px(12.5)).child(label)).child(self.st_color(s, target, c, label.into(), p, cx)))
                .children(self.st_picker(s, target, p, cx))
                .into_any_element()
        };
        let knob = |label: &str| self.st_knob(s, place, label, p, cx);
        match b.paint {
            Paint::Solid => rows.push(color(Target::Fill(place), "Color", b.color)),
            Paint::Linear | Paint::Radial => {
                rows.extend(self.gradient_editor(s, b, p, cx));
                if b.paint == Paint::Linear {
                    rows.push(knob("Direction"));
                } else {
                    rows.push(knob("Size"));
                    rows.push(self.st_hint("Drag the point to move the middle.", p).into_any_element());
                    rows.push(self.spot_pad(s, b, p, window, cx));
                }
            }
            Paint::Grid | Paint::Dots | Paint::Noise => {
                rows.push(color(Target::Fill(place), "Ground", b.color));
                rows.push(color(Target::Ink(place), if b.paint == Paint::Grid { "Lines" } else if b.paint == Paint::Dots { "Dots" } else { "Grains" }, b.ink));
                if b.paint != Paint::Noise {
                    rows.push(knob("Distance"));
                    rows.push(knob("Thickness"));
                }
            }
            Paint::Picture => {
                rows.push(
                    div()
                        .pt(px(4.))
                        .child(self.st_button("other-picture", "Choose another picture…", false, p).on_click(cx.listener(move |this, _, window, cx| this.choose_picture(place, false, window, cx))))
                        .into_any_element(),
                );
                rows.push(self.spot_pad(s, b, p, window, cx));
                rows.push(self.st_hint("The frame is what this window shows. Drag it to choose the part that stays in view.", p).into_any_element());
                rows.push(self.chips("fit", Fit::ALL.map(|f| (f, f.label())).to_vec(), b.fit, p, cx, move |this, f, cx| this.studio(cx, |s| {
                    s.backdrop("fit", place, |b| b.fit = f);
                    s.history.finish();
                })));
                rows.push(self.anchors(b, place, p, cx));
                rows.push(knob("Zoom"));
                let (fx, fy) = (b.flip_x, b.flip_y);
                rows.push(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(self.st_chip("flip-x", "Flip sideways", fx, p).on_click(cx.listener(move |this, _, _, cx| this.studio(cx, |s| s.backdrop("flip x", place, |b| b.flip_x = !fx)))))
                        .child(self.st_chip("flip-y", "Flip upside down", fy, p).on_click(cx.listener(move |this, _, _, cx| this.studio(cx, |s| s.backdrop("flip y", place, |b| b.flip_y = !fy)))))
                        .into_any_element(),
                );
            }
        }
        rows.push(self.st_title("Reading on it", p).into_any_element());
        if let Some(spots) = theme::spots().get(&place).copied()
            && resolve::is_busy(b)
        {
            let q = theme::style_now(if place == Place::Sidebar { Area::Sidebar } else { Area::Chat }).palette;
            if let Some(to) = resolve::calm_for(q.ui.base, q.ink_1, spots, b.scrim) {
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(self.st_hint(format!("Text is easier to read with a calm layer of {to:.0}% between picture and text."), p).flex_1().min_w_0())
                        .child(self.st_button("use-scrim", "Use it", false, p).h(px(26.)).on_click(cx.listener(move |this, _, _, cx| {
                            this.studio(cx, |s| {
                                s.backdrop("Calm layer", place, |b| b.scrim = to);
                                s.history.finish();
                            })
                        })))
                        .into_any_element(),
                );
            }
        }
        rows.push(knob("Calm layer"));
        rows.push(knob("Opacity"));
        rows.push(knob("Blur"));
        rows.push(self.st_title("Finish", p).into_any_element());
        for k in ["Brightness", "Contrast", "Saturation"] {
            rows.push(knob(k));
        }
        rows.push(color(Target::Tint(place), "Tint", b.tint));
        for k in ["Tint strength", "Dark edges", "Grain"] {
            rows.push(knob(k));
        }
        rows
    }

    /// A kind of background, drawn small.
    fn paint_tile(&self, id: impl Into<gpui_kit::ElementId>, paint: Option<Paint>, label: &'static str, on: bool, p: &OledPalette) -> gpui_kit::Stateful<gpui_kit::Div> {
        let (ink, ground) = (p.ink_2, p.bg_2);
        let drawing = gpui_kit::canvas(
            |_, _, _| (),
            move |b, (), window, _| {
                let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
                let mut dot = |x: f32, y: f32, dw: f32, dh: f32, r: f32, c: gpui_kit::Rgba| {
                    let at = Bounds::new(b.origin + gpui_kit::point(px(x), px(y)), gpui_kit::size(px(dw), px(dh))).intersect(&b);
                    window.paint_quad(gpui_kit::fill(at, c).corner_radii(px(r)));
                };
                let faint = |a: f32| gpui_kit::Rgba { a, ..ink };
                match paint {
                    Some(Paint::Solid) => dot(0., 0., w, h, 5., faint(0.55)),
                    Some(Paint::Radial) => {
                        for i in 0..5 {
                            let d = h - i as f32 * h / 5.;
                            dot((w - d) / 2., (h - d) / 2., d, d, d / 2., faint(0.2));
                        }
                    }
                    Some(Paint::Grid) => {
                        (1..(w / 10.) as i32 + 1).for_each(|i| dot(i as f32 * 10., 0., 1., h, 0., faint(0.6)));
                        (1..(h / 10.) as i32 + 1).for_each(|i| dot(0., i as f32 * 10., w, 1., 0., faint(0.6)));
                    }
                    Some(Paint::Dots) => {
                        for y in 0..(h / 9.) as i32 {
                            (0..(w / 9.) as i32).for_each(|x| dot(x as f32 * 9. + 4., y as f32 * 9. + 4., 3., 3., 1.5, faint(0.8)));
                        }
                    }
                    Some(Paint::Noise) => {
                        // Scattered, the same every time.
                        (0..150u32).for_each(|i| dot((i * 37 % 101) as f32 / 101. * w, (i * 53 % 97) as f32 / 97. * h, 1.5, 1.5, 0., faint(0.35 + (i % 4) as f32 * 0.15)));
                    }
                    Some(Paint::Linear | Paint::Picture) | None => {}
                }
            },
        )
        .absolute()
        .inset_0();
        let preview = div()
            .relative()
            .w_full()
            .h(px(34.))
            .rounded(px(5.))
            .overflow_hidden()
            .bg(ground)
            .when(paint == Some(Paint::Linear), |d| d.bg(linear_gradient(120., linear_color_stop(gpui_kit::Rgba { a: 0.7, ..ink }, 0.), linear_color_stop(ground, 1.))))
            .when(paint.is_none(), |d| d.bg(p.ui.base).border_1().border_color(p.line_strong))
            .child(drawing)
            .when(paint == Some(Paint::Picture), |d| d.flex().items_center().justify_center().child(svg().path("icons/image.svg").size(px(18.)).text_color(ink)));
        a11y_option(div().id(id), p.signal, label, on, true)
            .p(px(4.))
            .rounded(px(9.))
            .border_1()
            .border_color(if on { p.signal } else { p.line })
            .bg(if on { p.signal_soft } else { p.bg_1 })
            .flex()
            .flex_col()
            .items_center()
            .gap(px(3.))
            .cursor_pointer()
            .when(!on, |d| d.hover(|s| s.border_color(p.line_strong)))
            .child(preview)
            .child(div().w_full().text_center().text_size(px(10.5)).line_height(px(13.)).text_color(if on { p.ink_1 } else { p.ink_2 }).child(label))
    }

    #[allow(clippy::too_many_arguments)]
    fn chips<T: Copy + PartialEq + 'static>(&self, id: &'static str, list: Vec<(T, &'static str)>, now: T, p: &OledPalette, cx: &Context<Self>, choose: impl Fn(&mut Self, T, &mut Context<Self>) + Clone + 'static) -> AnyElement {
        div()
            .py(px(4.))
            .flex()
            .flex_wrap()
            .gap(px(5.))
            .children(list.into_iter().map(|(v, label)| {
                let choose = choose.clone();
                self.st_chip(SharedString::from(format!("{id}-{label}")), label, v == now, p).on_click(cx.listener(move |this, _, _, cx| choose(this, v, cx)))
            }))
            .into_any_element()
    }

    /// Nine places to stick the picture to.
    fn anchors(&self, b: &Backdrop, place: Place, p: &OledPalette, cx: &Context<Self>) -> AnyElement {
        let names = [["Top left", "Top", "Top right"], ["Left", "Middle", "Right"], ["Bottom left", "Bottom", "Bottom right"]];
        div()
            .w_full()
            .min_h(px(64.))
            .flex()
            .items_center()
            .child(div().flex_1().text_size(px(12.5)).child("Anchor"))
            .child(div().flex().flex_col().gap(px(3.)).children((0..3usize).map(|y| {
                div().flex().gap(px(3.)).children((0..3usize).map(|x| {
                    let (fx, fy) = (x as f32 * 50., y as f32 * 50.);
                    let on = b.focus_x == fx && b.focus_y == fy;
                    a11y_button(div().id(names[y][x]), p.signal, names[y][x], true)
                        .size(px(18.))
                        .rounded(px(4.))
                        .bg(if on { p.signal } else { p.bg_2 })
                        .border_1()
                        .border_color(if on { p.signal } else { p.line_strong })
                        .cursor_pointer()
                        .hover(|s| s.border_color(p.ink_3))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.studio(cx, |s| {
                                s.backdrop("anchor", place, |b| (b.focus_x, b.focus_y) = (fx, fy));
                                s.history.finish();
                            })
                        }))
                }))
            })))
            .into_any_element()
    }

    /// The picture (or the window) in small, with the point or the frame that can be dragged.
    fn spot_pad(&self, s: &Studio, b: &Backdrop, p: &OledPalette, window: &Window, cx: &Context<Self>) -> AnyElement {
        let place = s.place;
        let view = theme::place_bounds(place).map_or(window.viewport_size(), |b| b.size);
        let (vw, vh) = (f32::from(view.width).max(1.), f32::from(view.height).max(1.));
        let thumb = s.thumb.as_ref().filter(|t| b.paint == Paint::Picture && b.picture.as_ref() == Some(&t.name));
        let (iw, ih) = thumb.map_or((vw, vh), |t| (t.size.0 as f32, t.size.1 as f32));
        let w = 284f32.min(190. * iw / ih);
        let h = w * ih / iw;
        let grip = Grip::Spot(place);
        // The part of the picture the window shows.
        let frame = (thumb.is_some() && b.fit == Fit::Cover).then(|| {
            let scale = (vw / iw).max(vh / ih) * b.zoom / 100.;
            let (fw, fh) = ((vw / (iw * scale)).min(1.), (vh / (ih * scale)).min(1.));
            (b.focus_x / 100. * (1. - fw), b.focus_y / 100. * (1. - fh), fw, fh)
        });
        let (x, y) = if b.paint == Paint::Picture { (b.focus_x, b.focus_y) } else { (b.center_x, b.center_y) };
        let (tracks, key) = (s.tracks.clone(), grip.track());
        a11y_button(div().id("spot-pad"), p.signal, "Which part stays in view. Use the arrow keys", true)
            .relative()
            .w(px(w))
            .h(px(h))
            .rounded(px(8.))
            .overflow_hidden()
            .border_1()
            .border_color(p.line_strong)
            .bg(p.bg_2)
            .cursor_move()
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.grab(grip, ev.position, window, cx);
            }))
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                let (dx, dy) = match ev.keystroke.key.as_str() {
                    "left" => (-2., 0.),
                    "right" => (2., 0.),
                    "up" => (0., -2.),
                    "down" => (0., 2.),
                    _ => return,
                };
                cx.stop_propagation();
                this.studio(cx, |s| s.backdrop("spot", place, |b| {
                    let (x, y) = if b.paint == Paint::Picture { (&mut b.focus_x, &mut b.focus_y) } else { (&mut b.center_x, &mut b.center_y) };
                    (*x, *y) = (*x + dx, *y + dy);
                }));
            }))
            .when_some(theme::shown(place).filter(|_| b.paint == Paint::Radial), |d, i| d.child(img(i).absolute().inset_0().size_full().object_fit(ObjectFit::Fill)))
            .when_some(thumb, |d, t| d.child(img(t.image.clone()).absolute().inset_0().size_full().object_fit(ObjectFit::Fill)))
            .child(gpui_kit::canvas(move |b, _, _| drop(tracks.borrow_mut().insert(key, b)), |_, (), _, _| ()).absolute().inset_0())
            .when_some(frame, |d, (x, y, w, h)| {
                let shade = gpui_kit::rgba(0x00000088);
                d.child(div().absolute().left_0().right_0().top_0().h(relative(y)).bg(shade))
                    .child(div().absolute().left_0().right_0().bottom_0().h(relative((1. - y - h).max(0.))).bg(shade))
                    .child(div().absolute().left_0().top(relative(y)).w(relative(x)).h(relative(h)).bg(shade))
                    .child(div().absolute().right_0().top(relative(y)).w(relative((1. - x - w).max(0.))).h(relative(h)).bg(shade))
                    .child(div().absolute().left(relative(x)).top(relative(y)).w(relative(w)).h(relative(h)).border_2().border_color(rgb(0xffffff)))
            })
            .when(frame.is_none(), |d| {
                d.child(div().absolute().left(relative(x / 100.)).top(relative(y / 100.)).ml(px(-7.)).mt(px(-7.)).size(px(14.)).rounded_full().border_2().border_color(rgb(0xffffff)).bg(p.signal))
            })
            .into_any_element()
    }

    fn gradient_editor(&self, s: &Studio, b: &Backdrop, p: &OledPalette, cx: &Context<Self>) -> Rows {
        let place = s.place;
        let chosen = s.stop.min(b.stops.len() - 1);
        let ordered = b.ordered();
        let grip = Grip::Stop(place, chosen);
        let (tracks, key) = (s.tracks.clone(), grip.track());
        let mut parts: Vec<(f32, f32, Color, Color)> = ordered.windows(2).map(|w| (w[0].at, w[1].at, w[0].color, w[1].color)).collect();
        let (first, last) = (ordered[0], ordered[ordered.len() - 1]);
        parts.insert(0, (0., first.at, first.color, first.color));
        parts.push((last.at, 1., last.color, last.color));
        let full = b.stops.len() >= MAX_STOPS;
        let bar = div()
            .relative()
            .w_full()
            .h(px(46.))
            .child(
                div()
                    .id("gradient-bar")
                    .absolute()
                    .left(px(8.))
                    .right(px(8.))
                    .top_0()
                    .h(px(24.))
                    .rounded(px(6.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(p.line_strong)
                    .cursor_copy()
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        let Some(b) = this.studio.as_ref().and_then(|s| s.tracks.borrow().get(&Grip::Stop(place, 0).track()).copied()) else { return };
                        let at = (f32::from(ev.position.x - b.origin.x) / f32::from(b.size.width)).clamp(0., 1.);
                        this.add_stop(place, at, cx);
                    }))
                    .children(parts.into_iter().filter(|(a, z, ..)| z > a).map(|(a, z, from, to)| {
                        div().absolute().top_0().bottom_0().left(relative(a)).w(relative(z - a + 0.004)).bg(linear_gradient(90., linear_color_stop(from.rgba(), 0.), linear_color_stop(to.rgba(), 1.)))
                    })),
            )
            .child(
                div()
                    .absolute()
                    .left(px(8.))
                    .right(px(8.))
                    .top(px(26.))
                    .h(px(20.))
                    .child(gpui_kit::canvas(move |b, _, _| drop(tracks.borrow_mut().insert(key, b)), |_, (), _, _| ()).absolute().inset_0())
                    .children(b.stops.iter().enumerate().map(|(i, stop)| {
                        let on = i == chosen;
                        a11y_button(div().id(("stop", i)), p.signal, format!("Color {} at {:.0}%. Use the arrow keys to move it", i + 1, stop.at * 100.), true)
                            .absolute()
                            .left(relative(stop.at))
                            .top_0()
                            .ml(px(-8.))
                            .size(px(16.))
                            .rounded(px(5.))
                            .bg(stop.color.rgba())
                            .border_2()
                            .border_color(if on { p.ink_1 } else { p.ink_3 })
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.studio(cx, |s| {
                                    if s.stop != i {
                                        s.picker = None;
                                    }
                                    s.stop = i;
                                });
                                this.grab(Grip::Stop(place, i), ev.position, window, cx);
                            }))
                            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                                let by = match ev.keystroke.key.as_str() {
                                    "left" => -0.01,
                                    "right" => 0.01,
                                    "delete" | "backspace" => {
                                        cx.stop_propagation();
                                        this.remove_stop(place, i, cx);
                                        return;
                                    }
                                    _ => return,
                                };
                                cx.stop_propagation();
                                this.studio(cx, |s| {
                                    s.stop = i;
                                    s.backdrop("stop", place, |b| {
                                        if let Some(stop) = b.stops.get_mut(i) {
                                            stop.at += by;
                                        }
                                    })
                                });
                            }))
                    })),
            );
        let target = Target::Stop(place, chosen);
        let stop = b.stops[chosen];
        vec![
            self.st_hint(if full { "Eight colors are the most a gradient can have.".to_string() } else { "Click the bar to add a color. Drag the squares to move them.".to_string() }, p).pt(px(6.)).into_any_element(),
            bar.into_any_element(),
            div()
                .w_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .w_full()
                        .h(px(36.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(div().flex_1().text_size(px(12.5)).child(format!("Color {} at {:.0}%", chosen + 1, stop.at * 100.)))
                        .child(self.st_icon("remove-stop", "icons/trash.svg", "Remove this color", false, b.stops.len() > MIN_STOPS, p).on_click(cx.listener(move |this, _, _, cx| this.remove_stop(place, chosen, cx))))
                        .child(self.st_color(s, target, stop.color, "Color of the gradient".into(), p, cx)),
                )
                .children(self.st_picker(s, target, p, cx))
                .into_any_element(),
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .children(signature::gradients().into_iter().map(|(name, ready)| {
                    let ends = (ready.stops[0].color.rgba(), ready.stops[ready.stops.len() - 1].color.rgba());
                    a11y_button(div().id(name), p.signal, format!("Gradient {name}"), true)
                        .size(px(40.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(p.line_strong)
                        .bg(linear_gradient(ready.angle, linear_color_stop(ends.0, 0.), linear_color_stop(ends.1, 1.)))
                        .cursor_pointer()
                        .hover(|s| s.border_color(p.ink_2))
                        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(name).build(window, cx))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let ready = ready.clone();
                            this.studio(cx, |s| {
                                s.backdrop("ready gradient", place, |b| {
                                    b.stops = ready.stops;
                                    b.angle = ready.angle;
                                });
                                s.history.finish();
                                (s.stop, s.picker) = (0, None);
                            })
                        }))
                }))
                .into_any_element(),
        ]
    }

    fn add_stop(&mut self, place: Place, at: f32, cx: &mut Context<Self>) {
        self.studio(cx, |s| {
            let Some(b) = s.draft.backgrounds.get(&place) else { return };
            if b.stops.len() >= MAX_STOPS {
                return;
            }
            // The new one has the color that is there already.
            let o = b.ordered();
            let after = o.iter().position(|s| s.at >= at).unwrap_or(o.len() - 1);
            let (l, r) = (o[after.saturating_sub(1)], o[after]);
            let t = if r.at > l.at { ((at - l.at) / (r.at - l.at)).clamp(0., 1.) } else { 0. };
            let color = Color::of(crate::ui::palette::mix(l.color.rgba(), r.color.rgba(), t));
            let n = b.stops.len();
            s.backdrop("add stop", place, |b| b.stops.push(Stop { at, color }));
            s.history.finish();
            (s.stop, s.picker) = (n, None);
        });
    }

    fn remove_stop(&mut self, place: Place, i: usize, cx: &mut Context<Self>) {
        self.studio(cx, |s| {
            if s.draft.backgrounds.get(&place).is_none_or(|b| b.stops.len() <= MIN_STOPS || i >= b.stops.len()) {
                return;
            }
            s.backdrop("remove stop", place, |b| drop(b.stops.remove(i)));
            s.history.finish();
            (s.stop, s.picker) = (0, None);
        });
    }

    /// `colors`: the palette comes from it as well.
    fn choose_picture(&mut self, place: Place, colors: bool, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Choose a background picture".into()) });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |this, cx| this.take_picture(path, place, colors, cx));
        })
        .detach();
    }

    /// Copies the picture into mu's own folder and shows it.
    pub(in crate::ui::app) fn take_picture(&mut self, path: std::path::PathBuf, place: Place, colors: bool, cx: &mut Context<Self>) {
        self.studio(cx, |s| s.say("Reading the picture…"));
        cx.spawn(async move |this, cx| {
            let done = cx.background_executor().spawn(async move { assets::add(&path) }).await;
            let _ = this.update(cx, |this, cx| {
                match done {
                    Ok(name) => {
                        this.studio(cx, |s| {
                            s.history.finish();
                            s.backdrop("picture", place, |b| {
                                b.paint = Paint::Picture;
                                b.picture = Some(name);
                                (b.focus_x, b.focus_y) = (50., 50.);
                            });
                            s.colors_wanted = colors;
                            s.place = place;
                        });
                        this.find_picture_colors(cx);
                    }
                    Err(e) => this.studio(cx, |s| s.warn(e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Looks at the picture of the open background once: its colors, and a small copy.
    pub(super) fn find_picture_colors(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &mut self.studio else { return };
        let Some(name) = super::super::look::picture_of(&s.draft, s.place) else {
            s.found = None;
            return;
        };
        if s.found.as_ref().is_some_and(|(have, _)| *have == name) || s.finding.as_ref() == Some(&name) {
            return;
        }
        s.finding = Some(name.clone());
        cx.spawn(async move |this, cx| {
            let wanted = name.clone();
            let found = cx
                .background_executor()
                .spawn(async move {
                    let full = assets::load(&wanted)?;
                    let size = full.dimensions();
                    let k = (600. / size.0.max(size.1) as f32).min(1.);
                    let mut small = image::imageops::thumbnail(&full, ((size.0 as f32 * k) as u32).max(1), ((size.1 as f32 * k) as u32).max(1));
                    let colors = resolve::colors_of(&small);
                    small.pixels_mut().for_each(|p| p.0.swap(0, 2));
                    Some((colors, small, size))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(s) = &mut this.studio else { return };
                if s.finding.as_ref() == Some(&name) {
                    s.finding = None;
                }
                let Some((colors, small, size)) = found else { return };
                let image = Arc::new(RenderImage::new(vec![image::Frame::new(small)]));
                if let Some(old) = s.thumb.replace(Thumb { name: name.clone(), image, size }) {
                    this.look.retired.push(old.image);
                }
                s.found = Some((name, colors));
                if std::mem::take(&mut s.colors_wanted) {
                    // Picture and palette are one step.
                    let before = s.draft.clone();
                    s.generate("picture palette", colors);
                    if s.draft != before {
                        s.history.merge_last();
                    }
                    s.history.finish();
                    s.say("The palette comes from your picture. Undo takes both back.");
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---------------------------------------------------------------- materials

    fn part_chips(&self, id: &'static str, list: Vec<Area>, now: Area, s: &Studio, p: &OledPalette, cx: &Context<Self>, choose: fn(&mut Studio, Area)) -> AnyElement {
        div()
            .py(px(4.))
            .flex()
            .flex_wrap()
            .gap(px(5.))
            .children(list.into_iter().map(|a| {
                let set = s.draft.tokens.keys().any(|t| t.0 == a);
                self.st_chip(SharedString::from(format!("{id}-{}", a.key())), if set { format!("{} •", a.label()) } else { a.label().into() }, a == now, p).on_click(cx.listener(move |this, _, _, cx| {
                    this.studio(cx, |s| {
                        choose(s, a);
                        (s.picker, s.font_for, s.choosing) = (None, None, false);
                    })
                }))
            }))
            .into_any_element()
    }

    /// The chosen part, and on request all of them in three groups.
    fn part_list(&self, id: &'static str, list: Vec<Area>, now: Area, s: &Studio, p: &OledPalette, cx: &Context<Self>, choose: fn(&mut Studio, Area)) -> AnyElement {
        let open = s.choosing;
        let button = a11y_button(div().id(SharedString::from(format!("{id}-list"))), p.signal, format!("Part: {}. Choose another part", now.label()), true)
            .h(px(32.))
            .w_full()
            .px(px(10.))
            .rounded(px(7.))
            .border_1()
            .border_color(if open { p.signal } else { p.line_strong })
            .bg(p.bg_1)
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .on_click(cx.listener(|this, _, _, cx| this.studio(cx, |s| s.choosing = !s.choosing)))
            .child(div().flex_1().min_w_0().truncate().text_size(px(12.5)).font_medium().child(now.label()))
            .child(svg().path(if open { "icons/chevron-down.svg" } else { "icons/chevron-right.svg" }).size(px(14.)).text_color(p.ink_2));
        let groups = open.then(|| {
            PARTS.iter().filter_map(|&(title, areas)| {
                let here: Vec<Area> = areas.iter().copied().filter(|a| list.contains(a)).collect();
                (!here.is_empty()).then(|| {
                    div()
                        .flex()
                        .flex_col()
                        .child(div().pt(px(6.)).text_size(px(11.)).text_color(p.ink_3).child(title))
                        .child(self.part_chips(id, here, now, s, p, cx, choose))
                })
            })
        });
        div().w_full().flex().flex_col().child(button).children(groups.into_iter().flatten()).into_any_element()
    }

    fn page_materials(&self, s: &Studio, p: &OledPalette, cx: &Context<Self>) -> Rows {
        let mut rows: Rows = vec![self.st_title("Quality", p).pt_0().into_any_element()];
        rows.push(self.chips("quality", Quality::ALL.map(|q| (q, q.label())).to_vec(), s.quality, p, cx, |this, q, cx| this.studio(cx, |s| s.quality = q)));
        rows.push(
            self.st_hint(
                match s.quality {
                    Quality::Full => "Frost and fine grain as the theme asks for them.",
                    Quality::Balanced => "Frost without grain.",
                    Quality::Efficient => "See-through surfaces, no frost.",
                    Quality::Off => "Every surface is solid. The theme keeps its settings.",
                },
                p,
            )
            .into_any_element(),
        );
        rows.push(self.st_title("Surface", p).into_any_element());
        rows.push(self.part_list("surface", Area::ALL.iter().copied().filter(|a| has(*a, Role::Material)).collect(), s.surface, s, p, cx, |s, a| s.surface = a));
        let style = theme::style_now(s.surface);
        let material = self.value_now(s, Token(s.surface, Role::Material));
        rows.push(
            self.st_hint(
                match material.text() {
                    Some("transparent") => "The background shows through.",
                    Some("tinted") => "The background shows through a layer with a touch of the accent.",
                    Some("frosted") => "The background shows through, blurred. Needs a background on the Background page.",
                    Some("acrylic") => "Blurred, tinted and finely grained. Needs a background on the Background page.",
                    Some("invisible") => "Only what is on the surface is drawn.",
                    _ => "One color, nothing shows through.",
                },
                p,
            )
            .into_any_element(),
        );
        rows.extend(tokens::specs(s.surface).filter(|t| is_surface(t.role)).map(|t| self.st_row(s, &style, Token(s.surface, t.role), p, cx)));
        rows
    }

    // ---------------------------------------------------------------- typography

    fn page_typography(&self, s: &Studio, p: &OledPalette, cx: &Context<Self>) -> Rows {
        let a = s.letters;
        let mut rows: Rows = vec![self.part_chips("letters", Area::ALL.iter().copied().filter(|a| has(*a, Role::Font)).collect(), a, s, p, cx, |s, a| s.letters = a)];
        let style = theme::style_now(a);
        // Drawn as the part itself is: with the theme's colors and letters, not the Studio's.
        let q = &style.palette;
        let mono = matches!(a, Area::Code | Area::Terminal);
        let size = 14. * style.number(Role::TextSize).unwrap_or(100.) / 100.;
        let font = self.value_now(s, Token(a, Role::Font)).text().unwrap_or_default().to_string();
        let (first, rest) = theme::fonts(&font);
        let mut sample = div()
            .w_full()
            .my(px(4.))
            .p(px(12.))
            .rounded(px(9.))
            .overflow_hidden()
            .bg(q.ui.base)
            .border_1()
            .border_color(p.line)
            .text_color(q.ink_1)
            .text_size(px(size))
            .font_family(SharedString::from(first))
            .flex()
            .flex_col()
            .gap(px(4.));
        if !rest.is_empty() {
            sample.text_style().font_fallbacks = Some(gpui_kit::FontFallbacks::from_fonts(rest));
        }
        let weight = self.value_now(s, Token(a, Role::Weight)).text().and_then(|w| w.parse().ok()).unwrap_or(400.);
        let line = self.value_now(s, Token(a, Role::LineHeight)).number().unwrap_or(155.);
        rows.push(
            sample
                .font_weight(gpui_kit::FontWeight(weight))
                .line_height(relative(line / 100.))
                .children(if mono {
                    ["fn main() { let x = 0x1F; }", "0O 1lI |! {} [] () => != ==", "Größe naïve Привет 日本語", "✓ → … 🚀 🎨"]
                } else {
                    ["The refund arrives on the same day.", "Größe, naïve, señor, Привет, Ελλάδα", "你好 日本語 한국어", "0123456789  ✓ → …  😀 🎨 🚀"]
                })
                .into_any_element(),
        );
        rows.extend([Role::Font, Role::TextSize, Role::Weight, Role::LineHeight].into_iter().filter(|r| has(a, *r)).map(|r| self.st_row(s, &style, Token(a, r), p, cx)));
        rows
    }

    // ---------------------------------------------------------------- layout, components

    fn page_layout(&self, s: &Studio, p: &OledPalette, cx: &Context<Self>) -> Rows {
        let mut rows: Rows = Vec::new();
        let mut group = "";
        for &(a, r) in &LAYOUT {
            let title = if a == Area::App { "Whole app" } else { a.label() };
            if title != group {
                group = title;
                let head = self.st_title(title, p);
                rows.push(if rows.is_empty() { head.pt_0() } else { head }.into_any_element());
            }
            let label = match r {
                Role::Style => "Chat style",
                Role::Width => "Reading width",
                Role::Align => "Position of the conversation",
                Role::Gap => "Space between messages",
                r => r.label(),
            };
            rows.push(self.st_named_row(s, &theme::style_now(a), Token(a, r), label.into(), p, cx));
        }
        rows
    }

    fn page_components(&self, s: &Studio, p: &OledPalette, cx: &Context<Self>) -> Rows {
        let a = s.part;
        let mut rows: Rows = vec![
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(self.st_hint("Choose a part, or point at it in the window.", p).flex_1().min_w_0())
                .child(self.st_button("point-at", "Point at it", false, p).on_click(cx.listener(|this, _, window, cx| this.toggle_inspecting(window, cx))))
                .into_any_element(),
            self.part_list("part", Area::ALL.iter().copied().filter(|a| *a != Area::App).collect(), a, s, p, cx, |s, a| s.choose_part(a)),
        ];
        let style = theme::style_now(a);
        rows.extend(tokens::specs(a).map(|t| self.st_row(s, &style, Token(a, t.role), p, cx)));
        rows
    }

    // ---------------------------------------------------------------- motion

    fn page_motion(&self, s: &Studio, p: &OledPalette, window: &Window, cx: &Context<Self>) -> Rows {
        let app = theme::style_now(Area::App);
        let now = self.value_now(s, Token(Area::App, Role::Motion));
        let mut rows: Rows = vec![self.st_row(s, &app, Token(Area::App, Role::Motion), p, cx)];
        if self.reduced_motion {
            rows.push(self.st_hint("Windows is set to show less motion, so mu moves nothing, whatever is chosen here.", p).into_any_element());
        }
        if now.text() == Some("custom") {
            rows.extend([Role::Speed, Role::Travel, Role::Easing].map(|r| self.st_row(s, &app, Token(Area::App, r), p, cx)));
        }
        let long = crate::ui::motion::ms(260);
        let still = self.reduced_motion || self.appearance().animation_feel == crate::config::AnimationFeel::Instant;
        let t = match s.motion_test {
            Some(_) if still => 1.,
            Some(at) => (at.elapsed().as_secs_f32() / long.as_secs_f32().max(0.001)).min(1.),
            None => 1.,
        };
        if t < 1. {
            window.request_animation_frame();
        }
        let e = crate::ui::motion::fluid_overlay_ease(t);
        let way = 26. * crate::ui::motion::travel();
        rows.push(
            div()
                .w_full()
                .mt(px(8.))
                .h(px(104.))
                .rounded(px(9.))
                .bg(p.bg_1)
                .border_1()
                .border_color(p.line)
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .relative()
                        .top(px(way * (1. - e)))
                        .opacity(e)
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(px(9.))
                        .bg(p.bg_3)
                        .border_1()
                        .border_color(p.line_strong)
                        .text_size(px(12.5))
                        .child("Menus and dialogs open like this"),
                )
                .into_any_element(),
        );
        rows.push(
            div()
                .flex()
                .gap(px(8.))
                .child(self.st_button("motion-play", "Play it", false, p).on_click(cx.listener(|this, _, _, cx| this.studio(cx, |s| s.motion_test = Some(Instant::now())))))
                .child(self.st_button("sample-play", "Write a sample answer", false, p).on_click(cx.listener(|this, _, _, cx| this.play_sample(cx))))
                .into_any_element(),
        );
        rows.push(self.st_hint("Typing, sending and approving never wait for a movement. Nothing moves while mu is minimized.", p).into_any_element());
        rows
    }

    // ---------------------------------------------------------------- advanced

    fn page_advanced(&self, s: &Studio, p: &OledPalette, cx: &Context<Self>) -> Rows {
        let mut rows: Rows = vec![self.st_field(&s.find, false, p).into_any_element()];
        let typed = s.find.read(cx).value().trim().to_lowercase();
        if !typed.is_empty() {
            let hits: Vec<Token> = tokens::all().map(|t| t.0).filter(|t| {
                let text = format!("{} {} {t}", t.0.label(), t.1.label()).to_lowercase();
                typed.split_whitespace().all(|w| text.contains(w))
            }).collect();
            let more = hits.len().saturating_sub(24);
            if hits.is_empty() {
                rows.push(self.st_hint("Nothing with this name.", p).into_any_element());
            }
            let mut style: Option<(Area, AreaStyle)> = None;
            for t in hits.into_iter().take(24) {
                if style.as_ref().is_none_or(|(a, _)| *a != t.0) {
                    style = Some((t.0, theme::style_now(t.0)));
                }
                let label = format!("{}: {}", t.0.label(), t.1.label().to_lowercase());
                rows.push(self.st_named_row(s, &style.as_ref().unwrap().1, t, label.into(), p, cx));
            }
            if more > 0 {
                rows.push(self.st_hint(format!("{more} more. Type another word to find them."), p).into_any_element());
            }
            return rows;
        }
        rows.push(self.st_title("The theme as text", p).into_any_element());
        rows.push(self.st_hint("Every value with its name. A change shows at once; while something is wrong, the last good state stays on.", p).into_any_element());
        rows.push(
            div()
                .w_full()
                .h(px(320.))
                .p(px(4.))
                .rounded(px(8.))
                .bg(p.bg_1)
                .border_1()
                .border_color(if s.raw_error.is_some() { p.diff_del_fg } else { p.line_strong })
                .font_family(SharedString::from(self.appearance().code_font.clone()))
                .text_size(px(12.))
                .child(Textarea::new(&s.raw).appearance(false).h_full().text_color(p.ink_1))
                .into_any_element(),
        );
        if let Some(e) = &s.raw_error {
            rows.push(div().text_size(px(12.)).line_height(px(17.)).text_color(p.diff_del_fg).child(SharedString::from(e.clone())).into_any_element());
        }
        rows.push(self.st_title("Going back", p).into_any_element());
        rows.push(self.st_hint("Turning themes off shows mu as it was before them. Your theme stays saved.", p).into_any_element());
        rows.push(
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .child(self.st_button("themes-off", "Turn themes off", false, p).on_click(cx.listener(|this, _, window, cx| {
                    this.look.settings.enabled = false;
                    this.save_theme_settings();
                    this.drop_studio(window, cx);
                    this.status_notice = Some("Themes are off. Open the Theme Studio to use them again.".into());
                })))
                .child(self.st_button("reset-all", "Reset everything", false, p).on_click(cx.listener(|this, _, _, cx| this.studio(cx, |s| s.ask = Some(Ask::ResetAll)))))
                .into_any_element(),
        );
        rows.push(self.st_hint("If a theme ever keeps mu from starting, the next start shows the standard look by itself. You can also start it with --safe-theme.", p).into_any_element());
        rows
    }

    pub(super) fn fill_raw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.studio else { return };
        if s.page != Page::Advanced {
            return;
        }
        s.raw_error = None;
        let (raw, filling, text) = (s.raw.clone(), s.filling.clone(), s.draft.to_json());
        filling.set(true);
        raw.update(cx, |i, cx| i.set_value(text, window, cx));
        filling.set(false);
    }

    pub(super) fn type_raw(&mut self, typed: &str, cx: &mut Context<Self>) {
        self.studio(cx, |s| {
            if s.filling.get() {
                return;
            }
            match ThemeDocument::read(typed) {
                Ok((doc, left_out)) => {
                    s.raw_error = (!left_out.is_empty()).then(|| format!("Not known here, or not a value it can take: {}", left_out.join(", ")));
                    s.change("raw", |d| *d = doc);
                }
                Err(e) => s.raw_error = Some(e),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_value_can_be_reached() {
        for (t, _) in tokens::all() {
            assert!(t.0 != Area::App || matches!(t.1, Role::Font | Role::TextSize | Role::Density | Role::Radius | Role::Motion | Role::Speed | Role::Travel | Role::Easing) || t.kind() == Some(crate::ui::theme::tokens::Kind::Color), "{t}");
        }
        assert!(LAYOUT.iter().all(|&(a, r)| has(a, r)));
        assert!(Area::ALL.iter().all(|a| *a == Area::App || PARTS.iter().flat_map(|(_, l)| *l).filter(|b| *b == a).count() == 1), "every part is listed once");
    }
}
