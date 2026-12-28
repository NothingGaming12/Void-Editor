# Updating

When a newer version exists, the status bar says so and a small pop-up opens ([the daily check](privacy.md) can be turned off in Preferences > Privacy, which also has **Check now**).

Update now is new in 1.2.0. **From 1.1.0 or older, update by hand once:** download the new installer, zip or AppImage from the [latest release](https://github.com/NothingGaming12/Void-Editor/releases/latest) and install it as before.

**On Windows with 1.2.0 or 1.2.1:** after **Update now** the editor closes and nothing is to be seen for about 10 seconds. **Don't open it again in that time**, it opens by itself. If you did, the update is undone and files can be missing: if Void Editor doesn't start any more, reports a missing DLL or keeps offering the same update, close it, download the installer from the [latest release](https://github.com/NothingGaming12/Void-Editor/releases/latest) and run it once. Your projects and settings stay. Later versions show a window while they update and can't be interrupted this way.

**Update now** downloads the new version, checks it, installs it and restarts the editor with your project open again. You can go on editing while it downloads. The editor restarts by itself only when nothing is unsaved and no export, render or caption job runs; otherwise the pop-up says what it waits for and has a **Save and restart** button. **Cancel** stops it at any point before the restart, and nothing has changed.

| How you installed it | Update now |
|---|---|
| AppImage | Replaces the AppImage file. It keeps its name and place, so shortcuts and menu entries keep working (even if the name has the old version number in it). |
| Windows installer, or winget | Runs the new installer without questions, in the same folder. No administrator rights are needed. |
| Windows zip (portable) | Not automatic: download the new zip from the release page and replace the folder. |
| Scoop | `scoop update void-editor` |
| Arch package (AUR) | With your AUR helper, for example `yay -S void-editor` |
| Built from source | Get the new source and build it. |

Every download is checked against the `SHA256SUMS` file of the same release before anything is installed. If the check fails, the connection drops or the disk is full, the pop-up says so and your version stays as it was.

**If something goes wrong after the restart.** The old AppImage is kept as a hidden file next to the new one until the new version has run for a few seconds. If the new version closes in its first seconds twice, the next start puts the old one back and says so. On Windows a small window shows that the update is running. If the installer can't finish, it puts the old files back and starts the old version, which says why and links to the release page for updating by hand.

**Logs.** Every step is written to `update.log` in the `updates` folder (`%LOCALAPPDATA%\void-editor\updates` on Windows, `~/.local/share/void-editor/updates` on Linux); **Show the log** in the pop-up opens the folder. On Windows each run of the installer has a `setup-….log` next to it. Nothing is sent anywhere.

**A folder you can't write to** (for example an AppImage in `/opt`): the pop-up says so before downloading. Move the AppImage to a folder of your own.

**winget.** winget installs the same installer, and an update from the editor writes the new version number where winget reads it, so `winget list` and `winget upgrade` stay correct.
