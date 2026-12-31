# Privacy

Void Editor sends nothing about you anywhere. There is no analytics, no telemetry, no account, and no embedded webhook, token or key. Your projects, footage, file names and settings are never uploaded.

**The one automatic network request** is the update check, on by default:

- At most once a day, in the background, it makes **one HTTPS GET** to `https://api.github.com/repos/NothingGaming12/Void-Editor/releases/latest` (done with the system `curl`) and compares the release tag with the running version. A pre-release version (such as `1.0.0-rc.1`) asks `https://api.github.com/repos/NothingGaming12/Void-Editor/releases?per_page=10` instead, so it also hears of the next pre-release. A stable version is never offered a pre-release.
- It sends **no id and no system information**. The `User-Agent` is `void-editor/<version>`, which GitHub requires. Like any web request, it shows your **IP address to GitHub**.
- The check itself **downloads and installs nothing**. If a newer release exists, the status bar shows a small notice with the version, and a small pop-up appears at every start until you dismiss it: **Update now**, **Open release page** (in your browser), **Later** (closes it until the next start) and **Skip this version** (stays quiet for that version; a newer one shows it again). The pop-up never opens during an export, a render, a caption job or another dialog, and makes no request of its own.
- **Update now** is a click of yours: only then does the editor download the new version and the list of checksums, over HTTPS, from this project's release on GitHub (`github.com` and the storage hosts GitHub sends downloads to, nothing else). Nothing about you or your computer is sent. See [Updating](updating.md).
- Being offline, a repository with no releases (404), rate limits and timeouts are ignored silently.
- **Turn it off** in Preferences > Privacy ("Check for updates"), on the last screen of the welcome tour, or with `update_check = false` in `settings.toml`. Preferences > Privacy also has **Check now** and shows when it last ran.

**Discord shows that Void Editor is open (a local connection, on by default).** If the Discord desktop app is running on the same computer, Void Editor talks to it through Discord's local connection (a named pipe on Windows, a socket file on Linux), never over the network. It shows "Playing Void Editor", "Editing a video" and how long the editor has been open; nothing else, never a project, file, clip or export name. Discord then shows that on your profile. If Discord is not running nothing happens (the editor quietly tries again about once a minute). Turn it off in **Preferences > Privacy** ("Show Void Editor on my Discord profile"), which clears it at once; on a new install the welcome tour asks, and an existing install shows a one-time notice.

**Local statistics stay on this computer.** **Preferences > Statistics** counts time open, active editing time, edits, exports, captions and imports: counts, times and dates only, never names, paths or content. They are kept in `statistics.toml` in the data folder (`~/.local/share/void-editor/`, `%APPDATA%\void-editor` on Windows), never sent and never included in bug or crash reports. Switch them off ("Track statistics on this computer"), export them as JSON or reset them on that page.

**The Online tab contacts the community site only while you use it.** The media panel's Online tab lists sounds and themes people shared on `void-community.nothing-gaming.site`.

- Nothing is asked of the site until you open the tab. After that it is asked when you search, switch between the lists, listen to something or add it. The start-up, the other tabs and playback never contact it.
- A request contains what you searched for, which file you want and the program's version (`User-Agent: void-editor/<version>`). No account, no id, no cookies, nothing about your computer or projects. Like any website, the site sees your **IP address**, and it is reached through Cloudflare.
- Nothing can be uploaded from the editor. Sharing is done on the website, with a Discord sign-in.
- Files are treated as untrusted: they must match the size and checksum the list gave, a sound must be an MP3 the editor can decode, and a theme goes through the same strict check as an imported one.
- **Another address:** Preferences > Privacy > Online tab, or `community_server` in `settings.toml`. It must be `https://` (plain `http://` works only for `localhost`).

**Themes are local files.** Your themes are kept in the `themes` folder of the settings folder. A theme from elsewhere arrives only when you import a file or add one in the Online tab. The editor never uploads or updates themes. A theme file can't contain programs, and nothing in it is opened or fetched. See [Themes, looks and accent colour](themes.md).

**Bug reports are built locally and never sent by the program.** Help > Report a bug shows the exact text (version, commit, OS and kernel, GPU and driver, detected hardware backends, the last log lines, and your own words) in an editable box. Edit or delete anything, then choose **Open GitHub issue** (a prefilled new-issue page in your browser; you submit it there; a long log is shortened to fit the link and the note says so) or **Copy report**. Your home folder and user name are replaced by `~` and `<user>` by default.

**Crash reports stay on your computer.** On a crash, a report file (backtrace, version, OS, GPU, recent log lines, redacted the same way) is written to `~/.local/share/void-editor/crashes/` (the newest five are kept). The next start offers it in the same preview with the same two buttons, plus Dismiss and Don't ask again.

The only other network use is downloading a Whisper caption model, when you click Download.
