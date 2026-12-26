//! The setup wizard: the whole window the first time mu opens, and again from Settings or Ctrl+K.
//! The cat walks a line with five stops: plans, sign-in, look, extras, first project.

use std::time::{Duration, Instant};

use super::first_run::{CLI_KINDS, cli_detected};
use super::*;
use gpui_kit::Rgba;
use crate::bots::sprite;
use crate::ui::a11y::{a11y_button, a11y_option, a11y_switch};
use crate::ui::palette::ACCENT_PRESETS;
use crate::ui::pixels;
use crate::ui::primitives::{ButtonVariant, action_button};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Debug)]
pub(super) enum Step {
    Plans,
    SignIn,
    Look,
    Extras,
    Start,
}

const STEPS: [(Step, &str); 5] =
    [(Step::Plans, "Plans"), (Step::SignIn, "Sign in"), (Step::Look, "Look"), (Step::Extras, "Extras"), (Step::Start, "Start")];
const COLUMN: f32 = 600.;
const HOP: Duration = Duration::from_millis(460);
const HOP_SQUARES: f32 = 9.;

/// One tool on its way from picked to signed in.
#[derive(Clone, Default)]
pub(super) struct Tool {
    pub(super) picked: bool,
    /// Its sign-in window was opened from here.
    opened: bool,
    /// `None` until the tool was asked, or when it can't say.
    signed_in: Option<bool>,
    asked: bool,
    pub(super) failed: Option<String>,
}

pub(super) struct Setup {
    pub(super) open: bool,
    /// Opened again by the user, so it can simply be closed.
    again: bool,
    step: Step,
    pub(super) tools: [Tool; 5],
    installing_since: Option<Instant>,
    chat: bool,
    folder: Option<PathBuf>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// Frames left to bring the phone's codes into view: they are laid out after the switch.
    show_codes: u8,
    since: Instant,
    /// The stop the cat left, and when.
    hop: Option<(Step, Instant)>,
    /// Hearts, until then.
    pleased: Option<Instant>,
    ticking: bool,
}

impl Setup {
    pub(super) fn new(open: bool, found: &DetectedClis, cx: &mut Context<MuApp>) -> Self {
        Self {
            open,
            again: false,
            step: Step::Plans,
            tools: std::array::from_fn(|i| Tool { picked: cli_detected(found, CLI_KINDS[i]), ..Tool::default() }),
            installing_since: None,
            chat: false,
            folder: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            show_codes: 0,
            since: Instant::now(),
            hop: None,
            pleased: None,
            ticking: false,
        }
    }

    /// The phone's codes are on screen, so the pairing code must stay fresh.
    pub(super) fn shows_phone(&self) -> bool {
        self.open && self.step == Step::Extras
    }

    /// Hops or hearts for a moment.
    fn cheer(&mut self, ms: u64) {
        self.pleased = Some(Instant::now() + Duration::from_millis(ms));
    }

    fn go(&mut self, to: Step) {
        if self.step != to {
            self.hop = Some((self.step, Instant::now()));
            self.pleased = None;
            self.step = to;
        }
    }
}

/// What the wizard says about a plan: (what you have, what it needs).
fn plan(kind: CliToolKind) -> (&'static str, &'static str) {
    match kind {
        CliToolKind::Claude => ("Claude subscription", "Claude models, through Claude Code"),
        CliToolKind::Codex => ("ChatGPT plan", "GPT models, through Codex"),
        CliToolKind::Gemini => ("Google account", "Gemini models, through Gemini CLI"),
        CliToolKind::Grok => ("SuperGrok or X Premium+", "Grok models and X search. The free plan has small limits"),
        CliToolKind::Pi => ("Something else, or an API key", "Many providers in one tool, through Pi"),
    }
}

/// The plans people are most likely to have come first; `CLI_KINDS` keeps its own order.
const SHOWN: [CliToolKind; 5] =
    [CliToolKind::Claude, CliToolKind::Codex, CliToolKind::Gemini, CliToolKind::Grok, CliToolKind::Pi];

fn at(kind: CliToolKind) -> usize {
    CLI_KINDS.iter().position(|k| *k == kind).unwrap_or(0)
}

fn mark(kind: CliToolKind, p: &OledPalette) -> (&'static str, Rgba) {
    let provider = match kind {
        CliToolKind::Pi => return ("icons/terminal.svg", p.ink_2),
        CliToolKind::Claude => Provider::Anthropic,
        CliToolKind::Codex => Provider::OpenAI,
        CliToolKind::Gemini => Provider::Google,
        CliToolKind::Grok => Provider::XAi,
    };
    (crate::ui::assets::provider_svg_path(provider), p.provider_color(provider))
}

/// Quiet tints for the side panels that keep text readable on every theme of that lightness.
fn panel_presets(light: bool) -> [(&'static str, &'static str); 5] {
    if light {
        [("Sky", "#E9EFF7"), ("Lilac", "#F0EBF7"), ("Mint", "#E8F3EC"), ("Peach", "#F8ECE4"), ("Rose", "#F8E9ED")]
    } else {
        [("Navy", "#0E1624"), ("Plum", "#1A1124"), ("Forest", "#0D1A14"), ("Cocoa", "#1E140E"), ("Wine", "#210F16")]
    }
}

/// A failed install in plain words when the cause is a common one, else what the tool said.
fn plain_failure(name: &str, why: &str) -> String {
    let w = why.to_lowercase();
    if ["network", "enotfound", "etimedout", "econn", "getaddrinfo", "timed out"].iter().any(|s| w.contains(s)) {
        format!("Couldn't download {name}. Check your internet connection, then try again.")
    } else if ["eacces", "eperm", "permission denied"].iter().any(|s| w.contains(s)) {
        format!("Windows didn't let mu install {name}. Close programs that use it, then try again.")
    } else {
        why.to_string()
    }
}

fn install_label(n: usize) -> String {
    match n {
        0 => "Continue".into(),
        1 => "Install 1 tool".into(),
        n => format!("Install {n} tools"),
    }
}

impl MuApp {
    pub(super) fn open_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlays_with_window(window, cx);
        self.detected_clis = DetectedClis::scan();
        self.setup = Setup { again: true, ..Setup::new(true, &self.detected_clis, cx) };
        self.setup.focus.focus(window, cx);
        cx.notify();
    }

    fn close_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.setup.open = false;
        self.finish_first_run(cx);
        self.composer_input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn tool_installed(&self, kind: CliToolKind) -> bool {
        cli_detected(&self.detected_clis, kind)
    }

    fn installs_running(&self) -> bool {
        self.provider_cli_updating.is_some() || !self.cli_install_queue.is_empty()
    }

    fn setup_missing(&self) -> Vec<CliToolKind> {
        SHOWN.into_iter().filter(|k| self.setup.tools[at(*k)].picked && !self.tool_installed(*k)).collect()
    }

    fn setup_install(&mut self, kinds: Vec<CliToolKind>, cx: &mut Context<Self>) {
        if self.installs_running() || kinds.is_empty() {
            return;
        }
        for k in &kinds {
            self.setup.tools[at(*k)].failed = None;
        }
        self.trigger_cli_tools_install(kinds, cx);
    }

    /// Not one picked tool is ready, as far as they can tell.
    fn nobody_signed_in(&self) -> bool {
        CLI_KINDS.into_iter().filter(|k| self.setup.tools[at(*k)].picked).all(|k| !self.tool_installed(k) || self.setup.tools[at(k)].signed_in == Some(false))
    }

    fn setup_primary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.setup.step {
            Step::Plans => {
                if !self.setup.tools.iter().any(|t| t.picked) {
                    self.setup.go(Step::Look);
                    cx.notify();
                    return;
                }
                let missing = self.setup_missing();
                self.setup.go(Step::SignIn);
                self.setup_install(missing, cx);
                self.watch_sign_in(cx);
            }
            Step::SignIn => self.setup.go(Step::Look),
            Step::Look => self.setup.go(Step::Extras),
            Step::Extras => self.setup.go(Step::Start),
            Step::Start if !self.setup.chat && self.setup.folder.is_none() => self.pick_setup_folder(cx),
            Step::Start => {
                let (chat, folder) = (self.setup.chat, self.setup.folder.take());
                self.close_setup(window, cx);
                if chat {
                    self.new_chat_focused(window, cx);
                } else if self.active_session().entries.is_empty() && !self.active_session().chat {
                    let sid = self.active_session().id.clone();
                    self.apply_workspace_folder(sid, folder.unwrap_or_default(), cx);
                } else {
                    self.create_session_with_folder(folder, cx);
                }
            }
        }
        cx.notify();
    }

    fn pick_setup_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose your project folder".into()),
        });
        cx.spawn(async move |weak, cx| {
            let picked = rx.await.ok().and_then(|r| r.ok()).flatten().and_then(|v| v.into_iter().next());
            if let Some(folder) = picked {
                let _ = weak.update(cx, |this, cx| {
                    this.setup.folder = Some(folder);
                    this.setup.cheer(1900);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Asks each installed tool every few seconds whether it is signed in, while that step is shown.
    fn watch_sign_in(&mut self, cx: &mut Context<Self>) {
        let rt = self.runtime.clone();
        cx.spawn(async move |weak, cx| {
            loop {
                let ask = weak.update(cx, |this, _| {
                    (this.setup.open && this.setup.step == Step::SignIn).then(|| {
                        let cfg = this.config.providers.clone();
                        let kinds: Vec<_> = SHOWN
                            .into_iter()
                            .filter(|k| {
                                let t = &this.setup.tools[at(*k)];
                                t.picked && t.signed_in != Some(true) && this.tool_installed(*k)
                            })
                            .collect();
                        (kinds, cfg)
                    })
                });
                let Ok(Some((kinds, cfg))) = ask else { return };
                for kind in kinds {
                    let cfg = cfg.clone();
                    let said = rt.spawn(async move { crate::provider_catalog::signed_in(kind, &cfg).await }).await.ok().flatten();
                    let _ = weak.update(cx, |this, cx| {
                        let t = &mut this.setup.tools[at(kind)];
                        t.asked = true;
                        t.signed_in = said;
                        if said == Some(true) {
                            this.setup.cheer(1300);
                            this.refresh_provider_models(false, cx);
                        }
                        cx.notify();
                    });
                }
                cx.background_executor().timer(Duration::from_secs(3)).await;
            }
        })
        .detach();
    }

    // ---------- the cat ----------

    fn cat_mood(&self) -> &'static [&'static str] {
        let s = &self.setup;
        if s.pleased.is_some_and(|t| t > Instant::now()) {
            return if s.step == Step::Look { &["pet"] } else { &["done"] };
        }
        if s.step == Step::SignIn {
            let mut tools = s.tools.iter().filter(|t| t.picked);
            if self.installs_running() {
                return &["work"];
            } else if s.tools.iter().any(|t| t.failed.is_some()) {
                return &["sad"];
            } else if tools.clone().any(|t| t.opened && t.signed_in != Some(true)) {
                return &["watch"];
            } else if tools.any(|t| t.signed_in == Some(false)) {
                return &["ask"];
            }
        }
        &["idle", "idle", "yawn", "idle", "idle", "wash"]
    }

    /// Wakes the window when the cat's picture changes or a running install's clock moves on.
    fn tick_setup(&mut self, cx: &mut Context<Self>) {
        if self.setup.ticking {
            return;
        }
        self.setup.ticking = true;
        cx.spawn(async move |weak, cx| {
            loop {
                let next = weak.update(cx, |this, cx| {
                    let moves = this.setup.open && (this.media_moves() || this.installs_running());
                    if !moves {
                        this.setup.ticking = false;
                        return None;
                    }
                    cx.notify();
                    let next = if this.media_moves() {
                        sprite::play(this.cat_mood(), this.setup.since.elapsed()).1
                    } else {
                        Duration::from_secs(1)
                    };
                    Some(next.min(Duration::from_secs(1)))
                });
                let Ok(Some(next)) = next else { return };
                cx.background_executor().timer(next.max(Duration::from_millis(30))).await;
            }
        })
        .detach();
    }

    /// The line across the window with its four stops, and the cat on it.
    fn render_stage(&mut self, window: &mut Window, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let vw: f32 = window.viewport_size().width.into();
        let vh: f32 = window.viewport_size().height.into();
        let column = COLUMN.min(vw - 48.);
        let cell = column / STEPS.len() as f32;
        let stop = |s: Step| (vw - column) / 2. + cell * (s as usize as f32 + 0.5);
        let unit = pixels::whole(if vh < 760. { 2. } else { 3. }, window.scale_factor());

        let moves = self.media_moves();
        let now = Instant::now();
        let (mut x, mut up, mut pose) = (stop(self.setup.step), 0., None);
        if let Some((from, since)) = self.setup.hop {
            let t = now.duration_since(since).as_secs_f32() / HOP.as_secs_f32();
            if t < 1. && moves {
                let (along, high) = pixels::hop(t);
                x = stop(from) + (x - stop(from)) * along;
                up = high * HOP_SQUARES * unit;
                pose = Some(("drag", 0));
                window.request_animation_frame();
            } else {
                self.setup.hop = None;
            }
        }
        let mood = self.cat_mood();
        let (anim, frame) = pose.unwrap_or_else(|| if moves { sprite::play(mood, self.setup.since.elapsed()).0 } else { (mood[0], 0) });
        let (w, h) = (sprite::CAT.w, sprite::CAT.h);
        let (_, letters) = sprite::CAT.frame(anim, frame);
        // The body's middle is 17 squares in: the tail and the sparks need the rest.
        let cat = pixels::draw(letters.chunks(w).enumerate(), (w, h), unit, |c| sprite::colour("mu", c));
        let ground = h as f32 * unit + HOP_SQUARES * unit;
        // Whole screen pixels, or the squares shimmer while it hops.
        let snap = |v: f32| (v * window.scale_factor()).round() / window.scale_factor();

        div()
            .relative()
            .flex_shrink_0()
            .w_full()
            .h(px(ground + 40.))
            .child(div().absolute().left_0().top(px(ground)).w_full().h(px(2.)).bg(p.line_strong))
            .child(div().absolute().left_0().top(px(ground)).w(px(x)).h(px(2.)).bg(p.signal))
            .children(STEPS.into_iter().map(|(s, name)| {
                let done = s < self.setup.step;
                let here = s == self.setup.step;
                let can = done;
                let label = div()
                    .id(SharedString::from(format!("setup-stop-{name}")))
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(crate::ui::palette::corner(6.))
                    .text_size(self.fs(12.))
                    .text_color(if here { p.ink_1 } else if done { p.ink_2 } else { p.ink_3 })
                    .when(here, |d| d.font_medium())
                    .child(name);
                div()
                    .absolute()
                    .left(px(stop(s) - cell / 2.))
                    .top(px(ground - 3.))
                    .w(px(cell))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(5.))
                    .child(div().size(px(8.)).bg(if done || here { p.signal } else { p.line_strong }))
                    .child(if can {
                        a11y_button(label, p.signal, format!("Back to {name}"), true)
                            .cursor_pointer()
                            .hover(|d| d.bg(p.hover))
                            .on_click(cx.listener(move |this, _, _, cx| this.setup_go(s, cx)))
                    } else {
                        label
                    })
            }))
            .child(div().absolute().left(px(snap(x - 17. * unit))).top(px(snap(ground - h as f32 * unit - up))).child(cat))
            .into_any_element()
    }

    fn setup_go(&mut self, to: Step, cx: &mut Context<Self>) {
        self.setup.go(to);
        if to == Step::SignIn {
            self.watch_sign_in(cx);
        }
        cx.notify();
    }

    // ---------- the window ----------

    pub(super) fn render_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Dialogs);
        crate::ui::live_layer::retain_mounted_views(cx.entity_id(), &[]);
        crate::ui::live_layer::paint_inline();
        if !self.setup.focus.contains_focused(window, cx) {
            self.setup.focus.focus(window, cx);
        }
        self.tick_setup(cx);
        if self.settings_toggle_tracks.borrow().is_animating(Instant::now(), self.motion()) {
            window.request_animation_frame();
        }
        if self.setup.show_codes > 0 {
            self.setup.show_codes -= 1;
            self.setup.scroll.scroll_to_bottom();
            window.request_animation_frame();
        }
        let p = self.palette();
        let stage = self.render_stage(window, &p, cx);
        let step = self.setup.step;
        let (title, sub) = match step {
            Step::Plans => ("Which plans do you have?", "mu works through each company's own tool, on your account. Pick yours and mu installs what's missing."),
            Step::SignIn if self.installs_running() && self.nobody_signed_in() => {
                ("Installing your tools", "This can take a few minutes. Each one gets a Sign in button when it's ready.")
            }
            Step::SignIn => ("Sign in to your tools", "Each one opens a window for its login. mu notices when you're done."),
            Step::Look => ("Make it yours", "Everything changes as you click. You can change it again in Settings."),
            Step::Extras => ("Choose your extras", "All optional. You can change them later in Settings."),
            Step::Start => ("Where do you want to start?", "Open a folder to build something, or just talk to a model."),
        };
        let body = match step {
            Step::Plans => self.setup_plans(&p, cx),
            Step::SignIn => self.setup_sign_in(&p, cx),
            Step::Look => self.setup_look(&p, cx),
            Step::Extras => self.setup_extras(&p, cx),
            Step::Start => self.setup_start(&p, cx),
        };
        let short = f32::from(window.viewport_size().height) < 760.;
        // The title stays put, and on Look the small mu too: it shows what each setting does.
        let head = div()
            .w_full()
            .max_w(px(COLUMN))
            .child(
                div()
                    .id("setup-title")
                    .text_size(self.fs(24.))
                    .line_height(self.fs(30.))
                    .font_semibold()
                    .text_color(p.ink_1)
                    .role(Role::Heading)
                    .child(title),
            )
            .when(!(short && step == Step::Look), |d| {
                d.child(div().mt(px(6.)).text_size(self.fs(13.)).line_height(self.fs(20.)).text_color(p.ink_2).child(sub))
            })
            .when(step == Step::Look, |d| d.child(div().mt(px(if short { 10. } else { 18. })).child(self.setup_preview(short, &p))));
        let content = div().relative().w_full().max_w(px(COLUMN)).child(body);
        let motion = self.motion();
        let content = if motion.popover_duration().is_zero() {
            content.into_any_element()
        } else {
            let slide = motion.reveal_offset_px();
            content
                .with_animation(
                    SharedString::from(format!("setup-step-{}", step as u8)),
                    motion.animation(Duration::from_millis(240)).with_easing(crate::ui::motion::ease_out_ui()),
                    move |d, t| d.opacity(0.15 + 0.85 * t).top(px(slide * (1. - t))),
                )
                .into_any_element()
        };

        div()
            .id("mu-setup")
            .track_focus(&self.setup.focus)
            .tab_group()
            .role(Role::Dialog)
            .aria_label("Set up mu")
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if let Some(back) = crate::ui::a11y::tab_navigation_direction(&ev.keystroke) {
                    crate::ui::a11y::cycle_focus_in_scope(&this.setup.focus.clone(), back, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                } else if ev.keystroke.key == "enter" && this.setup.focus.is_focused(window) {
                    this.setup_primary(window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &CloseOverlay, window, cx| {
                if this.setup.again {
                    this.close_setup(window, cx);
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg_0)
            .text_color(p.ink_1)
            .child(
                TitleBar::new().h(px(40.)).bg(p.bg_0).border_color(p.bg_0).child(
                    div().flex().items_center().gap_2().child(img("icons/mu-logo.png").size(px(16.)).rounded(px(3.)).when(p.is_light, |d| d.bg(rgb(0x1C1C20)))).child(
                        div().text_size(self.fs(12.)).text_color(p.ink_2).child("Set up mu"),
                    ),
                ),
            )
            .child(stage)
            .child(div().flex_shrink_0().w_full().px(px(24.)).pt(px(if short { 12. } else { 24. })).flex().justify_center().child(head))
            .child(
                div()
                    .id(("setup-body", self.setup.step as usize)) // each step starts at its top
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.setup.scroll)
                    .child(div().w_full().px(px(24.)).pt(px(if step == Step::Look { 12. } else { 18. })).pb(px(20.)).flex().justify_center().child(content)),
            )
            .child(self.setup_footer(&p, cx))
            .into_any_element()
    }

    fn setup_button(&self, id: &'static str, variant: ButtonVariant, label: impl Into<String>, on: bool, p: &OledPalette) -> gpui_kit::Stateful<Div> {
        let label = label.into();
        a11y_button(action_button(id, p, variant, label.clone(), self.fs(13.), crate::ui::palette::corner(7.)), p.signal, label, on)
            .h(px(34.))
            .px(px(16.))
            .when(!on, |d| d.opacity(0.4).cursor_default())
    }

    fn setup_footer(&self, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let s = &self.setup;
        // The white button is the way on; it stays quiet while something above still needs doing.
        let (label, ready) = match s.step {
            Step::Plans if !s.tools.iter().any(|t| t.picked) => ("Continue without a plan".to_string(), false),
            Step::Plans => (install_label(self.setup_missing().len()), true),
            Step::SignIn if self.installs_running() => ("Continue".to_string(), false),
            Step::SignIn if self.nobody_signed_in() => ("Sign in later".to_string(), false),
            Step::SignIn | Step::Look | Step::Extras => ("Continue".to_string(), true),
            Step::Start if !s.chat && s.folder.is_none() => ("Choose folder\u{2026}".to_string(), true),
            Step::Start => ((if s.chat { "Start chatting" } else { "Open project" }).to_string(), true),
        };
        let note = match s.step {
            Step::SignIn if self.installs_running() => "Installs carry on if you continue.",
            Step::SignIn if self.nobody_signed_in() => "mu needs one of these before it can work.",
            _ => "",
        };
        let back = STEPS.iter().rev().find(|(t, _)| *t < s.step).map(|(t, _)| *t);
        div()
            .flex_shrink_0()
            .w_full()
            .px(px(24.))
            .py(px(18.))
            .border_t_1()
            .border_color(p.line)
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(COLUMN))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when_some(back, |d, to| {
                        d.child(self.setup_button("setup-back", ButtonVariant::Secondary, "Back", true, p).on_click(cx.listener(move |this, _, _, cx| this.setup_go(to, cx))))
                    })
                    .child(div().flex_1().min_w_0().px(px(6.)).text_size(self.fs(12.)).text_color(p.ink_3).child(note))
                    .child(
                        self.setup_button("setup-skip", ButtonVariant::Ghost, if s.again { "Close" } else { "Skip setup" }, true, p)
                            .on_click(cx.listener(|this, _, window, cx| this.close_setup(window, cx))),
                    )
                    .child(
                        self.setup_button("setup-next", if ready { ButtonVariant::Primary } else { ButtonVariant::Secondary }, label, true, p)
                            .on_click(cx.listener(|this, _, window, cx| this.setup_primary(window, cx))),
                    ),
            )
            .into_any_element()
    }

    /// A line of a step: picture, two lines of text, something on the right.
    fn setup_row(&self, id: SharedString, kind: Option<CliToolKind>, title: String, hint: AnyElement, right: AnyElement, p: &OledPalette) -> gpui_kit::Stateful<Div> {
        div()
            .id(id)
            .w_full()
            .min_h(px(60.))
            .px(px(14.))
            .py(px(10.))
            .rounded(crate::ui::palette::corner(10.))
            .border_1()
            .border_color(p.line)
            .bg(p.bg_1)
            .flex()
            .items_center()
            .gap(px(14.))
            .when_some(kind, |d, k| {
                let (path, colour) = mark(k, p);
                d.child(svg().path(path).size(px(20.)).flex_shrink_0().text_color(colour))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_size(self.fs(14.)).font_medium().text_color(p.ink_1).child(title))
                    .child(div().text_size(self.fs(12.)).text_color(p.ink_3).child(hint)),
            )
            .child(div().flex_shrink_0().child(right))
    }

    fn setup_plans(&self, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(SHOWN.map(|kind| {
                let on = self.setup.tools[at(kind)].picked;
                let (title, hint) = plan(kind);
                let tick = div()
                    .flex_shrink_0()
                    .size(px(20.))
                    .rounded(crate::ui::palette::corner(5.))
                    .border_1()
                    .border_color(if on { p.signal } else { p.ink_3 })
                    .when(on, |d| d.bg(p.ui.accent))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(on, |d| d.child(svg().path("icons/check.svg").size(px(13.)).text_color(p.ui.accent_fg)));
                let right = div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .when(self.tool_installed(kind), |d| d.child(div().text_size(self.fs(12.)).text_color(p.ink_3).child("Installed")))
                    .child(tick);
                let row = self.setup_row(format!("setup-plan-{}", at(kind)).into(), Some(kind), title.into(), hint.into_any_element(), right.into_any_element(), p);
                a11y_switch(row, p.signal, title, on, true)
                    .cursor_pointer()
                    .when(on, |d| d.border_color(p.signal))
                    .hover(|d| d.bg(p.hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let t = &mut this.setup.tools[at(kind)];
                        t.picked = !t.picked;
                        cx.notify();
                    }))
            }))
            .child(div().mt(px(6.)).text_size(self.fs(12.)).text_color(p.ink_3).child("You can add more later in Settings, under Providers."))
            .into_any_element()
    }

    fn setup_sign_in(&self, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(SHOWN.into_iter().filter(|k| self.setup.tools[at(*k)].picked).map(|kind| {
                let t = &self.setup.tools[at(kind)];
                let name = kind.npm_package().2;
                let small = |id: &'static str, label: &'static str, variant| {
                    a11y_button(
                        action_button(SharedString::from(format!("{id}-{}", at(kind))), p, variant, label, self.fs(12.5), crate::ui::palette::corner(6.)),
                        p.signal,
                        format!("{label}: {name}"),
                        true,
                    )
                    .h(px(30.))
                    .px(px(12.))
                };
                let sign_in = |label, variant| {
                    small("setup-sign", label, variant)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.setup.tools[at(kind)].opened = true;
                            this.open_cli_sign_in(kind, cx);
                        }))
                        .into_any_element()
                };
                let nothing = || div().into_any_element();
                let (hint, right) = if self.provider_cli_updating == Some(kind) {
                    let secs = self.setup.installing_since.map_or(0, |s| s.elapsed().as_secs());
                    let node = if kind != CliToolKind::Grok && crate::provider_catalog::resolve_npm_binary(None).is_none() {
                        ". Node.js comes first; Windows may ask for permission."
                    } else {
                        ""
                    };
                    (format!("Installing, {}:{:02}{node}", secs / 60, secs % 60), nothing())
                } else if self.cli_install_queue.contains(&kind) {
                    ("Installs next".to_string(), nothing())
                } else if let Some(why) = &t.failed {
                    let retry = small("setup-retry", "Try again", ButtonVariant::Secondary)
                        .when(self.installs_running(), |d| d.opacity(0.4))
                        .on_click(cx.listener(move |this, _, _, cx| this.setup_install(vec![kind], cx)));
                    (plain_failure(name, why), retry.into_any_element())
                } else if !self.tool_installed(kind) {
                    let go = small("setup-install", "Install", ButtonVariant::Primary)
                        .when(self.installs_running(), |d| d.opacity(0.4))
                        .on_click(cx.listener(move |this, _, _, cx| this.setup_install(vec![kind], cx)));
                    ("Not installed".to_string(), go.into_any_element())
                } else if t.signed_in == Some(true) {
                    let tick = div()
                        .size(px(20.))
                        .rounded_full()
                        .bg(p.signal)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(svg().path("icons/check.svg").size(px(12.)).text_color(p.signal_fg));
                    ("Signed in".to_string(), tick.into_any_element())
                } else if t.opened {
                    let what = if kind == CliToolKind::Pi { "Type /login in the window that opened" } else { "Finish in the window that opened" };
                    (what.to_string(), sign_in("Open again", ButtonVariant::Secondary))
                } else if !t.asked {
                    ("Checking\u{2026}".to_string(), nothing())
                } else {
                    let what = if t.signed_in.is_none() { "Installed. Sign in if you haven't yet" } else { "Not signed in yet" };
                    (what.to_string(), sign_in("Sign in", ButtonVariant::Primary))
                };
                let hint = div().when(t.failed.is_some(), |d| d.text_color(p.warn_fg)).child(hint).into_any_element();
                self.setup_row(format!("setup-tool-{}", at(kind)).into(), Some(kind), name.into(), hint, right, p)
            }))
            .into_any_element()
    }

    /// mu in small, in the look that is chosen now.
    fn setup_preview(&self, short: bool, p: &OledPalette) -> AnyElement {
        let look = &self.config.appearance;
        let r = px(look.corner_style.radius_px());
        let gap = match look.density {
            UiDensity::Compact | UiDensity::Ultra => 3.,
            UiDensity::Default => 5.,
            UiDensity::Relaxed | UiDensity::Spacious => 8.,
        };
        let session = |name: &'static str, on: bool| {
            div().px(px(8.)).py(px(gap)).rounded(r).text_size(self.fs(12.)).text_color(if on { p.ink_1 } else { p.ink_3 }).when(on, |d| d.bg(p.signal_soft)).truncate().child(name)
        };
        div()
            .w_full()
            .h(px(if short { 112. } else { 136. }))
            .rounded(crate::ui::palette::corner(10.))
            .border_1()
            .border_color(p.line_strong)
            .bg(p.bg_0)
            .overflow_hidden()
            .p(px(8.))
            .flex()
            .gap(px(14.))
            .child(
                div()
                    .w(px(look.density.rail_width_px() * 0.62))
                    .flex_shrink_0()
                    .h_full()
                    .rounded(r)
                    .border_1()
                    .border_color(p.line)
                    .bg(p.panel_bg)
                    .p(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(gap - 2.))
                    .child(session("Fix the login page", true))
                    .child(session("Weekly report", false))
                    .when(!short, |d| d.child(session("Rename the shop", false))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .py(px(4.))
                    .pr(px(4.))
                    .child(div().text_size(self.fs(13.)).text_color(p.ink_1).child("The login page works again."))
                    .child(div().mt(px(gap)).text_size(self.fs(12.)).text_color(p.ink_2).child("One check was missing. The tests pass."))
                    .child(div().flex_1())
                    .child(
                        div()
                            .w_full()
                            .pl(px(12.))
                            .pr(px(6.))
                            .py(px(gap + 1.))
                            .rounded(r)
                            .border_1()
                            .border_color(p.signal)
                            .bg(p.bg_1)
                            .flex()
                            .items_center()
                            .child(div().flex_1().min_w_0().truncate().text_size(self.fs(12.)).text_color(p.ink_3).child("What next?"))
                            .child(
                                div().size(px(22.)).rounded(r).bg(p.ui.accent).flex().items_center().justify_center().child(svg().path("icons/arrow-up.svg").size(px(12.)).text_color(p.ui.accent_fg)),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// A setting's name with its choices joined together on the right, as in Settings.
    fn setup_choice<T: Copy + PartialEq + 'static>(
        &self,
        name: &'static str,
        hint: &'static str,
        now: T,
        all: impl IntoIterator<Item = (T, &'static str)>,
        set: fn(&mut AppearanceSettings, T),
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let all: Vec<_> = all.into_iter().collect();
        let of = all.len();
        let choices = all.into_iter().enumerate().map(|(i, (value, label))| {
            let on = value == now;
            a11y_option(div().id(SharedString::from(format!("setup-{name}-{label}"))), p.signal, format!("{name}: {label}"), on, true)
                .px(px(12.))
                .py(px(6.))
                .when(i > 0, |d| d.border_l_1().border_color(p.line_strong))
                .map(|d| crate::ui::theme::segment(d, i, of))
                .bg(if on { p.bg_3 } else { p.bg_1 })
                .text_size(self.fs(12.5))
                .text_color(if on { p.ink_1 } else { p.ink_2 })
                .when(on, |d| d.font_medium())
                .cursor_pointer()
                .hover(|d| d.bg(p.hover))
                .on_click(cx.listener(move |this, _, _, cx| this.setup_restyle(cx, move |a| set(a, value))))
                .child(label)
        });
        self.setup_setting(name, hint, div().flex().rounded(crate::ui::palette::corner(7.)).border_1().border_color(p.line_strong).overflow_hidden().children(choices).into_any_element(), p)
    }

    fn setup_setting(&self, name: &'static str, hint: &'static str, right: AnyElement, p: &OledPalette) -> AnyElement {
        div()
            .w_full()
            .min_h(px(46.))
            .flex()
            .items_center()
            .gap(px(16.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_size(self.fs(13.)).font_medium().text_color(p.ink_1).child(name))
                    .child(div().text_size(self.fs(12.)).text_color(p.ink_3).child(hint)),
            )
            .child(div().flex_shrink_0().child(right))
            .into_any_element()
    }

    fn setup_look(&self, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let look = &self.config.appearance;
        let themes = SurfaceTheme::all().map(Surface::from).into_iter().chain([self.custom_surface()]).map(|theme| {
            let on = match theme {
                Surface::Custom(_) => look.custom_surface,
                t => look.surface() == t,
            };
            let mut shown = AppearanceSettings { panel_bg_hex: None, ..look.clone() };
            shown.set_surface(theme);
            let t = OledPalette::from_appearance(&shown);
            a11y_option(div().id(SharedString::from(format!("setup-theme-{}", theme.label()))), p.signal, theme.label(), on, true)
                .flex_1()
                .h(px(46.))
                .px(px(12.))
                .rounded(crate::ui::palette::corner(9.))
                .border_1()
                .border_color(if on { p.signal } else { p.line_strong })
                .bg(t.bg_0)
                .cursor_pointer()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().flex_shrink_0().w(px(14.)).h(px(26.)).rounded(crate::ui::palette::corner(4.)).border_1().border_color(t.line_strong).bg(t.bg_3))
                .child(div().text_size(self.fs(13.)).font_medium().text_color(t.ink_1).child(theme.label()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.choose_surface(theme, window, cx);
                    this.setup.cheer(960);
                }))
        });
        let swatch = |id: String, name: &'static str, colour: Rgba, on: bool| {
            a11y_option(div().id(SharedString::from(id)), p.ink_1, name, on, true)
                .size(px(28.))
                .rounded_full()
                .border_2()
                .border_color(if on { p.ink_1 } else { p.bg_0 })
                .p(px(2.))
                .cursor_pointer()
                .child(div().size_full().rounded_full().border_1().border_color(p.line_strong).bg(colour))
        };
        let accents = ACCENT_PRESETS.into_iter().map(|(name, hex)| {
            let c = OledPalette::from_appearance(&AppearanceSettings { accent_hex: hex.into(), ..look.clone() }).signal;
            swatch(format!("setup-accent-{name}"), name, c, look.accent_hex.eq_ignore_ascii_case(hex)).on_click(cx.listener(move |this, _, window, cx| {
                this.accent_hex_input.update(cx, |s, cx| s.set_value(hex, window, cx));
                this.setup_restyle(cx, move |a| a.accent_hex = hex.into())
            }))
        });
        let panels = std::iter::once(("Same as the theme", None)).chain(panel_presets(look.surface().is_light()).into_iter().map(|(n, h)| (n, Some(h)))).map(|(name, hex)| {
            let c = OledPalette::from_appearance(&AppearanceSettings { panel_bg_hex: hex.map(str::to_string), ..look.clone() }).panel_bg;
            swatch(format!("setup-panel-{name}"), name, c, look.panel_bg_hex.as_deref() == hex).on_click(cx.listener(move |this, _, window, cx| {
                this.setup_restyle(cx, move |a| a.panel_bg_hex = hex.map(str::to_string));
                let look = this.config.appearance.clone();
                this.panel_color.show(&look, window, cx);
            }))
        });
        let hex = div().w(px(104.)).child(self.render_dialog_input(&self.accent_hex_input, true, false, true, p, cx));
        div()
            .flex()
            .flex_col()
            .child(div().mb(px(8.)).flex().gap(px(8.)).children(themes))
            .children(self.render_background_picker(p, true, cx).map(|picker| div().my(px(8.)).child(picker)))
            .child(self.setup_setting(
                "Accent color",
                "Pick one, or type any hex code",
                div().flex().items_center().gap(px(4.)).children(accents).child(div().w(px(6.))).child(hex).into_any_element(),
                p,
            ))
            .child(self.setup_setting("Panel color", "Behind the side panels", div().flex().gap(px(4.)).children(panels).into_any_element(), p))
            .child(self.setup_choice(
                "Text scale",
                "The size of text in the interface and chat",
                look.font_scale,
                FontScale::all().map(|v| (v, v.label())),
                |a, v| a.font_scale = v,
                p,
                cx,
            ))
            .child(self.setup_choice("Layout density", "Sidebar width and spacing", look.density, UiDensity::all().map(|v| (v, v.label())), |a, v| a.density = v, p, cx))
            .child(self.setup_choice(
                "Corner radius",
                "How round rows, buttons and panels are",
                look.corner_style,
                CornerStyle::all().map(|v| (v, v.label())),
                |a, v| a.corner_style = v,
                p,
                cx,
            ))
            .child(self.setup_choice(
                "Animation",
                "Fluid is smooth. Instant doesn't move at all",
                look.animation_feel,
                [(AnimationFeel::Instant, "Instant"), (AnimationFeel::Fluid, "Fluid")],
                |a, v| a.animation_feel = v,
                p,
                cx,
            ))
            .into_any_element()
    }

    fn setup_restyle(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut AppearanceSettings)) {
        change(&mut self.config.appearance);
        let _ = self.save_config();
        self.setup.cheer(960);
        cx.notify();
    }

    fn setup_extras(&self, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        use crate::backend::computer_use;
        let control = self.config.safety.computer_use_enabled;
        let phone = self.config.remote.enabled;
        let control_hint = match &self.status_notice {
            Some(why) if !control && why.starts_with("Computer use stayed off") => why.clone(),
            _ if control && computer_use::driver_installed() => "On. Agents ask you before they first touch each app.".into(),
            _ if control => format!("Downloading its driver, {} MB. You can carry on.", computer_use::DRIVER_DOWNLOAD_MB),
            _ => format!("Agents can click and type in your Windows apps while you keep using your mouse. They ask before each app. {} MB download.", computer_use::DRIVER_DOWNLOAD_MB),
        };
        let row = |id: &'static str, title: &'static str, hint: String, toggle: AnyElement| self.setup_row(id.into(), None, title.into(), hint.into_any_element(), toggle, p);
        let codes = phone.then(|| {
            let code = |qr: Option<Div>, title: &'static str, line: String| {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().text_size(self.fs(13.)).font_medium().text_color(p.ink_1).child(title))
                    .child(div().min_h(self.fs(38.)).text_size(self.fs(12.)).text_color(p.ink_3).child(line))
                    .child(match qr {
                        Some(qr) => div().size(px(210.)).rounded(crate::ui::palette::corner(8.)).bg(rgb(0xffffff)).flex().items_center().justify_center().child(qr),
                        None => div().size(px(210.)).rounded(crate::ui::palette::corner(8.)).bg(p.bg_2),
                    })
            };
            let (app_qr, app_line) = match &self.phone_app {
                first_run::PhoneApp::Ready { qr_size, qr_cells, .. } => (first_run::qr_tile(*qr_size, qr_cells), "Scan it with your phone's camera, then open the downloaded file."),
                first_run::PhoneApp::Unchecked | first_run::PhoneApp::Checking => (None, "Looking for the latest version\u{2026}"),
                _ => (None, "Couldn't find the download. Settings, Phone app has it once you're online."),
            };
            let st = &self.remote_status;
            div()
                .w_full()
                .px(px(14.))
                .py(px(8.))
                .flex()
                .gap(px(20.))
                .child(code(app_qr, "1. Get the app", app_line.into()))
                .child(code(
                    first_run::qr_tile(st.qr_size, &st.qr_cells),
                    "2. Pair your phone",
                    st.error.clone().unwrap_or_else(|| "Scan it in the app. A new code comes every 5 minutes.".into()),
                ))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(self.setup.tools[at(CliToolKind::Claude)].picked, |d| {
                let lean = self.config.providers.claude_lean_mode;
                let hint = if !self.active_runs.is_empty() {
                    "You can change this once your agents finish."
                } else if lean {
                    "Recommended. Faster answers that use less of your plan. Turn it off if you added your own skills or MCP servers to Claude."
                } else {
                    "Off. Claude also loads your own skills, helpers and MCP servers, which uses more of your plan."
                };
                d.child(row(
                    "setup-lean",
                    "Lean Claude",
                    format!("{hint} The switch is also in the message box."),
                    self.render_toggle_switch("setup-lean-toggle", "Lean Claude", lean, cx.listener(|this, _, _, cx| this.toggle_lean_claude(cx))),
                ))
            })
            .child(row(
                "setup-control",
                "Computer use",
                control_hint,
                self.render_toggle_switch(
                    "setup-control-toggle",
                    "Computer use",
                    control,
                    cx.listener(|this, _, _, cx| {
                        this.toggle_computer_use(cx);
                        if this.config.safety.computer_use_enabled {
                            this.setup.cheer(1300);
                        }
                    }),
                ),
            ))
            .child(row(
                "setup-neko",
                "Neko on your desktop",
                "This cat, outside mu. Ask it to do things on your PC, now or on a schedule. It shows you its plan first.".into(),
                self.render_toggle_switch(
                    "setup-neko-toggle",
                    "Neko on your desktop",
                    self.bots.cfg.on,
                    cx.listener(|this, _, _, cx| {
                        this.bots.cfg.on = !this.bots.cfg.on;
                        this.bots_changed(cx);
                        if this.bots.cfg.on {
                            this.setup.cheer(1300);
                        }
                    }),
                ),
            ))
            .child(row(
                "setup-phone",
                "Phone app",
                "Follow your sessions and answer them from an Android phone, end-to-end encrypted.".into(),
                self.render_toggle_switch(
                    "setup-phone-toggle",
                    "Phone app",
                    phone,
                    cx.listener(|this, _, _, cx| {
                        this.toggle_remote_server(cx);
                        if this.config.remote.enabled {
                            this.setup.cheer(1300);
                            this.setup.show_codes = 3;
                        }
                    }),
                ),
            ))
            .children(codes)
            .into_any_element()
    }

    fn setup_start(&self, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let s = &self.setup;
        let row = |id: &'static str, icon: &'static str, title: &'static str, hint: String, on: bool| {
            let dot = div()
                .size(px(20.))
                .rounded_full()
                .border_1()
                .border_color(if on { p.signal } else { p.ink_3 })
                .flex()
                .items_center()
                .justify_center()
                .when(on, |d| d.child(div().size(px(10.)).rounded_full().bg(p.signal)));
            let hint = div().truncate().child(hint).into_any_element();
            let title_row = self.setup_row(id.into(), None, title.into(), hint, div().flex().items_center().gap(px(14.)).child(svg().path(icon).size(px(18.)).text_color(p.ink_3)).child(dot).into_any_element(), p);
            a11y_option(title_row, p.signal, title, on, true).cursor_pointer().min_h(px(76.)).when(on, |d| d.border_color(p.signal)).hover(|d| d.bg(p.hover))
        };
        let folder = s.folder.as_ref().map_or("Pick a folder with your code, or an empty one for something new.".to_string(), |f| f.display().to_string());
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(row("setup-project", "icons/folder.svg", "Work on a project", folder, !s.chat).on_click(cx.listener(|this, _, _, cx| {
                this.setup.chat = false;
                this.pick_setup_folder(cx);
                cx.notify();
            })))
            .child(
                row("setup-chat", "icons/chat.svg", "Just chat", "One model with web search. It can't see your files or run commands.".into(), s.chat).on_click(cx.listener(|this, _, _, cx| {
                    this.setup.chat = true;
                    cx.notify();
                })),
            )
            .into_any_element()
    }

    /// From the installs: which tool is being installed now, or why one stopped.
    pub(super) fn note_setup_install(&mut self, kind: CliToolKind, failed: Option<String>) {
        self.setup.installing_since = Some(Instant::now());
        let t = &mut self.setup.tools[at(kind)];
        t.asked = false;
        t.signed_in = None;
        t.failed = failed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_is_offered_once() {
        for k in CLI_KINDS {
            assert_eq!(SHOWN.iter().filter(|s| **s == k).count(), 1);
            assert_eq!(CLI_KINDS[at(k)], k);
        }
    }

    #[test]
    fn the_button_says_what_it_installs() {
        assert_eq!([0, 1, 3].map(install_label), ["Continue", "Install 1 tool", "Install 3 tools"]);
    }

    #[test]
    fn panel_tints_are_readable_on_their_themes() {
        for theme in SurfaceTheme::all() {
            for (name, hex) in panel_presets(theme.is_light()) {
                let p = OledPalette::from_appearance(&AppearanceSettings { theme, panel_bg_hex: Some(hex.into()), ..Default::default() });
                assert_ne!(p.panel_bg, p.bg_0, "{name} on {theme:?} falls back to the theme");
            }
        }
    }

    #[test]
    fn stops_are_in_walking_order() {
        assert!(STEPS.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(STEPS.iter().enumerate().all(|(i, s)| s.0 as usize == i));
    }
}
