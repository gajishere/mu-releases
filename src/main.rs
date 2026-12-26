// Tests stay console programs: from a window app, every git or node a test starts opens a window.
#![cfg_attr(all(feature = "gui-subsystem", not(test)), windows_subsystem = "windows")]
#![recursion_limit = "512"]

mod automation;
mod background;
mod bots;
mod backend;
mod calc;
mod chart;
mod chat;
mod cleanup;
mod code_map;
mod config;
mod git;
mod guard;
mod media;
mod model;
mod mu_design;
mod notify;
mod pictures;
mod provider_catalog;
mod proof;
mod pty;
mod quota;
mod remote;
mod report_pdf;
mod research;
mod scheduler;
mod secrets;
mod storage;
mod ui;
mod video;
mod voice;

use gpui_kit::{
    AppContext as _, KeyBinding, WindowOptions,
    component::TitleBar,
};

use ui::app::{
    CloseOverlay, MuApp, OpenPalette, OpenSettings, PasteImage, ToggleDiff, ToggleFiles,
    ToggleFocus, ToggleInspector, ToggleLiveView, ToggleSessions, ToggleTerminal, ToggleVoice,
};
use ui::assets::MuAssets;
use ui::live_layer::LiveShell;

/// `--after <pid>`: a restarting mu starts the next one, which waits for it to be gone.
pub const AFTER_FLAG: &str = "--after";
/// The installer asks the running mu to finish its step and quit. `mu_setup/install.rs` uses it too.
const FINISH_FLAG: &str = "--finish-and-quit";

/// GPUI reads this once, when the platform is created, to pick how the window is presented.
const GPUI_DISABLE_DIRECT_COMPOSITION: &str = "GPUI_DISABLE_DIRECT_COMPOSITION";

/// Appends a line to `<config_dir>/crash.log`, dropping the oldest half once it passes ~1 MB.
fn append_crash_log(text: &str) {
    use std::io::Write;
    let dir = config::MuConfig::config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("crash.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 1_000_000) {
        if let Ok(old) = std::fs::read(&path) {
            let _ = std::fs::write(&path, &old[old.len() / 2..]);
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(text.as_bytes());
    }
}

fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        append_crash_log(&format!(
            "[{}] panic in thread '{}': {}\n  at {}\n{}\n\n",
            chrono::Local::now().to_rfc3339(),
            thread.name().unwrap_or("<unnamed>"),
            msg,
            info.location().map(|l| l.to_string()).unwrap_or_default(),
            std::backtrace::Backtrace::force_capture()
        ));
        default(info);
    }));
}

/// Takes an exclusive lock on `<config_dir>/mu.lock`; `None` means another mu already holds it.
fn acquire_instance_lock() -> Option<std::fs::File> {
    let dir = config::MuConfig::config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(dir.join("mu.lock"))
        .ok()?;
    // A lock error other than "already held" must not stop mu from starting.
    match file.try_lock() {
        Err(std::fs::TryLockError::WouldBlock) => None,
        _ => Some(file),
    }
}

fn show_already_running() {
    append_crash_log(&format!(
        "[{}] second instance refused: mu is already running\n\n",
        chrono::Local::now().to_rfc3339()
    ));
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn MessageBoxW(h: isize, text: *const u16, caption: *const u16, ty: u32) -> i32;
        }
        let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        // SAFETY: both buffers are NUL-terminated and outlive the call.
        unsafe { MessageBoxW(0, w("mu is already running.").as_ptr(), w("mu").as_ptr(), 0x40) };
    }
}

fn main() {
    // Chat sessions run this same executable as their calculator server; it must come before
    // the single-instance lock, because the app that started it holds it.
    if std::env::args().nth(1).as_deref() == Some(calc::SERVE_FLAG) {
        calc::serve_stdio();
        return;
    }
    #[cfg(windows)]
    if std::env::args().nth(1).as_deref() == Some(bots::FLAG) {
        bots::pet::run();
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--perf-bench") {
        ui::app::perf_bench::run_perf_bench(std::env::args().nth(2));
        return;
    }
    install_panic_hook();
    let args: Vec<String> = std::env::args().skip(1).take(2).collect();
    if args.first().map(String::as_str) == Some(FINISH_FLAG) {
        background::ask_finish();
        return;
    }
    if let [flag, pid] = args.as_slice()
        && flag == AFTER_FLAG
        && let Ok(pid) = pid.parse()
    {
        background::wait_for_exit(pid);
    }
    if args.iter().any(|a| a == "--safe-theme") {
        ui::theme::store::start_safe();
    }
    let Some(_instance_lock) = acquire_instance_lock() else {
        // Usually mu is only hidden in the background: bring it up instead of refusing.
        if !background::wake_running(std::env::args().nth(1).as_deref()) {
            show_already_running();
        }
        return;
    };
    notify::prune_old_attachments();
    std::thread::spawn(background::register_identity);
    // By default GPUI presents through DirectComposition with a premultiplied-alpha swap chain.
    // The NVIDIA overlay hooks that swap chain and, while its toast is showing, the whole window
    // is blended almost fully transparent. Mu never draws a see-through window, so use the plain
    // opaque swap chain instead. An explicit value set by the user is left alone.
    let set_by_mu = cfg!(windows) && std::env::var_os(GPUI_DISABLE_DIRECT_COMPOSITION).is_none();
    if set_by_mu {
        // SAFETY: first statement of `main`, before any other thread exists.
        unsafe { std::env::set_var(GPUI_DISABLE_DIRECT_COMPOSITION, "1") };
    }
    let app = gpui_kit::application();
    if set_by_mu {
        // The platform has read it; do not hand it down to the CLIs and editors mu launches.
        // SAFETY: only taken on Windows (`set_by_mu`), where the process environment is
        // guarded by the OS and safe to change while other threads exist.
        unsafe { std::env::remove_var(GPUI_DISABLE_DIRECT_COMPOSITION) };
    }
    app
        .with_assets(MuAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            if let Err(e) = cx.text_system().add_fonts(ui::assets::fonts()) {
                append_crash_log(&format!("fonts not loaded: {e:#}\n"));
            }

            cx.bind_keys([
                KeyBinding::new("ctrl-b", ToggleSessions, None),
                KeyBinding::new("ctrl-i", ToggleInspector, None),
                KeyBinding::new("ctrl-shift-f", ToggleFocus, None),
                KeyBinding::new("ctrl-d", ToggleDiff, None),
                KeyBinding::new("ctrl-j", ToggleTerminal, None),
                KeyBinding::new("ctrl-shift-l", ToggleLiveView, None),
                KeyBinding::new("ctrl-e", ToggleFiles, None),
                KeyBinding::new("ctrl-shift-m", ToggleVoice, None),
                KeyBinding::new("ctrl-shift-v", PasteImage, None),
                KeyBinding::new("ctrl-k", OpenPalette, None),
                KeyBinding::new("ctrl-,", OpenSettings, None),
                KeyBinding::new("escape", CloseOverlay, None),
            ]);

            cx.bind_keys(ui::app::shortcuts::bindings());

            let options = WindowOptions {
                window_bounds: Some(ui::app::window_state::initial_window_bounds(cx)),
                ..TitleBar::window_options()
            };

            let wake = background::init();
            LiveShell::watch_text_fields(cx);
            gpui_kit::open_window(options, cx, |window, cx| {
                let app = cx.new(|cx| MuApp::new(window, cx));
                MuApp::run_in_background(&app, wake, window, cx);
                cx.new(|cx| LiveShell::new(app, cx))
            })
            .expect("failed to open Mu window");
        });
    background::show_tray(false);
    // Clean exit: the bridge's port/token file would only point at a dead process.
    let _ = std::fs::remove_file(config::MuConfig::config_dir().join("mu-browser-bridge.json"));
}
