//! Any color as the background: the "Custom" choice next to the ready-made themes, with its picker.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{
    AnyElement, AppContext as _, Bounds, Context, Entity, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Rgba,
    SharedString, StatefulInteractiveElement as _, Styled, Subscription, Window, canvas,
    component::input::{InputEvent, InputState},
    div, linear_color_stop, linear_gradient, prelude::FluentBuilder as _, px, relative, rgb, rgba,
};

use super::MuApp;
use super::panel_color::PanelColorFeedback;
use crate::config::{AppearanceSettings, Surface};
use crate::ui::a11y::{a11y_button, a11y_option};
use crate::ui::palette::{OledPalette, apply_gpui_theme, corner, wants_light_text};
use crate::ui::theme_studio::{HexParseError, RgbColor, parse_strict_hex_rgb};

/// Places to begin, dark ones first.
const STARTERS: [(&str, u32); 8] = [
    ("Pine", 0x0E1B16),
    ("Deep sea", 0x0B1A24),
    ("Plum", 0x1B1022),
    ("Espresso", 0x1D1512),
    ("Graphite", 0x26282C),
    ("Sage", 0xDFE7DC),
    ("Sky", 0xDCE7F2),
    ("Blush", 0xF5E3E0),
];

/// Hue (0 to 360), saturation and brightness (0 to 1): what the field and the bar show. Kept apart
/// from the color itself, because black and grey have no hue to read back.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Hsv {
    h: f32,
    s: f32,
    v: f32,
}

impl Hsv {
    fn rgb(self) -> u32 {
        let f = |n: f32| {
            let k = (n + self.h / 60.) % 6.;
            let c = self.v - self.v * self.s * k.min(4. - k).clamp(0., 1.);
            (c * 255.).round() as u32
        };
        f(5.) << 16 | f(3.) << 8 | f(1.)
    }

    /// `self` moved to `color`. Hue and saturation stay where the color leaves them open.
    fn moved_to(self, color: u32) -> Self {
        let c = RgbColor::from_u32(color);
        let [r, g, b] = [c.r, c.g, c.b].map(|v| v as f32 / 255.);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let d = max - min;
        let h = if d == 0. {
            self.h
        } else if max == r {
            60. * ((g - b) / d).rem_euclid(6.)
        } else if max == g {
            60. * ((b - r) / d + 2.)
        } else {
            60. * ((r - g) / d + 4.)
        };
        Hsv { h, s: if max == 0. { self.s } else { d / max }, v: max }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    /// Saturation across, brightness up.
    Field,
    Hue,
}

pub(super) struct BackgroundColor {
    hsv: Hsv,
    hex: Entity<InputState>,
    syncing: bool,
    error: Option<HexParseError>,
    /// The starter under the mouse, named below them.
    hovered: Option<&'static str>,
    held: Rc<Cell<Option<Part>>>,
    bounds: Rc<Cell<[Bounds<Pixels>; 2]>>,
}

impl BackgroundColor {
    pub(super) fn new(
        appearance: &AppearanceSettings,
        window: &mut Window,
        cx: &mut Context<MuApp>,
        subscriptions: &mut Vec<Subscription>,
    ) -> Self {
        let color = appearance.own_color().unwrap_or(STARTERS[0].1);
        let hex = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("#0E1B16");
            input.set_value(format!("#{color:06X}"), window, cx);
            input
        });
        subscriptions.push(cx.subscribe_in(&hex, window, |this, input, event: &InputEvent, window, cx| match event {
            InputEvent::Change if !this.background_color.syncing => {
                let typed = input.read(cx).value().to_string();
                match parse_strict_hex_rgb(&typed) {
                    Ok(c) => {
                        this.background_color.hsv = this.background_color.hsv.moved_to(c.to_u32());
                        this.background_color.error = None;
                        this.use_background(c.to_u32(), cx);
                    }
                    Err(e) => this.background_color.error = Some(e),
                }
                cx.notify();
            }
            // Leaves the field with the color that is on, written out.
            InputEvent::PressEnter { .. } | InputEvent::Blur => {
                if let Some(c) = this.config.appearance.own_color() {
                    this.show_background(c, window, cx);
                }
            }
            _ => {}
        }));
        Self {
            hsv: Hsv { h: 0., s: 0., v: 0. }.moved_to(color),
            hex,
            syncing: false,
            error: None,
            hovered: None,
            held: Rc::default(),
            bounds: Rc::default(),
        }
    }
}

impl MuApp {
    /// Puts a ready-made theme or the user's own color behind everything.
    pub(super) fn choose_surface(&mut self, surface: Surface, window: &mut Window, cx: &mut Context<Self>) {
        let was_light = self.config.appearance.surface().is_light();
        self.config.appearance.set_surface(surface);
        // A dark panel on a light background, or the other way round, would be unreadable.
        if surface.is_light() != was_light && self.config.appearance.panel_bg_hex.is_some() {
            self.config.appearance.panel_bg_hex = None;
            self.panel_color.reset(window, cx);
        }
        if let Surface::Custom(c) = surface {
            self.show_background(c, window, cx);
        }
        apply_gpui_theme(&self.config.appearance, cx);
        let _ = self.save_config();
        cx.notify();
    }

    /// What "Custom" switches to: the last own color, else one near the theme that is on.
    pub(super) fn custom_surface(&self) -> Surface {
        let light = self.config.appearance.theme.is_light();
        Surface::Custom(self.config.appearance.own_color().unwrap_or(STARTERS[if light { 5 } else { 0 }].1))
    }

    /// While a color is being picked: shown at once, saved a moment later.
    fn use_background(&mut self, color: u32, cx: &mut Context<Self>) {
        self.config.appearance.set_surface(Surface::Custom(color));
        apply_gpui_theme(&self.config.appearance, cx);
        self.save_config_debounced(cx);
        cx.notify();
    }

    fn show_background(&mut self, color: u32, window: &mut Window, cx: &mut Context<Self>) {
        let b = &mut self.background_color;
        if b.hsv.rgb() != color {
            b.hsv = b.hsv.moved_to(color);
        }
        b.error = None;
        b.syncing = true;
        let hex = b.hex.clone();
        hex.update(cx, |input, cx| input.set_value(format!("#{color:06X}"), window, cx));
        self.background_color.syncing = false;
        cx.notify();
    }

    fn pick_background(&mut self, hsv: Hsv, window: &mut Window, cx: &mut Context<Self>) {
        self.background_color.hsv = hsv;
        self.show_background(hsv.rgb(), window, cx);
        self.use_background(hsv.rgb(), cx);
    }

    fn point_background(&mut self, part: Part, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let b = self.background_color.bounds.get()[part as usize];
        let share = |at: Pixels, from: Pixels, size: Pixels| {
            let (at, from, size): (f32, f32, f32) = (at.into(), from.into(), size.into());
            if size > 0. { ((at - from) / size).clamp(0., 1.) } else { 0. }
        };
        let x = share(at.x, b.origin.x, b.size.width);
        let hsv = match part {
            Part::Field => Hsv { s: x, v: 1. - share(at.y, b.origin.y, b.size.height), ..self.background_color.hsv },
            Part::Hue => Hsv { h: x * 359.9, ..self.background_color.hsv },
        };
        self.pick_background(hsv, window, cx);
    }

    fn nudge_background(&mut self, part: Part, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let step = if ev.keystroke.modifiers.shift { 0.1 } else { 0.02 };
        let (x, y) = match ev.keystroke.key.as_str() {
            "left" => (-step, 0.),
            "right" => (step, 0.),
            "up" => (0., step),
            "down" => (0., -step),
            _ => return,
        };
        let now = self.background_color.hsv;
        let hsv = match part {
            Part::Field => Hsv { s: (now.s + x).clamp(0., 1.), v: (now.v + y).clamp(0., 1.), ..now },
            Part::Hue => Hsv { h: (now.h + (x + y) * 360.).clamp(0., 359.9), ..now },
        };
        cx.stop_propagation();
        self.pick_background(hsv, window, cx);
    }

    /// Follows the mouse for one part of the picker, also outside of it while the button is down.
    fn background_tracker(&self, part: Part, cx: &Context<Self>) -> impl IntoElement {
        let (app, held, all) = (cx.entity(), self.background_color.held.clone(), self.background_color.bounds.clone());
        canvas(
            move |bounds, _, _| {
                let mut now = all.get();
                now[part as usize] = bounds;
                all.set(now);
            },
            move |_, _, window, _| {
                let (moving, released) = (held.clone(), held);
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                    if moving.get() != Some(part) || !phase.bubble() {
                        return;
                    }
                    if ev.pressed_button == Some(MouseButton::Left) {
                        app.update(cx, |this, cx| this.point_background(part, ev.position, window, cx));
                    } else {
                        moving.set(None);
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| released.set(None));
            },
        )
        .absolute()
        .inset_0()
        .size_full()
    }

    /// The picker under the themes. Nothing while a ready-made theme is on.
    pub(super) fn render_background_picker(&self, p: &OledPalette, interactive: bool, cx: &Context<Self>) -> Option<AnyElement> {
        let Surface::Custom(color) = self.config.appearance.surface() else { return None };
        let hsv = self.background_color.hsv;
        let error = self.background_color.error;
        let pure = rgb(Hsv { s: 1., v: 1., ..hsv }.rgb());
        let (white, black) = (rgb(0xffffff), rgb(0x000000));
        let radius = corner(8.);
        // A white ring with a dark edge shows on every color.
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
        let grab = |part: Part| {
            cx.listener(move |this: &mut Self, ev: &gpui_kit::MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.background_color.held.set(Some(part));
                this.point_background(part, ev.position, window, cx);
            })
        };
        let field = a11y_button(div().id("background-field"), p.signal, "Color strength and brightness. Use the arrow keys", interactive)
            .relative()
            .w_full()
            .h(px(136.))
            .rounded(radius)
            .bg(pure)
            .cursor_crosshair()
            .when(interactive, |d| {
                d.on_mouse_down(MouseButton::Left, grab(Part::Field))
                    .on_key_down(cx.listener(|this, ev, window, cx| this.nudge_background(Part::Field, ev, window, cx)))
            })
            .child(div().absolute().inset_0().rounded(radius).bg(linear_gradient(
                90.,
                linear_color_stop(white, 0.),
                linear_color_stop(Rgba { a: 0., ..white }, 1.),
            )))
            .child(div().absolute().inset_0().rounded(radius).bg(linear_gradient(
                180.,
                linear_color_stop(Rgba { a: 0., ..black }, 0.),
                linear_color_stop(black, 1.),
            )))
            .child(div().absolute().inset_0().rounded(radius).border_1().border_color(p.line_strong))
            .child(self.background_tracker(Part::Field, cx))
            .child(thumb(rgb(color)).left(relative(hsv.s)).top(relative(1. - hsv.v)).mt(px(-8.)));
        let hue = a11y_button(div().id("background-hue"), p.signal, "Hue. Use the arrow keys", interactive)
            .relative()
            .w_full()
            .h(px(16.))
            .rounded_full()
            .cursor_pointer()
            .when(interactive, |d| {
                d.on_mouse_down(MouseButton::Left, grab(Part::Hue))
                    .on_key_down(cx.listener(|this, ev, window, cx| this.nudge_background(Part::Hue, ev, window, cx)))
            })
            .child(div().absolute().inset_0().flex().children((0..6).map(|i| {
                let at = |i: i32| rgb(Hsv { h: (i * 60 % 360) as f32, s: 1., v: 1. }.rgb());
                div()
                    .flex_1()
                    .h_full()
                    .when(i == 0, |d| d.rounded_l_full())
                    .when(i == 5, |d| d.rounded_r_full())
                    .bg(linear_gradient(90., linear_color_stop(at(i), 0.), linear_color_stop(at(i + 1), 1.)))
            })))
            .child(self.background_tracker(Part::Hue, cx))
            .child(thumb(pure).left(relative(hsv.h / 360.)).top_0());
        let starters = STARTERS.into_iter().map(|(name, c)| {
            let on = c == color;
            a11y_option(div().id(SharedString::from(format!("background-{name}"))), p.signal, format!("Background color {name}"), on, interactive)
                .size(px(32.))
                .rounded(corner(7.))
                .border_1()
                .border_color(if on { p.ink_1 } else { p.line_strong })
                .bg(rgb(c))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(on, |d| {
                    d.child(gpui_kit::svg().path("icons/check.svg").size(px(12.)).text_color(if wants_light_text(rgb(c)) { white } else { black }))
                })
                .when(interactive, |d| {
                    d.on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        let now = &mut this.background_color.hovered;
                        if *over {
                            *now = Some(name);
                        } else if *now == Some(name) {
                            *now = None;
                        }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.choose_surface(Surface::Custom(c), window, cx);
                    }))
                })
        });
        let note = match error {
            Some(e) => PanelColorFeedback::InvalidHex(e).message(),
            None => self.background_color.hovered.unwrap_or("Text and panels adjust, so everything stays readable.").into(),
        };
        Some(
            div()
                .w_full()
                .flex()
                .gap_4()
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(10.)).child(field).child(hue))
                .child(
                    div()
                        .w(px(152.))
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(
                            div()
                                .w_full()
                                .rounded(corner(6.))
                                .bg(p.bg_0)
                                .border_1()
                                .border_color(if error.is_some() { p.diff_del_fg } else { p.line_strong })
                                .child(self.render_dialog_input(&self.background_color.hex, interactive, false, false, p, cx)),
                        )
                        .child(div().flex().flex_wrap().gap_2().children(starters))
                        .child(
                            div()
                                .text_size(self.fs(11.5))
                                .text_color(if error.is_some() { p.diff_del_fg } else { p.ink_3 })
                                .child(note),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_color_survives_the_picker() {
        let start = Hsv { h: 200., s: 0.5, v: 0.5 };
        for r in (0..=255).step_by(17) {
            for g in (0..=255).step_by(17) {
                for b in (0..=255).step_by(15) {
                    let c = r << 16 | g << 8 | b;
                    assert_eq!(start.moved_to(c).rgb(), c, "{c:06X}");
                }
            }
        }
        // Grey and black keep the hue the user was at.
        assert_eq!(start.moved_to(0x808080).h, 200.);
        assert_eq!((start.moved_to(0).h, start.moved_to(0).s), (200., 0.5));
    }
}
