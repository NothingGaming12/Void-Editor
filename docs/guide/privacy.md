# Privacy

Void Editor collects nothing about you. There is no analytics, no telemetry, no account, and no embedded webhook, token or key. Your projects, footage, file names and settings are never uploaded.

**The one automatic network request** is the update check, on by default:

- At most once a day, in the background, it makes **one HTTPS GET** to `https://api.github.com/repos/NothingGaming12/Void-Editor/releases/latest` (done with the system `curl`) and compares the release tag with the running version. A pre-release version (such as `1.0.0-rc.1`) asks `https://api.github.com/repos/NothingGaming12/Void-Editor/releases?per_page=10` instead, so it also hears of the next pre-release. A stable version is never offered a pre-release.
- It sends **no id and no system information**. The `User-Agent` is `void-editor/<version>`, which GitHub requires. Like any web request, it shows your **IP address to GitHub**.
- It **never downloads or installs anything**. If a newer release exists, the status bar shows a small notice with the version; clicking it opens the release page in your browser.
- Being offline, a repository with no releases (404), rate limits and timeouts are ignored silently.
- **Turn it off** in Preferences > Privacy ("Check for updates"), on the last screen of the welcome tour, or with `update_check = false` in `settings.toml`. Preferences > Privacy also has **Check now** and shows when it last ran.

**Bug reports are built locally and never sent by the program.** Help > Report a bug shows the exact text (version, commit, OS and kernel, GPU and driver, detected hardware backends, the last log lines, and your own words) in an editable box. Edit or delete anything, then choose **Open GitHub issue** (a prefilled new-issue page in your browser; you submit it there; a long log is shortened to fit the link and the note says so) or **Copy report**. Your home folder and user name are replaced by `~` and `<user>` by default.

**Crash reports stay on your computer.** On a crash, a report file (backtrace, version, OS, GPU, recent log lines, redacted the same way) is written to `~/.local/share/void-editor/crashes/` (the newest five are kept). The next start offers it in the same preview with the same two buttons, plus Dismiss and Don't ask again.

The only other network use is downloading a Whisper caption model, when you click Download.
