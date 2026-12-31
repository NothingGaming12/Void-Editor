# Changelog

Notable changes to Void Editor.

## 1.3.0 (2026-12-31)

Three new looks for the editor, adjustable track height, smoother playback of screen recordings and phone videos, and many fixes that keep sound, picture and your work safe.

**Before you update:**

- **From 1.2.0 or newer, use Update now.** On 1.1.0 or older, download the new installer, zip or AppImage by hand once.
- **Your projects open as before**, and 1.2.x can still open projects saved in 1.3.0: the project format has not changed.
- **A few projects will look or sound different, because they were wrong before.** Phone videos and photos that came in sideways are now upright, and files whose sound starts later than their picture (or the other way round) are now in sync. If you worked around either by hand, check those clips before you export again.

**New**

- **Three new looks (experimental).** Preferences > Appearance > **Look** changes the design of the whole editor, not only its colours. The normal look stays the default. Your video and your exports are the same in every look. See [Themes](docs/guide/themes.md).
  - **Liquid Glass:** floating glass panels over soft colours taken from your video. Not affiliated with or endorsed by Apple.
  - **Frutiger Aero:** a bright summer sky with bubbles, white glassy panels and shiny buttons.
  - **Cozy Pixel:** the menus of a cozy pixel-art game, with its own letters and icons, in the colours of your theme. It needs more room than the others and is cramped in a 1280 x 720 window.
- **Track height.** Make the timeline's tracks lower or taller, from 40 to 200 %: with the slider left of the ruler, Alt + mouse wheel, or Alt+= and Alt+- (Alt+0 for normal). It is remembered. See [Editing](docs/guide/editing.md).
- **Japanese, Chinese, Korean and emoji text.** File names, clip names and everything you type in the editor now show these characters, and Thai and Hebrew too, instead of empty boxes. They come from the fonts installed on your computer. Text on the video already worked.

**Smoother playback**

- **Recordings with an uneven frame rate.** Screen and phone recordings often store no picture while nothing moves. These files dropped most of their frames in playback; now they play smoothly and export faster.
- **Phone videos are upright.** Videos and photos taken with a turned phone no longer come in sideways, and rotated 4K 60 fps video plays without dropping frames.

**Editing**

- **Reverse and split keep linked sound and picture in sync**, also when the sound starts or ends before or after the picture. When you reverse such a clip, both turn round together: sound that started a second before the picture then ends a second after it. Clips that follow move later if the sound needs the room.
- **Speed changes and trims keep linked clips in sync** when their sound and picture don't start together, and ripple trims no longer leave clips on top of each other.
- **The selection box of a caption sits on its text** when two captions are on screen at once. The upper one's box used to be below it.
- **Removing a track** no longer leaves a transition behind that doesn't fit.
- **Menus and dialogs fit small windows** and scroll when there isn't enough room.

**Your work is safer**

- **Undo no longer removes imported media by surprise.** Importing is now an undo step of its own.
- **Media imported after an undo** no longer shows another file's thumbnail, waveform or picture.
- **A failed autosave tells you**, for example when the disk is full, and is tried again every 15 seconds. Crash recovery keeps the old autosave until the new one is written, and finds a crashed session in cases it used to miss.
- **Settings or shortcuts that can't be read are kept.** The editor used to replace them with the defaults. Now it saves a copy first (`settings.broken.toml` or `keymap.broken.toml`) and says so.
- **Good MKV exports are no longer thrown away.** At some lengths the final check wrongly said the file was damaged.

## 1.2.2 (2026-12-28)

A fix for updating on Windows. Nothing else in the editor has changed, and your projects work as before.

**If Void Editor reports a missing DLL or won't start after an update:** close it, download the `setup.exe` from the [latest release](https://github.com/NothingGaming12/Void-Editor/releases/latest) and run it once by hand. Your projects and settings are kept. Everyone else on 1.2.0 or 1.2.1 can use **Update now**.

- **Updating on Windows no longer breaks if you open the editor again while it updates.** That used to stop the update, leave files missing and offer the same update again. Now a small window shows that the update is running, and opening the editor meanwhile does no harm.
- **A failed update puts your version back and tells you why**, with a link to download the new version by hand.
- **Linux AppImage:** opening a new version several times in its first seconds no longer brings the old one back.

## 1.2.1 (2026-12-24)

A small fix for choppy playback of some OBS recordings. Nothing else has changed, and your projects work as before.

- **Smooth playback of OBS recordings.** Some 120 fps MP4 recordings, usually from OBS, dropped most of their frames in a 60 fps project, and the F3 overlay often said "software decode" on a PC whose graphics card decodes them easily. The editor misread these files and went back to an earlier point in the video for every picture. They now play smoothly on the graphics card, and export faster. You don't have to record, import or change anything again.

## 1.2.0 (2026-12-23)

One-click updates, version history, project templates, music ducking, your own sound effects and custom words for captions.

**Before you update:**

- **On 1.1.0 or older you have to update by hand this once.** Those versions have no **Update now** button: download the new installer, zip or AppImage from the release page (or use winget or Scoop once they offer it). Updates after 1.2.0 can be done from inside the editor.
- **Projects saved in 1.2.0 cannot be opened in 1.1.0 or older.** 1.2.0 saves a newer project format (22). Older projects open in 1.2.0. Keep a copy of a project if you may need to go back.
- **Captions now stay put under a zoom.** An existing project with captions under a zoom block renders differently; tick **Zoom captions too** on the block for the old look.

- **Update now.** When a newer version exists, the update pop-up has an **Update now** button: it downloads the new version with a progress bar, checks it against the release's checksums, installs it and restarts the editor with your project open again. The status bar notice and Preferences > Privacy open the same pop-up. Works for the AppImage (the file is replaced under its own name, so shortcuts keep working) and the Windows installer. It never restarts over unsaved work or a running export or caption job, a failed or cancelled update leaves your version as it was, and an AppImage that doesn't start properly is replaced by the previous one. The portable zip, Scoop, Arch packages and source builds show how to update them instead. The daily check is still the only automatic network request. See [Updating](docs/guide/updating.md).
- **My sounds.** The Sounds tab has a **My sounds** list that keeps copies of your own sound effects (up to 10 MB each) for every project, next to **My folder**, the folder browser from before. Previews have a volume. Sounds you use from My sounds are copied next to your project, so it keeps working if you remove them. See [Audio](docs/guide/audio.md).
- **The playhead reaches the end.** Playing to the end, the End key and dragging past the last clip now put the playhead exactly at the end of the timeline instead of one frame before it, and the timecode shows the full length. The preview keeps showing the last frame. Text, sounds and clips added there start right after the last clip, and marking the out point there includes the last frame.
- **Version history.** File > **Version history…** lists earlier states of a saved project, kept at each save and every 5 minutes while you edit. Restore one (the current state is kept first) or open it as a copy. Old versions thin out by themselves, media files are never touched, and Preferences > General turns it off. See [Projects](docs/guide/projects.md).
- **Music ducking.** Set an audio track to Voice and others to Music (right-click a track's header, or the project's properties with nothing selected), and the music gets quieter while the voice is heard. Off by default; the same in playback and export. See [Audio](docs/guide/audio.md).
- **Project templates.** File > Save as template keeps a project's size, frame rate, tracks, text and caption look and, if you select them, intro and outro clips. File > New from template starts from one. See [Projects](docs/guide/projects.md).
- **Your own words in captions.** Preferences > Captions and models has a list of names and game terms captions should know, and corrections for what they keep getting wrong ("mirror" to "Mara"). Word timing stays exact, and nothing leaves your computer. See [Text and captions](docs/guide/overlays-and-text.md).
- **Captions stay put under a zoom** ([#97](https://github.com/NothingGaming12/Void-Editor/issues/97)). A zoom block no longer zooms generated captions, which could push them out of the frame. **This changes how existing projects with captions under a zoom look**; tick **Zoom captions too** on the zoom block to get the old look back. Other text zooms as before.
- **Smoother playback with several layers.** Footage with B-frames (most cameras, phones and downloads, and many OBS recordings) was decoded again from the previous keyframe every time playback passed a keyframe, which made projects with two 1080p60 layers drop frames. That is gone, and exports of such footage are faster too (1.7x to 2.1x real time in our two-layer test, same output).
- **A hung encoder check can't outlive the editor.** The test of each hardware encoder is stopped after its time limit even when the driver hangs, and ends with the editor on Linux and Windows.
- **Newer project format (22).** Projects saved by this version can't be opened in 1.1.0 or older; older projects open and look as before (except captions under a zoom, above).

## 1.1.0 (2026-12-22)

More effects, transitions and text animations, themes, and a simpler export dialog.

**Before you update: projects saved in 1.1.0 cannot be opened in 1.0.x.** 1.1.0 saves a newer project format (21), and 1.0.2 and older refuse such a file. Projects from older versions still open in 1.1.0 and look as they did. Keep a copy of a project if you may need to go back to 1.0.x.

- **More video effects.** The Effects section has an **Add effect** menu and a list of the clip's effects you can switch off, reorder, reset and remove: new are Blur, Sharpen, Film grain and Chromatic aberration. Vignette gained size, roundness and a colour, Glow a tint, and Color has Brightness, Gamma, Hue, Black and white and an on / off switch. **Copy effects** and **Paste effects** are in the Edit menu. See [Effects](docs/guide/effects.md).
- **More transitions.** Blur dissolve, dip to color, flash, push and slide in four directions, zoom in and out, spin, glitch and RGB split join the cross dissolve, dip to black and wipes. Wipes have a softness, dips and flashes a colour, and most transitions a pace (even or eased). The menus list them by type. See [Transitions](docs/guide/effects.md).
- **More text effects.** New In and Out animations: Bounce, Scale, Word by word and Glitch; slides have a distance, and Typewriter and Word by word a speed. **Emphasis** adds a movement that repeats while the text is shown (Shake, Pulse, Bounce or Glitch). Captions can **show words as spoken**, together with the word highlight. Shapes gained Bounce and Scale. See [Text and captions](docs/guide/overlays-and-text.md).
- **Themes.** Preferences > Appearance has eight built-in themes: Nothing (the default, unchanged), Catppuccin Mocha, Nord, Gruvbox Dark, Dracula, Tokyo Night, High contrast and Light. A theme applies at once and covers the whole editor, never the video or exports. Make your own with **New theme** and the theme editor (a colour button and hex field for every colour, live preview, and a note when text would be hard to read), and share them with **Export theme...** and **Import theme...**. Themes are small local files; the editor never downloads or uploads them. See [Themes and accent colour](docs/guide/themes.md) and the [file format](docs/themes.md).
- **Any accent colour.** Besides the accent dots there is a colour picker for the accent, and **Reset accent** goes back to the theme's own.
- **Export dialog: simpler, larger, centred.** The dialog now opens in the middle of the editor window every time (it can still be moved by its title, and it never opens partly off-screen, whatever the window size or interface scale). It is wider with roomier rows, and shows only what most exports need: Video or Audio only, quality, size limit, file name and folder. Everything else (encoding by quality or a custom codec and bitrate, container, resolution, frame rate, audio, encoder, framing, the second version, range and chapters) is in a collapsed **Advanced** section whose header sums up what it is set to. No option was removed and no export default changed. A soft glow in the accent colour sits behind the dialog (none at Low effects quality).
- **Export dialog: the first drag is smooth.** Dragging the dialog by its title no longer makes it jump on the first frame after each opening.
- **File names with spaces.** Space can be typed in the File name field (each space was removed as you typed it). Characters the file system can't take are replaced with `-` instead of blocking the export, and on Windows trailing dots are dropped and device names such as `CON` get a `_`.
- **Export progress: percentage and time left.** While exporting, the dialog shows a large percentage, a smooth bar and the time left under it ("About 3 min left"), and the status bar shows "Exporting 42% · About 3 min left". Frame counts are gone. The estimate is averaged so it doesn't jump around, says "Calculating…" for the first couple of seconds, and the percentage never goes backwards; at 100% it says "Finishing…" until the file is done.
- **Update pop-up stays until you dismiss it.** When a newer release is known, the pop-up appears at every start until you choose **Skip this version** (a still newer version shows it again). **Later** closes it until the next start, and **Open release page** now leaves it open. It still waits for an idle editor and the Discord note, the status bar notice stays, and the daily check is still the only automatic network request.
- **Windows installer: desktop shortcut ticked by default.** Untick it on the Select Additional Tasks page if you don't want one; the Start menu entry is unchanged.

## 1.0.2 (2026-12-18)

Discord presence, an update pop-up, local statistics and layout fixes.

- **Discord presence.** While Void Editor is open, your Discord profile shows "Playing Void Editor", "Editing a video" and how long it has been open. Nothing about your projects is shown. It talks only to the Discord app on your computer (no network request from the editor), retries quietly when Discord isn't running, and clears when you quit. On by default; turn it off in Preferences > Privacy. A one-time note (on the welcome tour's last screen for new installs) says so.
- **Update pop-up.** When the daily update check finds a newer release, a small window says so, with **Open release page**, **Later** (it asks again at the next start) and **Skip this version** (no pop-up for that version again; a later one shows it). It waits until the editor is idle (no export, render or caption job, no other dialog) and opens below the menu bar. The status bar notice stays, nothing is downloaded, and no extra request is made.
- **Export dialog: the crop preview no longer covers the Range row.** With "Also export a vertical 9:16 version" and "Crop to fill", the small crop preview hung below its row and overlapped the In to out / Whole timeline choice. It now sits inside its row at every window size and interface scale.
- **Preferences: no more clipped labels.** On About, "FFmpeg libraries" and "ffmpeg program" were cut short and the folder paths pushed their Open buttons off the page. The labels now get a column wide enough for them, long paths end in "…" (hover shows all of it) and the Open buttons stay in view. At a large interface scale the Hardware acceleration page also lost its Reset buttons; the label column now narrows on a narrow page, and a label too long for it wraps instead of being clipped.
- **Local statistics.** A new **Preferences > Statistics** page shows how long you've had the editor open and actively edited, sessions and day streaks, cuts, clips added and deleted, undos, transitions, speed changes, zoom and blur blocks, text clips, markers, exports (by format, hours exported, biggest file, fastest, 9:16 versions), caption runs, projects and imports, with a 30-day chart and a weekday breakdown. Only counts, times and dates are kept, never names, paths or content, in a file on your computer; nothing is sent and nothing goes into bug reports. **Copy summary**, **Export statistics...** (JSON) and **Reset statistics...** are on the page, and "Track statistics on this computer" turns counting off.
- **Privacy text.** Preferences > Privacy, the guide and the README now say that the update check is the only automatic network request, that Discord presence is a local connection you can turn off, and that statistics stay on your computer.

## 1.0.1 (2026-12-18)

Fixes since 1.0.0.

- **Auto captions work when a clip's audio ends before its video.** Recordings whose sound stops a little (or a lot) before the picture used to fail with "no audio in ..." and add no captions at all. The audio that exists is now transcribed, and the captions end where the audio ends (#93).
- **Audio track names.** Timeline clips and the Auto captions dialog now show the name a file gives an audio stream (for example `Mic`), ignore generic defaults such as `SoundHandler` or `OBS Audio Handler`, and otherwise say `Audio 2 (mono)`. When no track is named like a microphone, Auto captions suggests an unnamed mono track over a stereo mix (#94).
- **Dialogs stay below the title bar.** The Export dialog (Advanced, with a second 9:16 version), Preferences, Keyboard shortcuts and the other windows no longer open over the File / Edit / View / Help menus. In a short window or at a large interface scale, their contents scroll instead (#95).
- **Fade handles no longer hide clip names.** A clip's label now starts after its fade-in handle and ends before its fade-out handle, so the first letters stay readable on audio and text clips with fades (#96).
- **Export dialog close button in the corner.** The Export dialog's close button sat well inside the dialog with an empty strip to its right, and the form stopped short of the edge. The form now fits the dialog (which is a little narrower), so the button sits in the top right corner on the Simple and Advanced pages. The Report a bug window had the same, smaller, gap.
- **Even letter spacing.** Text across the interface no longer has letters that sit closer to one neighbour than the other (most visible at 125 % and 150 % display scaling). Text sizes and layouts are unchanged, and exported captions are not affected.

## 1.0.0 (2026-12-16)

First stable release: everything in [1.0.0-rc.1](https://github.com/NothingGaming12/Void-Editor/blob/main/CHANGELOG.md#100-rc1-2026-12-16), plus these changes since:

- **Captions follow the speech.** A sentence that starts after a pause now starts a new caption, instead of its first word hanging at the end of the caption before (#83).
- **Captions no longer make up words over silence.** Long quiet stretches used to fill with repeated or invented words; auto captions now only listen to the parts of the track where someone speaks, and drop the loops whisper sometimes writes anyway (#84).
- **Much faster captions.** Because silence is skipped, a long recording with a lot of quiet transcribes about 2.5 times faster, on the GPU and on the processor (#84).
- **A tidier release page.** The source code of the libraries bundled in the downloads now comes as one `third-party-sources` archive instead of about 140 separate files, so the installer, the zip and the AppImage are easy to find. `SOURCE-MANIFEST.txt` and the Windows source offer point to it.

## 1.0.0-rc.1 (2026-12-16)

First release candidate.

- **Playback and scrubbing:** VAAPI hardware decoding, audio-clocked sync, a frame cache and automatic background proxies; experimental NVIDIA support.
- **Editing:** multi-track timeline, split / trim / ripple, transitions, constant speed, speed ramps, reverse, freeze frame, markers with YouTube chapters, undo history, keyboard presets and a full remappable keymap.
- **Picture:** overlays with move, scale and crop, text with animations, shapes and callouts, chroma key, colour correction and `.cube` LUTs, vignette, glow, shake, blur and mosaic, zoom with camera follow, blurred-background fit. No keyframes anywhere.
- **Audio:** mixer with volume, mute, solo and fades, waveforms, sound-effects browser, silence removal, bleep, text to speech.
- **Captions:** offline auto captions with whisper.cpp and caption styles with word highlighting.
- **Export:** H.264, HEVC and AV1 (hardware or software), audio only, render queue, 16:9 and 9:16 together, fit under a size limit.
- **Projects:** readable `.void` files, autosave, crash recovery and media relinking.
- **App:** preferences window, welcome tour, local bug reports, an optional daily update check and no telemetry.
- **Platforms:** Linux (AppImage and AUR packaging). Windows builds and runs with D3D11VA decoding and AMD AMF export encoding, with a per-user installer and a portable zip (port in progress).
- **Fixed before the release:** a project opened through a relative path, a symlink or another spelling of its folder no longer shows the unsaved dot before any edit; on Windows, exporting is hardened against a rare crash when the program exits (#80).
- **Source code:** the release page carries the source of every library compiled into the Windows FFmpeg and the other bundled libraries, with a manifest; the Windows source offer names them (#81).
