# Updating

When a newer version exists, the status bar says so and a small pop-up opens ([the daily check](privacy.md) can be turned off in Preferences > Privacy, which also has **Check now**).

Update now is new in 1.2.0. **From 1.1.0 or older, update by hand once:** download the new installer, zip or AppImage from the [latest release](https://github.com/NothingGaming12/Void-Editor/releases/latest) and install it as before.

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

**If something goes wrong after the restart.** The old AppImage is kept as a hidden file next to the new one until the new version has run for a few seconds. If the new version closes in its first seconds twice, the next start puts the old one back and says so. On Windows the installer restores the old files if it can't finish, and starts the old version; its log is `%LOCALAPPDATA%\void-editor\updates\setup.log`.

**A folder you can't write to** (for example an AppImage in `/opt`): the pop-up says so before downloading. Move the AppImage to a folder of your own.

**winget.** winget installs the same installer, and an update from the editor writes the new version number where winget reads it, so `winget list` and `winget upgrade` stay correct.
