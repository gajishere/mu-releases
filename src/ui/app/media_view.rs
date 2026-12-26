//! Pictures and videos inside the conversation: the picture cache, the one video that can play,
//! and the large view over the app. What may be opened is decided in `crate::media`.
//!
//! A playing video (and a moving GIF) is drawn in a live slot, so its frames wake only the live
//! layer. Each drawn frame marks itself; one that is no longer drawn (scrolled away, another
//! session, window hidden) stops.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Bounds, ClipboardItem, Context, Corners, ElementId, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, Length, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, ParentElement as _, Pixels,
    RenderImage, SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, canvas,
    component::text::TextView, div, img, point, px, size, svg,
};
use image::{Frame, RgbaImage};

use super::MuApp;
use crate::config::AnimationFeel;
use crate::media::{self, Kind, Piece, Shown, Source};
use crate::ui::a11y::a11y_button;
use crate::ui::live_layer::{self, above_live, cover};
use crate::ui::palette::OledPalette;
use crate::video::{self, Video};

/// Decoded pictures kept; the oldest go first.
const CACHE_BYTES: usize = 128 * 1024 * 1024;
/// Largest inline size, in logical pixels.
pub(super) const INLINE: (f32, f32) = (640.0, 420.0);
const CELL: (f32, f32) = (260.0, 190.0);
pub(super) const THUMB: (f32, f32) = (160.0, 120.0);
const VIEWER_KEY: &str = "viewer";

struct Picture {
    image: Arc<RenderImage>,
    natural: (u32, u32),
    seconds: Option<f64>,
    bytes: usize,
}

enum Entry {
    Loading,
    Ready { picture: Rc<Picture>, used: u64 },
    Failed { gone: bool, at: Instant },
}

/// Path and the pixel box it was decoded for.
type Key = (PathBuf, u32, u32);

#[derive(Clone)]
struct Item {
    path: PathBuf,
    name: String,
}

struct Viewer {
    items: Rc<Vec<Item>>,
    index: usize,
    /// The inline place a video was playing in before the large view took it.
    came_from: Option<SharedString>,
}

/// What the player's drawing closures share with it.
struct PlayerView {
    video: Video,
    frame: RefCell<Option<Arc<RenderImage>>>,
    /// Frames delivered since one was last drawn.
    unpainted: Cell<u32>,
    asked: Cell<(u32, u32)>,
    track: Cell<Bounds<Pixels>>,
}

struct Player {
    serial: u64,
    /// Which place on screen shows it.
    key: SharedString,
    path: PathBuf,
    view: Rc<PlayerView>,
    was_playing: bool,
}

#[derive(Default)]
pub(super) struct MediaState {
    cache: HashMap<Key, Entry>,
    sizes: HashMap<PathBuf, (u32, u32)>,
    clock: u64,
    bytes: usize,
    /// Part of the transcript's cache signature: bumped whenever something it shows changed.
    pub(super) generation: u64,
    player: Option<Player>,
    serial: u64,
    muted: bool,
    viewer: Option<Viewer>,
    focus: Option<FocusHandle>,
    /// The frame before the current one: a scene still on screen may use it.
    retired: Option<Arc<RenderImage>>,
    gif_seen: Rc<Cell<Option<Instant>>>,
    gif_running: bool,
    scale: f32,
}

fn render_image(pixels: video::Pixels) -> Option<Arc<RenderImage>> {
    let data = RgbaImage::from_raw(pixels.width, pixels.height, pixels.data)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(data)])))
}

/// Gives the textures back once the current update is over: inside a click or a draw, `drop_image`
/// does not reach the window that is being updated.
pub(super) fn free_pictures(images: impl IntoIterator<Item = Arc<RenderImage>>, cx: &mut App) {
    for image in images {
        cx.defer(move |cx| cx.drop_image(image, None));
    }
}

fn load(path: &Path, max: (u32, u32)) -> Result<Picture, bool> {
    // One decode at a time: a large photo briefly needs its full size in memory.
    static DECODING: Mutex<()> = Mutex::new(());
    let _one = DECODING.lock();
    let gone = |e: media::CheckError| e == media::CheckError::Missing;
    if media::kind_of(path) == Some(Kind::Video) {
        media::check(path).map_err(gone)?;
        // No thumbnail is not a verdict: a plain dark frame stands in, and playing decides.
        let dark = video::Pixels { width: 16, height: 9, data: [0, 0, 0, 255].repeat(16 * 9) };
        let (pixels, seconds) = video::poster(path, max.0, max.1).unwrap_or((dark, None));
        let natural = (pixels.width, pixels.height);
        let bytes = pixels.data.len();
        return Ok(Picture { image: render_image(pixels).ok_or(false)?, natural, seconds, bytes });
    }
    let decoded = media::decode(path, max.0, max.1).map_err(gone)?;
    let bytes = decoded.frames.iter().map(|f| f.buffer().len()).sum();
    Ok(Picture { image: Arc::new(RenderImage::new(decoded.frames)), natural: decoded.natural, seconds: None, bytes })
}

/// `natural` fitted inside `max`, keeping its shape; `grow` also enlarges it.
fn fitted(natural: (u32, u32), max: (f32, f32), grow: bool) -> (f32, f32) {
    let (w, h) = (natural.0.max(1) as f32, natural.1.max(1) as f32);
    let scale = (max.0 / w).min(max.1 / h);
    let scale = if grow { scale } else { scale.min(1.0) };
    ((w * scale).max(24.0), (h * scale).max(24.0))
}

fn contain(bounds: Bounds<Pixels>, image: &RenderImage) -> Bounds<Pixels> {
    let s = image.size(0);
    let (iw, ih) = (i32::from(s.width).max(1) as f32, i32::from(s.height).max(1) as f32);
    let scale = (f32::from(bounds.size.width) / iw).min(f32::from(bounds.size.height) / ih);
    let (w, h) = (px(iw * scale), px(ih * scale));
    Bounds::new(
        point(bounds.origin.x + (bounds.size.width - w) / 2., bounds.origin.y + (bounds.size.height - h) / 2.),
        size(w, h),
    )
}

fn draw(bounds: Bounds<Pixels>, image: &Arc<RenderImage>, frame: usize, window: &mut Window) {
    let placed = contain(bounds, image);
    let _ = window.paint_image(placed, placed, Corners::all(px(8.)), image.clone(), frame, false);
}

fn painted_now(image: Arc<RenderImage>) -> impl IntoElement {
    canvas(|_, _, _| (), move |bounds, _, window, _| draw(bounds, &image, 0, window)).size_full()
}

fn timecode(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// A box `w` wide that narrows with the column and keeps its shape.
fn frame_box(w: f32, h: f32) -> gpui_kit::Div {
    div().relative().w(px(w)).max_w_full().aspect_ratio(w / h).flex_shrink_0()
}

/// Dark screenshots on a dark page need an edge, or they read as part of the app.
fn edge(p: &OledPalette) -> gpui_kit::Div {
    div().absolute().inset_0().rounded(crate::ui::palette::corner(8.)).border_1().border_color(p.line)
}

/// The end of a long folder path: the start is the same for every file.
fn folder_tail(path: &Path) -> String {
    let parts: Vec<_> = path.parent().into_iter().flat_map(|d| d.components()).map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    if parts.len() > 3 { format!("…\\{}", parts[parts.len() - 2..].join("\\")) } else { path.parent().unwrap_or(path).display().to_string() }
}

fn icon(path: &'static str, p: &OledPalette) -> impl IntoElement {
    svg().path(path).size(px(13.)).flex_shrink_0().text_color(p.ink_2)
}

fn button(id: SharedString, label: &'static str, p: &OledPalette) -> gpui_kit::Stateful<gpui_kit::Div> {
    a11y_button(div().id(ElementId::Name(id)), p.signal, label, true)
        .h(px(26.))
        .min_w(px(26.))
        .px(px(6.))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(crate::ui::palette::corner(6.))
        .cursor_pointer()
        .hover(|s| s.bg(p.hover))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
}

fn note_row(glyph: &'static str, title: String, detail: String, p: &OledPalette) -> gpui_kit::Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .rounded(crate::ui::palette::corner(8.))
        .bg(p.bg_1)
        .border_1()
        .border_color(p.line)
        .text_size(crate::ui::theme::ts(12.))
        .child(icon(glyph, p))
        .child(div().flex_shrink_0().text_color(p.ink_2).child(title))
        .child(div().flex_1().min_w_0().truncate().text_color(p.ink_3).child(detail))
}

impl MuApp {
    fn media_folder(&self) -> Option<String> {
        let sess = self.active_session();
        sess.has_folder().then(|| sess.working_dir.clone())
    }

    pub(super) fn media_moves(&self) -> bool {
        self.appearance().animation_feel != AnimationFeel::Instant && !self.reduced_motion
    }

    fn media_px(&self, logical: (f32, f32)) -> (u32, u32) {
        let scale = self.media.borrow().scale.max(1.0);
        ((logical.0 * scale).ceil() as u32, (logical.1 * scale).ceil() as u32)
    }

    fn media_changed(&mut self, cx: &mut Context<Self>) {
        self.media.get_mut().generation += 1;
        cx.notify();
    }

    /// The cached picture for `path` at `logical` size, starting a background load when needed.
    /// `Err(None)`: loading. `Err(Some(gone))`: it could not be shown.
    fn media_picture(&self, path: &Path, logical: (f32, f32), cx: &mut Context<Self>) -> Result<Rc<Picture>, Option<bool>> {
        let max = self.media_px(logical);
        let key = (path.to_path_buf(), max.0, max.1);
        let mut state = self.media.borrow_mut();
        state.clock += 1;
        let now = state.clock;
        let answer = match state.cache.get_mut(&key) {
            Some(Entry::Ready { picture, used }) => {
                *used = now;
                return Ok(picture.clone());
            }
            Some(Entry::Loading) => return Err(None),
            // It may have been written since; look again now and then.
            Some(Entry::Failed { gone, at }) => {
                if at.elapsed() < Duration::from_secs(3) {
                    return Err(Some(*gone));
                }
                *at = Instant::now();
                Some(*gone)
            }
            None => {
                state.cache.insert(key.clone(), Entry::Loading);
                None
            }
        };
        drop(state);
        let rt = self.runtime.clone();
        cx.spawn(async move |weak, cx| {
            let probe = key.0.clone();
            if answer.is_none() && let Ok(Some(dims)) = rt.spawn_blocking(move || media::probe(&probe)).await {
                let _ = weak.update(cx, |this, cx| {
                    this.media.get_mut().sizes.insert(key.0.clone(), dims);
                    this.media_changed(cx);
                });
            }
            let job = key.clone();
            let loaded = rt.spawn_blocking(move || load(&job.0, (job.1, job.2))).await.unwrap_or(Err(false));
            let _ = weak.update(cx, |this, cx| this.media_loaded(key, loaded, cx));
        })
        .detach();
        Err(answer)
    }

    /// A picture cut to fill `side` (both ways); empty while it loads, an icon when it cannot be shown.
    /// `room` is the size it is decoded for.
    pub(super) fn cover_picture(&self, path: &Path, room: (f32, f32), side: Length, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        match self.media_picture(path, room, cx) {
            Ok(picture) => img(picture.image.clone())
                .size(side)
                .rounded(crate::ui::palette::corner(4.))
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            Err(None) => div().size(side).into_any_element(),
            Err(Some(_)) => {
                div().size(side).flex().items_center().justify_center().child(icon("icons/image.svg", p)).into_any_element()
            }
        }
    }

    fn media_loaded(&mut self, key: Key, loaded: Result<Picture, bool>, cx: &mut Context<Self>) {
        let state = self.media.get_mut();
        let mut dropped = Vec::new();
        match loaded {
            Ok(picture) => {
                state.sizes.insert(key.0.clone(), picture.natural);
                state.bytes += picture.bytes;
                state.clock += 1;
                let ready = Entry::Ready { picture: Rc::new(picture), used: state.clock };
                // A slow file can be loaded twice.
                if let Some(Entry::Ready { picture, .. }) = state.cache.insert(key.clone(), ready) {
                    state.bytes -= picture.bytes;
                    dropped.push(picture.image.clone());
                }
            }
            Err(gone) => {
                state.cache.insert(key.clone(), Entry::Failed { gone, at: Instant::now() });
            }
        }
        while state.bytes > CACHE_BYTES {
            let oldest = state
                .cache
                .iter()
                .filter_map(|(k, e)| match e {
                    Entry::Ready { used, .. } if *k != key => Some((*used, k.clone())),
                    _ => None,
                })
                .min();
            let Some((_, k)) = oldest else { break };
            if let Some(Entry::Ready { picture, .. }) = state.cache.remove(&k) {
                state.bytes -= picture.bytes;
                dropped.push(picture.image.clone());
            }
        }
        free_pictures(dropped, cx);
        self.media_changed(cx);
    }

    /// `mu-ctl show_media`: puts files the agent names into its session's conversation.
    pub(super) fn show_media_control(
        &mut self,
        session_id: &str,
        params: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> serde_json::Value {
        let refuse = |error: String| serde_json::json!({"ok": false, "error": error});
        let active = matches!(session_id, "active" | "default").then(|| self.active_session().id.clone());
        let sid = active.as_deref().unwrap_or(session_id);
        let Some(sess) = self.sessions.iter_mut().find(|s| s.id == sid) else {
            return refuse("Unknown session".into());
        };
        let folder = sess.has_folder().then(|| sess.working_dir.clone());
        let caption = params["caption"].as_str().map(str::trim).filter(|c| !c.is_empty()).map(|c| c.chars().take(300).collect::<String>());
        let files = match media::checked_files(params, folder.as_deref()) {
            Ok(files) => files,
            Err(error) => return refuse(error),
        };
        sess.entries.push(crate::model::FlightEntry::SystemNote {
            text: media::note_text(&files, caption.as_deref()),
            is_error: false,
        });
        sess.updated_at = chrono::Local::now();
        let (sid, shown) = (sess.id.clone(), files.len());
        self.persist_session(&sid, cx);
        self.pending_scroll_bottom = true;
        self.media_changed(cx);
        serde_json::json!({"ok": true, "shown": shown})
    }

    /// `mu-ctl make_image`: has GPT or Gemini draw a picture, shows it and answers with its path.
    pub(super) fn make_image_control(
        &mut self,
        session_id: String,
        params: serde_json::Value,
        reply: std::sync::Arc<std::sync::Mutex<Option<tokio::sync::oneshot::Sender<serde_json::Value>>>>,
        cx: &mut Context<Self>,
    ) {
        let answer = move |v: serde_json::Value| {
            if let Some(tx) = reply.lock().ok().and_then(|mut r| r.take()) {
                let _ = tx.send(v);
            }
        };
        let sid = if matches!(session_id.as_str(), "active" | "default") { self.active_session().id.clone() } else { session_id };
        let Some(sess) = self.sessions.iter().find(|s| s.id == sid) else {
            return answer(serde_json::json!({"ok": false, "error": "Unknown session"}));
        };
        let folder = sess.has_folder().then(|| sess.working_dir.clone());
        let order = match crate::pictures::order(&params, folder.as_deref()) {
            Ok(order) => order,
            Err(error) => return answer(serde_json::json!({"ok": false, "error": error})),
        };
        let job = self.runtime.spawn(crate::pictures::make(order, self.config.providers.clone()));
        cx.spawn(async move |weak, cx| {
            let made = job.await.unwrap_or_else(|e| Err(e.to_string()));
            answer(match made {
                Ok((file, maker)) => {
                    let show = serde_json::json!({"files": [file], "caption": params["caption"]});
                    let shown = weak.update(cx, |this, cx| this.show_media_control(&sid, &show, cx)["ok"] == true).unwrap_or(false);
                    serde_json::json!({"ok": true, "file": file, "made_with": maker.label(), "shown": shown})
                }
                Err(error) => serde_json::json!({"ok": false, "error": error}),
            });
        })
        .detach();
    }

    /// `mu-ctl x_search`: answers from posts on X through the user's Grok.
    pub(super) fn x_search_control(
        &mut self,
        params: &serde_json::Value,
        reply: std::sync::Arc<std::sync::Mutex<Option<tokio::sync::oneshot::Sender<serde_json::Value>>>>,
    ) {
        let question = crate::backend::grok::x_question(params);
        let providers = self.config.providers.clone();
        self.runtime.spawn(async move {
            let found = match question {
                Ok(q) => crate::backend::grok::x_search(q, providers).await,
                Err(e) => Err(e),
            };
            if let Some(tx) = reply.lock().ok().and_then(|mut r| r.take()) {
                let _ = tx.send(match found {
                    Ok(answer) => serde_json::json!({"ok": true, "answer": answer}),
                    Err(error) => serde_json::json!({"ok": false, "error": error}),
                });
            }
        });
    }

    // -----------------------------------------------------------------------
    // Transcript blocks
    // -----------------------------------------------------------------------

    /// A prose segment holding Markdown pictures: text and pictures in turn.
    pub(super) fn render_media_prose(&self, id: &str, text: &str, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let wd = self.media_folder();
        let pieces = media::split_prose(text).unwrap_or_else(|| vec![Piece::Text(text.to_string())]);
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .children(pieces.into_iter().enumerate().map(|(n, piece)| {
                let id = format!("{id}-{n}");
                match piece {
                    Piece::Text(text) => {
                        let (state, has_math) = self.markdown_pool.borrow_mut().get_or_update(&id, &text, wd.as_deref(), true, cx);
                        let view = crate::ui::answer_table::with_tables(TextView::new(&state), p.ink_2, p)
                            .list_style(crate::ui::numbered_list::markers(&text, px(14.)))
                            .when(has_math, |tv| tv.markdown_extensions(super::markdown_cache::math_markdown_extensions()))
                            .on_link_click(Self::chat_link_handler(cx))
                            .selectable(true);
                        div().w_full().text_size(crate::ui::theme::ts(14.)).text_color(p.ink_2).child(view).into_any_element()
                    }
                    Piece::Media(shown) => self.render_gallery(&id, &shown, CELL, p, cx),
                }
            }))
            .into_any_element()
    }

    /// A `show_media` note; `None` for every other system note.
    pub(super) fn render_media_note(&self, idx: usize, text: &str, p: &OledPalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (files, caption) = media::parse_note(text)?;
        let shown: Vec<Shown> = files.into_iter().map(|src| Shown { alt: String::new(), src }).collect();
        let id = format!("note-{}-{idx}", self.active_session().id);
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(self.render_gallery(&id, &shown, CELL, p, cx))
                .when_some(caption, |d, c| d.child(div().text_size(crate::ui::theme::ts(12.)).text_color(p.ink_3).child(c)))
                .into_any_element(),
        )
    }

    /// The text of a sent prompt, with thumbnails for the pictures and videos attached to it.
    pub(super) fn render_prompt_body(&self, idx: usize, text: &str, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let (body, attached, others) = media::prompt_media(text);
        if attached.is_empty() {
            return crate::ui::numbered_list::aligned(text, self.fs(14.));
        }
        let items: Rc<Vec<Item>> = Rc::new(
            attached.into_iter().map(|(name, path)| Item { path: PathBuf::from(path), name }).collect(),
        );
        let id = format!("prompt-{}-{idx}", self.active_session().id);
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1p5()
            .when(!body.is_empty(), |d| d.child(crate::ui::numbered_list::aligned(body, self.fs(14.))))
            .child(div().w_full().flex().flex_wrap().gap_2().children((0..items.len()).map(|n| {
                let item = &items[n];
                // Only a local file that is still there gets a thumbnail; otherwise its name.
                let shown = match media::resolve(&item.path.to_string_lossy(), None) {
                    Source::File(path) => self.media_picture(&path, THUMB, cx),
                    _ => Err(Some(false)),
                };
                match shown {
                    Ok(picture) => {
                        let (w, h) = fitted(picture.natural, THUMB, false);
                        let video = media::kind_of(&item.path) == Some(Kind::Video);
                        self.media_openable(format!("{id}-{n}"), &items, n, p, cx)
                            .relative()
                            .w(px(w))
                            .h(px(h))
                            .child(painted_now(picture.image.clone()))
                            .when(video, |d| d.child(play_badge(26.)))
                            .into_any_element()
                    }
                    Err(state) => div()
                        .text_size(crate::ui::theme::ts(12.))
                        .text_color(p.ink_3)
                        .child(if state.is_some() { format!("{} (not available)", item.name) } else { item.name.clone() })
                        .into_any_element(),
                }
            })))
            .when(!others.is_empty(), |d| {
                d.child(div().text_size(crate::ui::theme::ts(12.)).text_color(p.ink_3).child(format!("Attached: {}", others.join(", "))))
            })
            .into_any_element()
    }

    /// A clickable frame that opens the large view.
    fn media_openable(
        &self,
        id: String,
        items: &Rc<Vec<Item>>,
        index: usize,
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let items = items.clone();
        a11y_button(div().id(ElementId::Name(id.into())), p.signal, format!("Open {} large", items[index].name), true)
            .rounded(crate::ui::palette::corner(8.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| this.open_media_viewer(items.clone(), index, window, cx)))
    }

    fn render_gallery(&self, id: &str, shown: &[Shown], cell: (f32, f32), p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let wd = self.media_folder();
        let sources: Vec<Source> = shown.iter().map(|s| media::resolve(&s.src, wd.as_deref())).collect();
        let items: Rc<Vec<Item>> = Rc::new(
            sources
                .iter()
                .filter_map(|s| match s {
                    Source::File(path) => Some(Item { path: path.clone(), name: media::file_name(&path.to_string_lossy()) }),
                    _ => None,
                })
                .collect(),
        );
        let grid = shown.len() > 1;
        let max = if grid { cell } else { INLINE };
        let mut file = 0;
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_start()
            .gap_2()
            .children(shown.iter().zip(sources).enumerate().map(|(n, (s, source))| {
                let id = format!("{id}-{n}");
                let element = match source {
                    Source::Web(url) => self.render_web_card(&id, &s.alt, url, p, cx),
                    Source::Refused => note_row("icons/image.svg", "Couldn't open".into(), s.src.clone(), p).into_any_element(),
                    Source::File(path) => {
                        let index = file;
                        file += 1;
                        match media::kind_of(&path) {
                            Some(Kind::Picture) => self.render_picture(&id, &items, index, max, p, cx),
                            Some(Kind::Video) => self.render_video(SharedString::from(id), &items, index, max, p, cx),
                            None => {
                                let name = media::file_name(&path.to_string_lossy());
                                note_row("icons/image.svg", format!("Couldn't open {name}"), path.display().to_string(), p)
                                    .into_any_element()
                            }
                        }
                    }
                };
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .map(|d| if grid { d.w(px(cell.0)).max_w_full() } else { d.w_full() })
                    .child(element)
                    .when(!s.alt.is_empty(), |d| {
                        d.child(div().text_size(crate::ui::theme::ts(11.5)).text_color(p.ink_3).child(s.alt.clone()))
                    })
            }))
            .into_any_element()
    }

    /// The pictures of a question's options, numbered like them, side by side in its card.
    pub(super) fn render_question_pictures(&self, pictures: &[String], options: &[String], p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let shown: Vec<Shown> = pictures
            .iter()
            .zip(options)
            .enumerate()
            .filter(|(_, (src, _))| !src.is_empty())
            .map(|(i, (src, label))| Shown { alt: format!("{}. {label}", i + 1), src: src.clone() })
            .collect();
        // Three fit side by side, so the options stay in view.
        self.render_gallery("question-picture", &shown, (190.0, 143.0), p, cx)
    }

    fn render_web_card(&self, id: &str, alt: &str, url: String, p: &OledPalette, cx: &mut Context<Self>) -> AnyElement {
        let title = if alt.is_empty() { "Picture on the web" } else { "Open picture" };
        a11y_button(
            note_row("icons/browser.svg", title.into(), url.clone(), p).id(ElementId::Name(format!("web-{id}").into())),
            p.signal,
            "Open the picture in the browser",
            true,
        )
        .cursor_pointer()
        .hover(|s| s.bg(p.hover))
        .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
        .into_any_element()
    }

    fn failed_row(&self, item: &Item, gone: bool, p: &OledPalette) -> AnyElement {
        let title = if gone { format!("{} not found", item.name) } else { format!("Couldn't open {}", item.name) };
        let full: SharedString = item.path.display().to_string().into();
        note_row("icons/image.svg", title, folder_tail(&item.path), p)
            .id(ElementId::Name(format!("failed-{full}").into()))
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(full.clone()).build(window, cx))
            .into_any_element()
    }

    fn placeholder(&self, path: &Path, max: (f32, f32), p: &OledPalette) -> AnyElement {
        let known = self.media.borrow().sizes.get(path).copied();
        let (w, h) = known.map_or((max.0.min(360.0), max.1.min(220.0)), |n| fitted(n, max, false));
        frame_box(w, h).rounded(crate::ui::palette::corner(8.)).bg(p.bg_1).into_any_element()
    }

    fn render_picture(
        &self,
        id: &str,
        items: &Rc<Vec<Item>>,
        index: usize,
        max: (f32, f32),
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let item = &items[index];
        let picture = match self.media_picture(&item.path, max, cx) {
            Ok(picture) => picture,
            Err(None) => return self.placeholder(&item.path, max, p),
            Err(Some(gone)) => return self.failed_row(item, gone, p),
        };
        let (w, h) = fitted(picture.natural, max, false);
        let image = if picture.image.frame_count() > 1 && self.media_moves() {
            self.animated(id, picture.image.clone(), cx)
        } else {
            painted_now(picture.image.clone()).into_any_element()
        };
        self.media_openable(id.to_string(), items, index, p, cx)
            .relative()
            .w(px(w))
            .max_w_full()
            .aspect_ratio(w / h)
            .flex_shrink_0()
            .child(image)
            .child(edge(p))
            .into_any_element()
    }

    /// A moving GIF or WebP, drawn in the live layer while it is on screen.
    fn animated(&self, id: &str, image: Arc<RenderImage>, cx: &mut Context<Self>) -> AnyElement {
        let mut state = self.media.borrow_mut();
        let seen = state.gif_seen.clone();
        if !state.gif_running {
            state.gif_running = true;
            seen.set(Some(Instant::now()));
            cx.spawn(async move |weak, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(40)).await;
                    let more = weak.update(cx, |this, cx| {
                        let state = this.media.get_mut();
                        if state.gif_seen.get().is_none_or(|t| t.elapsed() > Duration::from_millis(500)) {
                            state.gif_running = false;
                            return false;
                        }
                        if live_layer::is_inline() || !live_layer::tick_live_layer(cx) {
                            this.media_changed(cx);
                        }
                        true
                    });
                    if !more.unwrap_or(false) {
                        break;
                    }
                }
            })
            .detach();
        }
        drop(state);
        let total: Duration = (0..image.frame_count()).map(|i| Duration::from(image.delay(i))).sum();
        let started = Instant::now();
        above_live(SharedString::from(format!("gif-{id}")), move || {
            let (image, seen) = (image.clone(), seen.clone());
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    if !window.content_mask().bounds.intersects(&bounds) {
                        return;
                    }
                    seen.set(Some(Instant::now()));
                    let mut left = Duration::from_nanos((started.elapsed().as_nanos() % total.as_nanos().max(1)) as u64);
                    let mut frame = 0;
                    while frame + 1 < image.frame_count() && left >= Duration::from(image.delay(frame)) {
                        left -= Duration::from(image.delay(frame));
                        frame += 1;
                    }
                    draw(bounds, &image, frame, window);
                },
            )
            .size_full()
            .into_any_element()
        })
        .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Video
    // -----------------------------------------------------------------------

    fn render_video(
        &self,
        key: SharedString,
        items: &Rc<Vec<Item>>,
        index: usize,
        max: (f32, f32),
        p: &OledPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let item = &items[index];
        let large = key.as_ref() == VIEWER_KEY;
        // The poster is the same decode for the transcript and the large view.
        let poster_size = if large { INLINE } else { max };
        let poster = match self.media_picture(&item.path, poster_size, cx) {
            Ok(picture) => picture,
            Err(None) => return self.placeholder(&item.path, max, p),
            Err(Some(gone)) => return self.failed_row(item, gone, p),
        };
        let state = self.media.borrow();
        let player = state.player.as_ref().filter(|pl| pl.key == key && pl.path == item.path);
        let view = player.map(|pl| pl.view.clone());
        let muted = state.muted;
        drop(state);
        let failed = view.as_ref().is_some_and(|v| v.video.shared.failed.load(std::sync::atomic::Ordering::Relaxed));
        let playing = view.as_ref().is_some_and(|v| v.video.shared.playing.load(std::sync::atomic::Ordering::Relaxed));
        let natural = poster.natural;
        let (w, h) = fitted(natural, max, true);
        let path = item.path.clone();

        // A video Windows cannot play keeps a card that hands it on.
        if failed {
            let open = path.clone();
            return div()
                .w(px(w.max(260.0)))
                .max_w_full()
                .flex()
                .flex_col()
                .items_start()
                .gap_1()
                .child(frame_box(w, h).child(painted_now(poster.image.clone())))
                .child(note_row("icons/image.svg", format!("Can't play {} here", item.name), String::new(), p))
                .child(
                    button(format!("{key}-system").into(), "Open in default app", p)
                        .text_size(crate::ui::theme::ts(12.))
                        .text_color(p.ink_2)
                        .on_click(cx.listener(move |_, _, _, cx| cx.open_with_system(&open)))
                        .child("Open in default app"),
                )
                .into_any_element();
        }

        let shown: AnyElement = match &view {
            Some(view) if playing => {
                let (view, fallback) = (view.clone(), poster.image.clone());
                above_live(SharedString::from(format!("video-{key}")), move || {
                    video_surface(view.clone(), fallback.clone()).into_any_element()
                })
                .into_any_element()
            }
            Some(view) => video_surface(view.clone(), poster.image.clone()).into_any_element(),
            None => painted_now(poster.image.clone()).into_any_element(),
        };
        let toggle = |id: SharedString, key: SharedString, path: PathBuf, cx: &mut Context<Self>| {
            a11y_button(div().id(ElementId::Name(id)), p.signal, if playing { "Pause" } else { "Play" }, true)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_video(key.clone(), path.clone(), cx)))
        };
        let surface = toggle(format!("{key}-surface").into(), key.clone(), path.clone(), cx)
            .absolute()
            .inset_0()
            .when(!playing, |d| d.child(play_badge(44.)));

        let seconds = poster.seconds;
        let bar = {
            let view = view.clone();
            let (track_bg, fill) = (p.line_strong, p.signal);
            let build = move || scrub_bar(view.clone(), track_bg, fill).into_any_element();
            if playing {
                above_live(SharedString::from(format!("bar-{key}")), build).into_any_element()
            } else {
                build()
            }
        };
        let clock = {
            let view = view.clone();
            let build = move || {
                let (at, total) = view.as_ref().map_or((0.0, seconds), |v| {
                    let total = v.video.shared.duration();
                    (v.video.shared.position(), (total > 0.0).then_some(total).or(seconds))
                });
                let text = total.map_or_else(|| timecode(at), |t| format!("{} / {}", timecode(at), timecode(t)));
                div().size_full().flex().items_center().justify_end().child(text).into_any_element()
            };
            if playing {
                above_live(SharedString::from(format!("clock-{key}")), build).into_any_element()
            } else {
                build()
            }
        };
        let seek = |this: &mut Self, key: &SharedString, x: Pixels, cx: &mut Context<Self>| {
            let Some(pl) = this.media.get_mut().player.as_ref().filter(|pl| pl.key == *key) else { return };
            let track = pl.view.track.get();
            let total = pl.view.video.shared.duration();
            if total > 0.0 && track.size.width > px(0.) {
                let at = f32::from((x - track.origin.x) / track.size.width).clamp(0.0, 1.0);
                pl.view.video.seek(at as f64 * total);
                this.media_changed(cx);
            }
        };
        let (down_key, move_key) = (key.clone(), key.clone());
        let scrub = div()
            .id(ElementId::Name(format!("{key}-scrub").into()))
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(20.))
            .cursor_pointer()
            .child(bar)
            .child(
                div()
                    .id(ElementId::Name(format!("{key}-scrub-hit").into()))
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            seek(this, &down_key, e.position.x, cx);
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                        if e.pressed_button == Some(MouseButton::Left) {
                            seek(this, &move_key, e.position.x, cx);
                        }
                    })),
            );

        // A tall video gets a box as wide as its controls.
        let wide = if large { w.max(280.0) } else { w.max(CELL.0) };
        let clock_w = seconds.map_or(84.0, |s| 14.0 + 13.0 * timecode(s).len() as f32);
        let controls = div()
            .w_full()
            .max_w(px(wide))
            .flex()
            .items_center()
            .gap_1p5()
            .text_size(crate::ui::theme::ts(11.))
            .text_color(p.ink_3)
            .child(
                toggle(format!("{key}-play").into(), key.clone(), path.clone(), cx)
                    .size(px(26.))
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .rounded(crate::ui::palette::corner(6.))
                    .hover(|s| s.bg(p.hover))
                    .child(icon(if playing { "icons/pause.svg" } else { "icons/play.svg" }, p)),
            )
            .child(scrub)
            .child(div().w(px(clock_w)).h(px(20.)).flex_shrink_0().child(clock))
            .child(
                button(format!("{key}-mute").into(), if muted { "Unmute" } else { "Mute" }, p)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let state = this.media.get_mut();
                        state.muted = !state.muted;
                        let muted = state.muted;
                        if let Some(pl) = &state.player {
                            pl.view.video.set_muted(muted);
                        }
                        this.media_changed(cx);
                    }))
                    .child(icon(if muted { "icons/muted.svg" } else { "icons/volume.svg" }, p)),
            )
            .when(!large, |d| {
                let items = items.clone();
                d.child(
                    button(format!("{key}-large").into(), "Large view", p)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_media_viewer(items.clone(), index, window, cx)
                        }))
                        .child(icon("icons/expand.svg", p)),
                )
            });

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .when(large, |d| d.items_center())
            .child(
                div()
                    .relative()
                    .w(px(if large { w } else { wide }))
                    .max_w_full()
                    .flex()
                    .justify_center()
                    .rounded(crate::ui::palette::corner(8.))
                    .bg(gpui_kit::black())
                    .child(frame_box(w, h).child(div().absolute().inset_0().child(shown)))
                    .child(edge(p))
                    .child(surface),
            )
            .child(controls)
            .into_any_element()
    }

    fn toggle_video(&mut self, key: SharedString, path: PathBuf, cx: &mut Context<Self>) {
        let size = self.media_px(INLINE);
        let state = self.media.get_mut();
        if let Some(pl) = state.player.as_mut().filter(|pl| pl.key == key && pl.path == path) {
            let playing = pl.view.video.shared.playing.load(std::sync::atomic::Ordering::Relaxed);
            if playing {
                pl.view.video.pause();
            } else {
                pl.view.unpainted.set(0);
                pl.view.video.play();
            }
            pl.was_playing = !playing;
            return self.media_changed(cx);
        }
        // Only one plays at a time.
        self.stop_video(cx);
        let state = self.media.get_mut();
        let (video, mut woken) = Video::open(&path, size);
        video.set_muted(state.muted);
        video.play();
        state.serial += 1;
        let serial = state.serial;
        let view = Rc::new(PlayerView {
            video,
            frame: RefCell::new(None),
            unpainted: Cell::new(0),
            asked: Cell::new(size),
            track: Cell::default(),
        });
        state.player = Some(Player { serial, key, path, view, was_playing: true });
        cx.spawn(async move |weak, cx| {
            while woken.recv().await.is_some() {
                if weak.update(cx, |this, cx| this.video_woke(serial, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        self.media_changed(cx);
    }

    fn stop_video(&mut self, cx: &mut Context<Self>) {
        let state = self.media.get_mut();
        let Some(player) = state.player.take() else { return };
        // The drawing closures may hold the video a little longer: silence it now.
        player.view.video.pause();
        let frame = player.view.frame.borrow_mut().take();
        free_pictures(std::mem::replace(&mut state.retired, frame), cx);
        self.media_changed(cx);
    }

    /// The video thread has a new frame or changed state.
    fn video_woke(&mut self, serial: u64, cx: &mut Context<Self>) {
        let state = self.media.get_mut();
        let Some(pl) = state.player.as_mut().filter(|pl| pl.serial == serial) else { return };
        let view = pl.view.clone();
        let pixels = view.video.shared.frame.lock().ok().and_then(|mut f| f.take());
        if let Some(image) = pixels.and_then(render_image) {
            let previous = view.frame.replace(Some(image));
            if let Some(previous) = previous
                && let Some(old) = state.retired.replace(previous)
            {
                // Each frame is a new texture: the one before last is freed.
                cx.drop_image(old, None);
            }
            view.unpainted.set(view.unpainted.get() + 1);
        }
        let playing = view.video.shared.playing.load(std::sync::atomic::Ordering::Relaxed);
        let failed = view.video.shared.failed.load(std::sync::atomic::Ordering::Relaxed);
        let Some(pl) = state.player.as_mut() else { return };
        let changed = std::mem::replace(&mut pl.was_playing, playing) != playing;
        if failed || changed || !playing {
            return self.media_changed(cx);
        }
        match view.unpainted.get() {
            // Not drawn for a while: scrolled away, another session, or the window is hidden.
            20.. => {
                view.video.pause();
                pl.was_playing = false;
                self.media_changed(cx);
            }
            // Something paints it in place (an overlay, a slide): draw the whole view.
            8.. => self.media_changed(cx),
            _ => {
                if live_layer::is_inline() || !live_layer::tick_live_layer(cx) {
                    self.media_changed(cx);
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Large view
    // -----------------------------------------------------------------------

    pub(super) fn media_viewer_open(&self) -> bool {
        self.media.borrow().viewer.is_some()
    }

    fn open_media_viewer(&mut self, items: Rc<Vec<Item>>, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.media.get_mut();
        let path = items[index].path.clone();
        let mut came_from = None;
        if let Some(pl) = state.player.as_mut().filter(|pl| pl.path == path) {
            came_from = Some(std::mem::replace(&mut pl.key, VIEWER_KEY.into()));
        } else {
            self.stop_video(cx);
        }
        let state = self.media.get_mut();
        state.viewer = Some(Viewer { items, index, came_from });
        let focus = state.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        window.focus(&focus, cx);
        self.media_changed(cx);
    }

    /// Returns `false` when there was no large view to close.
    pub(super) fn close_media_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let state = self.media.get_mut();
        let Some(viewer) = state.viewer.take() else { return false };
        match (viewer.came_from, state.player.as_mut()) {
            (Some(back), Some(pl)) if pl.key.as_ref() == VIEWER_KEY => pl.key = back,
            (_, Some(pl)) if pl.key.as_ref() == VIEWER_KEY => self.stop_video(cx),
            _ => {}
        }
        self.composer_input.update(cx, |s, cx| s.focus(window, cx));
        self.media_changed(cx);
        true
    }

    fn step_media_viewer(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(viewer) = self.media.get_mut().viewer.as_mut() else { return };
        let n = viewer.items.len() as isize;
        if n < 2 {
            return;
        }
        viewer.index = (viewer.index as isize + by).rem_euclid(n) as usize;
        viewer.came_from = None;
        self.stop_video(cx);
        self.media_changed(cx);
    }

    /// Also records the window's scale, which pictures are decoded for.
    pub(super) fn render_media_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let _area = crate::ui::theme::enter(crate::ui::theme::tokens::Area::Dialogs);
        let viewport = gpui_kit::size(px(self.workspace_w(window)), window.viewport_size().height);
        let state = self.media.get_mut();
        state.scale = window.scale_factor();
        let (ww, wh): (f32, f32) = (viewport.width.into(), viewport.height.into());
        let (items, index, focus) = {
            let viewer = state.viewer.as_ref()?;
            (viewer.items.clone(), viewer.index, state.focus.clone()?)
        };
        let p = self.palette();
        let item = items.get(index)?.clone();
        // Sizes are rounded so that resizing the window does not decode at every step.
        let step = |v: f32| ((v / 160.0).floor() * 160.0).max(160.0);
        let room = ((ww - 96.0).max(160.0), (wh - 170.0).max(120.0));
        let body = match media::kind_of(&item.path) {
            Some(Kind::Video) => self.render_video(VIEWER_KEY.into(), &items, index, room, &p, cx),
            _ => match self.media_picture(&item.path, (step(room.0), step(room.1)), cx) {
                Ok(picture) => {
                    let (w, h) = fitted(picture.natural, room, false);
                    let image = if picture.image.frame_count() > 1 && self.media_moves() {
                        self.animated(VIEWER_KEY, picture.image.clone(), cx)
                    } else {
                        painted_now(picture.image.clone()).into_any_element()
                    };
                    div()
                        .id("media-large")
                        .relative()
                        .w(px(w))
                        .h(px(h))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(image)
                        .into_any_element()
                }
                Err(None) => div().text_color(p.ink_3).child("Loading…").into_any_element(),
                Err(Some(gone)) => self.failed_row(&item, gone, &p),
            },
        };
        let (open, reveal, copy) = (item.path.clone(), item.path.clone(), item.path.clone());
        // A default app for SVG is a browser, which would run its scripts.
        let openable = !item.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
        let many = items.len() > 1;
        let action = |id: &'static str, label: &'static str| {
            button(id.into(), label, &p).text_size(crate::ui::theme::ts(12.)).text_color(p.ink_2).child(label)
        };
        let arrow = |id: &'static str, label: &'static str, glyph: &'static str, by: isize, cx: &mut Context<Self>| {
            button(id.into(), label, &p)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.step_media_viewer(by, cx)
                }))
                .child(icon(glyph, &p))
        };
        let mut backdrop = p.bg_0;
        backdrop.a = 0.97;
        Some(
            div()
                .id("media-viewer")
                .absolute()
                .inset_0()
                .occlude()
                .child(cover())
                .track_focus(&focus)
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| match e.keystroke.key.as_str() {
                    "left" => this.step_media_viewer(-1, cx),
                    "right" => this.step_media_viewer(1, cx),
                    _ => {}
                }))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_media_viewer(window, cx);
                }))
                .bg(backdrop)
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("media-viewer-bar")
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .px_3()
                        .py_2()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(120.))
                                .truncate()
                                .text_size(crate::ui::theme::ts(12.5))
                                .text_color(p.ink_1)
                                .child(if many {
                                    format!("{}  ·  {} of {}", item.name, index + 1, items.len())
                                } else {
                                    item.name.clone()
                                }),
                        )
                        .when(openable, |d| {
                            d.child(
                                action("media-open", "Open in default app")
                                    .on_click(cx.listener(move |_, _, _, cx| cx.open_with_system(&open))),
                            )
                        })
                        .child(
                            action("media-reveal", "Show in folder")
                                .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&reveal))),
                        )
                        .child(action("media-copy", "Copy path").on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.display().to_string()));
                            this.status_notice = Some("Copied path".into());
                            cx.notify();
                        })))
                        .child(
                            button("media-close".into(), "Close", &p)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.close_media_viewer(window, cx);
                                }))
                                .child(icon("icons/close.svg", &p)),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .px_2()
                        .when(many, |d| d.child(arrow("media-prev", "Previous", "icons/chevron-left.svg", -1, cx)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .items_center()
                                .child(body),
                        )
                        .when(many, |d| d.child(arrow("media-next", "Next", "icons/chevron-right.svg", 1, cx))),
                )
                .into_any_element(),
        )
    }
}

fn play_badge(side: f32) -> impl IntoElement {
    div().absolute().inset_0().flex().items_center().justify_center().child(
        div()
            .size(px(side))
            .rounded_full()
            .bg(gpui_kit::black().opacity(0.6))
            .flex()
            .items_center()
            .justify_center()
            .child(svg().path("icons/play.svg").size(px(side * 0.45)).text_color(gpui_kit::white())),
    )
}

/// The newest frame (or the poster until the first one), asking the decoder for the drawn size.
fn video_surface(view: Rc<PlayerView>, poster: Arc<RenderImage>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _: &mut App| {
            if !window.content_mask().bounds.intersects(&bounds) {
                return;
            }
            view.unpainted.set(0);
            let scale = window.scale_factor();
            let want = (
                (f32::from(bounds.size.width) * scale).round() as u32,
                (f32::from(bounds.size.height) * scale).round() as u32,
            );
            let had = view.asked.get();
            if want.0.abs_diff(had.0) > 8 || want.1.abs_diff(had.1) > 8 {
                view.asked.set(want);
                view.video.set_size(want.0, want.1);
            }
            draw(bounds, view.frame.borrow().as_ref().unwrap_or(&poster), 0, window);
        },
    )
    .size_full()
}

fn scrub_bar(view: Option<Rc<PlayerView>>, track: gpui_kit::Rgba, fill: gpui_kit::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _: &mut App| {
            let line = |width: Pixels| {
                Bounds::new(point(bounds.origin.x, bounds.origin.y + bounds.size.height / 2. - px(2.)), size(width, px(4.)))
            };
            let round = |b: Bounds<Pixels>, color: gpui_kit::Rgba| gpui_kit::fill(b, color).corner_radii(px(2.));
            window.paint_quad(round(line(bounds.size.width), track));
            let Some(view) = view.as_ref() else { return };
            view.track.set(bounds);
            let total = view.video.shared.duration();
            if total > 0.0 {
                let at = (view.video.shared.position() / total).clamp(0.0, 1.0) as f32;
                window.paint_quad(round(line(bounds.size.width * at), fill));
            }
        },
    )
    .size_full()
}
