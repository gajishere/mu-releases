//! Video playback and poster frames through Windows Media Foundation. `IMFMediaEngine` in
//! frame-server mode plays the sound and keeps the picture in step with it; this thread only copies
//! each new frame, already scaled to the size it is drawn at.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// A BGRA picture.
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

#[derive(Default)]
pub struct Shared {
    /// The newest frame not yet taken by the interface.
    pub frame: Mutex<Option<Pixels>>,
    position: AtomicU64,
    duration: AtomicU64,
    pub playing: AtomicBool,
    pub muted: AtomicBool,
    pub failed: AtomicBool,
}

impl Shared {
    pub fn position(&self) -> f64 {
        f64::from_bits(self.position.load(Ordering::Relaxed))
    }

    pub fn duration(&self) -> f64 {
        f64::from_bits(self.duration.load(Ordering::Relaxed))
    }
}

enum Cmd {
    Play,
    Pause,
    Seek(f64),
    Mute(bool),
    Size(u32, u32),
    Event(u32),
    Quit,
}

/// One open video. Dropping it stops playback.
pub struct Video {
    tx: Sender<Cmd>,
    pub shared: Arc<Shared>,
}

impl Video {
    /// The receiver gets one message whenever there is a new frame or the state changed.
    pub fn open(path: &Path, size: (u32, u32)) -> (Self, UnboundedReceiver<()>) {
        let (tx, rx) = channel();
        let (wake, woken) = unbounded_channel();
        let shared = Arc::new(Shared::default());
        let thread_shared = shared.clone();
        let events = tx.clone();
        let path = path.to_path_buf();
        std::thread::spawn(move || {
            if run(&path, size, &thread_shared, &wake, events, rx).is_err() {
                thread_shared.failed.store(true, Ordering::Relaxed);
                thread_shared.playing.store(false, Ordering::Relaxed);
                let _ = wake.send(());
            }
        });
        (Self { tx, shared }, woken)
    }

    pub fn play(&self) {
        self.shared.playing.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Cmd::Play);
    }

    pub fn pause(&self) {
        self.shared.playing.store(false, Ordering::Relaxed);
        let _ = self.tx.send(Cmd::Pause);
    }

    pub fn seek(&self, seconds: f64) {
        self.shared.position.store(seconds.to_bits(), Ordering::Relaxed);
        let _ = self.tx.send(Cmd::Seek(seconds));
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Relaxed);
        let _ = self.tx.send(Cmd::Mute(muted));
    }

    pub fn set_size(&self, width: u32, height: u32) {
        let _ = self.tx.send(Cmd::Size(width, height));
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Quit);
    }
}

#[cfg(not(windows))]
fn run(_: &Path, _: (u32, u32), _: &Shared, _: &UnboundedSender<()>, _: Sender<Cmd>, _: Receiver<Cmd>) -> Result<(), ()> {
    Err(())
}

#[cfg(not(windows))]
pub fn poster(_: &Path, _: u32, _: u32) -> Option<(Pixels, Option<f64>)> {
    None
}

#[cfg(windows)]
use win::run;
#[cfg(windows)]
pub use win::poster;

#[cfg(windows)]
mod win {
    use super::*;
    use windows::Win32::Foundation::{HMODULE, RECT, SIZE};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject,
        GetDIBits, GetObjectW,
    };
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::Storage::EnhancedStorage::PKEY_Media_Duration;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
    use windows::Win32::UI::Shell::{IShellItem2, IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_THUMBNAILONLY};
    use windows::core::{BSTR, HSTRING, Interface, Result, implement};

    #[implement(IMFMediaEngineNotify)]
    struct Notify(Sender<Cmd>);

    impl IMFMediaEngineNotify_Impl for Notify_Impl {
        fn EventNotify(&self, event: u32, _: usize, _: u32) -> Result<()> {
            let _ = self.0.send(Cmd::Event(event));
            Ok(())
        }
    }

    struct Surfaces {
        target: ID3D11Texture2D,
        staging: ID3D11Texture2D,
        width: u32,
        height: u32,
    }

    fn surfaces(device: &ID3D11Device, width: u32, height: u32) -> Result<Surfaces> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..desc
        };
        let (mut target, mut staging) = (None, None);
        // SAFETY: valid descriptions and out pointers.
        unsafe {
            device.CreateTexture2D(&desc, None, Some(&mut target))?;
            device.CreateTexture2D(&staging_desc, None, Some(&mut staging))?;
        }
        Ok(Surfaces { target: target.ok_or_else(fail)?, staging: staging.ok_or_else(fail)?, width, height })
    }

    fn fail() -> windows::core::Error {
        windows::Win32::Foundation::E_FAIL.into()
    }

    /// The largest size no bigger than `want` with the video's shape.
    fn fit(native: (u32, u32), want: (u32, u32)) -> (u32, u32) {
        let scale = (want.0 as f64 / native.0 as f64).min(want.1 as f64 / native.1 as f64).min(1.0);
        let even = |v: f64| (v.round() as u32).max(2) & !1;
        (even(native.0 as f64 * scale), even(native.1 as f64 * scale))
    }

    pub(super) fn run(
        path: &Path,
        mut want: (u32, u32),
        shared: &Shared,
        wake: &UnboundedSender<()>,
        events: Sender<Cmd>,
        rx: Receiver<Cmd>,
    ) -> Result<()> {
        // SAFETY: COM and Media Foundation calls on this thread only; every pointer passed is a live local.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
            let (mut device, mut context) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let (device, context) = (device.ok_or_else(fail)?, context.ok_or_else(fail)?);
            let _ = device.cast::<ID3D10Multithread>()?.SetMultithreadProtected(true);
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.ok_or_else(fail)?;
            manager.ResetDevice(&device, token)?;
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 3)?;
            let attributes = attributes.ok_or_else(fail)?;
            let notify: IMFMediaEngineNotify = Notify(events).into();
            attributes.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
            attributes.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)?;
            attributes.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;
            let factory: IMFMediaEngineClassFactory =
                CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
            let engine = factory.CreateInstance(0, &attributes)?;
            engine.SetSource(&BSTR::from(path.to_string_lossy().as_ref()))?;

            let mut native = (0u32, 0u32);
            let mut textures: Option<Surfaces> = None;
            let mut last_pts = i64::MIN;
            // While paused, how long to keep looking for the frame a load, seek or resize owes.
            let mut owed = Some(Instant::now() + Duration::from_secs(10));
            loop {
                let playing = shared.playing.load(Ordering::Relaxed);
                let command = if playing || owed.is_some() {
                    rx.recv_timeout(Duration::from_millis(if playing { 6 } else { 12 }))
                } else {
                    rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
                };
                let soon = || Some(Instant::now() + Duration::from_secs(2));
                match command {
                    Ok(Cmd::Play) => engine.Play()?,
                    Ok(Cmd::Pause) => {
                        engine.Pause()?;
                        let _ = wake.send(());
                    }
                    Ok(Cmd::Seek(t)) => {
                        engine.SetCurrentTime(t)?;
                        owed = soon();
                    }
                    Ok(Cmd::Mute(m)) => engine.SetMuted(m)?,
                    Ok(Cmd::Size(w, h)) => {
                        want = (w, h);
                        (last_pts, owed) = (i64::MIN, soon());
                    }
                    Ok(Cmd::Event(e)) if e == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 => return Err(fail()),
                    Ok(Cmd::Event(e)) if e == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0 as u32 => {
                        engine.GetNativeVideoSize(Some(&mut native.0), Some(&mut native.1))?;
                        // Sound with no picture means the video codec is not installed.
                        if native.0 == 0 || native.1 == 0 {
                            return Err(fail());
                        }
                        shared.duration.store(engine.GetDuration().to_bits(), Ordering::Relaxed);
                    }
                    Ok(Cmd::Event(e)) if e == MF_MEDIA_ENGINE_EVENT_ENDED.0 as u32 => {
                        shared.playing.store(false, Ordering::Relaxed);
                        let _ = wake.send(());
                    }
                    Ok(Cmd::Event(_)) => {}
                    Ok(Cmd::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => {}
                }
                if owed.is_some_and(|until| Instant::now() > until) {
                    owed = None;
                }
                if native.0 == 0 || engine.GetReadyState() < MF_MEDIA_ENGINE_READY_HAVE_CURRENT_DATA.0 as u16 {
                    continue;
                }
                let Ok(pts) = engine.OnVideoStreamTick() else { continue };
                if pts == last_pts || pts < 0 {
                    continue;
                }
                let (width, height) = fit(native, want);
                if textures.as_ref().is_none_or(|s| (s.width, s.height) != (width, height)) {
                    textures = Some(surfaces(&device, width, height)?);
                }
                let s = textures.as_ref().ok_or_else(fail)?;
                let area = RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 };
                if engine.TransferVideoFrame(&s.target, None, &area, None).is_err() {
                    continue;
                }
                context.CopyResource(&s.staging, &s.target);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                context.Map(&s.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
                let row = width as usize * 4;
                let mut data = vec![0u8; row * height as usize];
                for (y, out) in data.chunks_exact_mut(row).enumerate() {
                    let from = (mapped.pData as *const u8).add(y * mapped.RowPitch as usize);
                    out.copy_from_slice(std::slice::from_raw_parts(from, row));
                }
                context.Unmap(&s.staging, 0);
                data.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
                last_pts = pts;
                if !playing {
                    owed = None;
                }
                shared.position.store(engine.GetCurrentTime().to_bits(), Ordering::Relaxed);
                let untaken = shared.frame.lock().is_ok_and(|mut f| f.replace(Pixels { width, height, data }).is_some());
                if !untaken {
                    let _ = wake.send(());
                }
            }
            let _ = engine.Shutdown();
            let _ = MFShutdown();
        }
        Ok(())
    }

    /// A frame for the card before playing, and the running time, from the Windows thumbnail service.
    pub fn poster(path: &Path, max_w: u32, max_h: u32) -> Option<(Pixels, Option<f64>)> {
        let path = HSTRING::from(path.as_os_str());
        // The shell wants an apartment of its own.
        std::thread::spawn(move || {
            // SAFETY: COM and GDI calls on this thread; handles are released before it ends.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let item: IShellItem2 = SHCreateItemFromParsingName(&path, None).ok()?;
                let seconds = item.GetUInt64(&PKEY_Media_Duration).ok().map(|d| d as f64 / 1e7);
                let factory: IShellItemImageFactory = item.cast().ok()?;
                let side = max_w.max(max_h) as i32;
                let bitmap = factory.GetImage(SIZE { cx: side, cy: side }, SIIGBF_THUMBNAILONLY).ok()?;
                let mut info = BITMAP::default();
                let got = GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some((&raw mut info).cast()));
                let (width, height) = (info.bmWidth.max(0) as u32, info.bmHeight.unsigned_abs());
                let mut data = vec![0u8; width as usize * height as usize * 4];
                let mut header = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: width as i32,
                        biHeight: -(height as i32),
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let dc = CreateCompatibleDC(None);
                let lines = if got == 0 || data.is_empty() {
                    0
                } else {
                    GetDIBits(dc, bitmap, 0, height, Some(data.as_mut_ptr().cast()), &mut header, DIB_RGB_COLORS)
                };
                let _ = DeleteDC(dc);
                let _ = DeleteObject(bitmap.into());
                data.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
                (lines != 0).then_some((Pixels { width, height, data }, seconds))
            }
        })
        .join()
        .ok()
        .flatten()
    }
}
