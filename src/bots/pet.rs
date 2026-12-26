//! What the user sees of the bots: the cat floating over the desktop, its speech bubble, and the
//! small panel to talk to it. Plain Win32 and GDI, so an idle bot costs a few megabytes and next to
//! no processor time.

use super::job::{Job, State};
use super::run::{self, Press, World, change, world};
use super::{link, sprite};
use std::cell::RefCell;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCWSTR, w};

const PET: PCWSTR = w!("mu-bot-pet");
const BUBBLE: PCWSTR = w!("mu-bot-bubble");
const PANEL: PCWSTR = w!("mu-bot-panel");
const POKED: u32 = WM_APP + 2;
const TICK: usize = 1;
const EDIT_ID: usize = 100;
const FIRST_BUTTON: usize = 101;
/// Height of the panel's header: face, name and close button share its middle line.
const HEAD: i32 = 60;
/// Nothing going on for this long: the cat lies down.
const TIRED: Duration = Duration::from_secs(120);

// ---------------------------------------------------------------- state

struct Pet {
    bot: String,
    win: HWND,
    bubble: HWND,
    at: (i32, i32),
    anim: &'static str,
    frame: usize,
    due: Instant,
    /// A short animation of its own (yawn, wash, pet) that ends by itself.
    aside: Option<(&'static str, usize)>,
    /// Bubble text now on screen.
    said: String,
    mood_since: Instant,
    drag: Option<Drag>,
    stroke: Stroke,
    hover: bool,
}

struct Drag {
    from: POINT,
    at: (i32, i32),
    moved: bool,
}

#[derive(Default)]
struct Stroke {
    x: i32,
    dir: i32,
    turns: u32,
    since: Option<Instant>,
}

struct Panel {
    win: HWND,
    edit: HWND,
    buttons: [HWND; 3],
    bot: String,
    job: Option<String>,
    scroll: i32,
    height: i32,
    /// Where each job card was painted, for clicks.
    cards: Vec<(RECT, String)>,
    actions: Vec<(String, Do)>,
    /// The face beside its name.
    face: (&'static str, usize),
}

#[derive(Clone, PartialEq)]
enum Do {
    Press(Press),
    Open(String),
}

#[derive(Default)]
struct Ui {
    main: HWND,
    pets: Vec<Pet>,
    panel: Option<Panel>,
    hidden: bool,
    checked: Option<Instant>,
    awake: bool,
    wake_at: i64,
    wake_timer: HANDLE,
    fonts: Vec<(i32, i32, HFONT)>,
    edit_brush: HBRUSH,
    chance: u32,
}

thread_local! { static UI: RefCell<Ui> = RefCell::default(); }

/// Short borrows only: Windows calls back into the window procedures from many functions.
fn ui<R>(f: impl FnOnce(&mut Ui) -> R) -> R {
    UI.with(|u| f(&mut u.borrow_mut()))
}

// ---------------------------------------------------------------- colours and text

#[derive(Clone, Copy)]
struct Theme {
    bg: u32,
    raised: u32,
    line: u32,
    ink: u32,
    soft: u32,
    faint: u32,
    accent: u32,
    on_accent: u32,
}

fn theme() -> Theme {
    let (light, accent) = { let w = world(); (w.mu.light, if w.mu.accent == 0 { 0xf75275 } else { w.mu.accent }) };
    let lum = |c: u32| {
        let f = |v: u32| { let v = f64::from(v & 255) / 255.0; if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } };
        0.2126 * f(c >> 16) + 0.7152 * f(c >> 8) + 0.0722 * f(c)
    };
    let on_accent = if lum(accent) > 0.179 { 0x121216 } else { 0xffffff };
    if light {
        Theme { bg: 0xfaf8f4, raised: 0xeeeae2, line: 0xd0cbc0, ink: 0x161618, soft: 0x464549, faint: 0x636267, accent, on_accent }
    } else {
        Theme { bg: 0x111115, raised: 0x1e1e24, line: 0x363640, ink: 0xf3f2ee, soft: 0xbdbab3, faint: 0x939089, accent, on_accent }
    }
}

fn cref(rgb: u32) -> COLORREF {
    COLORREF((rgb & 255) << 16 | (rgb & 0xff00) | (rgb >> 16 & 255))
}

fn font(px: i32, weight: i32) -> HFONT {
    ui(|u| {
        if let Some((.., f)) = u.fonts.iter().find(|(p, w, _)| *p == px && *w == weight) {
            return *f;
        }
        // SAFETY: a plain font request; the handle is kept for the life of the process.
        let f = unsafe {
            CreateFontW(-px, 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, FONT_QUALITY(CLEARTYPE_NATURAL_QUALITY as u8), 0, w!("Inter"))
        };
        u.fonts.push((px, weight, f));
        f
    })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// Draws (or only measures) wrapped text; returns its height.
fn text(dc: HDC, s: &str, r: RECT, f: HFONT, rgb: u32, how: DRAW_TEXT_FORMAT) -> i32 {
    let mut t = wide(s);
    let mut r = r;
    // SAFETY: `dc` is live and `t`, `r` outlive the call.
    unsafe {
        let old = SelectObject(dc, f.into());
        SetTextColor(dc, cref(rgb));
        SetBkMode(dc, TRANSPARENT);
        let h = DrawTextW(dc, &mut t, &mut r, how | DT_NOPREFIX);
        SelectObject(dc, old);
        if how.contains(DT_CALCRECT) { r.bottom - r.top } else { h }
    }
}

fn text_width(dc: HDC, s: &str, f: HFONT, max: i32) -> (i32, i32) {
    let mut t = wide(s);
    let mut r = RECT { right: max, ..Default::default() };
    // SAFETY: as in `text`.
    unsafe {
        let old = SelectObject(dc, f.into());
        DrawTextW(dc, &mut t, &mut r, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
        SelectObject(dc, old);
    }
    (r.right, r.bottom)
}

fn fill(dc: HDC, r: RECT, rgb: u32) {
    // SAFETY: the brush lives for the call only.
    unsafe {
        let b = CreateSolidBrush(cref(rgb));
        FillRect(dc, &r, b);
        let _ = DeleteObject(b.into());
    }
}

fn rounded(dc: HDC, r: RECT, radius: i32, rgb: u32, line: Option<u32>) {
    // SAFETY: both objects are put back and deleted before returning.
    unsafe {
        let b = CreateSolidBrush(cref(rgb));
        let p = CreatePen(PS_SOLID, 1, cref(line.unwrap_or(rgb)));
        let (ob, op) = (SelectObject(dc, b.into()), SelectObject(dc, p.into()));
        let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, radius * 2, radius * 2);
        SelectObject(dc, ob);
        SelectObject(dc, op);
        let _ = DeleteObject(b.into());
        let _ = DeleteObject(p.into());
    }
}

/// Small pixel pictures, in the cat's own style.
fn stamp(dc: HDC, rows: &[&str], x: i32, y: i32, unit: i32, rgb: u32) {
    for (j, row) in rows.iter().enumerate() {
        for (i, c) in row.bytes().enumerate() {
            if c != b'.' {
                let (l, t) = (x + i as i32 * unit, y + j as i32 * unit);
                fill(dc, RECT { left: l, top: t, right: l + unit, bottom: t + unit }, rgb);
            }
        }
    }
}
const TICKED: &[&str] = &[".....", "....#", "#..#.", ".##..", "....."];
const NOW: &[&str] = &[".###.", "#####", "#####", "#####", ".###."];
const LATER: &[&str] = &[".###.", "#...#", "#...#", "#...#", ".###."];
const CROSS: &[&str] = &["#...#", ".#.#.", "..#..", ".#.#.", "#...#"];

// ---------------------------------------------------------------- see-through windows

/// Paints a window with per-pixel transparency. `draw` gets premultiplied 0xAARRGGBB pixels.
fn paint_layered(win: HWND, at: (i32, i32), size: (i32, i32), draw: impl FnOnce(HDC, &mut [u32])) {
    // SAFETY: every GDI object made here is released here, and `bits` stays valid until the bitmap is deleted.
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.0,
                biHeight: -size.1,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        if let Ok(bmp) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(dc, bmp.into());
            draw(dc, std::slice::from_raw_parts_mut(bits as *mut u32, (size.0 * size.1) as usize));
            let _ = GdiFlush();
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
            let _ = UpdateLayeredWindow(
                win, Some(screen), Some(&POINT { x: at.0, y: at.1 }), Some(&SIZE { cx: size.0, cy: size.1 }),
                Some(dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA,
            );
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
        }
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
    }
}

fn dpi(win: HWND) -> i32 {
    // SAFETY: no pointers involved.
    (unsafe { GetDpiForWindow(win) }).max(96) as i32
}

/// Screen pixels per drawn pixel.
fn unit(win: HWND) -> i32 {
    (dpi(win) * 3 + 48) / 96
}

fn pet_size(win: HWND) -> (i32, i32) {
    (sprite::CAT.w as i32 * unit(win), sprite::CAT.h as i32 * unit(win))
}

fn draw_pet(win: HWND, at: (i32, i32), coat: &str, anim: &str, frame: usize) {
    let u = unit(win) as usize;
    let (_, px) = sprite::CAT.frame(anim, frame);
    let w = sprite::CAT.w;
    paint_layered(win, at, pet_size(win), |_, out| {
        for (i, c) in px.iter().enumerate() {
            let Some(rgb) = sprite::colour(coat, *c) else { continue };
            for y in 0..u {
                let from = ((i / w) * u + y) * w * u + (i % w) * u;
                out[from..from + u].fill(0xff00_0000 | rgb);
            }
        }
    });
}

fn draw_bubble(pet: HWND, win: HWND, at: (i32, i32), said: &str) {
    if said.is_empty() {
        // SAFETY: a window of this thread.
        let _ = unsafe { ShowWindow(win, SW_HIDE) };
        return;
    }
    let (t, u, d) = (theme(), unit(pet), dpi(pet));
    let s = |v: i32| v * d / 96;
    let f = font(s(13), 500);
    let said: String = if said.chars().count() > 130 { said.chars().take(129).chain(['…']).collect() } else { said.to_string() };
    // SAFETY: the screen DC is only used for measuring.
    let (tw, th) = unsafe {
        let dc = GetDC(None);
        let r = text_width(dc, &said, f, s(230));
        ReleaseDC(None, dc);
        r
    };
    let (px, py) = (s(12), s(8));
    // Whole drawn pixels, so the steps in the corners stay even.
    let snap = |v: i32| (v + u - 1) / u * u;
    let (w, h, tail) = (snap(tw + px * 2), snap(th + py * 2), 3 * u);
    let (pw, _) = pet_size(pet);
    let area = work_area(pet);
    let x = (at.0 + pw / 2 - w / 2).clamp(area.left, (area.right - w).max(area.left));
    let head = at.1 + 7 * u;
    let above = head - h - tail >= area.top;
    let y = if above { head - h - tail } else { at.1 + pet_size(pet).1 };
    let nose = (at.0 + pw / 2 - x).clamp(4 * u, w - 4 * u) / u * u;
    paint_layered(win, (x, y), (w, h + tail), |dc, out| {
        let mut block = |bx: i32, by: i32, bw: i32, bh: i32, rgb: u32| {
            for yy in by.max(0)..(by + bh).min(h + tail) {
                let row = (yy * w) as usize;
                out[row + bx.max(0) as usize..row + (bx + bw).min(w) as usize].fill(0xff00_0000 | rgb);
            }
        };
        let top = if above { 0 } else { tail };
        let edge = t.line;
        block(2 * u, top, w - 4 * u, h, edge);
        block(u, top + u, w - 2 * u, h - 2 * u, edge);
        block(0, top + 2 * u, w, h - 4 * u, edge);
        block(2 * u, top + u, w - 4 * u, h - 2 * u, t.bg);
        block(u, top + 2 * u, w - 2 * u, h - 4 * u, t.bg);
        for i in 0..3 {
            let y = if above { h - u + i * u } else { tail - i * u };
            block(nose - (3 - i) * u, y, (6 - 2 * i) * u, u, edge);
            block(nose - (2 - i) * u, y, (4 - 2 * i) * u, u, t.bg);
        }
        text(dc, &said, RECT { left: px, top: top + py, right: w - px + 2, bottom: top + h }, f, t.ink, DT_WORDBREAK);
        // SAFETY: waits for the text above to land in `out`.
        let _ = unsafe { GdiFlush() };
        // GDI text clears the opacity of what it touches.
        for y in top + py..top + h - py + 1 {
            for v in &mut out[(y * w + px) as usize..(y * w + w - px + 2) as usize] {
                *v |= 0xff00_0000;
            }
        }
    });
    // SAFETY: a window of this thread.
    let _ = unsafe { ShowWindow(win, SW_SHOWNOACTIVATE) };
}

fn work_area(win: HWND) -> RECT {
    // SAFETY: `mi` has its size set as required.
    unsafe {
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(win, MONITOR_DEFAULTTONEAREST), &mut mi);
        mi.rcWork
    }
}

fn on_screen(win: HWND, at: (i32, i32)) -> (i32, i32) {
    let (w, h) = pet_size(win);
    // SAFETY: as in `work_area`; the point decides which screen it belongs to.
    let a = unsafe {
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: at.0 + w / 2, y: at.1 + h / 2 }, MONITOR_DEFAULTTONEAREST), &mut mi);
        mi.rcWork
    };
    (at.0.clamp(a.left, (a.right - w).max(a.left)), at.1.clamp(a.top, (a.bottom - h).max(a.top)))
}

// ---------------------------------------------------------------- what the cat shows

struct Mood {
    anim: &'static str,
    say: String,
    /// Whether something is going on; otherwise it may fall asleep.
    busy: bool,
}

fn mood(w: &World, bot: &str) -> Mood {
    let m = |anim, say: &str, busy| Mood { anim, say: say.to_string(), busy };
    if w.thinking.contains(bot) {
        return m("work", "Thinking…", true);
    }
    let mut jobs: Vec<&Job> = w.saved.jobs.iter().filter(|j| j.bot == bot).collect();
    jobs.reverse();
    if let Some(j) = jobs.iter().find(|j| j.state == State::NeedsYou) {
        return m("ask", &format!("{}: {}", j.title, j.note), true);
    }
    if let Some(j) = jobs.iter().find(|j| j.state == State::Draft) {
        return m("ask", &format!("OK to start? {}", j.title), true);
    }
    let first = w.cfg.bots.first().is_some_and(|b| b.id == bot);
    let asks = w.mu.sessions.iter().find(|s| first && s.state == "asks");
    if let Some(s) = asks.filter(|_| run::mu_is_up()) {
        return m("ask", &format!("“{}” needs you", s.title), true);
    }
    if let Some(n) = w.news.as_ref().filter(|n| n.bot == bot || (n.bot.is_empty() && first)) {
        return m(if n.good { "done" } else { "sad" }, &n.text, true);
    }
    if let Some(j) = jobs.iter().find(|j| j.state == State::Running) {
        let watching = j.steps.get(j.at).is_none_or(|s| s.action.is_wait() || s.action == super::job::Action::SleepPc || j.begun && matches!(s.action, super::job::Action::Ask { .. }));
        let note = if j.note.is_empty() { &j.title } else { &j.note };
        return m(if watching { "watch" } else { "work" }, note, true);
    }
    let going = w.mu.sessions.iter().filter(|s| first && s.state == "working").count();
    if going > 0 && run::mu_is_up() {
        return m("watch", &if going == 1 { "1 session is working".to_string() } else { format!("{going} sessions are working") }, true);
    }
    m("idle", "", false)
}

/// Advances every animation that is due, repaints what changed and sets the timer for the next one.
fn tick() {
    let now = Instant::now();
    if ui(|u| u.checked.is_none_or(|c| now - c > Duration::from_secs(4))) {
        ui(|u| u.checked = Some(now));
        run::start_due();
        // SAFETY: no pointers beyond the returned value.
        let state = unsafe { SHQueryUserNotificationState() }.unwrap_or(QUNS_ACCEPTS_NOTIFICATIONS);
        let hide = std::env::var_os("MU_BOTS_TEST").is_none() && matches!(state, QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE | QUNS_NOT_PRESENT);
        if ui(|u| std::mem::replace(&mut u.hidden, hide)) != hide {
            for (win, bubble) in ui(|u| u.pets.iter().map(|p| (p.win, p.bubble)).collect::<Vec<_>>()) {
                // SAFETY: windows of this thread.
                unsafe {
                    let _ = ShowWindow(win, if hide { SW_HIDE } else { SW_SHOWNOACTIVATE });
                    if hide { let _ = ShowWindow(bubble, SW_HIDE); }
                }
            }
            ui(|u| u.pets.iter_mut().for_each(|p| { p.due = now; p.said.clear() }));
        }
    }
    if ui(|u| u.hidden) {
        set_timer(4000);
        return;
    }
    let still = !animations_on();
    let panel_bot = ui(|u| u.panel.as_ref().map(|p| p.bot.clone()));
    let mut wait = Duration::from_secs(4);
    if let Some(bot) = panel_bot.as_ref().filter(|_| !still) {
        static OPENED: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
        let (face, next) = if world().thinking.contains(bot) { sprite::play(&["watch"], OPENED.elapsed()) } else { sprite::at_rest(OPENED.elapsed(), 0) };
        wait = wait.min(next);
        if let Some(win) = ui(|u| u.panel.as_mut().and_then(|p| (std::mem::replace(&mut p.face, face) != face).then_some(p.win))) {
            let head = RECT { left: 0, top: 0, right: 80 * dpi(win) / 96, bottom: HEAD * dpi(win) / 96 };
            // SAFETY: a window of this thread.
            let _ = unsafe { InvalidateRect(Some(win), Some(&head), false) };
        }
    }
    let count = ui(|u| u.pets.len());
    for i in 0..count {
        let bot = ui(|u| u.pets[i].bot.clone());
        let (mood, coat) = {
            let w = world();
            (mood(&w, &bot), w.cfg.bots.iter().find(|b| b.id == bot).map_or(String::new(), |b| b.coat.clone()))
        };
        let quiet_watch = mood.say.ends_with("working") && mood.anim == "watch" && !mood.say.contains(':');
        let (paint, bubble) = ui(|u| {
            u.chance = u.chance.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let roll = u.chance >> 16;
            let p = &mut u.pets[i];
            if mood.busy {
                p.mood_since = if p.anim == mood.anim { p.mood_since } else { now };
            }
            let anim = if p.drag.as_ref().is_some_and(|d| d.moved) {
                "drag"
            } else if mood.anim == "done" && now - p.mood_since > Duration::from_secs(8) {
                "idle"
            } else if !mood.busy && now - p.mood_since > TIRED && !p.hover {
                "sleep"
            } else {
                mood.anim
            };
            let mut paint = None;
            if p.anim != anim && p.aside.is_none() {
                p.anim = anim;
                p.frame = 0;
                if mood.busy || anim == "drag" { p.mood_since = now }
                p.due = now;
            }
            if p.drag.as_ref().is_some_and(|d| d.moved) && p.aside.take().is_some() {
                p.due = now;
            }
            if p.due <= now {
                let (name, frame) = match &mut p.aside {
                    Some((name, f)) => {
                        let (n, at) = (*name, *f);
                        *f += 1;
                        if *f >= sprite::CAT.len(n) { p.aside = None }
                        (n, at)
                    }
                    None => {
                        let at = p.frame;
                        p.frame = if still { at } else { (at + 1) % sprite::CAT.len(p.anim) };
                        if p.frame == 0 && p.anim == "idle" && !still && roll % 5 == 0 {
                            p.aside = Some((if roll % 2 == 0 { "wash" } else { "yawn" }, 0));
                        }
                        (p.anim, at)
                    }
                };
                let ms = if still { 4000 } else { sprite::CAT.frame(name, frame).0 };
                p.due = now + Duration::from_millis(u64::from(ms));
                paint = Some((p.win, p.at, name, frame));
            }
            wait = wait.min(p.due.saturating_duration_since(now));
            // Beside its open panel the bubble would only repeat what is written there.
            let say = if panel_bot.as_deref() == Some(&p.bot) || (quiet_watch && !p.hover) || p.anim == "drag" { String::new() } else { mood.say };
            let bubble = (say != p.said).then(|| {
                p.said = say.clone();
                (p.win, p.bubble, p.at, say)
            });
            (paint, bubble)
        });
        if let Some((win, at, name, frame)) = paint {
            draw_pet(win, at, &coat, name, frame);
        }
        if let Some((win, b, at, say)) = bubble {
            draw_bubble(win, b, at, &say);
        }
    }
    set_timer(wait.as_millis().max(30) as u32);
}

fn set_timer(ms: u32) {
    let main = ui(|u| u.main);
    // SAFETY: the timer belongs to this thread's own window.
    unsafe { SetTimer(Some(main), TICK, ms, None) };
}

fn animations_on() -> bool {
    let mut on = BOOL(1);
    // SAFETY: the call writes one BOOL.
    let _ = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    on.as_bool()
}

/// The PC stays awake while a job runs, and wakes up for the next routine.
fn hold_awake() {
    let (busy, next) = {
        let w = world();
        (w.saved.jobs.iter().any(|j| j.state == State::Running), w.saved.jobs.iter().filter(|j| j.state == State::Scheduled).filter_map(|j| j.next).min())
    };
    if ui(|u| std::mem::replace(&mut u.awake, busy)) != busy {
        // SAFETY: no pointers involved.
        unsafe { SetThreadExecutionState(if busy { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS }) };
    }
    let at = next.map_or(0, |n| n.timestamp());
    if ui(|u| std::mem::replace(&mut u.wake_at, at)) != at {
        let timer = ui(|u| u.wake_timer);
        // SAFETY: the timer handle lives as long as the process; the due time is only read.
        unsafe {
            if at == 0 {
                let _ = CancelWaitableTimer(timer);
            } else {
                let due = (at + 11_644_473_600) * 10_000_000;
                let _ = SetWaitableTimer(timer, &due, 0, None, None, true);
            }
        }
    }
}

// ---------------------------------------------------------------- the panel

fn focus_job(w: &World, bot: &str, chosen: Option<&str>) -> Option<Job> {
    let mine: Vec<&Job> = w.saved.jobs.iter().filter(|j| j.bot == bot).collect();
    if let Some(j) = mine.iter().find(|j| Some(j.id.as_str()) == chosen) {
        return Some((*j).clone());
    }
    [State::Draft, State::NeedsYou, State::Running, State::Scheduled]
        .iter()
        .find_map(|s| mine.iter().rev().find(|j| j.state == *s))
        .or(mine.last())
        .map(|j| (*j).clone())
}

/// Whether a step can take something away. Said out loud before the user approves it.
fn dangerous(a: &super::job::Action) -> bool {
    matches!(a, super::job::Action::Run { command, .. } if crate::backend::policy::is_dangerous(command))
}

fn actions(job: Option<&Job>) -> Vec<(String, Do)> {
    let Some(j) = job else { return vec![] };
    let stop = format!("Stop “{}”", j.title);
    let start = if j.steps.iter().any(|s| dangerous(&s.action)) { "Run it anyway" } else if j.is_routine() { "Start routine" } else { "Start" };
    let mut a = match j.state {
        State::Draft => vec![(start, Do::Press(Press::Start)), ("Not now", Do::Press(Press::Remove))],
        State::NeedsYou => vec![("Try again", Do::Press(Press::Again)), ("Skip step", Do::Press(Press::Skip)), ("Stop", Do::Press(Press::Stop))],
        State::Running => vec![(stop.as_str(), Do::Press(Press::Stop))],
        State::Scheduled => vec![("Run now", Do::Press(Press::RunNow)), ("Remove", Do::Press(Press::Remove))],
        _ => vec![("Clear", Do::Press(Press::Remove))],
    };
    if a.len() < 3 && !j.session.is_empty() {
        a.push(("Open in mu", Do::Open(j.session.clone())));
    }
    a.into_iter().map(|(label, act)| (label.to_string(), act)).collect()
}

fn state_line(j: &Job) -> String {
    match j.state {
        State::Draft if j.is_routine() => format!("{}. Waiting for your OK", j.when()),
        State::Draft => "Waiting for your OK".into(),
        State::Scheduled => {
            let next = j.next.map_or(String::new(), |n| format!(", next {}", n.format("%a %H:%M")));
            format!("{}{next}", j.when())
        }
        State::Running => if j.note.is_empty() { "Running".into() } else { j.note.clone() },
        State::NeedsYou => j.note.clone(),
        State::Done => if j.note.is_empty() { "Done".into() } else { format!("Done. {}", j.note) },
        State::Failed => format!("Didn't work out. {}", j.note),
        State::Stopped => "Stopped".into(),
    }
}

fn open_panel(bot: &str) {
    if let Some((win, same)) = ui(|u| u.panel.as_ref().map(|p| (p.win, p.bot == bot))) {
        // SAFETY: a window of this thread.
        let _ = unsafe { DestroyWindow(win) };
        if same {
            return;
        }
    }
    change(|w| w.news = None);
    let Some(pet) = ui(|u| u.pets.iter().find(|p| p.bot == bot).map(|p| (p.win, p.at))) else { return };
    let d = dpi(pet.0);
    let s = |v: i32| v * d / 96;
    let area = work_area(pet.0);
    let (w, h) = (s(380), s(520).min(area.bottom - area.top - s(16)));
    let (pw, ph) = pet_size(pet.0);
    let left = pet.1.0 - w - s(8);
    let x = if left >= area.left { left } else { (pet.1.0 + pw + s(8)).min(area.right - w) };
    let y = (pet.1.1 + ph - h).clamp(area.top + s(8), (area.bottom - h - s(8)).max(area.top + s(8)));
    let name = world().cfg.bots.iter().find(|b| b.id == bot).map_or(String::new(), |b| b.name.clone());
    let t = theme();
    // SAFETY: standard window and control creation on this thread; all strings outlive the calls.
    unsafe {
        let module = GetModuleHandleW(None).unwrap_or_default();
        let Ok(win) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_CONTROLPARENT, PANEL, &HSTRING::from(name), WS_POPUP | WS_CLIPCHILDREN, x, y, w, h, None, None, Some(module.into()), None,
        ) else { return };
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(win, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as *const _, 4);
        let line = cref(t.line);
        let _ = DwmSetWindowAttribute(win, DWMWA_BORDER_COLOR, &line as *const _ as *const _, 4);
        let child = |class: PCWSTR, title: PCWSTR, style: i32, id: usize| {
            CreateWindowExW(WINDOW_EX_STYLE(0), class, title, WS_CHILD | WS_TABSTOP | WINDOW_STYLE(style as u32), 0, 0, 0, 0, Some(win), Some(HMENU(id as *mut _)), Some(module.into()), None).unwrap_or_default()
        };
        let edit = child(w!("EDIT"), w!(""), ES_MULTILINE | ES_AUTOVSCROLL, EDIT_ID);
        let buttons = [0, 1, 2].map(|i| child(w!("BUTTON"), w!(""), BS_OWNERDRAW, FIRST_BUTTON + i));
        SendMessageW(edit, WM_SETFONT, Some(WPARAM(font(s(14), 400).0 as usize)), Some(LPARAM(0)));
        SendMessageW(edit, EM_SETLIMITTEXT, Some(WPARAM(4000)), None);
        let _ = SetWindowSubclass(edit, Some(edit_proc), 1, 0);
        let brush = CreateSolidBrush(cref(t.raised));
        let old = ui(|u| {
            u.panel = Some(Panel { win, edit, buttons, bot: bot.into(), job: None, scroll: i32::MAX, height: 0, cards: vec![], actions: vec![], face: ("idle", 0) });
            std::mem::replace(&mut u.edit_brush, brush)
        });
        if !old.is_invalid() {
            let _ = DeleteObject(old.into());
        }
        let _ = ShowWindow(edit, SW_SHOWNA);
        lay_out();
        let _ = ShowWindow(win, SW_SHOW);
        let _ = SetForegroundWindow(win);
        let _ = SetFocus(Some(edit));
    }
}

/// Places the text box and the buttons that fit the job in view.
fn lay_out() {
    let Some((win, edit, buttons, bot, chosen, had)) = ui(|u| u.panel.as_ref().map(|p| (p.win, p.edit, p.buttons, p.bot.clone(), p.job.clone(), p.actions.clone()))) else { return };
    let job = focus_job(&world(), &bot, chosen.as_deref());
    let acts = actions(job.as_ref());
    let s = |v: i32| v * dpi(win) / 96;
    let mut r = RECT::default();
    // SAFETY: windows of this thread.
    unsafe {
        let _ = GetClientRect(win, &mut r);
        let _ = MoveWindow(edit, s(24), r.bottom - s(58), r.right - s(48), s(38), true);
        if acts != had {
            let n = acts.len() as i32;
            let each = if n > 0 { (r.right - s(32) - s(8) * (n - 1)) / n } else { 0 };
            // A keyboard user pressing the button that goes away must not lose their place.
            let lost = buttons[acts.len()..].iter().any(|b| GetFocus() == *b);
            for (i, b) in buttons.iter().enumerate() {
                match acts.get(i) {
                    Some((label, _)) => {
                        let _ = SetWindowTextW(*b, &HSTRING::from(label.as_str()));
                        let _ = MoveWindow(*b, s(16) + i as i32 * (each + s(8)), r.bottom - s(112), each, s(34), true);
                        let _ = ShowWindow(*b, SW_SHOWNA);
                        let _ = InvalidateRect(Some(*b), None, false);
                    }
                    None => { let _ = ShowWindow(*b, SW_HIDE); }
                }
            }
            if lost { let _ = SetFocus(Some(edit)); }
        }
    }
    ui(|u| if let Some(p) = u.panel.as_mut() { p.actions = acts });
    // SAFETY: as above.
    let _ = unsafe { InvalidateRect(Some(win), None, false) };
}

fn paint_panel(win: HWND) {
    let Some((bot, chosen, scroll, has_buttons)) = ui(|u| u.panel.as_ref().map(|p| (p.bot.clone(), p.job.clone(), p.scroll, !p.actions.is_empty()))) else { return };
    let t = theme();
    let d = dpi(win);
    let s = |v: i32| v * d / 96;
    let (name, coat, chat, jobs, thinking, focus) = {
        let w = world();
        let b = w.cfg.bots.iter().find(|b| b.id == bot).cloned().unwrap_or_default();
        let chat: Vec<_> = w.saved.chat.iter().filter(|c| c.bot == bot).cloned().collect();
        let focus = focus_job(&w, &bot, chosen.as_deref()).map(|j| j.id);
        let jobs: Vec<_> = w.saved.jobs.iter().filter(|j| j.bot == bot).map(|j| (j.clone(), j.steps.iter().map(|s| s.action.describe(&|id| w.title_of(id))).collect::<Vec<_>>())).collect();
        (b.name, b.coat, chat, jobs, w.thinking.contains(&bot), focus)
    };
    // SAFETY: every object made here is released here.
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let screen = BeginPaint(win, &mut ps);
        let mut r = RECT::default();
        let _ = GetClientRect(win, &mut r);
        let dc = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, r.right, r.bottom);
        let old = SelectObject(dc, bmp.into());
        fill(dc, r, t.bg);

        // The conversation, then the jobs.
        let (top, bottom) = (s(HEAD), r.bottom - s(if has_buttons { 122 } else { 78 }));
        let (left, right) = (s(16), r.right - s(16));
        let (body, small, bold) = (font(s(14), 400), font(s(12), 400), font(s(14), 600));
        let row = text_width(dc, "x", small, 999).1;
        let wrap = DT_WORDBREAK | DT_EDITCONTROL;
        let mut cards = vec![];
        let mut run = |dc: HDC, y0: i32, draw: bool, cards: &mut Vec<(RECT, String)>| -> i32 {
            let mut y = y0;
            let how = if draw { wrap } else { wrap | DT_CALCRECT };
            for c in &chat[chat.len().saturating_sub(40)..] {
                if c.mine {
                    let (w, h) = text_width(dc, &c.text, body, right - left - s(72));
                    let bx = RECT { left: right - w - s(24), top: y, right, bottom: y + h + s(14) };
                    if draw {
                        rounded(dc, bx, s(10), t.raised, None);
                        text(dc, &c.text, RECT { left: bx.left + s(12), top: y + s(7), right: right - s(10), bottom: bx.bottom }, body, t.ink, wrap);
                    }
                    y = bx.bottom + s(12);
                } else {
                    y += text(dc, &c.text, RECT { left, top: y, right: right - s(24), bottom: 1 << 20 }, body, t.ink, how) + s(14);
                }
            }
            if thinking {
                y += text(dc, "Thinking…", RECT { left, top: y, right, bottom: 1 << 20 }, body, t.faint, how) + s(14);
            }
            for (j, steps) in &jobs {
                let open = focus.as_deref() == Some(&j.id);
                let from = y;
                let mut inner = |y: i32, draw: bool| -> i32 {
                    let how = if draw { wrap } else { wrap | DT_CALCRECT };
                    let (l, rr) = (left + s(14), right - s(14));
                    let mut y = y + s(11);
                    y += text(dc, &j.title, RECT { left: l, top: y, right: rr, bottom: 1 << 20 }, bold, t.ink, how) + s(2);
                    let alert = matches!(j.state, State::NeedsYou | State::Failed);
                    y += text(dc, &state_line(j), RECT { left: l, top: y, right: rr, bottom: 1 << 20 }, small, if alert { t.ink } else { t.faint }, how);
                    if open {
                        y += s(8);
                        for (i, step) in steps.iter().enumerate() {
                            let live = matches!(j.state, State::Running | State::NeedsYou);
                            let (icon, ic, ink) = if j.state == State::Done || (live && i < j.at) {
                                (TICKED, t.soft, t.faint)
                            } else if live && i == j.at {
                                (if j.state == State::NeedsYou { CROSS } else { NOW }, t.accent, t.ink)
                            } else {
                                (LATER, t.faint, t.soft)
                            };
                            let danger = dangerous(&j.steps[i].action);
                            let mut h = 0;
                            if danger {
                                h = text(dc, "Careful: this can delete or overwrite things for good.", RECT { left: l + s(22), top: y, right: rr, bottom: 1 << 20 }, small, t.accent, how);
                            }
                            h += text(dc, step, RECT { left: l + s(22), top: y + h, right: rr, bottom: 1 << 20 }, small, if danger { t.ink } else { ink }, how);
                            if draw {
                                let u = s(2).max(1);
                                stamp(dc, icon, l, y + (row - 5 * u) / 2, u, ic);
                            }
                            y += h + s(6);
                        }
                        y -= s(4);
                    }
                    y + s(11)
                };
                let end = inner(y, false);
                let card = RECT { left, top: from, right, bottom: end };
                if draw {
                    rounded(dc, card, s(10), t.raised, Some(if open { t.line } else { t.raised }));
                    inner(y, true);
                    cards.push((card, j.id.clone()));
                }
                y = end + s(8);
            }
            y - y0
        };
        let height = run(dc, 0, false, &mut vec![]);
        let most = (height - (bottom - top)).max(0);
        let scroll = scroll.clamp(0, most);
        let _ = SaveDC(dc);
        IntersectClipRect(dc, 0, top, r.right, bottom);
        run(dc, top - scroll, true, &mut cards);
        if most > 0 {
            let track = bottom - top;
            let bar = (track * track / height).max(s(24));
            let y = top + (track - bar) * scroll / most;
            rounded(dc, RECT { left: r.right - s(7), top: y, right: r.right - s(3), bottom: y + bar }, s(2), t.line, None);
        }
        let _ = RestoreDC(dc, -1);

        // Its face and name.
        let (u, mid) = (s(2).max(1), s(HEAD) / 2);
        let (anim, frame) = ui(|u| u.panel.as_ref().map(|p| p.face)).unwrap_or(("idle", 0));
        let (from, rows) = sprite::CAT.face(anim, frame);
        for (y, row) in rows.iter().enumerate() {
            for (x, letter) in row.iter().enumerate() {
                if let Some(rgb) = sprite::colour(&coat, *letter) {
                    let (l, tp) = (s(16) + x as i32 * u, mid - 9 * u + (y + from - sprite::HEAD_TOP) as i32 * u);
                    fill(dc, RECT { left: l, top: tp, right: l + u, bottom: tp + u }, rgb);
                }
            }
        }
        text(dc, &name, RECT { left: s(28) + 20 * u, top: mid - s(14), right: r.right - s(48), bottom: mid + s(14) }, font(s(16), 600), t.ink, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
        stamp(dc, CROSS, r.right - s(16) - 5 * u, mid - 5 * u / 2, u, t.faint);
        rounded(dc, RECT { left: s(12), top: r.bottom - s(68), right: r.right - s(12), bottom: r.bottom - s(12) }, s(10), t.raised, Some(t.line));

        let _ = BitBlt(screen, 0, 0, r.right, r.bottom, Some(dc), 0, 0, SRCCOPY);
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        let _ = EndPaint(win, &ps);
        ui(|u| {
            if let Some(p) = u.panel.as_mut() {
                p.cards = cards;
                p.height = height;
                // At the end it stays at the end when something is added.
                p.scroll = if scroll == most { i32::MAX } else { scroll };
            }
        });
    }
}

fn scroll_by(win: HWND, by: i32) {
    ui(|u| {
        if let Some(p) = u.panel.as_mut() {
            let mut r = RECT::default();
            // SAFETY: a window of this thread.
            let _ = unsafe { GetClientRect(win, &mut r) };
            let s = |v: i32| v * dpi(win) / 96;
            let room = r.bottom - s(if p.actions.is_empty() { 78 } else { 122 }) - s(HEAD);
            let most = (p.height - room).max(0);
            p.scroll = (p.scroll.min(most) + by).clamp(0, most);
        }
    });
    // SAFETY: as above.
    let _ = unsafe { InvalidateRect(Some(win), None, false) };
}

fn send_text() {
    let Some((edit, bot)) = ui(|u| u.panel.as_ref().map(|p| (p.edit, p.bot.clone()))) else { return };
    // SAFETY: the buffer is as long as the length passed with it.
    let said = unsafe {
        let mut buf = vec![0u16; GetWindowTextLengthW(edit) as usize + 1];
        let n = GetWindowTextW(edit, &mut buf);
        String::from_utf16_lossy(&buf[..n as usize]).trim().to_string()
    };
    if said.is_empty() || world().thinking.contains(&bot) {
        return;
    }
    // SAFETY: a control of this thread.
    let _ = unsafe { SetWindowTextW(edit, w!("")) };
    ui(|u| if let Some(p) = u.panel.as_mut() { p.scroll = i32::MAX; p.job = None });
    run::hear_user(&bot, &said);
}

fn show_mu(session: String) {
    if !run::mu_is_up() {
        std::thread::spawn(run::open_mu);
        return;
    }
    // SAFETY: plain lookups; this process was just clicked, so it may pass the right to come forward on.
    unsafe {
        if let Some(h) = link::find(link::MU) {
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
        }
    }
    std::thread::spawn(move || link::tell_mu(&serde_json::json!({"op": "show", "session": session})));
}

fn click_button(i: usize) {
    let Some((act, job)) = ui(|u| {
        let p = u.panel.as_ref()?;
        Some((p.actions.get(i)?.1.clone(), focus_job(&world(), &p.bot, p.job.as_deref())?.id))
    }) else { return };
    match act {
        Do::Press(what) => run::press(&job, what),
        Do::Open(session) => show_mu(session),
    }
}

unsafe extern "system" fn edit_proc(win: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    // A box with several lines keeps Enter to itself: it never reaches the panel as a command.
    if msg == WM_KEYDOWN && wp.0 == 0x0D {
        send_text();
        return LRESULT(0);
    }
    // SAFETY: passes the message on unchanged.
    let r = unsafe { DefSubclassProc(win, msg, wp, lp) };
    // SAFETY: a control of this thread.
    unsafe {
        if msg == WM_PAINT && GetWindowTextLengthW(win) == 0 {
            let dc = GetDC(Some(win));
            let mut rc = RECT::default();
            // Where typed text goes, and clear of the cursor.
            SendMessageW(win, EM_GETRECT, None, Some(LPARAM(&mut rc as *mut _ as isize)));
            rc.left += 3 * dpi(win) / 96;
            text(dc, "Tell me what to look after…", rc, font(14 * dpi(win) / 96, 400), theme().faint, DT_SINGLELINE);
            ReleaseDC(Some(win), dc);
        }
        if matches!(msg, WM_CHAR | WM_SETTEXT | WM_PASTE) {
            let _ = InvalidateRect(Some(win), None, true);
        }
    }
    r
}

unsafe extern "system" fn panel_proc(win: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let point = || ((lp.0 & 0xffff) as i16 as i32, (lp.0 >> 16 & 0xffff) as i16 as i32);
    let s = |v: i32| v * dpi(win) / 96;
    match msg {
        WM_PAINT => paint_panel(win),
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEWHEEL => scroll_by(win, -((wp.0 >> 16) as i16 as i32) * s(60) / 120),
        WM_COMMAND => match (wp.0 & 0xffff, wp.0 >> 16 & 0xffff) {
            (2, _) => { // Esc
                // SAFETY: a window of this thread.
                let _ = unsafe { DestroyWindow(win) };
            }
            (id, 0) if (FIRST_BUTTON..FIRST_BUTTON + 3).contains(&id) => click_button(id - FIRST_BUTTON),
            _ => {}
        },
        WM_LBUTTONDOWN => {
            let (x, y) = point();
            let mut r = RECT::default();
            // SAFETY: a window of this thread.
            unsafe {
                let _ = GetClientRect(win, &mut r);
                if y < s(HEAD) && x > r.right - s(44) {
                    let _ = DestroyWindow(win);
                } else if y < s(HEAD) {
                    let _ = ReleaseCapture();
                    SendMessageW(win, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
                } else {
                    let hit = ui(|u| {
                        let p = u.panel.as_mut()?;
                        let id = p.cards.iter().find(|(c, _)| x >= c.left && x < c.right && y >= c.top && y < c.bottom)?.1.clone();
                        p.job = Some(id);
                        Some(())
                    });
                    if hit.is_some() { lay_out() }
                }
            }
        }
        WM_SETCURSOR => {
            let mut at = POINT::default();
            // SAFETY: standard cursor handling.
            unsafe {
                let _ = GetCursorPos(&mut at);
                let _ = ScreenToClient(win, &mut at);
                let mut r = RECT::default();
                let _ = GetClientRect(win, &mut r);
                let over = at.y < s(HEAD) && at.x > r.right - s(44)
                    || ui(|u| u.panel.as_ref().is_some_and(|p| p.cards.len() > 1 && at.y > s(HEAD) && p.cards.iter().any(|(c, _)| at.x >= c.left && at.x < c.right && at.y >= c.top && at.y < c.bottom)));
                if over && HWND(wp.0 as *mut _) == win {
                    SetCursor(LoadCursorW(None, IDC_HAND).ok());
                    return LRESULT(1);
                }
                return DefWindowProcW(win, msg, wp, lp);
            }
        }
        WM_CTLCOLOREDIT => {
            let t = theme();
            // SAFETY: Windows passes the control's DC in `wp`.
            unsafe {
                SetTextColor(HDC(wp.0 as *mut _), cref(t.ink));
                SetBkColor(HDC(wp.0 as *mut _), cref(t.raised));
            }
            return LRESULT(ui(|u| u.edit_brush).0 as isize);
        }
        WM_DRAWITEM => {
            let t = theme();
            // SAFETY: Windows passes a valid DRAWITEMSTRUCT for the length of the message.
            let di = unsafe { &*(lp.0 as *const DRAWITEMSTRUCT) };
            let first = di.CtlID as usize == FIRST_BUTTON;
            let label = ui(|u| u.panel.as_ref().and_then(|p| p.actions.get((di.CtlID as usize).wrapping_sub(FIRST_BUTTON)).map(|a| a.0.clone())));
            let main = first && matches!(label.as_deref(), Some("Start" | "Start routine" | "Try again"));
            let (bg, ink) = if main { (t.accent, t.on_accent) } else { (t.raised, t.ink) };
            fill(di.hDC, di.rcItem, t.bg);
            let focus = di.itemState.0 & ODS_FOCUS.0 != 0;
            rounded(di.hDC, di.rcItem, s(8), bg, Some(if focus { t.ink } else if main { t.accent } else { t.line }));
            let mut r = di.rcItem;
            r.top += i32::from(di.itemState.0 & ODS_SELECTED.0 != 0);
            (r.left, r.right) = (r.left + s(10), r.right - s(10));
            text(di.hDC, label.as_deref().unwrap_or(""), r, font(s(13), 600), ink, DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS);
            return LRESULT(1);
        }
        WM_DESTROY => {
            ui(|u| u.panel = None);
            poke();
        }
        // SAFETY: unchanged message for the default handler.
        _ => return unsafe { DefWindowProcW(win, msg, wp, lp) },
    }
    LRESULT(0)
}

// ---------------------------------------------------------------- the cat's window

fn place(i: usize, at: (i32, i32)) {
    let (win, bubble, said) = ui(|u| {
        let p = &mut u.pets[i];
        p.at = at;
        (p.win, p.bubble, p.said.clone())
    });
    // SAFETY: windows of this thread.
    let _ = unsafe { SetWindowPos(win, Some(HWND_TOPMOST), at.0, at.1, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE) };
    if !said.is_empty() {
        draw_bubble(win, bubble, at, &said);
    }
}

fn menu(win: HWND, bot: &str) {
    let name = world().cfg.bots.iter().find(|b| b.id == bot).map_or("the bot".into(), |b| b.name.clone());
    // SAFETY: the menu is created, shown and destroyed here.
    let pick = unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(m, MF_STRING, 1, &HSTRING::from(format!("Talk to {name}")));
        let _ = AppendMenuW(m, MF_STRING, 2, w!("Open mu"));
        let _ = AppendMenuW(m, MF_STRING, 3, w!("Back to the corner"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(m, MF_STRING, 4, w!("Close until mu starts again"));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let _ = SetForegroundWindow(win);
        let r = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY, at.x, at.y, None, win, None);
        let _ = DestroyMenu(m);
        r.0
    };
    match pick {
        1 => open_panel(bot),
        2 => show_mu(String::new()),
        3 => {
            if let Some(i) = ui(|u| u.pets.iter().position(|p| p.bot == bot)) {
                let at = corner(win, i as i32);
                change(|w| w.saved.at.insert(bot.to_string(), at));
                place(i, at);
            }
        }
        // SAFETY: no pointers involved.
        4 => unsafe { PostQuitMessage(0) },
        _ => {}
    }
}

fn corner(win: HWND, i: i32) -> (i32, i32) {
    let mut r = RECT::default();
    // SAFETY: the call fills one RECT.
    let _ = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    let (w, h) = pet_size(win);
    (r.right - (w + 8) * (i + 1), r.bottom - h)
}

unsafe extern "system" fn pet_proc(win: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Not while the windows are still being made.
    let Some((i, bot)) = UI.with(|u| u.try_borrow().ok().and_then(|u| u.pets.iter().position(|p| p.win == win || p.bubble == win).map(|i| (i, u.pets[i].bot.clone())))) else {
        // SAFETY: unchanged message for the default handler.
        return unsafe { DefWindowProcW(win, msg, wp, lp) };
    };
    let is_pet = ui(|u| u.pets[i].win == win);
    let mut at = POINT::default();
    // SAFETY: the call fills one POINT.
    let _ = unsafe { GetCursorPos(&mut at) };
    match msg {
        WM_LBUTTONDOWN if is_pet => {
            // SAFETY: a window of this thread.
            unsafe { SetCapture(win) };
            ui(|u| { let p = &mut u.pets[i]; p.drag = Some(Drag { from: at, at: p.at, moved: false }) });
        }
        WM_MOUSEMOVE if is_pet => {
            let step = ui(|u| {
                let p = &mut u.pets[i];
                if !std::mem::replace(&mut p.hover, true) { p.due = Instant::now(); p.mood_since = Instant::now(); }
                if let Some(d) = p.drag.as_mut() {
                    let by = (at.x - d.from.x, at.y - d.from.y);
                    d.moved |= by.0.abs() + by.1.abs() > 5;
                    return d.moved.then_some((d.at.0 + by.0, d.at.1 + by.1));
                }
                // Stroking: back and forth over the cat a few times.
                let dir = (at.x - p.stroke.x).signum();
                if (at.x - p.stroke.x).abs() >= 6 {
                    if dir == -p.stroke.dir { p.stroke.turns += 1; p.stroke.since.get_or_insert(Instant::now()); }
                    p.stroke.dir = dir;
                    p.stroke.x = at.x;
                }
                if p.stroke.since.is_some_and(|s| s.elapsed() > Duration::from_secs(2)) { p.stroke = Stroke { x: at.x, dir, ..Default::default() } }
                if p.stroke.turns >= 4 {
                    p.stroke = Stroke::default();
                    p.aside = Some(("pet", 0));
                    p.due = Instant::now();
                }
                None
            });
            // SAFETY: the struct has its size set as required.
            unsafe {
                let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: win, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut t);
            }
            if let Some(to) = step { place(i, to) }
            tick();
        }
        WM_MOUSELEAVE => {
            ui(|u| { let p = &mut u.pets[i]; p.hover = false; p.stroke = Stroke::default(); p.mood_since = Instant::now() });
            tick();
        }
        WM_LBUTTONUP => {
            let drag = ui(|u| u.pets[i].drag.take());
            // SAFETY: gives back the capture taken above.
            let _ = unsafe { ReleaseCapture() };
            match drag {
                Some(d) if d.moved => {
                    let to = on_screen(win, ui(|u| u.pets[i].at));
                    change(|w| w.saved.at.insert(bot, to));
                    place(i, to);
                }
                Some(_) => open_panel(&bot),
                // The bubble: straight to the session it is about, otherwise to the panel.
                None if !is_pet => {
                    let session = {
                        let w = world();
                        let own = w.saved.jobs.iter().any(|j| j.bot == bot && matches!(j.state, State::NeedsYou | State::Draft));
                        let asks = w.mu.sessions.iter().find(|s| s.state == "asks").map(|s| s.id.clone());
                        if own { None } else { asks.or_else(|| w.news.as_ref().map(|n| n.session.clone()).filter(|s| !s.is_empty())) }
                    };
                    match session {
                        Some(s) => { change(|w| w.news = None); show_mu(s) }
                        None => open_panel(&bot),
                    }
                }
                None => {}
            }
            tick();
        }
        WM_RBUTTONUP => menu(win, &bot),
        WM_DPICHANGED => { ui(|u| u.pets[i].due = Instant::now()); tick() }
        // SAFETY: unchanged message for the default handler.
        _ => return unsafe { DefWindowProcW(win, msg, wp, lp) },
    }
    LRESULT(0)
}

/// Makes the windows match the list of bots.
fn show_bots() {
    let cfg = super::load_config();
    let orphans = {
        let mut w = world();
        w.cfg = cfg.clone();
        w.saved.jobs.iter().any(|j| j.live() && !cfg.bots.iter().any(|b| b.id == j.bot))
    };
    if orphans {
        change(|w| {
            for j in w.saved.jobs.iter_mut().filter(|j| j.live() && !cfg.bots.iter().any(|b| b.id == j.bot)) {
                j.state = State::Stopped;
            }
        });
    }
    let gone: Vec<(HWND, HWND)> = ui(|u| {
        let out = u.pets.iter().filter(|p| !cfg.bots.iter().any(|b| b.id == p.bot)).map(|p| (p.win, p.bubble)).collect();
        u.pets.retain(|p| cfg.bots.iter().any(|b| b.id == p.bot));
        out
    });
    // SAFETY: windows of this thread; class names are static.
    unsafe {
        for (a, b) in gone {
            let _ = DestroyWindow(b);
            let _ = DestroyWindow(a);
        }
        let module = GetModuleHandleW(None).unwrap_or_default();
        for (i, b) in cfg.bots.iter().enumerate() {
            if ui(|u| u.pets.iter().any(|p| p.bot == b.id)) {
                continue;
            }
            let make = |class, title: &str| {
                CreateWindowExW(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class, &HSTRING::from(title), WS_POPUP, 0, 0, 1, 1, None, None, Some(module.into()), None).unwrap_or_default()
            };
            let (win, bubble) = (make(PET, &b.name), make(BUBBLE, ""));
            let at = world().saved.at.get(&b.id).copied().unwrap_or_else(|| corner(win, i as i32));
            // The window has to be on its screen before its size can follow that screen's scale.
            let _ = SetWindowPos(win, Some(HWND_TOPMOST), at.0, at.1, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
            let at = on_screen(win, at);
            let now = Instant::now();
            ui(|u| {
                u.pets.push(Pet { bot: b.id.clone(), win, bubble, at, anim: "idle", frame: 0, due: now, aside: None, said: String::new(), mood_since: now, drag: None, stroke: Stroke::default(), hover: false })
            });
            let _ = ShowWindow(win, SW_SHOWNOACTIVATE);
        }
    }
    ui(|u| u.pets.iter_mut().for_each(|p| p.due = Instant::now()));
    poke();
}

/// Asks the window thread to look at the world again. From any thread.
fn poke() {
    if let Some(h) = link::find(link::BOTS) {
        // SAFETY: a message without pointers.
        let _ = unsafe { PostMessageW(Some(h), POKED, WPARAM(0), LPARAM(0)) };
    }
}

unsafe extern "system" fn main_proc(win: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => tick(),
        POKED => {
            // Many changes can arrive at once; look once.
            let mut m = MSG::default();
            // SAFETY: only takes this window's own messages off the queue.
            while unsafe { PeekMessageW(&mut m, Some(win), POKED, POKED, PM_REMOVE) }.as_bool() {
                // "Close" comes through whatever is asked for. It belongs to the main loop.
                if m.message == WM_QUIT {
                    // SAFETY: a plain number.
                    unsafe { PostQuitMessage(0) };
                    return LRESULT(0);
                }
            }
            hold_awake();
            lay_out();
            tick();
        }
        WM_COPYDATA => {
            // SAFETY: this is a WM_COPYDATA message.
            let Some(v) = (unsafe { link::read(lp) }) else { return LRESULT(0) };
            match v["op"].as_str() {
                // Answer first, act after: the sender is waiting.
                // SAFETY: a message without pointers.
                Some("quit") => unsafe { PostQuitMessage(0) },
                Some("restart") => {
                    let _ = std::process::Command::new(super::exe()).args([super::FLAG, "--after", &std::process::id().to_string()]).spawn();
                    // SAFETY: as above.
                    unsafe { PostQuitMessage(0) };
                }
                Some("reload") => {
                    show_bots();
                    run::take_prepared_job();
                }
                Some("talk") => {
                    // SAFETY: answers the message being handled.
                    let _ = unsafe { ReplyMessage(LRESULT(1)) };
                    open_panel(v["bot"].as_str().unwrap_or_default());
                }
                _ => run::hear_mu(&v),
            }
            return LRESULT(1);
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            for i in 0..ui(|u| u.pets.len()) {
                let (w, at) = ui(|u| (u.pets[i].win, u.pets[i].at));
                let to = on_screen(w, at);
                if to != at { place(i, to) }
                ui(|u| u.pets[i].due = Instant::now());
            }
            tick();
        }
        WM_POWERBROADCAST => {
            ui(|u| u.checked = None);
            tick();
            return LRESULT(1);
        }
        // SAFETY: unchanged message for the default handler.
        _ => return unsafe { DefWindowProcW(win, msg, wp, lp) },
    }
    LRESULT(0)
}

/// The whole bots process.
pub fn run() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pid) = args.iter().position(|a| a == "--after").and_then(|i| args.get(i + 1)?.parse().ok()) {
        // SAFETY: waits for the process this one replaces, then closes the handle.
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                WaitForSingleObject(h, 10_000);
                let _ = CloseHandle(h);
            }
        }
    }
    if link::find(link::BOTS).is_some() {
        return;
    }
    for left in [super::exe().with_extension("old"), super::old_exe(), super::old_exe().with_extension("old")] {
        let _ = std::fs::remove_file(left);
    }
    // SAFETY: standard start of a window program; strings and procedures are static.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let module = GetModuleHandleW(None).unwrap_or_default();
        let hand = LoadCursorW(None, IDC_HAND).unwrap_or_default();
        let arrow = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let class = |name, proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT, cursor, style| {
            RegisterClassW(&WNDCLASSW { style, lpfnWndProc: Some(proc), hInstance: module.into(), lpszClassName: name, hCursor: cursor, ..Default::default() });
        };
        class(link::BOTS, main_proc, arrow, WNDCLASS_STYLES(0));
        class(PET, pet_proc, hand, WNDCLASS_STYLES(0));
        class(BUBBLE, pet_proc, hand, WNDCLASS_STYLES(0));
        class(PANEL, panel_proc, arrow, CS_DROPSHADOW);
        let Ok(main) = CreateWindowExW(WS_EX_TOOLWINDOW, link::BOTS, &link::window_name(), WS_POPUP, 0, 0, 0, 0, None, None, Some(module.into()), None) else { return };
        ui(|u| {
            u.main = main;
            u.chance = std::process::id();
            u.wake_timer = CreateWaitableTimerW(None, false, None).unwrap_or_default();
        });
        // mu's own typeface; Windows falls back to one of its own if this fails.
        let inter = &crate::ui::assets::fonts()[0];
        let mut added = 0;
        AddFontMemResourceEx(inter.as_ptr() as *const _, inter.len() as u32, None, &mut added);
        world().saved = super::load_saved();
        let _ = run::POKE.set(poke);
        show_bots();
        run::take_prepared_job();
        run::resume();
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let panel = ui(|u| u.panel.as_ref().map(|p| p.win));
            if panel.is_some_and(|p| IsDialogMessageW(p, &m).as_bool()) {
                continue;
            }
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}
