//! The Studio's controls. Every value of a theme is one row: its name, where the value comes from,
//! a control that fits its kind, and a way back to what it takes over.

use std::rc::Rc;

use gpui_kit::{
    AnyElement, Context, ElementId, InteractiveElement as _, IntoElement as _, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, Rgba, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, Window, canvas, component::{Sizable as _, StyledExt as _, input::Input}, div, linear_color_stop, linear_gradient,
    prelude::FluentBuilder as _, px, relative, rgb, rgba, svg,
};

use super::{Grip, MuApp, Notation, Picker, QUICK, Studio, Target};
use crate::ui::a11y::{a11y_button, a11y_option, a11y_switch};
use crate::ui::app::background_color::Hsv;
use crate::ui::palette::{OledPalette, wcag_contrast};
use crate::ui::theme::document::{Backdrop, Place};
use crate::ui::theme::resolve::AreaStyle;
use crate::ui::theme::tokens::{Area, Color, Kind, Role, Token, Value};
use crate::ui::theme::{self};

type Div = gpui_kit::Div;

pub(super) fn stepped(v: f32, min: f32, max: f32, step: f32) -> f32 {
    ((v / step).round() * step).clamp(min, max)
}

pub(super) struct Knob {
    pub(super) label: &'static str,
    pub(super) min: f32,
    pub(super) max: f32,
    pub(super) step: f32,
    pub(super) unit: &'static str,
    pub(super) of: fn(&mut Backdrop) -> &mut f32,
}

const fn k(label: &'static str, min: f32, max: f32, step: f32, unit: &'static str, of: fn(&mut Backdrop) -> &mut f32) -> Knob {
    Knob { label, min, max, step, unit, of }
}

/// The sliders of a background. Pages pick them by name.
pub(super) const KNOBS: [Knob; 15] = [
    k("Direction", 0., 360., 5., "°", |b| &mut b.angle),
    k("Size", 5., 200., 1., "%", |b| &mut b.reach),
    k("Distance", 6., 200., 1., "px", |b| &mut b.size),
    k("Thickness", 0.5, 20., 0.5, "px", |b| &mut b.thickness),
    k("Zoom", 100., 300., 1., "%", |b| &mut b.zoom),
    k("Opacity", 0., 100., 1., "%", |b| &mut b.opacity),
    k("Blur", 0., 64., 1., "px", |b| &mut b.blur),
    k("Brightness", -100., 100., 1., "", |b| &mut b.brightness),
    k("Contrast", -100., 100., 1., "", |b| &mut b.contrast),
    k("Saturation", -100., 100., 1., "", |b| &mut b.saturation),
    k("Tint strength", 0., 100., 1., "%", |b| &mut b.tint_strength),
    k("Dark edges", 0., 100., 1., "%", |b| &mut b.vignette),
    k("Grain", 0., 100., 1., "%", |b| &mut b.grain),
    k("Calm layer", 0., 100., 1., "%", |b| &mut b.scrim),
    k("Density", 6., 200., 1., "px", |b| &mut b.size),
];

fn solid(c: Rgba) -> Rgba {
    Rgba { a: 1., ..c }
}

/// The color a token has on screen while it is not set.
pub(super) fn shown_color(s: &AreaStyle, t: Token) -> Rgba {
    if let Some(c) = s.values.get(&t.1).and_then(Value::color) {
        return c.rgba();
    }
    let p = &s.palette;
    let raised = matches!(
        t.0,
        Area::UserMessage | Area::Tools | Area::Workers | Area::Code | Area::Composer | Area::Menus | Area::Questions | Area::Checklists | Area::Map | Area::Notices | Area::Thinking
    );
    match t.1 {
        Role::Background if t.0 == Area::Buttons => p.signal,
        Role::Background if matches!(t.0, Area::Sidebar | Area::Inspector) && p.panel_bg.a > 0. => p.panel_bg,
        Role::Background | Role::Background2 if raised => solid(p.bg_1),
        Role::Background | Role::Background2 => p.ui.base,
        Role::Raised | Role::Header | Role::Fill2 => solid(p.bg_2),
        Role::TextSecondary => p.ink_2,
        Role::TextMuted | Role::LineNumbers | Role::Disabled => p.ink_3,
        Role::Accent | Role::Reviewer | Role::Edge => p.signal,
        Role::AccentText => p.signal_fg,
        Role::Focus => p.ui.focus,
        Role::Border => p.line,
        Role::BorderStrong | Role::Thumb => p.line_strong,
        Role::Hover | Role::Pressed => solid(p.hover),
        Role::Selected => solid(p.bg_2),
        Role::Success => p.diff_add_fg,
        Role::Warning => p.warn_fg,
        Role::Error => p.diff_del_fg,
        Role::Lead => p.role_lead,
        Role::Worker => p.role_worker,
        Role::Keyword => p.syn_keyword,
        Role::Type => p.syn_type,
        Role::Str => p.syn_string,
        Role::Number => p.syn_number,
        Role::Comment => p.syn_comment,
        Role::Macro => p.syn_macro,
        Role::Track => Rgba { a: 0., ..p.bg_1 },
        _ => p.ink_1,
    }
}

impl MuApp {
    /// What a value that is no color is while nobody set it.
    pub(super) fn plain_value(&self, t: Token) -> Value {
        use crate::config::{AnimationFeel, UiDensity};
        let look = self.appearance();
        let word = |w: &str| Value::Text(w.into());
        match (t.0, t.1) {
            (_, Role::Material) => word("solid"),
            (Area::Code | Area::Terminal, Role::Font) => Value::Text(look.code_font.clone()),
            (_, Role::Font) => word(crate::config::UI_FONT),
            (Area::Headings, Role::Weight) => word("600"),
            (_, Role::Weight) => word("400"),
            (_, Role::LineHeight) => Value::Number(155.),
            (_, Role::Opacity | Role::TextSize | Role::RowHeight | Role::Speed | Role::Travel) => Value::Number(100.),
            (_, Role::Angle) => Value::Number(if t.0 == Area::Buttons { 135. } else { 180. }),
            (Area::App, Role::Radius) => Value::Number(look.corner_style.radius_px()),
            (a, Role::Radius) => Value::Number((a.base_radius() * look.corner_style.radius_px() / 7.).round()),
            (a, Role::BorderWidth) => Value::Number(if matches!(a, Area::AgentMessage | Area::Thinking | Area::TopBar | Area::Buttons) { 0. } else { 1. }),
            (Area::Chat, Role::Width) => Value::Number(crate::ui::layout::MAIN_COLUMN_MAX_WIDTH_PX),
            (Area::Scrollbars, Role::Width) => Value::Number(8.),
            (Area::Chat, Role::Gap) => Value::Number(24.),
            (Area::UserMessage | Area::Composer, Role::PadX) => Value::Number(12.),
            (Area::UserMessage | Area::Composer, Role::PadY) => Value::Number(8.),
            (Area::Buttons, Role::PadX) => Value::Number(9.),
            (Area::Buttons, Role::PadY) => Value::Number(4.),
            (_, Role::Gap) => Value::Number(6.),
            (_, Role::PadX | Role::PadY | Role::Indent | Role::Shadow) => Value::Number(0.),
            (_, Role::Style) => word("classic"),
            (_, Role::Align) => word("center"),
            (_, Role::Marker) => word("bar"),
            (_, Role::Mark) => word("circle"),
            (_, Role::Density) => word(match look.density {
                UiDensity::Ultra => "ultra",
                UiDensity::Compact => "compact",
                UiDensity::Default => "default",
                UiDensity::Relaxed => "comfortable",
                UiDensity::Spacious => "spacious",
            }),
            (_, Role::Motion) => word(match look.animation_feel {
                AnimationFeel::Instant => "instant",
                _ => "fluid",
            }),
            (_, Role::Easing) => word("soft"),
            (_, Role::Dividers) => Value::Flag(t.0 == Area::TopBar),
            (_, Role::Avatars) => Value::Flag(true),
            (_, Role::ShowNumbers) => Value::Flag(false),
            _ => Value::Flag(false),
        }
    }

    /// The value a row shows: its own, the one it takes over, or mu's.
    pub(super) fn value_now(&self, s: &Studio, t: Token) -> Value {
        let own = std::iter::successors(Some(t), |t| t.parent()).find_map(|t| s.draft.tokens.get(&t));
        own.cloned().unwrap_or_else(|| self.plain_value(t))
    }

    /// Where a value comes from, in words.
    fn source(s: &Studio, t: Token) -> String {
        if s.token_set(t) {
            return "Set here".into();
        }
        let up = std::iter::successors(t.parent(), |t| t.parent()).find(|t| s.draft.tokens.contains_key(t));
        if let Some(up) = up {
            return format!("From {}", if up.0 == Area::App { "the whole app" } else { up.0.label() });
        }
        let made = s.draft.generated.is_some()
            && matches!(t.1, Role::Background | Role::Raised | Role::Text | Role::TextSecondary | Role::TextMuted | Role::Accent | Role::Border | Role::Worker | Role::Reviewer | Role::Keyword)
            && Token(Area::App, t.1).kind().is_some_and(|_| t.0 == Area::App || t.parent().is_some());
        if made { "From Quick Style".into() } else { "Standard".into() }
    }

    pub(super) fn st_icon(&self, id: impl Into<ElementId>, icon: &'static str, label: &'static str, on: bool, enabled: bool, p: &OledPalette) -> Stateful<Div> {
        a11y_button(div().id(id), p.signal, label, enabled)
            .size(px(28.))
            .flex_shrink_0()
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .when(on, |d| d.bg(p.signal_soft))
            .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(p.hover)))
            .when(!enabled, |d| d.opacity(0.35))
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(label).build(window, cx))
            .child(svg().path(icon).size(px(15.)).text_color(if on { p.signal_soft_fg } else { p.ink_2 }))
    }

    pub(super) fn st_button(&self, id: impl Into<ElementId>, label: impl Into<SharedString>, main: bool, p: &OledPalette) -> Stateful<Div> {
        let label = label.into();
        a11y_button(div().id(id), p.signal, label.clone(), true)
            .h(px(30.))
            .flex_shrink_0()
            .px(px(12.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .cursor_pointer()
            .text_size(px(12.5))
            .font_medium()
            .when(main, |d| d.bg(p.ink_1).text_color(p.ui.base).hover(|s| s.opacity(0.9)))
            .when(!main, |d| d.bg(p.bg_2).border_1().border_color(p.line_strong).text_color(p.ink_1).hover(|s| s.bg(p.hover)))
            .active(|s| s.opacity(0.8))
            .child(label)
    }

    /// One of several.
    pub(super) fn st_chip(&self, id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool, p: &OledPalette) -> Stateful<Div> {
        let label = label.into();
        a11y_option(div().id(id), p.signal, label.clone(), on, true)
            .h(px(28.))
            .px(px(10.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_size(px(12.))
            .border_1()
            .map(|d| if on { d.bg(p.signal_soft).border_color(p.signal).text_color(p.ink_1).font_medium() } else { d.bg(p.bg_1).border_color(p.line).text_color(p.ink_2).hover(|s| s.bg(p.hover)) })
            .child(label)
    }

    pub(super) fn st_switch(&self, id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool, p: &OledPalette) -> Stateful<Div> {
        a11y_switch(div().id(id), p.signal, label, on, true)
            .w(px(34.))
            .h(px(20.))
            .flex_shrink_0()
            .rounded_full()
            .p(px(3.))
            .flex()
            .when(on, |d| d.justify_end().bg(p.signal))
            .when(!on, |d| d.bg(p.bg_3).border_1().border_color(p.line_strong).p(px(2.)))
            .cursor_pointer()
            .child(div().size(px(14.)).rounded_full().bg(if on { p.signal_fg } else { p.ink_2 }))
    }

    pub(super) fn st_field(&self, input: &gpui_kit::Entity<gpui_kit::component::input::InputState>, bad: bool, p: &OledPalette) -> Div {
        div()
            .w_full()
            .min_w_0()
            .rounded(px(7.))
            .bg(p.ui.base)
            .border_1()
            .border_color(if bad { p.diff_del_fg } else { p.line_strong })
            .text_color(p.ink_1)
            .child(Input::new(input).appearance(false).small().text_color(p.ink_1))
    }

    pub(super) fn st_title(&self, text: impl Into<SharedString>, p: &OledPalette) -> Div {
        div().pt(px(18.)).pb(px(2.)).text_size(px(13.)).font_semibold().text_color(p.ink_1).child(text.into())
    }

    pub(super) fn st_hint(&self, text: impl Into<SharedString>, p: &OledPalette) -> Div {
        div().text_size(px(12.)).line_height(px(17.)).text_color(p.ink_3).child(text.into())
    }

    /// Remembers where a bar or a field is, for dragging on it.
    fn st_track(&self, s: &Studio, grip: Grip) -> AnyElement {
        let (tracks, id) = (s.tracks.clone(), grip.track());
        canvas(move |b, _, _| drop(tracks.borrow_mut().insert(id, b)), |_, (), _, _| ()).absolute().inset_0().into_any_element()
    }

    /// A slider. `at` is 0 to 1.
    fn st_slider(&self, s: &Studio, grip: Grip, label: String, at: f32, nudge: Rc<dyn Fn(&mut Self, f32, &mut Window, &mut Context<Self>)>, p: &OledPalette, cx: &Context<Self>) -> AnyElement {
        a11y_button(div().id(SharedString::from(format!("slider-{grip:?}"))), p.signal, label, true)
            .relative()
            .w_full()
            .h(px(20.))
            .rounded(px(6.))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.grab(grip, ev.position, window, cx);
                }),
            )
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                let far = if ev.keystroke.modifiers.shift { 10. } else { 1. };
                let by = match ev.keystroke.key.as_str() {
                    "left" | "down" => -far,
                    "right" | "up" => far,
                    _ => return,
                };
                cx.stop_propagation();
                nudge(this, by, window, cx);
            }))
            .child(
                // The bar ends where the middle of the handle can go.
                div().absolute().left(px(7.)).right(px(7.)).top_0().bottom_0().child(self.st_track(s, grip)).child(
                    div().absolute().left_0().right_0().top(px(8.)).h(px(4.)).rounded_full().bg(p.bg_3).child(div().h_full().w(relative(at)).rounded_full().bg(p.signal)),
                )
                .child(
                    div()
                        .absolute()
                        .left(relative(at))
                        .top(px(3.))
                        .ml(px(-7.))
                        .size(px(14.))
                        .rounded_full()
                        .bg(p.ink_1)
                        .border_2()
                        .border_color(p.bg_1),
                ),
            )
            .into_any_element()
    }

    /// Name and value of a slider, and the slider.
    fn st_number(&self, name: AnyElement, value: String, extra: Option<AnyElement>, slider: AnyElement, p: &OledPalette) -> Div {
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .min_h(px(28.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(div().flex_1().min_w_0().child(name))
                    .children(extra)
                    .child(div().min_w(px(44.)).flex().justify_end().text_size(px(12.)).text_color(p.ink_2).child(value)),
            )
            .child(slider)
    }

    pub(super) fn st_knob(&self, s: &Studio, place: Place, label: &str, p: &OledPalette, cx: &Context<Self>) -> AnyElement {
        let Some(i) = KNOBS.iter().position(|k| k.label == label) else { return div().into_any_element() };
        let knob = &KNOBS[i];
        let mut b = s.draft.backgrounds.get(&place).cloned().unwrap_or_default();
        let v = *(knob.of)(&mut b);
        let standard = *(knob.of)(&mut Backdrop::default());
        let nudge = Rc::new(move |this: &mut Self, by: f32, _: &mut Window, cx: &mut Context<Self>| {
            this.studio(cx, |s| {
                let k = &KNOBS[i];
                s.backdrop(k.label, place, |b| *(k.of)(b) = stepped(*(k.of)(b) + by * k.step, k.min, k.max, k.step));
            })
        });
        let slider = self.st_slider(s, Grip::Knob(place, i), format!("{label}, {v}{}. Use the arrow keys", knob.unit), (v - knob.min) / (knob.max - knob.min), nudge, p, cx);
        let back = (v != standard).then(|| {
            self.st_icon(SharedString::from(format!("knob-back-{i}")), "icons/rotate-ccw.svg", "Reset", false, true, p)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.studio(cx, |s| {
                        let k = &KNOBS[i];
                        s.backdrop(k.label, place, |b| *(k.of)(b) = standard);
                        s.history.finish();
                    })
                }))
                .into_any_element()
        });
        let name = div().text_size(px(12.5)).text_color(p.ink_1).child(SharedString::from(label.to_string())).into_any_element();
        self.st_number(name, Value::Number(v).show(Kind::Number { min: 0., max: 0., step: 0., unit: knob.unit }), back, slider, p).into_any_element()
    }

    /// The square that opens the picker for a color, and the picker while it is open.
    pub(super) fn st_color(&self, s: &Studio, target: Target, c: Color, label: String, p: &OledPalette, cx: &Context<Self>) -> AnyElement {
        let open = s.picker.as_ref().is_some_and(|k| k.target == target);
        a11y_button(div().id(SharedString::from(format!("color-{target:?}"))), p.signal, format!("{label}: {c}. Change the color"), true)
            .h(px(26.))
            .flex_shrink_0()
            .pl(px(4.))
            .pr(px(8.))
            .rounded(px(7.))
            .border_1()
            .border_color(if open { p.signal } else { p.line })
            .bg(p.bg_1)
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open_picker(target, window, cx);
            }))
            .child(swatch(c, 18., 4., p))
            .child(div().text_size(px(11.5)).text_color(p.ink_2).child(c.to_string()))
            .into_any_element()
    }

    /// One value of a theme.
    pub(super) fn st_row(&self, s: &Studio, style: &AreaStyle, t: Token, p: &OledPalette, cx: &Context<Self>) -> AnyElement {
        self.st_named_row(s, style, t, t.1.label().into(), p, cx)
    }

    pub(super) fn st_named_row(&self, s: &Studio, style: &AreaStyle, t: Token, label: SharedString, p: &OledPalette, cx: &Context<Self>) -> AnyElement {
        let Some(kind) = t.kind() else { return div().into_any_element() };
        let own = s.token_set(t);
        let locked = s.draft.locked.contains(&t);
        let moved = style.moved.contains(&t.1) && s.readable;
        let source = if moved { format!("{}, shifted to stay readable", Self::source(s, t)) } else { Self::source(s, t) };
        let name = div()
            .flex()
            .flex_wrap()
            .items_baseline()
            .gap_x(px(7.))
            .child(div().text_size(px(12.5)).text_color(p.ink_1).child(label.clone()))
            .child(div().min_w_0().text_size(px(11.)).text_color(if own { p.signal_soft_fg } else { p.ink_3 }).child(source))
            .into_any_element();
        let back = own.then(|| {
            self.st_icon(SharedString::from(format!("back-{t}")), "icons/rotate-ccw.svg", "Reset to inherited", false, true, p)
                .on_click(cx.listener(move |this, _, _, cx| this.studio(cx, |s| s.unset(t))))
                .into_any_element()
        });
        let line = |name: AnyElement, right: Vec<AnyElement>| div().w_full().min_h(px(34.)).flex().items_center().gap(px(4.)).child(div().flex_1().min_w_0().child(name)).children(right);
        match kind {
            Kind::Color => {
                let c = s.draft.tokens.get(&t).and_then(Value::color).unwrap_or_else(|| Color::of(shown_color(style, t)));
                let lock = own.then(|| {
                    let (icon, say) = if locked { ("icons/lock.svg", "Locked: Quick Style leaves it alone") } else { ("icons/lock-open.svg", "Lock this color") };
                    self.st_icon(SharedString::from(format!("lock-{t}")), icon, say, locked, true, p)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.studio(cx, |s| {
                                s.change(&format!("lock {t}"), |d| {
                                    if !d.locked.remove(&t) {
                                        d.locked.insert(t);
                                    }
                                })
                            })
                        }))
                        .into_any_element()
                });
                let target = Target::Token(t);
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(line(name, lock.into_iter().chain(back).chain([self.st_color(s, target, c, label.to_string(), p, cx)]).collect()))
                    .children(self.st_picker(s, target, p, cx))
                    .into_any_element()
            }
            Kind::Number { min, max, step, .. } => {
                let v = self.value_now(s, t).number().unwrap_or(min);
                let nudge = Rc::new(move |this: &mut Self, by: f32, _: &mut Window, cx: &mut Context<Self>| {
                    this.studio(cx, |s| s.set(t, Value::Number(stepped(v + by * step, min, max, step))));
                });
                let at = ((v - min) / (max - min)).clamp(0., 1.);
                let shown = Value::Number(v).show(kind);
                let slider = self.st_slider(s, Grip::Number(t), format!("{label}, {shown}. Use the arrow keys"), at, nudge, p, cx);
                self.st_number(name, shown, back, slider, p).pb(px(4.)).into_any_element()
            }
            Kind::Choice(list) => {
                let now = self.value_now(s, t);
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .pb(px(6.))
                    .child(line(name, back.into_iter().collect()))
                    .child(div().flex().flex_wrap().gap(px(5.)).children(list.iter().map(|&(key, label)| {
                        self.st_chip(SharedString::from(format!("{t}-{key}")), label, now.text() == Some(key), p).on_click(cx.listener(move |this, _, _, cx| {
                            this.studio(cx, |s| {
                                s.set(t, Value::Text(key.into()));
                                s.history.finish();
                            })
                        }))
                    })))
                    .into_any_element()
            }
            Kind::Flag => {
                let on = self.value_now(s, t).flag().unwrap_or(false);
                let switch = self
                    .st_switch(SharedString::from(format!("{t}")), label.clone(), on, p)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.studio(cx, |s| {
                            s.set(t, Value::Flag(!on));
                            s.history.finish();
                        })
                    }))
                    .into_any_element();
                line(name, back.into_iter().chain([switch]).collect()).into_any_element()
            }
            Kind::Font => {
                let now = self.value_now(s, t).text().unwrap_or_default().to_string();
                let open = s.font_for == Some(t);
                let first = theme::fonts(&now).0;
                let missing = !s.fonts.is_empty() && !s.fonts.iter().any(|f| f.eq_ignore_ascii_case(&first)) && now != crate::config::UI_FONT;
                let button = a11y_button(div().id(SharedString::from(format!("font-{t}"))), p.signal, format!("{label}: {now}. Change the font"), true)
                    .h(px(26.))
                    .max_w(px(170.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(if open { p.signal } else { p.line })
                    .bg(p.bg_1)
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let now = now.clone();
                        this.open_fonts(t, now, window, cx);
                    }))
                    .child(div().truncate().text_size(px(12.)).text_color(p.ink_1).child(SharedString::from(first.clone())))
                    .into_any_element();
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(line(name, back.into_iter().chain([button]).collect()))
                    .when(missing, |d| d.child(self.st_hint(format!("{first} is not on this computer, so the next font in the list or the standard one is shown. People who have it will see it."), p).pb(px(6.))))
                    .when(open, |d| d.child(self.st_fonts(s, t, p, cx)))
                    .into_any_element()
            }
        }
    }

    fn st_fonts(&self, s: &Studio, t: Token, p: &OledPalette, cx: &Context<Self>) -> AnyElement {
        let typed = s.font_text.read(cx).value().trim().to_lowercase();
        let hits: Vec<String> = s.fonts.iter().filter(|f| typed.is_empty() || f.to_lowercase().contains(typed.as_str())).take(60).cloned().collect();
        let none = hits.is_empty();
        div()
            .w_full()
            .pb(px(8.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(self.st_field(&s.font_text, false, p))
            .child(
                div()
                    .id("font-list")
                    .w_full()
                    .max_h(px(236.))
                    .overflow_y_scroll()
                    .rounded(px(7.))
                    .border_1()
                    .border_color(p.line)
                    .bg(p.bg_1)
                    .py(px(4.))
                    .children(hits.into_iter().map(|f| {
                        let name = f.clone();
                        a11y_option(div().id(SharedString::from(format!("pick-font-{f}"))), p.signal, f.clone(), false, true)
                            .h(px(28.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(p.hover))
                            .on_click(cx.listener(move |this, _, _, cx| this.choose_font(&name, cx)))
                            .child(div().truncate().font_family(SharedString::from(f.clone())).text_size(px(13.)).text_color(p.ink_1).child(SharedString::from(f)))
                    }))
                    .when(none, |d| d.child(self.st_hint("No font of this name here. Press Enter to use the name anyway.", p).px(px(10.)).py(px(4.)))),
            )
            .child(self.st_hint(if t.0 == Area::Code { "Several names with commas: the next ones fill in missing characters." } else { "Several names with commas make a list of substitutes." }, p))
            .into_any_element()
    }

    fn open_fonts(&mut self, t: Token, now: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.studio else { return };
        s.font_for = if s.font_for == Some(t) { None } else { Some(t) };
        let input = s.font_text.clone();
        // An empty field shows the whole list; a list of substitutes is there to be edited.
        let text = if now.contains(',') { now } else { String::new() };
        input.update(cx, |i, cx| {
            i.set_value(text, window, cx);
            i.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn choose_font(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(t) = self.studio.as_ref().and_then(|s| s.font_for) else { return };
        let value = Value::Text(name.trim().into()).checked(Kind::Font);
        self.studio(cx, |s| match value {
            Some(v) => {
                s.set(t, v);
                s.history.finish();
                s.font_for = None;
            }
            None => s.warn("A font is named, not given as a file. Install the font first, then choose it here."),
        });
    }

    // ---------------------------------------------------------------- the color picker

    pub(super) fn open_picker(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        self.note_picked();
        let Some(s) = &mut self.studio else { return };
        if s.picker.as_ref().is_some_and(|k| k.target == target) {
            s.picker = None;
            cx.notify();
            return;
        }
        let c = s.color(target);
        let notation = s.picker.as_ref().map_or(Notation::Hex, |k| k.notation);
        s.history.finish();
        s.picker = Some(Picker { target, hsv: Hsv { h: 0., s: 0., v: 0. }.moved_to(c.0 >> 8), alpha: c.alpha(), notation, error: false });
        self.fill_color_text(window, cx);
        cx.notify();
    }

    /// A color somebody stayed with goes to the last used ones.
    pub(super) fn note_picked(&mut self) {
        let Some(c) = self.studio.as_ref().and_then(|s| Some(s.color(s.picker.as_ref()?.target))) else { return };
        if self.look.settings.colors.first() != Some(&c) {
            self.look.settings.note_color(c);
            self.save_theme_settings();
        }
    }

    /// Takes over what field, bars or a swatch say.
    pub(super) fn use_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.studio else { return };
        let Some(k) = &mut s.picker else { return };
        k.error = false;
        let c = Color(k.hsv.rgb() << 8 | (k.alpha * 255.).round() as u32);
        let target = k.target;
        s.set_color(target, c);
        self.fill_color_text(window, cx);
    }

    fn take_color(&mut self, c: Color, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(k) = self.studio.as_mut().and_then(|s| s.picker.as_mut()) {
            (k.hsv, k.alpha) = (k.hsv.moved_to(c.0 >> 8), c.alpha());
        }
        self.use_picker(window, cx);
        self.studio(cx, |s| s.history.finish());
    }

    pub(super) fn fill_color_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &self.studio else { return };
        let Some(k) = &s.picker else { return };
        let text = written(s.color(k.target), k.notation);
        let (input, filling) = (s.color_text.clone(), s.filling.clone());
        filling.set(true);
        input.update(cx, |i, cx| i.set_value(text, window, cx));
        filling.set(false);
        if let Some(k) = self.studio.as_mut().and_then(|s| s.picker.as_mut()) {
            k.error = false;
        }
        cx.notify();
    }

    pub(super) fn type_color(&mut self, typed: &str, cx: &mut Context<Self>) {
        let Some(s) = &mut self.studio else { return };
        if s.filling.get() {
            return;
        }
        let Some(k) = &mut s.picker else { return };
        let c = read_color(typed);
        k.error = c.is_none();
        if let Some(c) = c {
            (k.hsv, k.alpha) = (k.hsv.moved_to(c.0 >> 8), c.alpha());
            let target = k.target;
            s.set_color(target, c);
        }
        cx.notify();
    }

    /// The picker under the row it belongs to.
    pub(super) fn st_picker(&self, s: &Studio, target: Target, p: &OledPalette, cx: &Context<Self>) -> Option<AnyElement> {
        let k = s.picker.as_ref().filter(|k| k.target == target)?;
        let c = s.color(target);
        let (white, black) = (rgb(0xffffff), rgb(0x000000));
        let clear = |c: Rgba| Rgba { a: 0., ..c };
        let pure = rgb(Hsv { s: 1., v: 1., ..k.hsv }.rgb());
        let thumb = |fill: Rgba| {
            div()
                .absolute()
                .size(px(16.))
                .ml(px(-8.))
                .rounded_full()
                .border_1()
                .border_color(rgba(0x00000099))
                .child(div().size_full().rounded_full().border_2().border_color(white).bg(fill))
        };
        let keys = |grip: Grip| {
            cx.listener(move |this: &mut Self, ev: &KeyDownEvent, window, cx| {
                let step = if ev.keystroke.modifiers.shift { 0.1 } else { 0.01 };
                let (x, y) = match ev.keystroke.key.as_str() {
                    "left" => (-step, 0.),
                    "right" => (step, 0.),
                    "up" => (0., step),
                    "down" => (0., -step),
                    _ => return,
                };
                cx.stop_propagation();
                if let Some(k) = this.studio.as_mut().and_then(|s| s.picker.as_mut()) {
                    match grip {
                        Grip::Field => (k.hsv.s, k.hsv.v) = ((k.hsv.s + x).clamp(0., 1.), (k.hsv.v + y).clamp(0., 1.)),
                        Grip::Hue => k.hsv.h = (k.hsv.h + (x + y) * 360.).clamp(0., 359.9),
                        _ => k.alpha = (k.alpha + x + y).clamp(0., 1.),
                    }
                }
                this.use_picker(window, cx);
            })
        };
        let grab = |grip: Grip| {
            cx.listener(move |this: &mut Self, ev: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.grab(grip, ev.position, window, cx);
            })
        };
        let field = a11y_button(div().id("studio-color-field"), p.signal, "Strength and brightness. Use the arrow keys", true)
            .relative()
            .w_full()
            .h(px(132.))
            .rounded(px(7.))
            .bg(pure)
            .cursor_crosshair()
            .on_mouse_down(MouseButton::Left, grab(Grip::Field))
            .on_key_down(keys(Grip::Field))
            .child(div().absolute().inset_0().rounded(px(7.)).bg(linear_gradient(90., linear_color_stop(white, 0.), linear_color_stop(clear(white), 1.))))
            .child(div().absolute().inset_0().rounded(px(7.)).bg(linear_gradient(180., linear_color_stop(clear(black), 0.), linear_color_stop(black, 1.))))
            .child(self.st_track(s, Grip::Field))
            .child(thumb(rgb(c.0 >> 8)).left(relative(k.hsv.s)).top(relative(1. - k.hsv.v)).mt(px(-8.)));
        let bar = |id: &'static str, label: &'static str, grip: Grip| {
            a11y_button(div().id(id), p.signal, label, true)
                .relative()
                .w_full()
                .h(px(16.))
                .rounded_full()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, grab(grip))
                .on_key_down(keys(grip))
        };
        let hue = bar("studio-color-hue", "Hue. Use the arrow keys", Grip::Hue)
            .child(div().absolute().inset_0().flex().children((0..6).map(|i| {
                let at = |i: i32| rgb(Hsv { h: (i * 60 % 360) as f32, s: 1., v: 1. }.rgb());
                div()
                    .flex_1()
                    .h_full()
                    .when(i == 0, |d| d.rounded_l_full())
                    .when(i == 5, |d| d.rounded_r_full())
                    .bg(linear_gradient(90., linear_color_stop(at(i), 0.), linear_color_stop(at(i + 1), 1.)))
            })))
            .child(self.st_track(s, Grip::Hue))
            .child(thumb(pure).left(relative(k.hsv.h / 360.)).top_0());
        let full = rgb(c.0 >> 8);
        // Only where something can shine through.
        let see_through = matches!(target, Target::Token(_) | Target::Ink(_));
        let alpha = see_through.then(|| {
            bar("studio-color-alpha", "Opacity of the color. Use the arrow keys", Grip::Alpha)
                .child(checkers(8.))
                .child(div().absolute().inset_0().rounded_full().border_1().border_color(p.line_strong).bg(linear_gradient(
                    90.,
                    linear_color_stop(clear(full), 0.),
                    linear_color_stop(full, 1.),
                )))
                .child(self.st_track(s, Grip::Alpha))
                .child(thumb(full).left(relative(k.alpha)).top_0())
        });
        let line = |label: &'static str, id: &'static str, colors: Vec<Color>| {
            (!colors.is_empty()).then(|| {
                div().w_full().flex().flex_col().gap(px(5.)).child(div().text_size(px(11.)).text_color(p.ink_3).child(label)).child(
                    div().flex().flex_wrap().gap(px(5.)).children(colors.into_iter().enumerate().map(|(i, c)| {
                        a11y_button(div().id((id, i)), p.signal, format!("Use {c}"), true)
                            .rounded(px(6.))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| this.take_color(c, window, cx)))
                            .when(id == "studio-swatch", |d| {
                                d.on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, _, _, cx| {
                                        this.look.settings.swatches.retain(|o| *o != c);
                                        this.save_theme_settings();
                                        cx.notify();
                                    }),
                                )
                            })
                            .child(swatch(c, 24., 6., p))
                    })),
                )
            })
        };
        let picture = s.found.as_ref().map(|(_, g)| vec![g.background, g.surface, g.text, g.accent, g.accent_2]).unwrap_or_default();
        let has = self.look.settings.swatches.contains(&c);
        Some(
            div()
                .w_full()
                .mb(px(8.))
                .p(px(10.))
                .rounded(px(9.))
                .bg(p.bg_1)
                .border_1()
                .border_color(p.line)
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(field)
                .child(hue)
                .children(alpha)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(div().flex_1().min_w_0().child(self.st_field(&s.color_text, k.error, p)))
                        .children([(Notation::Hex, "Hex"), (Notation::Rgb, "RGB"), (Notation::Hsl, "HSL")].map(|(n, label)| {
                            self.st_chip(SharedString::from(format!("notation-{label}")), label, k.notation == n, p).h(px(26.)).px(px(7.)).text_size(px(11.)).on_click(cx.listener(
                                move |this, _, window, cx| {
                                    if let Some(k) = this.studio.as_mut().and_then(|s| s.picker.as_mut()) {
                                        k.notation = n;
                                    }
                                    this.fill_color_text(window, cx);
                                },
                            ))
                        })),
                )
                .when(k.error, |d| d.child(div().text_size(px(11.5)).text_color(p.diff_del_fg).child("Not a color yet. The last good one stays on: #RRGGBB, rgba(…) or hsl(…).")))
                .children(self.st_contrast(s, target, c, p, cx))
                .children(line("From your picture", "studio-found", picture))
                .children(line("Saved (right-click removes)", "studio-swatch", self.look.settings.swatches.clone()))
                .children(line("Last used", "studio-recent", self.look.settings.colors.clone()))
                .when(!has, |d| {
                    d.child(
                        a11y_button(div().id("studio-keep-color"), p.signal, "Save this color", true)
                            .self_start()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .cursor_pointer()
                            .rounded(px(6.))
                            .text_size(px(12.))
                            .text_color(p.ink_2)
                            .hover(|s| s.text_color(p.ink_1))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.look.settings.swatches.push(c);
                                let n = this.look.settings.swatches.len().saturating_sub(24);
                                this.look.settings.swatches.drain(..n);
                                this.save_theme_settings();
                                cx.notify();
                            }))
                            .child(svg().path("icons/plus.svg").size(px(12.)).text_color(p.ink_2))
                            .child("Save this color"),
                    )
                })
                .into_any_element(),
        )
    }

    /// How well text in this color can be read where it stands, and a way out when it can't.
    fn st_contrast(&self, s: &Studio, target: Target, c: Color, p: &OledPalette, cx: &Context<Self>) -> Option<AnyElement> {
        let Target::Token(t) = target else { return None };
        let style = theme::style_now(t.0);
        let q = &style.palette;
        let (on, need) = match t.1 {
            Role::Text | Role::TextSecondary | Role::TextMuted | Role::Keyword | Role::Type | Role::Str | Role::Number | Role::Comment | Role::Macro | Role::LineNumbers | Role::Active => (vec![q.ui.base, solid(q.bg_1)], 4.5),
            Role::Accent | Role::Focus => (vec![q.ui.base, solid(q.bg_1)], 3.),
            Role::AccentText => (vec![q.signal], 4.5),
            _ => return None,
        };
        let ratio = on.iter().map(|&b| wcag_contrast(c.rgba(), b)).fold(f32::MAX, f32::min);
        let good = ratio + 0.01 >= need;
        let better = Color::of(crate::ui::palette::readable(c.rgba(), if crate::ui::palette::wants_light_text(on[0]) { rgb(0xffffff) } else { rgb(0x000000) }, &on, need));
        Some(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .child(svg().path(if good { "icons/check.svg" } else { "icons/triangle-alert.svg" }).size(px(13.)).flex_shrink_0().text_color(if good { p.diff_add_fg } else { p.warn_fg }))
                .child(div().flex_1().min_w_0().text_color(p.ink_2).child(if good {
                    format!("Contrast {ratio:.1}:1, easy to read")
                } else if s.readable {
                    format!("Contrast {ratio:.1}:1, needs {need}:1. mu shifts it until it can be read.")
                } else {
                    format!("Contrast {ratio:.1}:1, needs {need}:1 to be read well.")
                }))
                .when(!good, |d| {
                    d.child(
                        a11y_button(div().id("studio-better"), p.signal, format!("Use the nearest readable color {better}"), true)
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .px(px(7.))
                            .h(px(24.))
                            .rounded(px(6.))
                            .bg(p.bg_2)
                            .cursor_pointer()
                            .hover(|s| s.bg(p.hover))
                            .text_color(p.ink_1)
                            .on_click(cx.listener(move |this, _, window, cx| this.take_color(better, window, cx)))
                            .child(swatch(better, 12., 3., p))
                            .child("Fix"),
                    )
                })
                .into_any_element(),
        )
    }

    pub(super) fn quick_label(i: usize) -> &'static str {
        QUICK[i]
    }
}

/// A color on a checkered ground, so that see-through ones look it.
pub(super) fn swatch(c: Color, size: f32, radius: f32, p: &OledPalette) -> Div {
    div()
        .relative()
        .size(px(size))
        .flex_shrink_0()
        .rounded(px(radius))
        .overflow_hidden()
        .when(c.alpha() < 1., |d| d.child(checkers(size / 3.)))
        .child(div().absolute().inset_0().rounded(px(radius)).bg(c.rgba()).border_1().border_color(p.line_strong))
}

fn checkers(size: f32) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |b, (), window, _| {
            window.paint_quad(gpui_kit::fill(b, rgb(0xffffff)));
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            for y in 0..(h / size).ceil() as i32 {
                for x in (0..(w / size).ceil() as i32).filter(|x| (x + y) % 2 == 0) {
                    let at = b.origin + gpui_kit::point(px(x as f32 * size), px(y as f32 * size));
                    window.paint_quad(gpui_kit::fill(gpui_kit::Bounds::new(at, gpui_kit::size(px(size), px(size))).intersect(&b), rgb(0xc4c4c4)));
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

fn hsl(c: Color) -> (f32, f32, f32) {
    let h = Hsv { h: 0., s: 0., v: 0. }.moved_to(c.0 >> 8);
    let l = h.v * (1. - h.s / 2.);
    let s = if l <= 0. || l >= 1. { 0. } else { (h.v - l) / l.min(1. - l) };
    (h.h, s, l)
}

fn written(c: Color, how: Notation) -> String {
    let a = (c.alpha() * 100.).round() / 100.;
    match how {
        Notation::Hex => c.to_string(),
        Notation::Rgb => {
            let [r, g, b, _] = c.0.to_be_bytes();
            if a < 1. { format!("rgba({r}, {g}, {b}, {a})") } else { format!("rgb({r}, {g}, {b})") }
        }
        Notation::Hsl => {
            let (h, s, l) = hsl(c);
            let (h, s, l) = (h.round(), (s * 100.).round(), (l * 100.).round());
            if a < 1. { format!("hsla({h}, {s}%, {l}%, {a})") } else { format!("hsl({h}, {s}%, {l}%)") }
        }
    }
}

/// `#RGB`, `#RRGGBB`, `#RRGGBBAA` (the `#` may be missing), `rgb()`, `rgba()`, `hsl()`, `hsla()`.
fn read_color(text: &str) -> Option<Color> {
    let text = text.trim().to_lowercase();
    let Some((name, rest)) = text.split_once('(') else {
        let digits = text.trim_start_matches('#');
        let long: String = if digits.len() == 3 { digits.chars().flat_map(|c| [c, c]).collect() } else { digits.into() };
        return Color::parse(&format!("#{long}"));
    };
    let list: Vec<(f32, bool)> = rest
        .trim_end_matches(')')
        .split([',', ' ', '/'])
        .filter(|v| !v.is_empty())
        .map(|v| Some((v.trim_end_matches(['%', '°']).trim_end_matches("deg").parse::<f32>().ok().filter(|n| n.is_finite())?, v.ends_with('%'))))
        .collect::<Option<_>>()?;
    let alpha = match list.get(3) {
        Some(&(v, percent)) => (if percent { v / 100. } else { v }).clamp(0., 1.),
        None => 1.,
    };
    if !(3..=4).contains(&list.len()) {
        return None;
    }
    let [a, b, c] = [list[0].0, list[1].0, list[2].0];
    let v = match name.trim() {
        "rgb" | "rgba" => [a, b, c].iter().fold(0u32, |all, v| all << 8 | v.clamp(0., 255.).round() as u32),
        "hsl" | "hsla" => {
            let (s, l) = ((b / 100.).clamp(0., 1.), (c / 100.).clamp(0., 1.));
            let v = l + s * l.min(1. - l);
            Hsv { h: a.rem_euclid(360.), s: if v == 0. { 0. } else { 2. * (1. - l / v) }, v }.rgb()
        }
        _ => return None,
    };
    Some(Color(v << 8 | (alpha * 255.).round() as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_can_be_written_in_every_way() {
        for (text, want) in [
            ("#4F8CFF", 0x4f8cffff),
            ("4f8cff80", 0x4f8cff80),
            ("#fff", 0xffffffff),
            ("rgb(255, 0, 128)", 0xff0080ff),
            ("rgba(255 0 128 / 50%)", 0xff008080),
            ("hsl(120, 100%, 50%)", 0x00ff00ff),
        ] {
            assert_eq!(read_color(text), Some(Color(want)), "{text}");
        }
        for bad in ["", "#12", "rgb(1,2)", "url(x)", "hsl(a,b,c)", "#12345g"] {
            assert_eq!(read_color(bad), None, "{bad}");
        }
        for v in (0..0xffffffu32).step_by(70_001) {
            let c = Color::rgb(v);
            for how in [Notation::Hex, Notation::Rgb] {
                assert_eq!(read_color(&written(c, how)), Some(c));
            }
            // Whole percents can't name every color.
            let near = read_color(&written(c, Notation::Hsl)).unwrap();
            for i in 0..3 {
                assert!(near.0.to_be_bytes()[i].abs_diff(c.0.to_be_bytes()[i]) <= 4, "{c} {near}");
            }
        }
    }

    #[test]
    fn sliders_stay_in_their_range() {
        assert_eq!(stepped(0.74, 0.5, 20., 0.5), 0.5);
        assert_eq!(stepped(999., 0., 64., 1.), 64.);
        assert_eq!(stepped(-101., -100., 100., 1.), -100.);
        let mut b = Backdrop::default();
        for k in &KNOBS {
            let v = *(k.of)(&mut b);
            assert!((k.min..=k.max).contains(&v), "{}", k.label);
        }
    }
}
