# How to build, run and install folder-follow


**Summary**
- Build with `scripts\verify.ps1`, then run `target\debug\folder-follow.exe`.
- Right-click the tray icon to pause, start with Windows, open the log or exit.

## Build

1. Exit any running folder-follow from its tray icon. A running copy locks the build.
2. Run `pwsh -NoProfile -File scripts\verify.ps1`.

The script sets up the toolchain. It then runs fmt, clippy, the tests, a build and a 5-second smoke run.

## Run

1. Start `target\debug\folder-follow.exe`. A tray icon appears.
2. Open a folder in Explorer.
3. Open any Open or Save dialog. It switches to that folder.

## FreeCommander

Do this once, so dialogs can follow FreeCommander:

1. In FreeCommander, open **Tools > Settings > View**.
2. Set **Main window title** to `[path] - FreeCommander XE`.

Without it, dialogs ignore FreeCommander and the log says why.

## Install

1. Right-click the tray icon.
2. Choose **Start with Windows**.

This copies the exe to `%LOCALAPPDATA%\Programs\folder-follow\`. It also adds `FolderFollow` to the HKCU Run key. After a rebuild, turn it off and on to refresh the copy.

## Uninstall

1. Turn off **Start with Windows**, then choose **Exit**.
2. Delete `%LOCALAPPDATA%\Programs\folder-follow\` and `%APPDATA%\folder-follow\`.

## Where is the log?

`%APPDATA%\folder-follow\folder-follow.log`. Choose **Open log** in the tray menu. Past 1 MB it moves to `folder-follow.log.old`, so both together stay under about 2 MB.

To list every Explorer tab in the log, run `folder-follow.exe --list`.
