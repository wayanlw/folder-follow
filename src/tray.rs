//! Tray icon with a context menu: Pause, Start with Windows, Open log, Exit.
//! A hidden top-level window receives the tray callbacks. It must be top-level, not
//! message-only, so it receives the TaskbarCreated broadcast after Explorer restarts.
//! Adapted from pane-pogo.

use crate::{applog, follow, startup};
use std::iter::once;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_ERROR, NIIF_INFO, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFY_ICON_INFOTIP_FLAGS, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, GetCursorPos,
    GetSystemMetrics, HICON, IDI_APPLICATION, IMAGE_ICON, LR_SHARED, LoadIconW, LoadImageW,
    MF_CHECKED, MF_STRING, MF_UNCHECKED, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SM_CXSMICON, SM_CYSMICON, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON,
    TrackPopupMenu, WINDOW_EX_STYLE, WM_APP, WM_COMMAND, WM_DESTROY, WM_RBUTTONUP,
    WM_SETTINGCHANGE, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::PCWSTR;

/// Window class of the hidden tray window. main.rs looks it up for single instance.
pub const CLASS: &str = "FolderFollowTray";
const WM_TRAY: u32 = WM_APP + 1;
const CMD_PAUSE: usize = 1;
const CMD_STARTUP: usize = 2;
const CMD_LOG: usize = 3;
const CMD_EXIT: usize = 4;
const CMD_AUTOFOLLOW: usize = 5;

/// Id of the "TaskbarCreated" message, registered at startup.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(once(0)).collect()
}

fn copy_into(dst: &mut [u16], s: &str) {
    let max = dst.len() - 1;
    for (d, c) in dst
        .iter_mut()
        .zip(s.encode_utf16().take(max).chain(once(0)))
    {
        *d = c;
    }
}

fn base_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    }
}

fn tooltip() -> String {
    if follow::is_paused() {
        "folder-follow (paused)".into()
    } else {
        "folder-follow".into()
    }
}

/// Creates the hidden window and adds the tray icon. Returns the window handle.
pub fn create() -> Result<HWND, String> {
    let class = wide(CLASS);
    let hinstance = unsafe { GetModuleHandleW(None) }.map_err(|e| e.to_string())?;
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: PCWSTR(class.as_ptr()),
        ..Default::default()
    };
    unsafe { RegisterClassW(&wc) };
    TASKBAR_CREATED.store(
        unsafe { RegisterWindowMessageW(PCWSTR(wide("TaskbarCreated").as_ptr())) },
        Ordering::Relaxed,
    );

    // Never shown: no WS_VISIBLE.
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(wide("folder-follow").as_ptr()),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
    }
    .map_err(|e| e.to_string())?;

    add_icon(hwnd)?;
    Ok(hwnd)
}

/// Resource ids of the icons embedded by build.rs (assets/folder-follow.rc).
const ICON_ACTIVE: usize = 1;
const ICON_PAUSED: usize = 2;
const ICON_ACTIVE_DARK: usize = 3;
const ICON_PAUSED_DARK: usize = 4;

/// True when the taskbar uses the light theme. Windows 11 defaults to a dark
/// taskbar, so a missing value counts as dark.
fn light_taskbar() -> bool {
    let mut value: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr()),
            PCWSTR(wide("SystemUsesLightTheme").as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    rc == ERROR_SUCCESS && value != 0
}

/// The tray icon for the current state and taskbar theme, at the small-icon
/// size. Falls back to the generic Windows icon so the tray never ends up without one.
pub fn tray_icon() -> Result<HICON, String> {
    let id = match (follow::is_paused(), light_taskbar()) {
        (false, true) => ICON_ACTIVE,
        (true, true) => ICON_PAUSED,
        (false, false) => ICON_ACTIVE_DARK,
        (true, false) => ICON_PAUSED_DARK,
    };
    let app = unsafe {
        let hinstance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        // LR_SHARED: Windows caches the handle, so repeated loads don't leak.
        LoadImageW(
            Some(hinstance.into()),
            PCWSTR(id as *const u16),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_SHARED,
        )
    };
    match app {
        Ok(h) => Ok(HICON(h.0)),
        Err(e) => {
            applog::write(&format!(
                "Tray icon: embedded icon {id} not loaded ({e}), using the default"
            ));
            unsafe { LoadIconW(None, IDI_APPLICATION) }.map_err(|e| e.to_string())
        }
    }
}

fn add_icon(hwnd: HWND) -> Result<(), String> {
    let mut data = base_data(hwnd);
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = WM_TRAY;
    data.hIcon = tray_icon()?;
    copy_into(&mut data.szTip, &tooltip());
    if unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool() {
        Ok(())
    } else {
        Err("could not add the tray icon".into())
    }
}

/// Refreshes the icon and tooltip after a pause, resume or theme change.
fn update_state(hwnd: HWND) {
    let mut data = base_data(hwnd);
    data.uFlags = NIF_TIP;
    if let Ok(icon) = tray_icon() {
        data.uFlags |= NIF_ICON;
        data.hIcon = icon;
    }
    copy_into(&mut data.szTip, &tooltip());
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}

/// Removes the tray icon. Call before the process exits.
pub fn remove(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &base_data(hwnd));
    }
}

/// Shows a balloon notification from the tray icon.
pub fn notify(hwnd: HWND, title: &str, text: &str, error: bool) {
    let mut data = base_data(hwnd);
    data.uFlags = NIF_INFO;
    data.dwInfoFlags = if error { NIIF_ERROR } else { NIIF_INFO } | NOTIFY_ICON_INFOTIP_FLAGS(0);
    copy_into(&mut data.szInfoTitle, title);
    copy_into(&mut data.szInfo, text);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}

/// Pauses or resumes dialog redirects from the tray menu.
fn toggle_pause(hwnd: HWND) {
    let paused = !follow::is_paused();
    follow::set_paused(paused);
    applog::write(if paused { "Paused" } else { "Resumed" });
    update_state(hwnd);
    let (title, text) = if paused {
        (
            "folder-follow paused",
            "Dialogs open as Windows normally does.",
        )
    } else {
        (
            "folder-follow resumed",
            "Dialogs follow the latest Explorer folder.",
        )
    };
    notify(hwnd, title, text, false);
}

fn show_menu(hwnd: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let check = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
        let pause_label = wide("Pause");
        let _ = AppendMenuW(
            menu,
            MF_STRING | check(follow::is_paused()),
            CMD_PAUSE,
            PCWSTR(pause_label.as_ptr()),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING | check(follow::auto_follow()),
            CMD_AUTOFOLLOW,
            PCWSTR(wide("Auto-follow").as_ptr()),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING | check(startup::is_enabled()),
            CMD_STARTUP,
            PCWSTR(wide("Start with Windows").as_ptr()),
        );
        let _ = AppendMenuW(menu, MF_STRING, CMD_LOG, PCWSTR(wide("Open log").as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, CMD_EXIT, PCWSTR(wide("Exit").as_ptr()));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Required so the menu closes when the user clicks elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
    }
}

fn open_log() {
    let Some(path) = applog::path() else {
        return;
    };
    if let Err(e) = std::process::Command::new("notepad.exe").arg(path).spawn() {
        applog::write(&format!("Could not open the log: {e}"));
    }
}

fn toggle_startup(hwnd: HWND) {
    let on = !startup::is_enabled();
    match startup::set_enabled(on) {
        Ok(Some(path)) => {
            applog::write(&format!("Start with Windows on: {}", path.display()));
            notify(
                hwnd,
                "Starts with Windows",
                &format!("folder-follow will start from {}", path.display()),
                false,
            );
        }
        Ok(None) => applog::write("Start with Windows off"),
        Err(e) => {
            applog::write(&format!("Start with Windows: {e}"));
            notify(hwnd, "Could not turn on Start with Windows", &e, true);
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_created = TASKBAR_CREATED.load(Ordering::Relaxed);
    if taskbar_created != 0 && msg == taskbar_created {
        // Explorer restarted and lost our icon. Delete first in case it still exists,
        // so NIM_ADD cannot fail on a duplicate.
        remove(hwnd);
        if let Err(e) = add_icon(hwnd) {
            applog::write(&format!("Re-adding tray icon failed: {e}"));
        } else {
            applog::write("Explorer restarted; tray icon re-added");
        }
        return LRESULT(0);
    }
    match msg {
        WM_TRAY if lparam.0 as u32 == WM_RBUTTONUP => show_menu(hwnd),
        WM_COMMAND => match wparam.0 & 0xFFFF {
            CMD_PAUSE => toggle_pause(hwnd),
            CMD_AUTOFOLLOW => {
                let on = !follow::auto_follow();
                follow::set_auto_follow(on);
                applog::write(if on {
                    "Auto-follow on"
                } else {
                    "Auto-follow off"
                });
            }
            CMD_STARTUP => toggle_startup(hwnd),
            CMD_LOG => open_log(),
            CMD_EXIT => unsafe { PostQuitMessage(0) },
            _ => {}
        },
        // Sent on a light/dark theme switch ("ImmersiveColorSet") among others.
        // Refreshing is cheap (LR_SHARED), so no need to inspect lparam.
        WM_SETTINGCHANGE => update_state(hwnd),
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
