//! Native system tray / menu-bar integration.
//!
//! * Windows: notification-area icon matching the .NET desktop app
//!   (Show/Hide window, Show/Hide console, Exit; minimising or closing the
//!   window hides it to the tray when "Minimise to tray icon" is enabled).
//! * macOS: menu-bar status item with Show/Hide window and Exit; hiding the
//!   window keeps the app running in the menu bar. The icon follows the same
//!   "Minimise to tray icon" setting.

#[cfg(windows)]
mod windows_impl {
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::System::Console::GetConsoleWindow;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const WM_TRAY: u32 = WM_APP + 1;
    const TRAY_ID: u32 = 1;
    const CMD_TOGGLE: u32 = 1;
    const CMD_CONSOLE: u32 = 2;
    const CMD_EXIT: u32 = 3;

    static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
    static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
    static MINIMISE_TO_TRAY: AtomicBool = AtomicBool::new(true);
    static EXITING: AtomicBool = AtomicBool::new(false);
    static WINDOW_HIDDEN: AtomicBool = AtomicBool::new(false);
    static CONSOLE_VISIBLE: AtomicBool = AtomicBool::new(false);
    static ICON_VISIBLE: AtomicBool = AtomicBool::new(false);
    static SEEN_VISIBLE: AtomicBool = AtomicBool::new(false);
    static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn start(main_hwnd: isize, minimise_to_tray: bool) {
        MAIN_HWND.store(main_hwnd, Ordering::SeqCst);
        MINIMISE_TO_TRAY.store(minimise_to_tray, Ordering::SeqCst);
        EXITING.store(false, Ordering::SeqCst);
        std::thread::Builder::new()
            .name("smtp4dev-tray".into())
            .spawn(tray_thread)
            .ok();
    }

    pub fn set_minimise_to_tray(value: bool) {
        MINIMISE_TO_TRAY.store(value, Ordering::SeqCst);
    }

    pub fn should_minimise_to_tray() -> bool {
        MINIMISE_TO_TRAY.load(Ordering::SeqCst) && !EXITING.load(Ordering::SeqCst)
    }

    pub fn hide_to_tray() {
        unsafe { hide_main_window() }
    }

    pub fn allow_exit() {
        EXITING.store(true, Ordering::SeqCst);
    }

    unsafe fn main_hwnd() -> HWND {
        MAIN_HWND.load(Ordering::SeqCst) as HWND
    }

    unsafe fn load_tray_icon() -> HICON {
        let mut candidates: Vec<std::path::PathBuf> = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("assets").join("icon.ico"));
                candidates.push(dir.join("app").join("icon.ico"));
                candidates.push(dir.join("icon.ico"));
            }
        }
        candidates.push(std::path::PathBuf::from("assets").join("icon.ico"));
        for p in candidates {
            if p.exists() {
                let w = wide(&p.to_string_lossy());
                let h = LoadImageW(std::ptr::null_mut(), w.as_ptr(), IMAGE_ICON, 32, 32, LR_LOADFROMFILE);
                if !h.is_null() {
                    return h as HICON;
                }
            }
        }
        LoadIconW(std::ptr::null_mut(), IDI_APPLICATION)
    }

    unsafe fn add_icon() {
        if ICON_VISIBLE.load(Ordering::SeqCst) {
            return;
        }
        let hwnd = TRAY_HWND.load(Ordering::SeqCst) as HWND;
        if hwnd.is_null() {
            return;
        }
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_ID;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = load_tray_icon();
        let tip = wide("smtp4dev");
        for (i, c) in tip.iter().take(nid.szTip.len() - 1).enumerate() {
            nid.szTip[i] = *c;
        }
        if Shell_NotifyIconW(NIM_ADD, &nid) != 0 {
            ICON_VISIBLE.store(true, Ordering::SeqCst);
        }
    }

    unsafe fn remove_icon() {
        if !ICON_VISIBLE.load(Ordering::SeqCst) {
            return;
        }
        let hwnd = TRAY_HWND.load(Ordering::SeqCst) as HWND;
        if !hwnd.is_null() {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = TRAY_ID;
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
        ICON_VISIBLE.store(false, Ordering::SeqCst);
    }

    unsafe fn show_main_window() {
        let hwnd = main_hwnd();
        if hwnd.is_null() {
            return;
        }
        if IsZoomed(hwnd) != 0 {
            ShowWindow(hwnd, SW_SHOWMAXIMIZED);
        } else {
            ShowWindow(hwnd, SW_SHOW);
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
        WINDOW_HIDDEN.store(false, Ordering::SeqCst);
    }

    unsafe fn hide_main_window() {
        let hwnd = main_hwnd();
        if hwnd.is_null() {
            return;
        }
        ShowWindow(hwnd, SW_HIDE);
        WINDOW_HIDDEN.store(true, Ordering::SeqCst);
    }

    unsafe fn toggle_main_window() {
        if WINDOW_HIDDEN.load(Ordering::SeqCst) {
            show_main_window();
        } else {
            hide_main_window();
        }
    }

    unsafe fn toggle_console() {
        let hwnd = GetConsoleWindow();
        if hwnd.is_null() {
            return;
        }
        let next = !CONSOLE_VISIBLE.load(Ordering::SeqCst);
        ShowWindow(hwnd, if next { SW_SHOW } else { SW_HIDE });
        CONSOLE_VISIBLE.store(next, Ordering::SeqCst);
    }

    unsafe fn show_context_menu(hwnd: HWND) {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let toggle_label = if WINDOW_HIDDEN.load(Ordering::SeqCst) { "Show" } else { "Hide" };
        let console_label = if CONSOLE_VISIBLE.load(Ordering::SeqCst) { "Hide console" } else { "Show console" };
        let t1 = wide(toggle_label);
        let t2 = wide(console_label);
        let t3 = wide("Exit");
        AppendMenuW(menu, MF_STRING, CMD_TOGGLE as usize, t1.as_ptr());
        AppendMenuW(menu, MF_STRING, CMD_CONSOLE as usize, t2.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(menu, MF_STRING, CMD_EXIT as usize, t3.as_ptr());
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, std::ptr::null()) as u32;
        DestroyMenu(menu);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        match cmd {
            CMD_TOGGLE => toggle_main_window(),
            CMD_CONSOLE => toggle_console(),
            CMD_EXIT => {
                allow_exit();
                let main = main_hwnd();
                if !main.is_null() {
                    PostMessageW(main, WM_CLOSE, 0, 0);
                }
            }
            _ => {}
        }
    }

    unsafe extern "system" fn tray_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        let taskbar_created = TASKBAR_CREATED.load(Ordering::SeqCst);
        if taskbar_created != 0 && msg == taskbar_created {
            if MINIMISE_TO_TRAY.load(Ordering::SeqCst) {
                ICON_VISIBLE.store(false, Ordering::SeqCst);
                add_icon();
            }
            return 0;
        }
        match msg {
            WM_TRAY => {
                let event = lparam as u32;
                if wparam as u32 == TRAY_ID {
                    match event {
                        WM_LBUTTONUP | WM_LBUTTONDBLCLK => toggle_main_window(),
                        WM_RBUTTONUP | WM_CONTEXTMENU => show_context_menu(hwnd),
                        _ => {}
                    }
                }
                0
            }
            WM_DESTROY => {
                remove_icon();
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    fn tray_thread() {
        unsafe {
            let taskbar_name = wide("TaskbarCreated");
            let taskbar_msg = RegisterWindowMessageW(taskbar_name.as_ptr());
            TASKBAR_CREATED.store(taskbar_msg, Ordering::SeqCst);
            let hinstance = GetModuleHandleW(std::ptr::null());
            let class_name = wide("Smtp4devTrayWindow");
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(tray_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_ptr(),
            };
            RegisterClassW(&wc);
            let title = wide("smtp4dev tray");
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return;
            }
            TRAY_HWND.store(hwnd as isize, Ordering::SeqCst);
            let console = GetConsoleWindow();
            if !console.is_null() {
                CONSOLE_VISIBLE.store(IsWindowVisible(console) != 0, Ordering::SeqCst);
            }

            let mut applied: Option<bool> = None;
            let mut msg: MSG = std::mem::zeroed();
            loop {
                while PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE) != 0 {
                    if msg.message == WM_QUIT {
                        return;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let want = MINIMISE_TO_TRAY.load(Ordering::SeqCst);
                if applied != Some(want) {
                    applied = Some(want);
                    if want {
                        add_icon();
                    } else {
                        remove_icon();
                        if WINDOW_HIDDEN.load(Ordering::SeqCst) {
                            show_main_window();
                        }
                    }
                }
                // Minimise to tray when the option is enabled (only after the
                // window has been visible once, so startup creation is untouched).
                let main = main_hwnd();
                if !main.is_null() && IsWindowVisible(main) != 0 {
                    SEEN_VISIBLE.store(true, Ordering::SeqCst);
                }
                if want && !main.is_null() && SEEN_VISIBLE.load(Ordering::SeqCst) && IsIconic(main) != 0 && !WINDOW_HIDDEN.load(Ordering::SeqCst) {
                    hide_main_window();
                }
                std::thread::sleep(std::time::Duration::from_millis(120));
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod macos_impl {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject};
    use objc2::{AnyThread, DefinedClass, MainThreadMarker, define_class, msg_send, sel};
    use objc2_app_kit::{
        NSApplication, NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem,
        NSVariableStatusItemLength, NSView,
    };
    use objc2_foundation::{NSData, NSSize, NSString};
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicBool, Ordering};

    static MINIMISE_TO_TRAY: AtomicBool = AtomicBool::new(true);
    static EXITING: AtomicBool = AtomicBool::new(false);

    struct TrayTargetIvars {
        ns_view: usize,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "Smtp4devTrayTarget"]
        #[ivars = TrayTargetIvars]
        struct TrayTarget;

        impl TrayTarget {
            #[unsafe(method(showWindow:))]
            fn show_window(&self, _sender: Option<&AnyObject>) {
                let view = unsafe { &*(self.ivars().ns_view as *const NSView) };
                if let Some(window) = view.window() {
                    window.deminiaturize(None);
                    window.makeKeyAndOrderFront(None);
                }
                if let Some(mtm) = MainThreadMarker::new() {
                    let app = NSApplication::sharedApplication(mtm);
                    app.unhide(None);
                    #[allow(deprecated)]
                    app.activateIgnoringOtherApps(true);
                }
            }

            #[unsafe(method(hideWindow:))]
            fn hide_window(&self, _sender: Option<&AnyObject>) {
                let view = unsafe { &*(self.ivars().ns_view as *const NSView) };
                if let Some(window) = view.window() {
                    window.orderOut(None);
                }
            }

            #[unsafe(method(exitApp:))]
            fn exit_app(&self, _sender: Option<&AnyObject>) {
                EXITING.store(true, Ordering::SeqCst);
                if let Some(mtm) = MainThreadMarker::new() {
                    NSApplication::sharedApplication(mtm).terminate(None);
                }
            }
        }
    );

    struct TrayState {
        status_item: Retained<NSStatusItem>,
        _target: Retained<TrayTarget>,
        ns_view: usize,
    }

    thread_local! {
        static STATE: RefCell<Option<TrayState>> = const { RefCell::new(None) };
    }

    fn make_target(ns_view: usize) -> Retained<TrayTarget> {
        let this = TrayTarget::alloc().set_ivars(TrayTargetIvars { ns_view });
        unsafe { msg_send![super(this), init] }
    }

    fn make_item(
        mtm: MainThreadMarker,
        title: &str,
        action: objc2::runtime::Sel,
        target: &TrayTarget,
    ) -> Retained<NSMenuItem> {
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &NSString::from_str(title),
                Some(action),
                &NSString::from_str(""),
            )
        };
        unsafe { item.setTarget(Some(target as &AnyObject)) };
        item
    }

    pub fn start(ns_view: isize, minimise_to_tray: bool) {
        MINIMISE_TO_TRAY.store(minimise_to_tray, Ordering::SeqCst);
        EXITING.store(false, Ordering::SeqCst);
        let Some(mtm) = MainThreadMarker::new() else { return; };
        let target = make_target(ns_view as usize);

        let status_item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        status_item.setAutosaveName(Some(&NSString::from_str("smtp4dev-tray")));
        if let Some(button) = status_item.button(mtm) {
            let data = NSData::with_bytes(include_bytes!("../../../assets/tray-icon.png"));
            if let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) {
                image.setSize(NSSize::new(18.0, 18.0));
                image.setTemplate(true);
                button.setImage(Some(&image));
            }
            button.setToolTip(Some(&NSString::from_str("smtp4dev")));
        }

        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        menu.addItem(&make_item(mtm, "Show smtp4dev", sel!(showWindow:), &target));
        menu.addItem(&make_item(mtm, "Hide smtp4dev", sel!(hideWindow:), &target));
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&make_item(mtm, "Exit smtp4dev", sel!(exitApp:), &target));
        status_item.setMenu(Some(&menu));
        status_item.setVisible(minimise_to_tray);

        STATE.with(|slot| {
            *slot.borrow_mut() = Some(TrayState {
                status_item,
                _target: target,
                ns_view: ns_view as usize,
            });
        });
    }

    pub fn set_minimise_to_tray(value: bool) {
        MINIMISE_TO_TRAY.store(value, Ordering::SeqCst);
        STATE.with(|slot| {
            if let Some(state) = slot.borrow().as_ref() {
                state.status_item.setVisible(value);
            }
        });
        if !value {
            show_main_window();
        }
    }

    pub fn should_minimise_to_tray() -> bool {
        MINIMISE_TO_TRAY.load(Ordering::SeqCst) && !EXITING.load(Ordering::SeqCst)
    }

    pub fn hide_to_tray() {
        let ns_view = STATE.with(|slot| slot.borrow().as_ref().map(|state| state.ns_view));
        if let Some(ns_view) = ns_view {
            if let Some(mtm) = MainThreadMarker::new() {
                let view = unsafe { &*(ns_view as *const NSView) };
                if let Some(window) = view.window() {
                    let _ = mtm;
                    window.orderOut(None);
                }
            }
        }
    }

    pub fn allow_exit() {
        EXITING.store(true, Ordering::SeqCst);
    }

    fn show_main_window() {
        let ns_view = STATE.with(|slot| slot.borrow().as_ref().map(|state| state.ns_view));
        if let Some(ns_view) = ns_view {
            let view = unsafe { &*(ns_view as *const NSView) };
            if let Some(window) = view.window() {
                window.deminiaturize(None);
                window.makeKeyAndOrderFront(None);
            }
            if let Some(mtm) = MainThreadMarker::new() {
                let app = NSApplication::sharedApplication(mtm);
                app.unhide(None);
                #[allow(deprecated)]
                app.activateIgnoringOtherApps(true);
            }
        }
    }
}

#[cfg(windows)]
pub use windows_impl::{allow_exit, hide_to_tray, set_minimise_to_tray, should_minimise_to_tray, start};

#[cfg(target_os = "macos")]
pub use macos_impl::{allow_exit, hide_to_tray, set_minimise_to_tray, should_minimise_to_tray, start};

#[cfg(not(any(windows, target_os = "macos")))]
pub fn start(_main: isize, _minimise_to_tray: bool) {}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn set_minimise_to_tray(_value: bool) {}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn should_minimise_to_tray() -> bool {
    false
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn hide_to_tray() {}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn allow_exit() {}
