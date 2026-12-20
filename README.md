# folder-follow

A Windows tray app that makes Open and Save dialogs follow the folder most recently used in File Explorer or FreeCommander. No admin rights are needed.

Early development version. No public binary download is available yet. Custom dialogs and dialogs in elevated apps may stay in their original folder. See [known limitations](docs/limitations.md).

## Build

Requires Rust (edition 2024), the x86_64-pc-windows-gnu toolchain, rustfmt, clippy and MinGW. The verification script currently expects Rustup and MinGW installed through Scoop for the current user.

Exit any running copy from its tray icon, then run:

```powershell
pwsh -NoProfile -File scripts/verify.ps1
```

This checks formatting, runs clippy and tests, builds the app and performs a five-second smoke run. Exit 2 means a copy is running: exit it from the tray and rerun. Cargo currently contains no automated unit tests; dialog behavior needs manual verification with Explorer, FreeCommander and Excel Open > Browse.

## Use

Start `target/debug/folder-follow.exe`, visit a folder in Explorer, then open an Open or Save dialog. Right-click the tray icon to pause, start with Windows, open the log or exit.

For FreeCommander, set **Tools > Settings > View > Main window title** to `[path] - FreeCommander XE`.

See [installation and removal](docs/how-to.md). Logs contain folder paths and window titles on your computer; review them before sharing.

## License

[MIT](LICENSE).