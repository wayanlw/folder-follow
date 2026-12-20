//! Log file at %APPDATA%\folder-follow\folder-follow.log. The app has no
//! console, so this is where events and errors go. From pane-pogo.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use windows::Win32::System::SystemInformation::GetLocalTime;

const MAX_BYTES: u64 = 1024 * 1024;

pub fn path() -> Option<PathBuf> {
    let appdata = std::env::var("APPDATA").ok()?;
    Some(
        PathBuf::from(appdata)
            .join("folder-follow")
            .join("folder-follow.log"),
    )
}

/// Starts a fresh log if the old one is over 1 MB, so the log and its
/// `.log.old` stay under about 2 MB together.
fn rotate() {
    if let Some(p) = path()
        && fs::metadata(&p)
            .map(|m| m.len() > MAX_BYTES)
            .unwrap_or(false)
    {
        let _ = fs::rename(&p, p.with_extension("log.old"));
    }
}

pub fn write(msg: &str) {
    let Some(p) = path() else {
        return;
    };
    if let Some(dir) = p.parent() {
        let _ = fs::create_dir_all(dir);
    }
    rotate();
    let t = unsafe { GetLocalTime() };
    let line = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} [{}] {msg}\n",
        t.wYear,
        t.wMonth,
        t.wDay,
        t.wHour,
        t.wMinute,
        t.wSecond,
        std::process::id()
    );
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&p) {
        let _ = f.write_all(line.as_bytes());
    }
}
