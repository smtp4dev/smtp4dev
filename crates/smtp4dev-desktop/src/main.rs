//! smtp4dev Desktop - native cross-platform application built with gpui-fluent-ui.
//!
//! Runs the complete smtp4dev Rust backend (SMTP, IMAP, POP3, REST API,
//! analysis workers and settings) in-process on an ephemeral loopback URL and
//! presents a native Fluent 2 interface. The browser UI remains available at
//! the same URL for browser-based use.

use gpui_fluent_ui::component::TitleBar;
use smtp4dev_desktop::app;
use gpui_fluent_ui::*;
use smtp4dev_cli::{start_app, stop_app, StartArgs};

fn main() {
    // Keep the console window attached so desktop users see the same
    // colourised startup and activity logs as the console edition (the tray
    // menu can still hide/show it for diagnostics).
    #[cfg(windows)]
    smtp4dev_core::serverlog::enable_virtual_terminal();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("tokio runtime");
    let running = match rt.block_on(start_app(StartArgs {
        is_desktop: true,
        fixed_urls: Some("http://127.0.0.1:0".into()),
        args,
    })) {
        Ok(app) => app,
        Err(e) => {
            let msg = e.to_string();
            if let Some(rest) = msg.strip_prefix("__HELP__:") {
                show_message("smtp4dev - Command Line Help", rest);
            } else if let Some(rest) = msg.strip_prefix("__CLI_ERROR__:") {
                show_message("smtp4dev - Command Line Error", rest);
                std::process::exit(1);
            } else {
                show_message("smtp4dev - Fatal Error", &msg);
                std::process::exit(1);
            }
            return;
        }
    };

    let base_url = running.base_url.clone();
    // GPUI's macOS backend renders through Metal. Headless/VM macOS sessions
    // without a Metal-capable GPU cannot create a native window, so keep the
    // server running and open the same Fluent UI in the default browser rather
    // than leaving an invisible background process with no way to interact.
    #[cfg(target_os = "macos")]
    if !metal_device_available() {
        eprintln!("[ui] Could not open Fluent window: accessing a compatible Metal device");
        eprintln!("[ui] No Metal-capable GPU is available on this Mac; opening the smtp4dev web interface in your browser.");
        eprintln!("[ui] Web interface: {base_url}");
        eprintln!("[ui] Press Ctrl+C to stop smtp4dev.");
        open_in_browser(&base_url);
        let _ = rt.block_on(tokio::signal::ctrl_c());
        let _ = rt.block_on(stop_app(running));
        return;
    }
    gpui_fluent_ui::application()
        .with_assets(smtp4dev_desktop::AppAssets)
        .run(move |cx| {
            if let Err(e) = gpui_fluent_ui::init(cx) {
                show_message("smtp4dev - Fatal Error", &format!("Could not initialise the Fluent theme: {e:#}"));
                cx.quit();
                return;
            }
            cx.set_app_identity("Rnwood.Smtp4dev", "smtp4dev");
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1440.), px(920.)), cx))),
                window_min_size: Some(size(px(900.), px(620.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("smtp4dev".into()),
                    ..TitleBar::title_bar_options()
                }),
                ..TitleBar::window_options()
            };
            let url = base_url.clone();
            let browser_fallback_url = base_url.clone();
            let opening = gpui_fluent_ui::open_window(options, cx, move |window, cx| {
                cx.new(|cx| app::DesktopApp::new(url.clone(), window, cx))
            });
            cx.spawn(async move |_| {
                match opening.await {
                    Ok(_) => eprintln!("[ui] Fluent window opened"),
                    Err(error) => {
                        eprintln!("[ui] Could not open Fluent window: {error:#}");
                        eprintln!("[ui] Opening the smtp4dev web interface in your browser: {browser_fallback_url}");
                        open_in_browser(&browser_fallback_url);
                    }
                }
            })
            .detach();
        });

    let _ = rt.block_on(stop_app(running));
}

/// GPUI's macOS renderer requires a Metal device. `MTLCreateSystemDefaultDevice`
/// returns null in VM/headless sessions without GPU acceleration.
#[cfg(target_os = "macos")]
fn metal_device_available() -> bool {
    #[link(name = "Metal", kind = "framework")]
    unsafe extern "C" {
        fn MTLCreateSystemDefaultDevice() -> *mut std::ffi::c_void;
    }
    // The probe intentionally keeps the process-lifetime device reference:
    // releasing an Objective-C object from a raw C pointer would require
    // extra FFI, and the probe runs only once per process.
    !unsafe { MTLCreateSystemDefaultDevice() }.is_null()
}

fn open_in_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let spawned = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "linux")]
    let spawned = std::process::Command::new("xdg-open").arg(url).spawn();
    #[cfg(windows)]
    let spawned = {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn()
    };
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    let spawned: std::io::Result<std::process::Child> = Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "opening a browser is not supported on this platform",
    ));
    if let Err(error) = spawned {
        eprintln!("[ui] Could not launch the default browser: {error}");
    }
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn show_message(title: &str, message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let t = wide(title);
    let m = wide(message);
    unsafe {
        MessageBoxW(std::ptr::null_mut(), m.as_ptr(), t.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

#[cfg(not(windows))]
fn show_message(title: &str, message: &str) {
    if title.ends_with("Command Line Help") {
        println!("{message}");
    } else {
        eprintln!("{title}\n\n{message}");
    }
}


