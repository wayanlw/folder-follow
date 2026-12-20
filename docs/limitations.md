# folder-follow: known limits


**Summary**
- In each case below, the dialog opens where Windows would put it anyway. Nothing breaks.
- Where the log says why, the log line is given. Log: `%APPDATA%\folder-follow\folder-follow.log`.

## Dialogs that do not follow

| Case | What happens | Log line |
|---|---|---|
| App runs as admin | Windows blocks input from a non-admin tool, so the dialog is skipped. | `Skipped "<title>": the app runs as admin` |
| Explorer shows a non-folder view: This PC, Recycle Bin, network or search | No folder to send. | none |
| Explorer folder path is longer than 260 characters | No folder to send. [Inferred from code: 260-character buffer in `src/follow.rs`] | none |
| FreeCommander title does not start with `[path]` | No folder to send. Set it once: `docs/how-to.md`. | `FreeCommander title "<title>" has no folder...` |
| FreeCommander shows an archive, FTP site or other non-folder | No folder to send. | same as above |
| The file name box does not take the path | The tool does not press OK, so nothing is saved in the wrong folder. Not yet seen live. | `Not redirected "<title>": the file name box did not take <path>` |
| Dialog is not visible and responding within 5 seconds | The tool gives up on that dialog. | none |
| Last active window is another file manager | Only Explorer and FreeCommander are tracked. | none |

## Other limits

- **Other dialog switchers:** Listary or similar tools also move dialogs. Run only one, or test results are unclear.
- **Installed copy:** a rebuild does not update the copy that starts with Windows. Turn **Start with Windows** off and on to refresh it.
