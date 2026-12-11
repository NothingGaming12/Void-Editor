# Pre-release secret and privacy scan

Run on 2026-12-11 at `main` = `22ca0f2`, before the repository goes public. Report only: nothing was removed and no history was rewritten.

**Verdict: no secrets found and no history rewrite is required.** One item deserves a decision before going public: some design screenshots show other players' user names and a server list (finding 1).

## What was scanned

| Area | Coverage |
|---|---|
| Git objects | A mirror clone of `origin` (all branches and all `refs/pull/*` heads, which become public too) plus every local branch: 232 commits, 2033 blobs, about 73 MB uncompressed, 24 MiB packed. No tags |
| Commit metadata | Every author, committer and trailer; every commit message |
| Images | Every version of every `.png` in history (64 files outside `assets/logo/`), looked at; PNG metadata of the current files |
| GitHub text | PR and issue titles, bodies, issue comments and review comments |

Neither gitleaks nor trufflehog is installed, so the content scan used regular expressions: AWS, GitHub, OpenAI / Anthropic, Google and Slack keys; JWTs; private-key headers; Discord / Slack / Telegram webhooks; `password` / `token` / `api_key` assignments; credentials in URLs; e-mail addresses; Unix, macOS and Windows home paths; private IP addresses; session and temporary paths; recording file names. A regex scan can miss an unusual secret format; GitHub's own secret scanning (free on public repositories) is a good second check after publishing.

## Findings

| # | Finding | Where | Recommendation |
|---|---|---|---|
| 1 | **Real gameplay with other people in it:** in-game chat with other players' user names, the owner's name in the server sidebar, and in one image a multiplayer server list (server names and descriptions) | `docs/design/main-before.png`, `docs/design/main-after.png`, `docs/design/restyle-1/main-before-after.png` (the server list is in this one). Older versions of these and `docs/design/export-{low,medium,high}.png`, `main-medium.png` exist only in history | **Remove going forward** (or replace with blurred / synthetic ones) if you are not comfortable. The names were public chat on a public server, so a history rewrite is not worth it. See the note below |
| 2 | Absolute home paths `/home/nothing/...` | Redaction tests in `crates/app/src/report.rs` and `crash.rs` (made-up files); visible in screenshots of the export and preferences dialogs | **Ignore.** `nothing` is a handle that identifies nobody |
| 3 | Other home paths (`/home/me`, `/home/u`, `/home/x`, `/home/creator`, `C:\Users\Ann`, `C:\Users\me`, `/Users/Ann`) | Tests, docs, one screenshot | **Ignore.** Placeholders |
| 4 | Temporary paths (`/tmp/claude-1000/s/<number>/scratchpad/...`) | Start-screen screenshots in `docs/design/restyle-1/` and `restyle-3/` | **Ignore.** Random session numbers, no information |
| 5 | AI co-author trailers (`Co-Authored-By: Claude ... <noreply@anthropic.com>`) | Most commits | **Ignore** unless you do not want the AI assistance to be visible. Removing them needs a history rewrite |
| 6 | Hardware, OS and workflow details (CPU, GPU, Artix, Hyprland, runit, dual boot, OBS settings) | `CLAUDE.md`, `docs/`, README | **Ignore**, but note that `CLAUDE.md` and `docs/history/` become public as they are |
| 7 | `docs/windows-port.md` has your open questions on code signing, patents and cost | `docs/windows-port.md` section 5 | **Ignore**, or trim later if you prefer not to publish planning notes |

## Commit identities

All addresses are GitHub no-reply addresses. No personal e-mail appears in any commit, message or file.

| Role | Identity | Commits |
|---|---|---|
| Author | `nothing <219470157+NothingGaming12@users.noreply.github.com>` | 162 |
| Author | `NothingGaming <219470157+NothingGaming12@users.noreply.github.com>` | 69 |
| Author | `NothingGaming12 <219470157+NothingGaming12@users.noreply.github.com>` | 1 |
| Committer | `GitHub <noreply@github.com>` (merges) | 69 |
| Committer | the owner identities above | 163 |

The only other address in the history is `noreply@anthropic.com` (trailers).

## Secrets, personal files and large binaries

- **Secrets:** no match for any key, token, webhook, private key or password pattern, in files, history, commit messages or PR text.
- **`.env`, key and credential files:** none ever committed. `.claude/settings.local.json` exists locally, is ignored and was never committed.
- **Video, audio, models:** none in history. `testclips/` was never committed. `crates/media/assets/probe.h264` is a 754-byte generated test picture.
- **`.void` files:** only the test fixtures, with media paths rewritten to `/clips/`.
- **Large files:** the largest blob is 1.5 MB (a design screenshot). Screenshots and fonts make up most of the 24 MiB pack. Nothing needs removing for size.
- **PNG metadata:** no text, EXIF or time chunks in the current images.

## Note: what a rewrite would and would not remove

Rewriting `main` does not remove an object from GitHub: every merged PR keeps its head under `refs/pull/<n>/head`, which cannot be deleted by pushing, and PR descriptions link to some of these images. Truly removing a file needs GitHub Support to purge it, or publishing a fresh repository. Deleting the images in a normal commit hides them from the default view only.

## Also becomes public

- **All remote branches**, including old ones (`docs`, `feat-guides-presets`, `fix-cheat-sheet-arrows`, `phase-4-proxies`, `phase-6-export`, `phase-7-*`). Delete the ones you do not want shown.
- **All pull requests and their text** (scanned, nothing found).
- **GitHub Actions run logs** (162 runs). They come from CI containers, not your machine, and were not scanned.
