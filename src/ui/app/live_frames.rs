//! The pictures of the Live View. Each one is a texture of its own (about 5 MB), so a picture that is
//! no longer shown is given back: in memory are the newest of each mode, and none while the panel is closed.

use super::*;

#[derive(Default)]
struct Slot {
    path: Option<PathBuf>,
    image: Option<Arc<RenderImage>>,
    /// Counts the frames that arrived; `decoded` is the one last sent to the decoder, 0 for none.
    seq: u64,
    decoded: u64,
}

impl Slot {
    fn forget_image(&mut self) -> Option<Arc<RenderImage>> {
        self.decoded = 0;
        self.image.take()
    }
}

#[derive(Default)]
pub(super) struct LiveFrames {
    browser: Slot,
    desktop: Slot,
    /// The frame before the current one: the scene on screen may use it until the next draw.
    retired: Option<Arc<RenderImage>>,
    session: String,
}

impl LiveFrames {
    fn slot(&self, mode: LiveViewMode) -> &Slot {
        match mode {
            LiveViewMode::Browser => &self.browser,
            LiveViewMode::Desktop => &self.desktop,
        }
    }

    fn slot_mut(&mut self, mode: LiveViewMode) -> &mut Slot {
        match mode {
            LiveViewMode::Browser => &mut self.browser,
            LiveViewMode::Desktop => &mut self.desktop,
        }
    }

    pub(super) fn image(&self, mode: LiveViewMode) -> Option<&Arc<RenderImage>> {
        self.slot(mode).image.as_ref()
    }

    /// A frame exists, though its picture may still be on its way.
    pub(super) fn has(&self, mode: LiveViewMode) -> bool {
        self.slot(mode).path.is_some()
    }

    pub(super) fn any(&self) -> bool {
        self.browser.path.is_some() || self.desktop.path.is_some()
    }

    fn arrived(&mut self, mode: LiveViewMode, path: PathBuf) {
        let slot = self.slot_mut(mode);
        slot.path = Some(path);
        slot.seq += 1;
    }

    /// A decoded picture (`None`: the file is unreadable). Returns the picture to free.
    fn decoded(&mut self, mode: LiveViewMode, seq: u64, image: Option<Arc<RenderImage>>) -> Option<Arc<RenderImage>> {
        let slot = self.slot_mut(mode);
        // A newer frame is on its way, or the panel closed meanwhile.
        if slot.decoded != seq {
            return None;
        }
        let Some(image) = image else {
            if slot.seq == seq {
                slot.path = None;
            }
            return None;
        };
        let previous = slot.image.replace(image)?;
        self.retired.replace(previous)
    }

    /// Before each draw: the pictures this draw no longer uses, and the frame to decode for it.
    fn settle(&mut self, visible: bool, mode: LiveViewMode, session: &str) -> (Vec<Arc<RenderImage>>, Option<(PathBuf, u64)>) {
        let mut gone: Vec<_> = self.retired.take().into_iter().collect();
        if !visible {
            gone.extend(self.browser.forget_image());
            gone.extend(self.desktop.forget_image());
            return (gone, None);
        }
        if self.session != session {
            self.session = session.to_string();
            let hidden = if mode == LiveViewMode::Browser { &mut self.desktop } else { &mut self.browser };
            gone.extend(hidden.forget_image());
        }
        let slot = self.slot_mut(mode);
        let next = slot.path.clone().filter(|_| slot.decoded != slot.seq).map(|path| (path, slot.seq));
        slot.decoded = slot.seq;
        (gone, next)
    }
}

impl MuApp {
    /// Takes a new Live View screenshot. It is decoded by the next draw that shows it.
    pub(super) fn update_live_view_frame(&mut self, mode: LiveViewMode, path: PathBuf, cx: &mut Context<Self>) {
        self.live_frames.arrived(mode, path);
        cx.notify();
    }

    /// Frees what the coming draw does not show, and decodes a new frame on a background thread. The
    /// old picture stays until the new one is ready, so nothing flickers.
    pub(super) fn sync_live_frames(&mut self, visible: bool, cx: &mut Context<Self>) {
        let mode = self.live_view_mode;
        let session = self.active_session().id.clone();
        let (gone, next) = self.live_frames.settle(visible, mode, &session);
        media_view::free_pictures(gone, cx);
        let Some((path, seq)) = next else { return };
        let svg_renderer = cx.svg_renderer();
        let rt = self.runtime.clone();
        cx.spawn(async move |weak, cx| {
            let image = rt
                .spawn_blocking(move || -> Option<Arc<RenderImage>> {
                    let bytes = std::fs::read(&path).ok()?;
                    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("png").to_ascii_lowercase();
                    let fmt = match ext.as_str() {
                        "jpg" | "jpeg" => ImageFormat::Jpeg,
                        "webp" => ImageFormat::Webp,
                        "bmp" => ImageFormat::Bmp,
                        _ => ImageFormat::Png,
                    };
                    gpui_kit::Image::from_bytes(fmt, bytes).to_image_data(svg_renderer).ok()
                })
                .await
                .ok()
                .flatten();
            let _ = weak.update(cx, |this, cx| {
                let old = this.live_frames.decoded(mode, seq, image);
                media_view::free_pictures(old, cx);
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use LiveViewMode::{Browser, Desktop};

    /// Shows a new frame and returns its picture and what was freed on the way.
    fn show(f: &mut LiveFrames, mode: LiveViewMode, draw: bool) -> (Arc<RenderImage>, Vec<Arc<RenderImage>>) {
        f.arrived(mode, PathBuf::from("f.png"));
        let (mut freed, next) = f.settle(true, mode, "s");
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::new(1, 1))]));
        freed.extend(f.decoded(mode, next.expect("a new frame is decoded").1, Some(image.clone())));
        if draw {
            freed.extend(f.settle(true, mode, "s").0);
        }
        (image, freed)
    }

    #[test]
    fn every_frame_is_freed_once_and_never_while_shown() {
        for draw in [true, false] {
            let mut f = LiveFrames::default();
            let (mut made, mut freed) = (Vec::new(), Vec::new());
            for i in 0..100 {
                let (image, gone) = show(&mut f, if i % 10 == 0 { Browser } else { Desktop }, draw);
                assert!(!gone.iter().any(|g| g.id == image.id), "the new frame stays");
                made.push(image.id);
                freed.extend(gone.iter().map(|g| g.id));
                assert!(made.len() - freed.len() <= 3, "{} frames kept", made.len() - freed.len());
            }
            // Another session: only the picture on screen stays. A closed panel keeps none.
            freed.extend(f.settle(true, Desktop, "other").0.iter().map(|g| g.id));
            assert_eq!(made.len() - freed.len(), 1);
            freed.extend(f.settle(false, Desktop, "other").0.iter().map(|g| g.id));
            made.sort_by_key(|id| id.0);
            freed.sort_by_key(|id| id.0);
            assert_eq!(made, freed);
        }
    }

    #[test]
    fn a_closed_panel_decodes_nothing_and_shows_the_last_frame_when_it_opens() {
        let mut f = LiveFrames::default();
        f.arrived(Browser, "a.png".into());
        assert!(f.settle(false, Browser, "s").1.is_none());
        f.arrived(Browser, "b.png".into());
        let (_, next) = f.settle(true, Browser, "s");
        let (path, seq) = next.unwrap();
        assert_eq!(path, PathBuf::from("b.png"));
        assert!(f.settle(true, Browser, "s").1.is_none(), "one decode per frame");
        // Closed before the decode ended: its picture is not kept.
        f.settle(false, Browser, "s");
        f.decoded(Browser, seq, Some(Arc::new(RenderImage::new(Vec::new()))));
        assert!(f.image(Browser).is_none());
        // An unreadable file does not leave the panel waiting.
        let (_, next) = f.settle(true, Browser, "s");
        f.decoded(Browser, next.unwrap().1, None);
        assert!(!f.has(Browser));
    }
}
