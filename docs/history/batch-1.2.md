# 1.2 batch

Design notes and decisions of the `batch-1.2` branch, one section per stage.

## A. One-click updater
- **Modules** (`crates/app/src/update/`): `install` (how this copy was installed, download, checks, staging, the swap), `source` (`GitHub` over the system `curl`; `Folder` for tests and debug builds only), `restart` (what happens at the restart and in the new version's first seconds), `sha256` (own 60 lines, FIPS vectors; no new dependency). The pop-up is `update_ui`; the daily check in `update` is unchanged and still downloads nothing.
- **No API request for the assets:** their addresses are built from the tag (`/releases/download/<tag>/<name>`), which is restricted to a semantic version of letters, digits, `.` and `-`.
- **Redirects** are followed one hop at a time (`curl` without `--location`), each address checked against `source::HOSTS` first. HTTPS only, `-q` (no user config), `--max-filesize` plus a size check while downloading (600 MB).
- **AppImage:** `Kind::AppImage` needs `APPIMAGE` *and* the program to lie in `APPDIR` (a terminal that is an AppImage leaks both to its children). A hidden file next to the AppImage is created first (proves the folder is writable before downloading, and makes the final rename atomic), filled from the private download, hashed there (the bytes that are installed are the bytes that were checked), and then **tried**: `--version` must print the expected version within 60 s. The swap is a hard link of the old file to `.<name>.previous`, then a rename.
- **Rollback:** `updates/pending.toml` records the attempt. The new version removes it and the backup after 5 s with its window up or on a clean exit; after two starts that didn't get there, the third puts the old file back, starts it and sets `update_skipped`.
- **Windows installer:** the editor starts the verified `setup.exe` (held open without write sharing from the hash to the start) with `/VERYSILENT /SUPPRESSMSGBOXES /UPDATE=1` and exits. In that mode `void-editor.iss` waits up to two minutes for the editor to close, copies the install folder to `{tmp}`, installs, and starts the editor; on failure it copies the files back and starts the old one, which finds the record and reports it. `DisplayVersion` is written by the installer, so winget's view stays right.
- **Portable zip: no self-update.** A running exe and its DLLs can only be renamed, not replaced, so a swap is a dozen renames with a rollback that can't be tested here; the pop-up opens the release page instead.
- **Restart rules:** automatic only when `editor_idle`, nothing is unsaved and no export, queue, caption, silence or frame job runs. There is no "Don't save" in this path.
- **Testing by hand** (debug builds): `VOID_UPDATE_SOURCE=<folder>` with `latest.json`, `SHA256SUMS` and the asset replaces GitHub, `VOID_UPDATE_AUTO=1` clicks the button. Release builds contain neither.

## B. Sound effects browser
- **No bundled sounds.** This stage first added 67 sounds synthesized in code; the owner didn't like how they sounded, so the pack, its generator and its credits were removed again before release. No released version had built-in sounds (checked against 1.1.0), and sounds placed from the pack while testing were copied beside the project, so those projects still play and export.
- **One browser.** The tab got a `Place` (My sounds, My folder); list, search, favourites, previews and drag are the old code. Someone who already had a folder sees it first, everyone else My sounds. An empty list is an invitation with its button (`sounds_ui::invitation`).
- **My sounds** are copies in `<local data>/sounds/mine`, checked by extension, size (10 MB) and by decoding them, each inside `guard::catch`.
- **Placing copies.** `place_sound`, the one place clicks and drags go through, first copies a file of My sounds into the project's media folder (an identical copy is reused), so projects never point into the editor's own folder. Sounds of My folder are used in place, as before.

## C. Fixes
- **#97 captions under a zoom:** `Project::outside_zoom` is the one rule, asked by the preview (`ShownLayer::outside_zoom`), the export and the preview handles. Only generated captions (`caption_set != 0`); other text zooms as before. `ZoomBlock::zoom_captions` brings the old look back per block, like the blur's "Blur text too". This and ducking share format 22.
- **Encoder probe:** `run_with_timeout` did not tie its child to the editor, and after the kill it waited without a limit for the process and for its error output. A process stuck in a driver call can't be killed until the call returns, so the editor's thread hung with it. It is now spawned with `spawn_tied` and given one second to go after the kill. The audio-only export and espeak-ng are tied too.
- **#100:** the Windows child count asks `process_alive` for each match, so a child that has exited but is still in the snapshot is not counted.
- **#98:** `--screenshot` waits for thumbnails, waveforms and proxies (`busy()` on each) and the sound list, up to 30 s.
- **Two 1080p60 layers dropping frames: found and fixed.** Every keyframe of footage with B-frames cost a whole GOP. The container index holds DTS, which with B-frames lies before the PTS, so one frame before a keyframe `can_decode_forward_to` said "a keyframe lies between: seek". The seek to that time then landed on the keyframe *before*, and about 119 frames were decoded again (360 ms at a 2 s GOP). One layer's 0.5 s frame queue nearly hides that; two layers sharing the GPU decoder take over 600 ms and drop frames. The decoder now always goes forward for a step under five frames. Neither the read-back (4 ms per 1080p frame) nor the compositor was the limit. It was reported on Windows (D3D11VA) and reproduced with VAAPI; the code is the same for every backend, but Windows was not measured again.

| Linux, VAAPI, headless 62 Hz window, synthetic 1080p60 30 Mbit/s, 2 s GOP | 1.1.0 | this branch |
|---|---|---|
| Two layers: presented / due | 530 / 661 | 540 / 541 (shorter run) |
| Two layers: LATE, skipped | 5, 24 | 0, 0 |
| Two layers: longest decode step | 628 ms | 9.6 ms |
| One layer: presented / due, longest step | 542 / 661, 367 ms | 539 / 540, 4.9 ms |
| Scrub behind the playhead, forward p50 / p95 | 83 / 117 ms | 83 / 117 ms |
| Export of the two-layer project | 1.70x | 2.10x, byte-identical |

- **Playhead at the exact end:** the player clamped to the start of the last frame, because a clip's end is exclusive and there is nothing to decode at it. Now `Player::position` may be exactly `duration()` and `Player::picture_time` (the position, held on the last frame) is what decoding, layers, zoom, blur, shake, shapes and "the clip under the playhead" use; anything that only needs a time (timecode, markers, out point, where new clips and blocks go) uses `position`. So at the end: split does nothing (there is nothing to cut), W trims nothing, Q leaves the last frame, mark in takes the last frame and mark out includes it, one step back lands on the last frame. When the last clip ends partway through a frame, that part is still not exported and the playhead skips over it. Pressing Play on the last frame plays it; only at the end does it start over. End while playing stops there (it used to start again from zero).
- **Windows CI is no longer `continue-on-error`:** that setting had shown a failing Clippy as a green run since stage A.

## D. Version history
- **Store** (`app::versions`): one complete `.void` file per version in `<local data>/versions/<name>-<FNV of the path>/<unix>-<n>-<pid>.void`, with one comment line first for the list (kind, clips, seconds, last edit). No index file, so nothing can get out of step; a file without a readable first line is listed as damaged.
- **When:** after every save, and every 5 minutes while the project differs from the last version. Written by the autosave thread, after the save itself; a failure is only logged, since the project is safe. A state equal to the newest version is not written again. Untitled projects have the autosave only.
- **Restore** goes through `load_file` like crash recovery (media jobs restart, undo history starts anew, the project is unsaved). The current state is written first, on the UI thread; if that fails nothing is restored. **Open as copy** resolves media from the project's folder, then loads without a path; it asks about unsaved changes first.
- **Limits:** `LIMITS`, `surplus` (all for 3 h, hourly for 2 days, then daily; 100 versions, 100 MB) and `clean_all` (500 MB over all projects, oldest first). The version just written is never deleted.

## E. Custom caption words
- **`void_captions::Vocabulary`** holds both lists: `prompt()` ("Glossary: A, B.", at most 600 characters) and `apply()` on the finished words of each stretch, after `fit_words`, so nothing in the clean-up or timing steps sees a corrected word.
- **The prompt fades:** whisper-rs has no switch for whisper.cpp's `carry_initial_prompt`, so the prompt only leads the first windows of a run. With a word list the audio is therefore cut into stretches of 2 minutes instead of 10 (at the quietest moment, as before). Without one nothing changes.
- **Matching** is by `clean::key` (case and punctuation ignored), longest phrase first, one pass (a correction's output is not corrected again). Punctuation around the match and a possessive `'s` are kept. Listed words also match joined or split, from six letters on.
- **Timing:** as many words out as in keep their own times; otherwise the span is shared by length, ending exactly where the last heard word did.

## F. Project templates
- A template is an ordinary `.void` file in `<data>/templates/<name>.void`, so old templates migrate like projects. `Project::as_template(keep, look)` reduces the open project: tracks and volumes stay, clips go except the chosen ones (and what is linked to them), the gaps between those close, and blocks outside them, markers, marks, solo and unused media go.
- **Text look:** `Project::text_look` (new in v22, absent by default) is what new text clips get. It comes from the selected text clip, else the look the project already has, else its first text clip that isn't a caption. The **caption style** in use is stored beside the project (`ProjectFile::caption_look`, only in templates); on use it becomes the chosen style, and one of the same name but another look is added under a new name, never replacing the user's.
- **Media** is referred to, not copied: an intro of 100 MB is not duplicated per template. A file that has gone is reported by the ordinary missing-media window.
- The new project's size and rate can still be changed in the dialog; the project is written like any new one, and the template is read before any folder is made.

## G. Music ducking
- **Model:** `Track::duck` (`None` / `Voice` / `Music`) and `Project::ducking` (amount, threshold, attack, release), both absent in the file while unused. Nothing happens until both roles are given out.
- **The gain is a pure function of time** (`void_engine::duck::DuckPlan`). The plan lists the stretches where a voice track is above the threshold; the gain at `t` follows from the nearest stretch before and after it. A usual compressor has a memory, so a seek, a scrub or an export range would sound different from playing through; here they can't. Because the next stretch is known, the music goes down *before* the voice (attack) and is down when it begins.
- **Loudness comes from the waveform peaks** (5 ms steps, cached per file), looked at in 10 ms steps through trim, speed, transitions, clip gain, fades, track volume, mute and solo. The realtime thread decodes nothing extra: a helper thread makes the plan and hands it over. Until a new file's peaks exist, the music plays unlowered; export makes them first.
- Dips up to 30 ms belong to a word, sounds under 50 ms are clicks, and the music stays down for 300 ms after the voice so it doesn't pump. These three are fixed; the ramps are eased in dB.
- **Separate audio tracks** in an export use the whole project's plan, so together they sound like the mix.
- `waveform::load_or_generate` is shared with the waveform builder; one stream is never decoded twice at once, and temporary peak files have unique names.

## Final checks (2026-12-22, 5800X / RX 9070 XT, headless compositor, against main c6385f8)
- 1182 tests passed, 0 failed, both with default features and `--no-default-features`; clippy clean both ways.
- 13 projects without new features (zoom, effects, colour, layers; 2 to 10 s), VAAPI H.264: every file byte-identical to main's.
- `--bench-play 10`, one 1080p60 layer: 540/540, LATE 0, underruns 0 on both; longest decode 360 ms on main, 12 ms here. With ducking: 660/661, LATE 0, underruns 0.
- `--bench-scrub 6`, four runs each: forward 83/117 ms on both; backward p95 100 ms on both, p50 50 or 67 ms on main and 67 ms here (one 60 Hz frame apart).

## Windows hand test (2026-12-22, Windows 11, 5800X / RX 9070 XT)
Run with a renamed test build (its own AppId, name, folder and data folders) and a local release server; the installed editor was not touched.
- **Updater:** the installed copy went from 1.1.0 to 1.2.0 in place in about 15 s and reopened its project (also from a path with spaces and accents); the registry and `winget list` then said 1.2.0. Wrong checksum, damaged file, truncated download, lost connection, foreign redirect, missing release file and Cancel each left every installed file as it was and nothing in `updates`. With one installed file locked, setup failed halfway, put all files back and started the old version, which said so. A setup that wants administrator rights is refused without a prompt.
- **Waiting:** an export ran to its end with the update ready, and an unsaved project waited for "Save and restart".
- **Portable zip and Scoop folder:** recognised, no download, release page or `scoop update`.
- **Encoder probe:** no `ffmpeg.exe` left after closing or killing the editor during the probe, also with an AV1 probe made to hang.
- **Fixed here:** template names Windows reserves (`CON`, `NUL.old`) are refused, since older Windows can't write such a file; the update pop-up is wide enough for its four buttons.
- **Fixed here, scrubbing:** the "no seek for a step under five frames" rule of section C also applied to proxies, where every frame is a keyframe and a seek skips the frames between. A forward scrub decoded each frame it passed: p95 133 ms behind the playhead against 100 ms on main, in every run. `VideoDecoder::can_decode_forward_to` now goes forward there only for the very next frame.
- **Fixed in 1.2.1:** the test for "every frame is a keyframe" (`only_keyframes_at`) looked for the next keyframe half a frame on. OBS writes MP4 with one tick per frame (1/120 s at 120 fps), where half a frame rounds back to the same keyframe, so long-GOP files passed for all-intra and each two-frame step on a 60 fps timeline went back to the start of its GOP. The neighbours are now looked up one tick away.
- **Missed here:** nobody opened the editor again while the installer worked. See "The update that undid itself" below.
- **Known, not from this batch:** when two generated captions are on screen together, `unstack` moves the upper one, but its selection box stays at the unmoved place. Names in Chinese, Japanese or emoji show as boxes in the interface (its fonts lack them); the files work.

| Windows, D3D11VA, 120 Hz window, synthetic 1080p60 80 Mbit/s with B-frames | main c6385f8 | this branch |
|---|---|---|
| One layer, `--bench-play 20`: presented / due, LATE | 1140 / 1140, 0 | 1140 / 1140, 0 |
| Two layers, `--bench-play 15`: presented / due, skipped, LATE | 843-845 / 840, 3-4, 1 | 840 / 840, 0, 0 |
| `--bench-scrub 8`, three runs: forward p50 / p95 | 50 / 100 ms | 50 / 100 ms |
| `--bench-scrub 8`, three runs: backward p50 / p95 | 50 / 100 ms | 50 / 100 ms |
| UI frames over 20 ms | 0 | 0 |

A single audio underrun turned up now and then in both (1 in 11 two-layer runs of main, 1 in 9 of this branch after the fix). An AMD AMF H.264 export with ducking and captions agrees with the preview window: flat colours within 3 of 255, 27 to 29 dB PSNR over the whole picture (two different scalers); the music is 10 to 12 dB lower under the voice.

## The update that undid itself (Windows, 1.2.0 to 1.2.1, found 2026-12-28)
**Report:** 1.2.0 offers 1.2.1, "Update now" downloads it, the editor vanishes, and the next start is 1.2.0 again, offering the update. A per-user installer copy in the default folder; no crash, no dump, nothing in the event log. The editor's `updates\setup.log` had it all:

| Time | What happened |
|---|---|
| 16:47:15.7 | the 1.2.1 installer starts, `/VERYSILENT`: nothing on screen |
| 16:47:16.4 | the editor has closed; `[InstallDelete]` removes every DLL, unpacking begins |
| 16:47:18.4 | `SHA256SUMS` and `pending.toml` disappear from `updates`: only a *starting* editor does that. The user had opened it again |
| 16:47:21.6 | every file is in place except `void-editor.exe`, which is running: "in use (5)", four retries |
| 16:47:26.9 | abort. Inno Setup's rollback deletes the DLLs it had installed. `DeinitializeSetup` would have copied the backup over it, but returned early *because the editor was running* |

- **Why the editor started at all without its DLLs:** the owner's `PATH` has an FFmpeg and a vcpkg folder with the same ones. On other PCs the second start stops in Windows' "DLL was not found" message, which holds `void-editor.exe` just as well, and afterwards the installation is without DLLs for good. Both were reproduced with renamed builds of the two tags.
- **Why the tests passed:** the installer test and the hand test let the update run in peace. The one failure tried (a locked file) was tried with the editor closed, so the backup did come back.
- **The installer now** unpacks to `{tmp}` while the old version is whole, *moves* the old files to `{app}\.previous` (a running program can be renamed, not replaced) and copies the new ones in: well under a second instead of six, and a running editor can't stop it. On any failure the old files are moved back, running editor or not. It shows a small window although the run is silent, and never fails without a message (1.2.0 and 1.2.1 say next to nothing themselves). This also holds for an update by hand and through winget.
- **Not terminated:** an editor opened during the update is left alone, since it may have unsaved work by then; the installer asks to close it and open the new version, rather than adding a second window.
- **The editor now** closes only after the installer has shown that it runs (a named mutex); before, an installer stopped by an antivirus program left nothing at all. Opened while files are replaced, it says so and ends. The pop-up says for 5 s that the editor will close and come back. A failed update opens the pop-up once with the reason, the release page and the log. `update.log` is appended to, and each installer run has its own log: the first try's was overwritten by the second.
- **AppImage:** not the same flaw. The file is swapped with one rename before the editor closes, so a second start gets a whole file, old or new. Found next to it: opening the new version three times within its first 5 seconds counted as "it keeps dying" and put the old version back. A start next to one that still runs no longer counts.
- **1.2.0 and 1.2.1 users:** the installer that runs is the new release's, so the next release repairs the path for them (checked with a build of the 1.2.0 tag). The published 1.2.1 files stay as they are: replacing them would break the winget, Scoop and AUR checksums.
- **Regression test:** `scripts/installer/test-update.ps1` (in CI): the real `void-editor.iss` with a stand-in editor under its own AppId; the editor opened again during the update, a locked file, a failure after the swap with the editor open, a refused downgrade, and the usual case.
