//! Recent folders: a small button at the right end of each Open/Save dialog's file
//! name box. Its menu lists up to five recently active folders that are still open.
//! Picking one navigates the dialog there, as if its path had been typed.

use std::cell::{Cell, RefCell};

use crate::{follow, tray};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BM_SETIMAGE, BN_CLICKED, BS_ICON, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyMenu, GA_ROOT, GetAncestor, GetCursorPos, GetForegroundWindow,
    GetWindowRect, IMAGE_ICON, IsWindow, IsWindowVisible, MF_GRAYED, MF_STRING, RegisterClassW,
    SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SendMessageW,
    SetForegroundWindow, SetMenuDefaultItem, SetWindowPos, ShowWindow, TPM_LEFTALIGN,
    TPM_RETURNCMD, TrackPopupMenu, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COMMAND, WNDCLASSW, WS_CHILD,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows::core::PCWSTR;

/// Window class of the button's popup window.
const CLASS: &str = "FolderFollowRecent";
/// Side of the square button, in pixels.
const SIZE: i32 = 20;
/// Folders offered in the menu.
const MAX_ITEMS: usize = 5;
/// Folders remembered. Closed ones are kept until they fall off this list.
const MRU_KEEP: usize = 20;
/// Menu item ids start here; item i is `CMD_FIRST + i`.
const CMD_FIRST: usize = 100;

thread_local! {
    /// Remembered folders, most recently active first.
    #[allow(clippy::missing_const_for_thread_local)]
    static MRU: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Button popup window as a raw handle; 0 until first shown.
    #[allow(clippy::missing_const_for_thread_local)]
    static BUTTON: Cell<isize> = const { Cell::new(0) };
    /// Dialog and its file name box that the button serves, while one is open.
    #[allow(clippy::missing_const_for_thread_local)]
    static TARGET: Cell<Option<(isize, isize)>> = const { Cell::new(None) };
}

/// Records that `folder` was just active. Case-insensitive, so it moves to the front.
pub fn remember(folder: &str) {
    MRU.with(|m| {
        let mut m = m.borrow_mut();
        m.retain(|f| !f.eq_ignore_ascii_case(folder));
        m.insert(0, folder.to_string());
        m.truncate(MRU_KEEP);
    });
}

/// Remembered folders that are still open, most recent first. Open folders never
/// remembered follow them, so the list is never short of open folders.
fn recent_open() -> Vec<String> {
    let open = follow::open_folders();
    let mut list: Vec<String> = MRU.with(|m| {
        m.borrow()
            .iter()
            .filter(|f| open.iter().any(|o| o.eq_ignore_ascii_case(f)))
            .cloned()
            .collect()
    });
    for o in &open {
        if !list.iter().any(|f| f.eq_ignore_ascii_case(o)) {
            list.push(o.clone());
        }
    }
    list.truncate(MAX_ITEMS);
    list
}

/// Registers the button's window class. Call once at startup.
pub fn register_class() -> Result<(), String> {
    let class = tray::wide(CLASS);
    let hinstance = unsafe { GetModuleHandleW(None) }.map_err(|e| e.to_string())?;
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: PCWSTR(class.as_ptr()),
        ..Default::default()
    };
    if unsafe { RegisterClassW(&wc) } == 0 {
        return Err("could not register the recent-folders window class".into());
    }
    Ok(())
}

/// The button's popup window, created on first use. Its child is a push button.
fn button() -> Option<HWND> {
    let existing = BUTTON.with(Cell::get);
    if existing != 0 {
        return Some(HWND(existing as *mut _));
    }
    let class = tray::wide(CLASS);
    let hinstance = unsafe { GetModuleHandleW(None) }.ok()?;
    let popup = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            PCWSTR(class.as_ptr()),
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            SIZE,
            SIZE,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
    }
    .ok()?;
    let child = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(tray::wide("BUTTON").as_ptr()),
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_ICON as u32),
            0,
            0,
            SIZE,
            SIZE,
            Some(popup),
            None,
            Some(hinstance.into()),
            None,
        )
    }
    .ok()?;
    // The program's own tray icon, so the button matches the app.
    if let Ok(icon) = tray::tray_icon() {
        unsafe {
            SendMessageW(
                child,
                BM_SETIMAGE,
                Some(WPARAM(IMAGE_ICON.0 as usize)),
                Some(LPARAM(icon.0 as isize)),
            );
        }
    }
    BUTTON.with(|b| b.set(popup.0 as isize));
    Some(popup)
}

/// Moves the button to the right end of the file name box, vertically centred.
fn place(btn: HWND, edit: HWND) {
    let mut r = RECT::default();
    if unsafe { GetWindowRect(edit, &mut r) }.is_err() {
        return;
    }
    let x = r.right - SIZE - 2;
    let y = (r.top + r.bottom - SIZE) / 2;
    unsafe {
        let _ = SetWindowPos(
            btn,
            None,
            x,
            y,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
        );
    }
}

/// Shows the button for a file dialog that is ready for it.
pub fn show_for(dialog: HWND, edit: HWND) {
    TARGET.with(|t| t.set(Some((dialog.0 as isize, edit.0 as isize))));
    if let Some(btn) = button() {
        place(btn, edit);
        unsafe {
            let _ = ShowWindow(btn, SW_SHOWNOACTIVATE);
        }
    }
}

/// Runs every timer tick. Keeps the button on its dialog's file name box, and
/// hides it once the dialog closes or is hidden.
pub fn tick() {
    let Some((dialog, edit)) = TARGET.with(Cell::get) else {
        return;
    };
    let dialog = HWND(dialog as *mut _);
    let edit = HWND(edit as *mut _);
    let btn = BUTTON.with(Cell::get);
    let alive =
        unsafe { IsWindow(Some(dialog)) }.as_bool() && unsafe { IsWindowVisible(dialog) }.as_bool();
    if !alive {
        TARGET.with(|t| t.set(None));
        if btn != 0 {
            unsafe {
                let _ = ShowWindow(HWND(btn as *mut _), SW_HIDE);
            }
        }
        return;
    }
    if btn == 0 || !unsafe { IsWindow(Some(edit)) }.as_bool() {
        return;
    }
    // Show the button only while its dialog (or the button's own menu) has focus.
    // Otherwise it would float over other programs while the dialog sits in the background.
    let btn = HWND(btn as *mut _);
    let fg = unsafe { GetForegroundWindow() };
    let focused = fg == btn || unsafe { GetAncestor(fg, GA_ROOT) } == dialog;
    let visible = unsafe { IsWindowVisible(btn) }.as_bool();
    if focused {
        place(btn, edit);
        if !visible {
            unsafe {
                let _ = ShowWindow(btn, SW_SHOWNOACTIVATE);
            }
        }
    } else if visible {
        unsafe {
            let _ = ShowWindow(btn, SW_HIDE);
        }
    }
}

/// Opens the recent-folders menu under the cursor and navigates the dialog to the pick.
fn show_menu(owner: HWND) {
    let folders = recent_open();
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        if folders.is_empty() {
            let _ = AppendMenuW(
                menu,
                MF_STRING | MF_GRAYED,
                0,
                PCWSTR(tray::wide("No open folders").as_ptr()),
            );
        }
        for (i, folder) in folders.iter().enumerate() {
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_FIRST + i,
                PCWSTR(tray::wide(folder).as_ptr()),
            );
        }
        // Bold the top item: the last active folder, and the one Enter picks.
        if !folders.is_empty() {
            let _ = SetMenuDefaultItem(menu, 0, 1);
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Required so the menu closes when the user clicks elsewhere.
        let _ = SetForegroundWindow(owner);
        let picked = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_RETURNCMD,
            pt.x,
            pt.y,
            None,
            owner,
            None,
        )
        .0 as usize;
        let _ = DestroyMenu(menu);

        let Some(folder) = picked.checked_sub(CMD_FIRST).and_then(|i| folders.get(i)) else {
            return;
        };
        if let Some((dialog, edit)) = TARGET.with(Cell::get) {
            let dialog = HWND(dialog as *mut _);
            follow::navigate(dialog, HWND(edit as *mut _), folder);
            let _ = SetForegroundWindow(dialog);
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // A button click arrives as WM_COMMAND with BN_CLICKED in the high word.
    if msg == WM_COMMAND && ((wparam.0 >> 16) as u32) == BN_CLICKED {
        show_menu(hwnd);
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
