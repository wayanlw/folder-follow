//! folder-follow: Open and Save dialogs open in the folder of the most recently
//! active File Explorer window. Runs as a tray app. See docs/design.md.
//!
//! Usage:
//!   folder-follow          start the tray app
//!   folder-follow --list   write every Explorer tab and its folder to the log, then exit

// GUI app: no console window. Output goes to the log file (see applog.rs).
#![windows_subsystem = "windows"]

mod applog;
mod follow;
mod recent;
mod startup;
mod tray;

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, FindWindowW, GetMessageW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK,
    MESSAGEBOX_STYLE, MSG, MessageBoxW, TranslateMessage,
};
use windows::core::PCWSTR;

fn main() {
    if let Err(e) = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok() {
        applog::write(&format!("COM init failed: {e}"));
        message_box(
            &format!("folder-follow could not start.\n\n{e}"),
            MB_ICONERROR,
        );
        std::process::exit(1);
    }

    if std::env::args().any(|a| a == "--list") {
        follow::log_tabs();
        return;
    }

    // Single instance: a second copy would redirect every dialog twice.
    let class = tray::wide(tray::CLASS);
    if unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) }.is_ok() {
        message_box(
            "folder-follow is already running. Find it in the tray.",
            MB_ICONINFORMATION,
        );
        return;
    }

    let tray_hwnd = match tray::create() {
        Ok(h) => h,
        Err(e) => {
            applog::write(&format!("Tray icon: {e}"));
            message_box(
                &format!("folder-follow could not start its tray icon.\n\n{e}"),
                MB_ICONERROR,
            );
            std::process::exit(1);
        }
    };
    applog::write("Started");

    if let Err(e) = recent::register_class() {
        applog::write(&format!("Recent folders button disabled: {e}"));
    }
    follow::load_settings();
    let hooks = follow::install();

    let mut msg = MSG::default();
    loop {
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if r.0 <= 0 {
            break; // 0 = WM_QUIT, -1 = error
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    follow::uninstall(hooks);
    tray::remove(tray_hwnd);
    applog::write("Exited");
}

fn message_box(text: &str, icon: MESSAGEBOX_STYLE) {
    let text = tray::wide(text);
    let title = tray::wide("folder-follow");
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | icon,
        );
    }
}
