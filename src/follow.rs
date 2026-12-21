//! Tracks the most recently active File Explorer or FreeCommander window. When a file dialog
//! appears, types that folder into the dialog's file name box, presses OK, then
//! restores the original file name.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use crate::{applog, recent, tray};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, IServiceProvider};
use windows::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Shell::{
    IFolderView, IPersistFolder2, IShellBrowser, IShellWindows, IWebBrowser2, SHGetPathFromIDListW,
    SID_STopLevelBrowser, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_SYSTEM_DIALOGSTART, EVENT_SYSTEM_FOREGROUND, EnumChildWindows, FindWindowExW,
    FindWindowW, GA_ROOT, GetAncestor, GetClassNameW, GetDlgCtrlID, GetWindowTextW,
    GetWindowThreadProcessId, IDOK, IsWindow, IsWindowVisible, KillTimer, SMTO_ABORTIFHUNG,
    SendMessageTimeoutW, SendMessageW, SetTimer, WINEVENT_OUTOFCONTEXT, WM_COMMAND, WM_GETTEXT,
    WM_NULL, WM_SETREDRAW, WM_SETTEXT,
};
use windows::core::{BOOL, Interface, PCWSTR, w};

// The initialisers are already const; clippy's lint misfires on this form.
thread_local! {
    /// Most recently active file manager window: Explorer or FreeCommander.
    /// Its folder is read on demand, so navigation inside it is always current.
    #[allow(clippy::missing_const_for_thread_local)]
    static LAST_SOURCE: Cell<Option<isize>> = const { Cell::new(None) };
    /// Last (dialog, folder) redirect. A dialog is redirected again only when
    /// the target folder changes or the user visits Explorer or FreeCommander,
    /// so their own navigation survives switching to other apps.
    #[allow(clippy::missing_const_for_thread_local)]
    static APPLIED: RefCell<Option<(isize, String)>> = const { RefCell::new(None) };
    /// Dialog waiting to be redirected, when it was first seen, and whether
    /// its app runs as admin while folder-follow does not.
    #[allow(clippy::missing_const_for_thread_local)]
    static PENDING: Cell<Option<(isize, Instant, bool)>> = const { Cell::new(None) };
    /// Whether folder-follow itself runs as admin. Set by `install`.
    #[allow(clippy::missing_const_for_thread_local)]
    static SELF_ADMIN: Cell<bool> = const { Cell::new(false) };
    /// When paused, dialogs are left alone. Explorer is still tracked.
    #[allow(clippy::missing_const_for_thread_local)]
    static PAUSED: Cell<bool> = const { Cell::new(false) };
    /// When off, dialogs are not redirected. Loaded from settings at startup.
    #[allow(clippy::missing_const_for_thread_local)]
    static AUTO_FOLLOW: Cell<bool> = const { Cell::new(true) };
}

/// Wait this long after a dialog appears before touching it. Sending OK while
/// the dialog is still being created crashed Excel in comdlg32.dll. 500 ms
/// fixed it but felt slow; 150 ms passed testing.
const SETTLE: Duration = Duration::from_millis(150);
/// Give up on a dialog that never becomes ready.
const GIVE_UP: Duration = Duration::from_secs(5);
/// How often the timer checks a pending dialog.
const TICK_MS: u32 = 30;

pub fn is_paused() -> bool {
    PAUSED.with(Cell::get)
}

pub fn set_paused(paused: bool) {
    PAUSED.with(|p| p.set(paused));
    PENDING.with(|p| p.set(None));
}

/// Whether dialogs are redirected to the active folder. Off leaves them where
/// Windows opens them; the recent-folder buttons still work.
pub fn auto_follow() -> bool {
    AUTO_FOLLOW.with(Cell::get)
}

/// Turns auto-follow on or off and saves the choice for the next start.
pub fn set_auto_follow(on: bool) {
    AUTO_FOLLOW.with(|a| a.set(on));
    let Some(path) = settings_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = if on {
        "auto-follow=on"
    } else {
        "auto-follow=off"
    };
    if let Err(e) = std::fs::write(&path, text) {
        applog::write(&format!("Could not save settings: {e}"));
    }
}

/// Loads the saved auto-follow choice. Call once at startup; on by default.
pub fn load_settings() {
    let on = settings_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_none_or(|t| !t.contains("auto-follow=off"));
    AUTO_FOLLOW.with(|a| a.set(on));
}

/// Settings file, beside the log in %APPDATA%\folder-follow.
fn settings_path() -> Option<std::path::PathBuf> {
    Some(applog::path()?.with_file_name("settings.txt"))
}

/// Hooks and timer that drive the tracking. They need a message loop on the
/// thread that calls `install`.
pub struct Hooks {
    foreground: HWINEVENTHOOK,
    dialog: HWINEVENTHOOK,
    timer: usize,
}

pub fn install() -> Hooks {
    SELF_ADMIN.with(|s| s.set(runs_as_admin(std::process::id())));
    unsafe {
        let foreground = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        let dialog = SetWinEventHook(
            EVENT_SYSTEM_DIALOGSTART,
            EVENT_SYSTEM_DIALOGSTART,
            None,
            Some(on_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        let timer = SetTimer(None, 0, TICK_MS, Some(on_timer));
        Hooks {
            foreground,
            dialog,
            timer,
        }
    }
}

pub fn uninstall(hooks: Hooks) {
    unsafe {
        let _ = UnhookWinEvent(hooks.foreground);
        let _ = UnhookWinEvent(hooks.dialog);
        let _ = KillTimer(None, hooks.timer);
    }
}

/// Writes every Explorer tab and its folder to the log. For diagnosis.
pub fn log_tabs() {
    match explorer_tabs() {
        Ok(tabs) => {
            for t in tabs {
                applog::write(&format!(
                    "tab {:?} active={} {}",
                    t.top.0,
                    t.active,
                    t.path.as_deref().unwrap_or("<not a folder>")
                ));
            }
        }
        Err(e) => applog::write(&format!("Could not list Explorer windows: {e}")),
    }
}

/// First descendant of `parent` that matches `pred`.
fn find_descendant(parent: HWND, pred: &dyn Fn(HWND) -> bool) -> Option<HWND> {
    struct Ctx<'a> {
        pred: &'a dyn Fn(HWND) -> bool,
        found: Option<HWND>,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lp: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lp.0 as *mut Ctx) };
        if (ctx.pred)(hwnd) {
            ctx.found = Some(hwnd);
            false.into()
        } else {
            true.into()
        }
    }
    let mut ctx = Ctx { pred, found: None };
    unsafe {
        let _ = EnumChildWindows(Some(parent), Some(cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.found
}

/// File name box of a file dialog. Control 1148 (cmb13) is a combo box with an
/// Edit inside in Open dialogs; control 1001 is the same in Save dialogs;
/// control 1152 (edt1) is a plain Edit in older dialogs. Other apps' dialogs
/// often use 1001 too, so it counts only inside the modern file dialog,
/// which holds a DUIViewWndClassName window.
fn filename_edit(dialog: HWND) -> Option<HWND> {
    let modern = find_descendant(dialog, &|h| class_name(h) == "DUIViewWndClassName").is_some();
    let ctl = find_descendant(dialog, &|h| match unsafe { GetDlgCtrlID(h) } {
        1148 | 1152 => true,
        1001 => modern,
        _ => false,
    })?;
    if class_name(ctl) == "Edit" {
        return Some(ctl);
    }
    find_descendant(ctl, &|h| class_name(h) == "Edit")
}

fn get_text(hwnd: HWND) -> Vec<u16> {
    let mut buf = vec![0u16; 1024];
    let n = unsafe {
        SendMessageW(
            hwnd,
            WM_GETTEXT,
            Some(WPARAM(buf.len())),
            Some(LPARAM(buf.as_mut_ptr() as isize)),
        )
    };
    buf.truncate(n.0.max(0) as usize);
    buf
}

fn set_text(hwnd: HWND, text: &[u16]) {
    let mut z = text.to_vec();
    z.push(0);
    unsafe { SendMessageW(hwnd, WM_SETTEXT, None, Some(LPARAM(z.as_ptr() as isize))) };
}

/// True when the dialog's thread answers a message, so it is not busy creating
/// or navigating.
fn responsive(hwnd: HWND) -> bool {
    let r = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_NULL,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            200,
            None,
        )
    };
    r.0 != 0
}

/// Navigate a file dialog to `folder`. The caller checks it is ready.
/// Returns false, without pressing OK, when the file name box does not hold
/// the folder after the write: OK would then act on the old text, such as
/// saving a file in the wrong folder.
fn redirect(dialog: HWND, edit: HWND, folder: &str) -> bool {
    let original = get_text(edit);
    let path: Vec<u16> = folder.encode_utf16().collect();
    // Stop the file name box drawing, so the typed path does not flash.
    set_redraw(edit, false);
    set_text(edit, &path);
    let ok = get_text(edit) == path;
    if ok {
        unsafe { SendMessageW(dialog, WM_COMMAND, Some(WPARAM(IDOK.0 as usize)), None) };
    }
    set_text(edit, &original);
    set_redraw(edit, true);
    ok
}

/// Turns drawing of a window on or off. Turning it on repaints the window.
fn set_redraw(hwnd: HWND, on: bool) {
    unsafe {
        SendMessageW(hwnd, WM_SETREDRAW, Some(WPARAM(on as usize)), None);
        if on {
            let _ = InvalidateRect(Some(hwnd), None, true);
        }
    }
}

/// True when the process runs as admin. False when it cannot be checked.
fn runs_as_admin(pid: u32) -> bool {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut token = HANDLE::default();
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = OpenProcessToken(process, TOKEN_QUERY, &mut token).is_ok()
            && GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut elevation as *mut _ as *mut _),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
            .is_ok();
        if !token.is_invalid() {
            let _ = CloseHandle(token);
        }
        let _ = CloseHandle(process);
        ok && elevation.TokenIsElevated != 0
    }
}

/// True when the window's app runs as admin and folder-follow does not.
/// Windows blocks messages from a normal app to an admin app, so such a
/// dialog cannot be redirected.
fn admin_only(hwnd: HWND) -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid != 0 && !SELF_ADMIN.with(Cell::get) && runs_as_admin(pid)
}

/// Runs every `TICK_MS`. Redirects the pending dialog once it is ready.
unsafe extern "system" fn on_timer(_hwnd: HWND, _msg: u32, _id: usize, _time: u32) {
    recent::tick();
    let Some((raw, seen, admin)) = PENDING.with(Cell::get) else {
        return;
    };
    let dialog = HWND(raw as *mut _);
    let age = seen.elapsed();
    if !unsafe { IsWindow(Some(dialog)) }.as_bool() || age > GIVE_UP {
        PENDING.with(|p| p.set(None));
        return;
    }
    if admin {
        // Log file dialogs only; message boxes in admin apps are not news.
        if filename_edit(dialog).is_some() {
            applog::write(&format!(
                "Skipped \"{}\": the app runs as admin",
                window_title(dialog)
            ));
        }
        PENDING.with(|p| p.set(None));
        return;
    }
    if age < SETTLE || !unsafe { IsWindowVisible(dialog) }.as_bool() || !responsive(dialog) {
        return;
    }
    let Some(edit) = filename_edit(dialog) else {
        // Not a file dialog, such as a message box.
        PENDING.with(|p| p.set(None));
        return;
    };
    recent::show_for(dialog, edit);
    PENDING.with(|p| p.set(None));
    // Read the folder now, not at the last window switch: the user may have
    // navigated inside Explorer since then, and that folder is the last active one.
    let target = target_folder();
    if let Some(f) = &target {
        recent::remember(f);
    }
    if !auto_follow() {
        return;
    }
    let Some(folder) = target else {
        return;
    };
    let key = (raw, folder);
    if APPLIED.with(|a| a.borrow().as_ref() == Some(&key)) {
        return;
    }
    if !redirect(dialog, edit, &key.1) {
        applog::write(&format!(
            "Not redirected \"{}\": the file name box did not take {}",
            window_title(dialog),
            key.1
        ));
        return;
    }
    applog::write(&format!(
        "Redirected \"{}\" to {}",
        window_title(dialog),
        key.1
    ));
    APPLIED.with(|a| *a.borrow_mut() = Some(key));
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// One Explorer tab: its top-level window, whether it is the visible tab,
/// and its file-system folder. `None` means a non-folder view such as This PC.
struct Tab {
    top: HWND,
    active: bool,
    path: Option<String>,
}

fn tab_info(browser: &IWebBrowser2) -> windows::core::Result<Tab> {
    unsafe {
        let top = HWND(browser.HWND()?.0 as *mut _);
        let sp: IServiceProvider = browser.cast()?;
        let sb: IShellBrowser = sp.QueryService(&SID_STopLevelBrowser)?;
        // The visible tab is the first ShellTabWindowClass child.
        let tab_hwnd = sb.GetWindow()?;
        let first_tab =
            FindWindowExW(Some(top), None, w!("ShellTabWindowClass"), None).unwrap_or_default();
        let active = tab_hwnd == first_tab;
        let view: IFolderView = sb.QueryActiveShellView()?.cast()?;
        let folder: IPersistFolder2 = view.GetFolder()?;
        let pidl = folder.GetCurFolder()?;
        let mut buf = [0u16; 260];
        let ok = SHGetPathFromIDListW(pidl, &mut buf).as_bool();
        CoTaskMemFree(Some(pidl as *const _));
        let path = ok.then(|| {
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            String::from_utf16_lossy(&buf[..len])
        });
        Ok(Tab { top, active, path })
    }
}

fn explorer_tabs() -> windows::core::Result<Vec<Tab>> {
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
        let mut tabs = Vec::new();
        for i in 0..windows.Count()? {
            let Ok(disp) = windows.Item(&VARIANT::from(i)) else {
                continue;
            };
            let Ok(browser) = disp.cast::<IWebBrowser2>() else {
                continue;
            };
            if let Ok(tab) = tab_info(&browser)
                && class_name(tab.top) == "CabinetWClass"
            {
                tabs.push(tab);
            }
        }
        Ok(tabs)
    }
}

/// Folder of the visible tab in the given Explorer window.
fn folder_of(top: HWND) -> Option<String> {
    explorer_tabs()
        .ok()?
        .into_iter()
        .find(|t| t.top == top && t.active)
        .and_then(|t| t.path)
}

/// Main window class of FreeCommander XE.
const FREECOMMANDER: &str = "FreeCommanderXE.SingleInst.1";

/// Folder of FreeCommander's active panel, read from its title. Needs the
/// title pattern to start with `[path]` (Tools > Settings > View > Main window
/// title), because FreeCommander exposes the path nowhere else outside its
/// process. `None` when the title holds no existing folder, such as an
/// archive, FTP site or the default title.
fn freecommander_folder(top: HWND) -> Option<String> {
    let title = window_title(top);
    let path = title
        .rfind(" - FreeCommander")
        .map_or(title.as_str(), |i| &title[..i])
        .trim();
    if std::path::Path::new(path).is_absolute() && std::path::Path::new(path).is_dir() {
        Some(path.to_string())
    } else {
        applog::write(&format!(
            "FreeCommander title \"{title}\" has no folder. Set its Main window title to [path]"
        ));
        None
    }
}

/// The folder of an Explorer or FreeCommander window, or `None` for a non-folder view.
fn source_folder(top: HWND) -> Option<String> {
    if class_name(top) == FREECOMMANDER {
        freecommander_folder(top)
    } else {
        folder_of(top)
    }
}

/// The folder the dialog should open in, or `None` to leave Windows alone.
fn target_folder() -> Option<String> {
    let top = HWND(LAST_SOURCE.with(Cell::get)? as *mut _);
    if !unsafe { IsWindow(Some(top)) }.as_bool() {
        return None;
    }
    source_folder(top)
}

/// Folders of every open Explorer tab and the FreeCommander window.
pub fn open_folders() -> Vec<String> {
    let mut folders: Vec<String> = explorer_tabs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|t| t.path)
        .collect();
    let class = tray::wide(FREECOMMANDER);
    if let Ok(top) = unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) }
        && let Some(path) = freecommander_folder(top)
    {
        folders.push(path);
    }
    folders
}

/// Navigates a file dialog to `folder`, as the recent-folders menu does.
pub fn navigate(dialog: HWND, edit: HWND, folder: &str) {
    if redirect(dialog, edit, folder) {
        applog::write(&format!("Opened {folder} from the recent list"));
    } else {
        applog::write(&format!(
            "Not opened {folder}: the file name box did not take it"
        ));
    }
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if hwnd.is_invalid() {
        return;
    }
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    let class = class_name(root);
    if event == EVENT_SYSTEM_FOREGROUND && (class == "CabinetWClass" || class == FREECOMMANDER) {
        LAST_SOURCE.with(|c| c.set(Some(root.0 as isize)));
        // A visit to the source asks for its folder again, even if unchanged.
        APPLIED.with(|a| *a.borrow_mut() = None);
        if let Some(folder) = source_folder(root) {
            recent::remember(&folder);
        }
    } else if !is_paused()
        && (event == EVENT_SYSTEM_DIALOGSTART
            || (event == EVENT_SYSTEM_FOREGROUND && class == "#32770"))
    {
        // Queue it; the timer acts once the dialog is ready. Keep the first
        // sighting so a repeat event doesn't restart the settle delay.
        if PENDING.with(Cell::get).map(|(h, _, _)| h) != Some(root.0 as isize) {
            let admin = admin_only(root);
            PENDING.with(|p| p.set(Some((root.0 as isize, Instant::now(), admin))));
        }
    }
}
