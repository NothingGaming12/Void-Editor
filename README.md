# Void Editor

<img src="assets/logo/png/void-editor-128.png" width="128" height="128" alt="Void Editor logo (pixel art)" style="image-rendering: pixelated">

A native video editor for Linux, written in Rust. Its main goal is smooth scrubbing and playback; a small, uncluttered UI comes second.

Void Editor is a personal tool for editing YouTube videos: long OBS recordings (1–2 h) with overlays and sound effects, plus vertical Shorts. It uses the GPU for decoding (VAAPI) and rendering (wgpu), and draws its own timeline. There is no Electron and no web view.

![Void Editor](docs/screenshot.png)

![Captions dialog](docs/screenshot-captions.png)

![Keyboard shortcuts](docs/screenshot-shortcuts.png)

## Status

Early development. It plays, scrubs, cuts and exports footage, and saves projects with autosave and crash recovery.

| Phase | | |
|---|---|---|
| 0 | Workspace, FFmpeg/VAAPI decode, benchmarks | done |
| 1 | GPU playback window, audio-clocked A/V sync, correct colour | done |
| 2 | Timeline, scrubbing with frame cache, theme, thumbnails | done |
| 3 | Split, trim, ripple, move, undo/redo, remappable keymap | done |
| 4 | Background proxies with transparent switching | done |
| 5 | Audio: multi-track mixing, per-track/clip volume, waveforms, meter | done |
| 6 | Export (GPU H.264/HEVC); redesigned dialog with Simple/Advanced, audio-only export and a File menu | done (redesign in review) |
| 7 | Overlays and transforms, clip speed, text, zoom lane, blur and chroma key, crop, transitions, fades from and to black; reverse, text to speech, black box blur, bleep, auto captions (in review) | done (text to speech, black box, bleep, captions in review) |
| 8 | Project save/load, autosave, crash recovery, relink | done (in review) |
| 7+ | Small tools: markers and YouTube chapters, freeze frame, frame to PNG, undo history window | in review |
| 7+ | Sound-effects browser (Sounds tab), audio controls first in the properties panel | in review |
| 7+ | Remove silence (analyse audio, preview the cuts on the timeline, ripple them out) | in review |
| 7+ | Text animation presets (In and Out), caption styles with word-by-word highlight (Shorts pop, Karaoke), saved styles | in review |
| 7+ | Vignette and glow per clip, impact shake blocks on a shake lane; scroll bars no longer cover the panels | in review |
| 7+ | Speed ramps from presets (slow-mo dip, speed-up, ease in / out, hit-slow) with a curve preview | in review |
| 7+ | Per-clip colour correction (exposure, contrast, saturation, vibrance, temperature, tint, highlights, shadows), `.cube` 3D LUTs, copy / paste color and a before / after toggle | in review |
| 7+ | Camera follow: zoom blocks whose focus moves, recorded live with the mouse (at 100, 50 or 25 % speed) or as a start-to-end glide, with smoothing, nudge and movement scale; no keyframes | in review |
| 7+ | Fit with blurred background: a clip fitted inside the frame over a blurred, enlarged copy of itself (a 16:9 clip in a 9:16 project), per clip, and as the bars of a Shorts "fit" export and of the dual-export vertical version | in review |
| 6+ | Render queue (background exports that survive edits and restarts) and a second 9:16 / 16:9 export in one click | in review |
| 9 | Preferences window (Ctrl+,): every setting in one searchable window with sections, Reset per setting and Reset all, cache sizes and Clear buttons, accent colour, interface scale, text size, compact mode, About | in review |
| 9 | Smart guides on the preview (snap to centre, edges, safe margin, thirds and other layers) and keyboard presets (Premiere, Resolve, Kdenlive, Shotcut, CapCut, Final Cut style) with a first-run chooser | in review |
| 7+ | Shapes and callouts: rectangle, rounded rectangle, ellipse, line, arrow and a spotlight highlight box drawn over the video, with fill, outline, shadow, In/Out animations (fade, pop, slide, wipe draw) and saved styles; edited directly on the preview | in review |
| 6+ | Fit under a size limit: Discord 10 MB, 25 MB, 50 MB, 500 MB or a custom size; the export picks its bitrate, audio bitrate, frame rate and resolution to fit, checks the real file and re-encodes smaller if needed | in review |
| 9 | Hardware backends: one layer for VAAPI, NVIDIA (experimental: NVDEC decode, NVENC encode) and software, detected at start-up and cached, with Auto / VAAPI / NVIDIA / Software choices for decoding and encoding, fallbacks, and AV1 export | in review |
| 9 | First-run welcome tour, daily update check (opt-out), Help > Report a bug and local crash reports; nothing is ever sent automatically except the update check (see [Privacy](#privacy)) | in review |
| 9 | Polish: UI redesign (new fonts, icons, menus, tool bar, status bar, restyled panels, timeline and dialogs), then a second round (crisp text and pixel-aligned icons, multi-block editing in the zoom and blur lanes, longer bleeps, make tools in the tool bar, Export dialog sizing); Windows port | UI rounds in review; Windows port planned |

## Features (today)

- **Playback.** Hardware-decoded (VAAPI), with audio as the master clock and frame-accurate seeking. 60 and 120 fps sources play without late frames, even under full CPU load.
- **Adaptive decoding.** If the hardware decoder can't keep up with a very high bitrate source, playback switches that source to software decoding automatically.
- **Proxies.** Generated automatically in the background as all-intra H.264 (VAAPI) at 540p, 720p (default) or 1080p, with the heaviest sources first. Export always uses originals. Press **P** to toggle proxies.
  - **Scrubbing** uses the proxy, so the picture keeps up with the mouse. When you stop on a frame, the full-quality original replaces it.
  - **Playback** uses the **original** whenever it can sustain the timeline frame rate, so playback is full quality. Only sources that can't (e.g. very high-bitrate HEVC) play from their proxy.
  - A **"proxy"** badge in the preview shows whenever you're not seeing full quality, and the F3 overlay says what playback is decoding and why.
- **Scrubbing.** Latest-wins seeking with a frame cache, keyframe-aware decode-or-seek decisions, and preview frames during fast drags. With proxies the picture stays about one UI frame behind the mouse, whatever the source codec or bitrate.
- **Timeline.**
  - Multiple video and audio tracks, with filmstrip thumbnails, zoom and pan, and snapping to clip edges and the playhead.
  - Each audio stream of a source file (e.g. OBS game and mic tracks) gets its own audio track, linked to the video.
- **Editing.**
  - Split at the playhead, trim, and ripple trim (including Q/W to the playhead).
  - Delete and ripple delete, which keeps overlays in sync across tracks.
  - Drag clips between tracks, multi-select, and undo/redo.
- **Audio.**
  - A real mixer: per-track volume, mute and solo (in the track headers), per-clip volume and fade in/out. Drag the small handles at the top corners of an audio clip to fade it, or use the properties panel.
  - A master peak meter with clip light, and waveforms on audio clips (dB-scaled; cached, so they load instantly the second time).
  - Audio scrubbing: short snippets while dragging the playhead or stepping frames. Toggle it with **Shift+S** or the transport chip.
  - The same mixer code renders offline for export.
- **Export** (Ctrl+M, the **Export** button at the top right, or File → Export…).
  - **Simple / Advanced** toggle. Simple names quality by file size: *Small file*, *Balanced*, *High quality* (H.264 in an MP4, no numbers to pick). Advanced exposes container (MP4, MKV, MOV), video codec (H.264, HEVC or AV1, on the GPU with VAAPI or NVIDIA NVENC (experimental) and x264/x265/SVT-AV1 as a fallback; the dialog shows which encoder will run), variable or constant bitrate and its value, audio codec (AAC, MP3, Opus, FLAC where the container allows) and its bitrate, and keeping audio tracks separate.
  - **Resolution** and **Frame rate** are plain dropdowns: *Match project* (the default), 4K down to 480p, vertical 1080×1920 / 720×1280 and square, and 24–120 fps. There are no presets.
  - **Audio only**: MP3, Opus, WAV (24-bit), FLAC or AAC (`.m4a`), from the same offline mixer as the preview.
  - A separate **Folder** (with Browse…) and **File name** field. The folder, name and every option are remembered across restarts in `settings.toml` (and per project in the `.void` file), so the dialog never resets to a default path. Nothing is overwritten without asking.
  - A live **estimated file size** (bitrate × length, plus audio) updates as settings change.
  - Exports the whole timeline or the range between the in/out marks (**I** / **O**, **Alt+X** clears; the range option explains itself when there are no marks).
  - Shorts-style sizes are centre-cropped by default, with an offset slider to move the crop; or "fit" shows the whole frame with black bars.
  - Runs in the background with progress, ETA and Cancel. It always renders from the originals, never proxies, through the same compositor as the preview. Cancelled or failed exports leave no partial file, and the output is decode-checked before it's accepted.
- **Projects.**
  - **New project** (Ctrl+N, or the start screen): name, folder, resolution (1080p, 1440p, 4K, 720p, vertical 1080×1920 / 1440×2560, or custom) and frame rate. Create saves `<folder>/<name>/<name>.void` and opens it. The resolution and frame rate drive the preview, the timeline and export ("Match project" is the default export size and rate); change them later with **Project settings…** in the properties panel.
  - Saved as human-readable `.void` files (RON) with Ctrl+S / Ctrl+Shift+S; Ctrl+O opens, File → Close project returns to the start screen (no default key, bind `close_project` in `keymap.toml` if you want one), and `void-editor project.void` opens one from the command line. Dropping a `.void` file on the window opens it.
  - Everything is restored: tracks, clips and links, in/out marks, track volume/mute/solo, clip volume, fades and speed, export settings, playhead, timeline zoom and scroll, and the proxy resolution.
  - Media is stored relative to the project file (and absolute as a fallback) and checked by a content fingerprint, so a project folder can be moved together with its footage. Missing or replaced files open a relink window: locate one file and the others from the same folder are offered too. Clips are never dropped; offline clips show on the timeline until relinked. Proxies and waveforms are found again without being rebuilt, even after media moves.
  - **Autosave** writes in the background 2 s after an edit (and at least every 30 s while editing) to `~/.local/share/void-editor/autosave/`, never over your project file. After a crash, the next start offers to restore it.
  - The window title shows the project name with `•` when there are unsaved changes; closing, New and Open ask to save first. The start screen lists the last 10 projects.
- **Media types.** Video (mp4, mkv, mov, avi, webm), audio (mp3, wav, opus, ogg, flac, m4a, aac; cover art is ignored) and images (png, jpg, jpeg, webp, gif, including animated GIFs).
  - Images keep their transparency and are letterboxed (never stretched) into the project frame, in the preview and in export; so is any source with a different aspect ratio.
  - A still image is placed with the **Image length** from the properties panel (5 s by default) and can be dragged to any length.
  - Remove media with the trash icon on its row, right-click → **Remove from project**, or select it and press Delete. If clips use it you're asked first, and the clips are removed with it (undoable).
  - Each media row shows a thumbnail: a frame of the video, the image itself, or a speaker for audio files. Images show their resolution only ("1920×1080 · image").
- **Overlays and layers.**
  - Video and image clips on tracks above V1 are composited on top, bottom to top, with transparency respected (in the preview and in export).
  - Drop media onto a track row to place it there (or on the next free track above). **+ Video** / **+ Audio** in the timeline's top-left corner add tracks; right-click a track header → **Delete track** (asks first if it has clips).
  - **Move and resize on the preview:** click a picture to select its clip, drag inside to move it, drag a corner to scale it. The properties panel has X, Y, Scale and Opacity fields and **Reset** (fit the frame, centred).
- **Text.** **T** (or the **Text** button above the media list) adds a 4 s text clip at the playhead on an overlay track (V2 or above).
  - The properties panel has the words, any installed font (searchable list, default JetBrains Mono), size, bold/italic, alignment, fill colour, and ticks for **outline**, **shadow** and a background **box**, each with its own colour (alpha included) and amount, plus **fade in/out**. Fades also drag on the clip's top corners.
  - Drag the text on the preview to move it, drag a corner to resize it (the same handles as any overlay). Text clips trim, split and move like other clips, with no length limit.
  - Preview and export draw the same picture (one rasterizer, shaped with ligatures, kerning and font fallback; the export draws it at the output's resolution). Pictures are drawn ahead of the playhead on a background thread, so playback stays smooth.
- **Speed.** Slow motion and speed-ups from 10% to 1000% per clip.
  - **Ctrl+]** / **Ctrl+[** step the selected clips (or the clip under the playhead) faster / slower: 10, 25, 50, 75, 100, 125, 150, 200, 300, 400, 600, 800, 1000%. The properties panel has a **Speed** field (any value in 0.1% steps) and a **100%** reset.
  - The clip keeps its start and the part of the source it plays, so its length on the timeline follows the speed, and later clips ripple on every track (like a ripple trim). A slow-down that would run into a clip on another track is refused with a message. Trims, splits and moves work as usual on sped-up clips.
  - **Keep pitch** (on by default, per clip and its linked audio) time-stretches the audio with [Rubber Band](https://breakfastquay.com/rubberband/) so voices sound normal. Turn it off for a resampled, tape-style speed change where the pitch follows the speed. Preview and export use the same audio code, so they sound the same.
  - Clips faster than 200% play from their proxy (decoding the original costs speed × as much); when you stop, the full-quality frame replaces it as usual. Export always uses the originals.
  - The timeline shows the speed on the clip ("200%"; "· resampled" when keep pitch is off).
- **Render queue.** **Add to queue** in the Export dialog snapshots the project as it is now and the dialog's settings as a job, then closes the dialog. Keep editing, change settings, even open another project: the job renders what you queued. Jobs run one at a time in the background, from the originals, with the same partial-file safety and the same final check as a plain export. The status bar shows only a small chip (`Export 2/3 · 41%`) while jobs exist; click it, or use **View → Render queue…**, for the window: each job's name, size, progress, time left and status, with **Cancel**, **Retry**, **Remove** and **Open folder**. A failed job shows its error. Jobs that were not finished when you quit come back at the next start and wait for **Resume** (or **Discard**). Plain **Export** works as before, and waits while a queued job is running.
- **Second version (9:16 or 16:9).** Tick **Also export a vertical 9:16 version** (a vertical project offers **a 16:9 version**) and **Export** queues two files: the project at its own size as `name.mp4`, and `name-vertical.mp4` (`-landscape` for the reverse) cropped to the other shape with the centre crop, 1080×1920 by default (other sizes and, in Advanced, its own bitrate are in the dialog). The offset slider moves the crop window and a small preview shows what it keeps. Range, codec and audio follow the main file.
- **Fit under a size limit.** In the Export dialog, tick **Size limit: Fit under** and pick **Discord 10 MB**, **25 MB**, **50 MB**, **500 MB** or **Custom** (MB). The export then sets itself up to fit, from the length of the exported range (after cuts, speed changes and transitions): the video bitrate is what is left of the limit after a 4 % safety margin, the container and the audio, but never more than the chosen quality would use. If that is too low to look decent at the size and frame rate, it lowers the audio bitrate (down to 96 kbps), then the frame rate (60 to 30), then the resolution (1080p, 720p, 480p), re-checking each time. The dialog shows what it chose before and during the export, for example *To fit 10 MB: 720p30, 1.6 Mbps video, 96 kbps audio (about 9.6 MB)*, or why it can't fit (the audio alone is too big, or the range is too long for the limit even at 480p30), in which case Export is disabled. After the export the real file size is checked; if it came out over, it is encoded again with a lower bitrate (at most three encodes in all), and the status bar says so. The output is always an MP4 (H.264, HEVC or AV1 with AAC or MP3) with the index at the front, so Discord plays it inline. Works with the render queue and the second (9:16) version: the limit applies to each file. The choice is remembered.
- **Shapes and callouts.** **H** (Edit > Add > Shape, or the shape button in the tool bar) adds a shape at the playhead on the next free layer above V1, like text. Types: rectangle, rounded rectangle, ellipse, line, arrow (optionally with a head at both ends) and a **highlight box** that dims everything outside it. Each has a fill colour with alpha (or none), an outline colour and width, a corner radius (rounded rectangle and highlight), and an optional drop shadow; the properties panel has all of it, and with several shapes selected every change applies to all of them as one undo step. On the preview, click an outline (or a filled shape) to select it, drag to move (all selected shapes together), drag the corner and edge handles of a box or the end points of a line or arrow; moves and resizes snap to the same smart guides as the other preview tools (Alt skips them). **Ctrl+C / Ctrl+V / Ctrl+Shift+D** copy, paste at the playhead and duplicate shapes and text clips; shapes split, trim and move like any clip. **In** and **Out** animations (none, fade, pop, slide, and **wipe draw**: a line or arrow draws itself from start to end, a box outlines itself clockwise) with a length; **Save as style** keeps a look under a name in `settings.toml`. Shapes are drawn by the same code as the preview in the export, anti-aliased at any resolution, follow zooms and camera follow, stay steady under shake and sit under the text. No keyframes.
- **Fit with blurred background.** Select a video or image clip and tick **Fit with blurred background** under **Background** in the properties panel. The clip is drawn fitted inside the frame, nothing cropped, over a blurred, scaled-to-fill copy of itself, so a 16:9 clip in a 9:16 project fills the screen. **Blur**, **Dim** (how much the background is darkened) and **Zoom** (enlarge the background beyond covering the frame) are number fields; with several clips selected they apply to all of them. It follows the clip's crop, colour, key and opacity, and goes with it through transitions, fades, zooms and camera follow; export draws it with the same code as the preview. No keyframes.
  - **In the export dialog:** with **Fit the whole frame** chosen under Framing, tick **Blurred background instead of black bars**; and **Second version** can be **Fit over a blurred background** instead of a crop.
- **Color correction.** Select a video or image clip and open **Color** in the properties panel: **Exposure** (in stops), **Contrast**, **Saturation**, **Vibrance**, **Temperature**, **Tint**, **Highlights** and **Shadows**, each a number field you can drag (double-click one to reset it), and **Reset** at the top. No keyframes: the correction holds for the whole clip, so it works the same on every piece of a speed ramp, a reversed clip, a cropped or moved clip and across transitions (a transition blends the two already-corrected pictures). With several clips selected, a field you change is set on all of them (their other values stay).
  - **LUT:** **Import…** loads a `.cube` 3D LUT (the dialog remembers its folder). The file is copied into `<project folder>/media/luts/` and referenced from the project; if it goes missing the properties show **Locate…** (the clip plays with its sliders until you do). Pick a loaded LUT from the list per clip and set its **Intensity**. The LUT is applied after the sliders.
  - **Copy color / Paste color** (Edit menu, **Ctrl+Alt+C** / **Ctrl+Alt+V**): grade one clip, copy it, select other clips and paste, in one undo step. **After / Before** in the section header (or **Shift+G**) shows the picture without the correction in the preview only; export always applies it.
  - It is evaluated in the shared compositor shader, so the preview and the export match. White balance, exposure and the shadow / highlight curves work in linear light (BT.709 source, display gamma 2.4), contrast and saturation in the encoded signal, and a tiny dither keeps stretched gradients from banding. A clip with every value at zero renders exactly as before.
- **Speed ramps.** **Shift+R** (Clip menu, or **Speed ramp…** in the properties panel) eases the speed inside a clip, with no keyframes. Pick a preset: **Slow-mo dip** (normal, slow, normal), **Speed-up** (normal, fast, normal), **Ease in** (slows into the end), **Ease out** (starts slow), **Hit-slow** (snaps to slow at the hit, holds, eases back). Each has a ramp length, a target speed and a hold length, and the dialog draws the curve and says how much longer or shorter the clip gets.
  - The ramp goes on the selected clip (or the clip under the playhead), inside the in/out range when it lies on the clip. The dip, speed-up and hit-slow are placed at the playhead (or the marked range). A shape that doesn't fit is shortened.
  - It is made of short pieces (about 50 ms each, whole frames) at eased constant speeds and plays as one clip: the picture and the audio carry on through the pieces with no seek, and keep-pitch audio changes speed without clicks. Later clips ripple, and adding a ramp is one undo step.
  - On the timeline the ramp is one clip with its speed curve drawn on it. A click selects all of it (picture and sound). **Shift+R** on it edits it; **Remove** in the properties (or the Clip menu) puts back one plain clip. The Speed field and **Ctrl+] / Ctrl+[** change the speed outside the ramp, and reversing turns the whole ramp round. Moving a piece away or trimming inside a ramp turns it into plain clips that keep their speeds.
- **Blur.** A blur lane under the zoom lane holds blur blocks. Each block blurs rectangles and ellipses you place on the preview (Gaussian, mosaic or a solid black box; strength adjustable except for the black box), for its time range only. Blocks can overlap: they stack into sub-lanes and apply top lane first (drag a block up or down to reorder). Captions on top of the picture stay sharp unless the block's "Blur text too" is on. Shapes follow the picture under a zoom. Press `B` to add one.
- **Reverse.** Play a clip backwards, with its linked audio: **Ctrl+R** (selected clips, else the clip under the playhead) or the **Reverse** checkbox in the properties panel. The linked audio turns with the picture, as one undo step; **Ctrl+Alt+R** (or Alt on the checkbox) reverses just that clip.
  - Long-GOP footage can't be decoded backwards in real time, so the part of the source the clip uses (plus the handles of its transitions) is rendered once in the background to an all-intra file with the frames reversed (the audio to a reversed FLAC), in `~/.cache/void-editor/reverse/`. The clip says "reversed · preparing" until it is ready; meanwhile it plays from its proxy and the sound is silent. After that it plays and scrubs like any clip, and the render survives restarts.
  - Trimming or splitting a reversed clip needs no new render. Trims move the source window the right way round (the end of a reversed clip is the *start* of its footage). Speed (with or without keep pitch), crop, transitions, fades and the rest all work.
  - Export uses the same render, so the file matches the preview frame for frame. Any render that is missing is made first ("Rendering reversed clips…"). The cache is limited to 40 GB (the least recently used renders go first); a 1080p60 render takes about 24 GB per hour of footage, 1080p120 40–80 GB.
- **Auto captions.** **Ctrl+Shift+C** (or the **Captions** button in the media panel) opens the captions dialog. Pick **one audio track** (your mic track, say; only that track is ever transcribed, never the mix or the other tracks), whether to take the whole track, its selected clips or the in/out range, a model and a language, then **Generate**. Whisper runs on this computer (the GPU through Vulkan when it works, else the processor) in the background with a progress bar and Cancel, reading the **original audio of the source file**: clip volume, fades and mute don't change what it hears, and speed changes, trims, splits, jump cuts and reversed clips are mapped back to the right timeline times. The result is ordinary text clips on one video track above V1, one per short phrase (at most two lines: about 42 characters per line in 16:9, 20 in a vertical frame, broken at pauses and sentence ends), in one default style (bold white with a black outline, in the lower third). Adding them is one undo step, and so is removing them (**Remove all** in the dialog or on a caption's properties). Select any caption and change its font, size, colours or effects: with **Edit style for all captions together** on (the default) the whole set follows, while each caption keeps its own words and you can still retime or reword single ones. **Models:** nothing is bundled. The first time you pick a model the dialog shows its size (Tiny 74 MB, Base 141 MB, Small 465 MB, Medium 1.4 GB, Large v3 turbo 547 MB) and asks before downloading it with `curl` from the whisper.cpp project on Hugging Face into `~/.local/share/void-editor/models/`. That download is the only time the program uses the network; **Small** is the default. A 100 s test clip transcribes in 2 s on the GPU (50x realtime) with the Tiny model.
- **Sound-effects browser.** The media panel has a **Media | Sounds** tab strip. Pick a folder once (it is remembered; **Change folder** switches) and Void Editor scans it in the background for wav, mp3, ogg, flac and m4a, keeping a cached index so big libraries open instantly. Search by words, collapse folders, star favourites and filter to them. Click a sound to preview it (click again to stop; it never disturbs playback and Play silences it), drag it onto an audio track, or double-click it (or press its **+** button, shown on hover) to add it at the playhead.
- **Text animations.** A text clip's properties have **In** and **Out** presets: Fade, Pop (scales up with a slight overshoot), Slide left / right / up / down, Typewriter (letters appear one by one, or disappear from the end) and Blur, each with its own length (default 0.25 s). Picking one plays it once in the preview. No keyframes. They combine with the clip's position and scale, its own fades and edge fades, and look the same in the preview and the export. Splitting a clip gives the first half the In and the second half the Out; trims and ripples keep the presets.
- **Caption styles.** The Captions dialog and a generated caption's properties show a style gallery: **Default**, **Boxed**, **Bold outline**, **Shorts pop** (big, centred, the spoken word highlighted), **Karaoke** (words fill with the accent colour as they are spoken) and **Minimal**. Clicking one restyles the whole set at once (one undo step); the words are untouched. The two word styles need the per-word times whisper gives, which are now stored with each generated caption; captions generated by an older version keep working as phrase-level text, show those two styles dimmed with a note, and offer **Regenerate captions** (replaces the set in one undo step). A style is plain data (font, size, colours, outline, shadow, box, highlight colour, position, In/Out presets): **Save as style** keeps the selected caption's look in `~/.config/void-editor/settings.toml`, scaled to whatever frame size you apply it to; right-click one of your styles to delete it. Reversed clips have no word timing (the speech plays backwards), so they stay phrase-level.
- **Remove silence.** **Ctrl+Shift+X** (Edit menu, or the waveform button in the tool bar) opens a window that finds the quiet stretches of some audio and cuts them out. It analyses the selected audio clips (a selected video brings its linked audio), else the audio track under the playhead, else the audio inside the in/out range; the in/out range, when set, limits whatever was chosen. The source files are read directly, so clip volume, fades and mute don't change what counts as silent. Three settings: **Threshold** (default -40 dB), **Min length** (0.4 s) and **Padding** (0.1 s kept on each side of a cut, not applied where the silence runs into the edge of a clip). The window shows how many cuts there are and how much time they remove, and draws every cut as a red ghost region on the timeline while it is open; moving a slider updates both at once without decoding again. **Remove** ripples the cuts out of every track (linked video and audio, other tracks, text, zoom and blur blocks, markers, transitions, as a ripple delete does) as one undo step. With several clips chosen (a mic and a game track, say) a moment is cut only where all of them are quiet. Speed changes, trims, splits and reversed clips are accounted for. The analysis runs in the background with a progress bar and Cancel, and the settings are remembered.
- **Markers and chapters.** **M** adds a marker at the playhead (a mauve tick in the ruler, with its name). **Ctrl+Left / Ctrl+Right** jump to the previous / next marker. With nothing selected the properties panel lists them: click a time to jump, edit the name, delete. **Copy YouTube chapters** puts `0:00 Name` lines (sorted, the first always at 0:00, unnamed markers as "Chapter N") on the clipboard, **Save .txt…** writes them to a file, and the Export dialog has an **Also write the markers as YouTube chapters (.txt)** option (for an in/out range the times start at the range). A note warns when YouTube wouldn't accept them (fewer than three, or one shorter than 10 s). Markers are saved in the project and move with ripple edits like zoom blocks do.
- **Freeze frame.** **Shift+F** (Edit menu) asks how long to hold (default 2 s) and then splits the clip under the playhead there and inserts the frame as an ordinary still clip on the same track, rippling everything after it, in one undo step. The still keeps the clip's position, crop and key; the linked audio is split and the hold is silent (music and other tracks keep playing). The frame is saved as a PNG in the project's `media/` folder.
- **Frame to PNG.** **Ctrl+Shift+P** (File and Edit menus) saves the frame under the playhead at the project's resolution as a PNG, drawn by the same code as the export (layers, zoom, blur, text, transitions), from the original footage. The file dialog remembers its folder.
- **Undo history.** **Ctrl+H** (Edit menu) opens a window listing every edit of the session by name, with the current state marked; click an entry to jump to that state (and click a later one to come back, until you make a new edit).
- **Bleep.** A generated sine tone (default 1 kHz, no files or programs needed). **Ctrl+Shift+B** (or the **Bleep** button in the media panel) asks for length, frequency and volume (**Preview** plays it first) and adds it at the playhead on the first free audio track. **Shift+B** (*Bleep selection*) censors the in/out range, else the selected audio clips (with only video selected, its linked audio; Alt-click picks just one stream, e.g. the mic): it splits those clips at the range edges, mutes the middle part (clip volume at -60 dB) and puts a bleep of exactly that length over it, as one undo step. The tone is a WAV in the project's `media/` folder, so afterwards it trims, moves and fades like any clip. Select a bleep clip and its length, frequency and volume appear in the properties panel; changing them regenerates the tone (one undo step).
- **Text to speech.** **Shift+T** (or the **Speech** button in the media panel) opens a small dialog: type text, pick an [espeak-ng](https://github.com/espeak-ng/espeak-ng) voice, set speed and pitch, **Preview** it, then **Add**. Add renders a WAV into the project's `media/` folder (next to the `.void` file) and places it at the playhead on the first free audio track, as one undo step. From then on it is an ordinary audio file: volume, fades, trims, speed and export all work. It is offline and robotic by design (no models, no network). Without `espeak-ng` installed the dialog says so.
- **Crop.** Per video or image clip: cut any of the four edges off the picture (fractions of the source frame). Drag the bar handles in the middle of each edge of the selected picture on the preview (the uncropped frame is outlined while you drag), or type **Left / Right / Top / Bottom** percentages in the properties panel (**Reset** shows the whole frame). The rest of the picture stays where it was, the cut parts show the layers below, and it works with move/scale, zoom, blur, chroma key and Shorts framing. Each drag is one undo step.
- **Transitions.** Between two clips that touch on the same track: cross dissolve, dip to black, and wipes left / right / up / down (with a soft edge).
  - **Ctrl+D** adds a cross dissolve of the default length (0.5 s) to the cuts between the selected clips, or with none selected to the cut nearest the playhead. Right-click a cut on the timeline to pick the type directly. The linked audio on the same cut gets a crossfade of the same length (equal power, so the loudness stays even); audio cuts can also have a crossfade on their own.
  - **Properties panel:** select a video or overlay clip and use *Fades and transitions*: Fade in / Fade out lengths on free edges, and on a cut the transition type (None, dissolve, dip, wipes) and its length, so Ctrl+D and the right-click menu are optional.
  - A transition is drawn as a box across the cut, along the bottom of the track. **Drag either end** to change its length (it stays centred on the cut and snaps to frames); click it to select it, **Delete** removes it. The properties panel has the type, the length and Remove. Right-click it to change the type.
  - The clips don't move and the timeline keeps its length: during the transition each clip plays a little of its footage from beyond the cut. Where a clip has none (it runs to the very start or end of its file) its edge frame is held and its audio is silent there.
  - Each side keeps its own speed, crop, position, scale and chroma key; zoom and blur apply to the blended picture. Ripple edits keep transitions; an edit that opens a gap at the cut, or removes either clip, removes the transition, and shortening a clip shortens it.
  - The default length is in the properties panel with nothing selected (**Transition length**). Text clips have fades instead.
  - **Fade in from black / fade out to black** on a video clip's free edge (no clip touching it): **Ctrl+D** with no cut around (the selected clips, else the clip under the playhead, at the edge nearer the playhead) or right-click near the edge. It is a box at the clip's edge; **drag its inner end** to change the length. The linked audio fades with it. The ends of transition and fade boxes snap to clip edges, the playhead and each other's ends (N toggles snapping).
- **Vignette and glow.** Per video clip, in the **Effects** section of the properties panel. **Vignette** darkens the picture towards its edges (amount, softness), following the clip's crop. **Glow** adds a soft bloom around the bright parts (threshold, amount, radius); an overlay's glow spills onto the layers below. Both look the same in the preview and the export, and each drag is one undo step.
- **Shake.** A shake lane sits under the blur lane. **J** adds a 1 s impact shake at the playhead (Edit > Add, or the tool bar). A block shakes the picture (footage, overlays and the blur under them; captions on top stay steady) with a smooth, slightly rotating motion that starts strong and dies out: set its **Amount**, **Frequency** and **Decay** in the properties panel. It zooms in just enough that no black edges show (**Edge fill** 100 %; 0 % never zooms). The motion is the same every time you play it and in the export. Drag blocks and their edges like zoom blocks, select several with Shift/Ctrl-click or a box, and ripple edits move them with the clips. No keyframes.
- **Chroma key.** Per clip, in the properties panel: pick the colour (eyedropper on the preview), tolerance, softness and spill reduction. `Shift+K` toggles a green-screen key on the selected clips.
- **Zoom.** A zoom lane sits above V1 with zoom blocks. A block zooms the whole composited picture (footage, overlays and text) in the preview and in export, with no keyframes.
  - **Z** adds a block: over the in/out marks if set, else over the selected clips, else 3 s at the playhead. A block that would overlap another is cut short; with no room at all you get a message.
  - Drag a block to move it, drag its edges to resize it (they snap), **Delete** removes it. Moves and resizes never overlap neighbours.
  - The properties panel has the **amount** (1× to 4×), **ease in** and **ease out** (a smooth curve; the timeline block draws it) and the **focus** X/Y.
  - **Focus on the preview:** while a block is selected and playback is paused, the preview shows the whole frame with the focus rectangle (the part of the picture the zoom fills the frame with). Drag inside it to move the focus, drag a corner to change the amount, or drag anywhere else to draw a new rectangle; a click puts the focus there. Untick **Edit focus on the unzoomed frame** (or press **Shift+Z**) to review the zoomed result instead. Playing always shows the result.
  - The zoom scales every layer straight from its source (not a stretched snapshot), and the export draws text at the nearest whole multiple of the zoom so captions stay sharp.
  - **Camera follow** (no keyframes): the block's **Focus** switch is *Fixed*, *Start to end* or *Recorded*.
    - **Record camera** (**R**, or the button in the properties): the block plays and the focus follows your mouse over the preview, which shows the whole frame with the camera's rectangle under the pointer. Pick **100 %, 50 % or 25 %** speed first: the slower speeds play silently in slow motion so fast action is easy to track. Hold R and let go to stop, or tap it and tap again (Space or Esc stop too); it stops by itself at the end of the block. The take is one undo step.
    - **Countdown:** the properties' Record camera button counts down first (None, 3, 5 or 10 s; 5 by default, remembered) with the playhead at the start and the focus rectangle already following your mouse, so you can aim at the subject; Esc or a second click cancels. **Ctrl+Shift+R** does the same from the keyboard; **R** still starts at once.
    - With in/out marks inside the block, recording replays only that part and replaces just that piece of the path, blended into the rest.
    - The path is simplified and smoothed automatically; afterwards **Smoothing** (0 = exactly as recorded), **Offset X / Y** (nudge the whole path; or drag its rectangle on the preview) and **Movement** (how far it moves: 50 % half as far, 0 % stands still) change it without recording again. You never edit single points.
    - **Start to end**: the camera zooms in on point A, glides smoothly to point B, and zooms out from there. Drag A and B on the preview (a click moves the one nearer the playhead), or type them.
    - The paused preview draws the camera's whole path; the timeline block says "path" or "glide". Preview and export use the same function per frame, so the export matches. Crop, Shorts framing, blur regions and shake all follow the moving camera.
- **Colour.** Correct BT.601/709/2020 matrices, limited/full range and chroma siting. A regression test checks pixel values against FFmpeg.
- **Smart guides.** Dragging a layer, text, its crop edges, a zoom focus rectangle or a blur region on the preview snaps it to the frame's centre, edges, a 5 % safe margin, the thirds and the edges and centres of the other layers, within 6 screen pixels at any zoom; a thin accent line (with a small label such as "safe 5% · 96 px") shows what it snapped to. Resizing snaps the edge nearest a guide, and dragging the X / Y fields in the properties snaps too. Hold **Alt** while dragging to place freely, or turn guides off with the tool-bar toggle next to snapping (**Shift+N**; remembered).
- **Preferences** (File → Preferences…, Ctrl+,). One window for every setting, with a section list (General, Playback, Editing, Keyboard, Export, Hardware acceleration, Captions and models, Sounds, Storage, Appearance, About) and a search box that filters settings by name across all sections. Every setting has a Reset button and applies at once; the decoder, audio output device and language say "Restart to apply". **Reset all settings…** asks first and keeps your shortcuts, saved caption styles and starred sounds. Storage shows the size of each cache (proxies, reverse renders, waveforms, thumbnails, export queue, sound index) with Clear and Open folder; Hardware acceleration picks the decoding and encoding backends (Auto, VAAPI, NVIDIA (experimental), Software) and shows what was detected, with Re-detect. About shows the version, licence, GPU, the decoder in use and FFmpeg versions, links and folders.
- **Keyboard presets.** The first start asks "Which shortcuts do you want?": Void Editor (default), Adobe Premiere Pro, DaVinci Resolve, Kdenlive, Shotcut, CapCut or Final Cut Pro style. Each maps Void's actions to that editor's well-known defaults (J/K/L, split, ripple delete, markers, in/out, timeline zoom…); see [docs/keymap-presets.md](docs/keymap-presets.md) for every key and what was left at Void's default. Switch any time from the **Keyboard preset** dropdown in the shortcuts window (F1) or **Help → Keyboard presets…**; your own rebinds stay on top of a preset as overrides in `keymap.toml` (switching asks before overwriting them). If you already have a `keymap.toml`, you are not asked.
- **Configuration.** Data-driven theme and fully remappable keyboard shortcuts.

## Building (Arch / Artix)

System packages:

```sh
sudo pacman -S --needed rust clang pkgconf ffmpeg rubberband libva mesa vulkan-radeon alsa-lib cmake vulkan-headers shaderc spirv-headers glslang
```

- `ffmpeg` provides the libraries Void Editor links against. The build uses the system FFmpeg; **FFmpeg 9.1** (Arch's current package) is tested, and 9.0 headers still build. The bindings come from `ffmpeg-sys-next` 9.1.x, which supports FFmpeg 9.1's headers; older 9.0.x bindings fail on them (`unknown type name 'CUarray'` in `hwcontext_cuda.h`), so if you see that error after a system upgrade, update the checkout (the lock file pins the right versions) and rebuild. No CUDA toolkit or extra flags are needed.
- `clang` is needed by bindgen to generate the FFmpeg bindings.
- `rubberband` does the pitch-preserving speed changes (Arch's `ffmpeg` already depends on it).
- `libva` and `mesa` provide VAAPI decoding (AMD/Intel). Use `libva-mesa-driver` or your distro's equivalent if VAAPI isn't available.
- `vulkan-radeon` is the Vulkan driver for AMD. Use `vulkan-intel` or the NVIDIA driver on other GPUs.
- `cmake`, `vulkan-headers`, `shaderc` (for `glslc`), `spirv-headers` and `glslang` build whisper.cpp (auto captions) with its Vulkan backend, so transcription runs on the GPU. Without a usable Vulkan device it runs on the processor. `curl` downloads models when you ask for one.
- `espeak-ng` is optional, for text to speech.
- `alsa-lib` is for audio output. PipeWire users should also have `pipewire-alsa`.

Proxy generation and export also use the `ffmpeg` command-line tool, from the same `ffmpeg` package. The file dialogs use the XDG desktop portal when it's running; otherwise they fall back to `zenity` or `kdialog` if installed, or you can type the path.

Build and run:

```sh
cargo build --release
cargo run --release -- path/to/video.mp4 [more files...]
```

To add Void Editor to your application menu and give it its icon on Wayland (where the window icon comes from the desktop file, matched by the app id `void-editor`):

```sh
install -Dm755 target/release/void-editor ~/.local/bin/void-editor
install -Dm644 packaging/linux/void-editor.desktop ~/.local/share/applications/void-editor.desktop
for n in 16 24 32 48 64 128 256 512; do install -Dm644 assets/logo/png/void-editor-$n.png ~/.local/share/icons/hicolor/${n}x$n/apps/void-editor.png; done
```

Files given on the command line are imported and appended to the timeline. You can also start without arguments and drop files onto the window, or press Ctrl+I.

Options: `--fps N` sets the timeline frame rate (default 60). `--sw` forces software decoding. `--proxy-res 540p|720p|1080p` overrides the proxy setting for one run.

## Usage

- **Tool bar (under the timeline):** split and delete; transitions, zoom and blur; text, text to speech, captions, remove silence and bleep (hover a button for its shortcut); transport; snapping, smart guides, proxies and scrub audio.
- **Media list (left):** imported files. Drag one onto the timeline, or double-click it to append.
- **Timeline (bottom):**
  - Drag on the ruler or empty space to scrub. Drag clips to move them, and drag clip edges to trim. Hold Ctrl while trimming for a ripple trim; hold Alt to move a clip without its linked audio.
  - **Zoom and blur lanes:** Shift-click blocks, or drag a box from empty lane space, to select several (for example a blur in each sub-lane). Dragging one moves them all; dragging an edge resizes them all by the same amount, stopping where the first would hit a neighbour.
  - Wheel pans, Ctrl+wheel zooms, Shift+wheel scrolls tracks.
- **Properties (right):** details of the selected clip.

Common shortcuts. **Press F1 (or `?`) in the app for the full list**, searchable by action or key. To rebind, open **Preferences → Keyboard** (Ctrl+, or **Change shortcuts…** in the F1 window): click a key cap and press a new combination (Esc cancels, Backspace clears; a key already in use offers Swap / Replace / Cancel; Reset per action or Reset all). Changes are saved to `keymap.toml` at once.

| Key | Action |
|---|---|
| Space | Play / pause |
| ← / → | Previous / next frame (Shift: 1 second) |
| ↑ / ↓ | Previous / next edit point |
| S | Split at playhead |
| Q / W | Ripple-trim clip start / end to playhead |
| Delete / Shift+Delete | Delete (leave gap) / ripple delete |
| Ctrl+Z / Ctrl+Shift+Z | Undo / redo |
| Ctrl+H | Undo history window |
| M / Ctrl+Left / Ctrl+Right | Add marker at the playhead / previous / next marker |
| Shift+F | Freeze frame (hold the frame under the playhead) |
| Ctrl+Shift+P | Save the frame under the playhead as a PNG |
| Ctrl+] / Ctrl+[ | Clip speed faster / slower |
| Ctrl+Alt+C / Ctrl+Alt+V | Copy / paste the color correction of a clip |
| Shift+G | Color before / after (preview only) |
| Shift+R | Speed ramp dialog (slow-mo dip, speed-up, ease in / out, hit-slow) |
| Ctrl+R / Ctrl+Alt+R | Reverse the clip on / off, with its linked audio / that clip only |
| Shift+T | Text to speech (espeak-ng) at the playhead |
| Ctrl+Shift+B | Bleep dialog: a generated tone at the playhead |
| Ctrl+Shift+C | Generate captions from an audio track (whisper, offline) |
| Ctrl+Shift+X | Remove silence: analyse audio and cut the quiet parts |
| Shift+B | Bleep selection: mute the in/out range (or the selected audio) and put a bleep over it |
| Ctrl+D | Add a transition (cuts between the selected clips, else the cut nearest the playhead); with no cut, a fade from or to black at a free clip edge |
| Z / Shift+Z | Add zoom block / edit its focus on the unzoomed frame or review the zoom |
| R | Record camera: the selected zoom block's focus follows the mouse while it plays (hold and release, or press again, to stop) |
| Ctrl+Shift+R | Record camera with a countdown first (Esc cancels) |
| B / Shift+K | Add blur block / chroma key on or off for the selected clips |
| J | Add a shake block at the playhead |
| N | Toggle snapping |
| Shift+S | Audio while scrubbing on/off |
| = / - / \ | Zoom in / out / fit timeline |
| Ctrl+S / Ctrl+Shift+S | Save / save as |
| Ctrl+O / Ctrl+N | Open / new project |
| Ctrl+I | Import |
| I / O / Alt+X | Mark in / mark out / clear marks |
| Ctrl+M | Export |
| Ctrl+, | Preferences |
| F3 | Performance overlay |

## Configuration

| File | Purpose |
|---|---|
| `~/.config/void-editor/theme.toml` | Colours. The built-in default is [`crates/app/assets/theme.toml`](crates/app/assets/theme.toml); copy it and change any palette entry or role. Missing keys fall back to the default. |
| `~/.config/void-editor/settings.toml` | Everything in **Preferences** (Ctrl+,), plus the dialogs' last choices: `proxy_resolution = "720p"`, `image_seconds`, `transition_seconds`, `fade_seconds`, `project_width` / `project_height` / `project_fps` (new projects), `autosave_seconds`, `recent_projects`, `decoder` (`auto` / `software`), `audio_device`, `audio_scrub`, `use_proxies`, `snapping`, `smart_guides`, `delete_ripples`, `export_encoder` (`auto` / `vaapi` / `software`), `queue_restore` (`ask` / `resume` / `discard`), `caption_models_folder`, `accent`, `ui_scale`, `font_scale`, `compact`, `update_check` (daily update check, default on), `crash_ask`, `onboarding_done`, and an `[export]` table with the export dialog's folder, file name and options. Every key is optional; keys the program doesn't know are kept when it saves. Changing the proxy resolution deletes proxies at other resolutions and regenerates them. |
| `~/.local/share/void-editor/autosave/` | Autosaves of open projects (one per window). Deleted after a save or a clean exit; whatever is left after a crash is offered for restore at the next start. |
| `~/.local/share/void-editor/recent.txt` | The recent projects list. |
| `~/.local/share/void-editor/crashes/` | Crash reports written by the panic hook (newest five kept). Never sent; see [Privacy](#privacy). |
| `~/.cache/void-editor/queue/` | Render queue: `index.ron` and one project snapshot per unfinished job. A job's snapshot goes when it finishes or is removed. |
| `~/.cache/void-editor/peaks/` | Waveform peak files (~0.7 MB per audio stream per hour). Safe to delete. |
| `~/.cache/void-editor/proxies/` | Proxy cache. Per hour of 1080p120 footage it takes about 8–13 GB at 540p, **11–17 GB at 720p** and 19–37 GB at 1080p, depending on content. Safe to delete. Right-click a media item to rebuild or delete its proxy. |
| `~/.config/void-editor/keymap.toml` | Shortcuts, as `[bindings]` entries such as `split = ["S", "Ctrl+K"]` (written for you by the F1 window, which keeps your comments; only actions that differ from the defaults are listed). Action ids are listed in [`crates/app/src/keymap.rs`](crates/app/src/keymap.rs). |

Press **F5** to reload both without restarting.

## Privacy

Void Editor collects nothing about you. There is no analytics, no telemetry, no account, and no embedded webhook, token or key. Your projects, footage, file names and settings are never uploaded.

**The one automatic network request** is the update check, on by default:

- At most once a day, in the background, it makes **one HTTPS GET** to `https://api.github.com/repos/NothingGaming12/Void-Editor/releases/latest` (done with the system `curl`) and compares the release tag with the running version.
- It sends **no id and no system information**. The `User-Agent` is `void-editor/<version>`, which GitHub requires. Like any web request, it shows your **IP address to GitHub**.
- It **never downloads or installs anything**. If a newer release exists, the status bar shows a small notice with the version; clicking it opens the release page in your browser.
- Being offline, a repository with no releases (404), rate limits and timeouts are ignored silently.
- **Turn it off** in Preferences > Privacy ("Check for updates"), on the last screen of the welcome tour, or with `update_check = false` in `settings.toml`. Preferences > Privacy also has **Check now** and shows when it last ran.

**Bug reports are built locally and never sent by the program.** Help > Report a bug shows the exact text (version, commit, OS and kernel, GPU and driver, detected hardware backends, the last log lines, and your own words) in an editable box. Edit or delete anything, then choose **Open GitHub issue** (a prefilled new-issue page in your browser; you submit it there; a long log is shortened to fit the link and the note says so) or **Copy report**. Your home folder and user name are replaced by `~` and `<user>` by default.

**Crash reports stay on your computer.** On a crash, a report file (backtrace, version, OS, GPU, recent log lines, redacted the same way) is written to `~/.local/share/void-editor/crashes/` (the newest five are kept). The next start offers it in the same preview with the same two buttons, plus Dismiss and Don't ask again.

The only other network use is downloading a Whisper caption model, when you click Download.

## Hardware notes

Developed and benchmarked on an AMD Ryzen 7 5800X with a Radeon RX 9070 XT (Mesa radeonsi/RADV, VAAPI H.264/HEVC/AV1) under Hyprland/Wayland, with 1080p60 and 1080p120 OBS recordings.

- **Decoding.** Hardware decoders have a fixed bitstream throughput, about 170–210 Mbit/s for H.264 on this GPU. Above that, Void Editor falls back to software decoding.
- **High-bitrate HEVC.** At 1080p120 above ~150 Mbit/s it can't be decoded in real time by either decoder. Such sources are flagged "heavy" in the media list, get their proxy first, and play from it (720p by default) with 0 late frames.
- **OBS CBR 80 Mbit/s** (H.264, 1080p120, 1 s keyframes, no B-frames) plays from the original on the hardware decoder with about 2× headroom (232 fps decode against 120 needed).
- **Export speed.** 2.2–2.6× realtime at 1080p60 with VAAPI (H.264 or HEVC), 1.5–1.9× at 1080p120; decoding high-bitrate originals is the limit. Overlay tracks decode in parallel: about 1.7× with two 1080p layers and 1.25× with three.
- **Default export bitrates.** *Balanced* (and Advanced's default) is 24 Mbit/s H.264 / 16 Mbit/s HEVC at 1080p60, scaled by pixel count and frame rate (40 / 28 Mbit/s at 1080p120). *Small file* is half of that and *High quality* double. That's about 2× YouTube's upload recommendation, because YouTube re-encodes everything and fast game footage needs the headroom.
- **Recording settings.** For editing originals directly, record at 50–100 Mbit/s (H.264) or 40–80 Mbit/s (HEVC).

Other GPUs should work through wgpu (Vulkan) and VAAPI, but haven't been tested. Windows support is planned.

## Experimental NVIDIA support

**Experimental, untested, please report bugs** ([open an issue](https://github.com/NothingGaming12/Void-Editor/issues/new)).

Void Editor can decode with NVIDIA's NVDEC (through FFmpeg's CUDA hwaccel) and encode with NVENC (`h264_nvenc`, `hevc_nvenc`, and `av1_nvenc` on RTX 40 and newer). This code was written from FFmpeg's documentation and the VAAPI path, and **has never run on a real NVIDIA GPU**: the developer only has an AMD card.

- It needs the NVIDIA driver (`libcuda`, `libnvidia-encode`) and an FFmpeg built with `--enable-ffnvcodec` (`--enable-cuda`, `--enable-nvdec`, `--enable-nvenc`); Arch's `ffmpeg` package is. Nothing extra is needed to build Void Editor, and without the driver or those FFmpeg parts NVIDIA simply shows as unavailable.
- Frames go through system memory (downloaded after decoding, uploaded by NVENC), like VAAPI's: simple and robust rather than fastest.
- Preferences → **Hardware acceleration** chooses the backend for decoding and for encoding separately: **Auto** (default), VAAPI, NVIDIA (experimental), Software. Auto uses the first backend that works in the order VAAPI, NVIDIA, software, so it never picks NVIDIA over a working VAAPI; on an NVIDIA-only machine it uses NVIDIA. The section shows what was detected and has **Re-detect**.
- Detection really opens each backend (a tiny decode and encode, each with a timeout) once, and caches the answer per machine (`~/.cache/void-editor/hw-detect.ron`), so start-up isn't slowed down. A machine without an NVIDIA driver, without VAAPI, or without either starts normally.
- If the chosen backend doesn't work, the next one is used and the status bar says so. If a hardware decoder fails in the middle of a file, that file continues in software; if a hardware encoder fails during an export, the export restarts in software (when "Fall back to software" is on, the default).
- NVENC exports use preset p5 with high-quality tuning, two-pass (quarter resolution), spatial AQ, and VBR or CBR at the dialog's bitrate. H.264 on NVENC is limited to 4096 px per side; the export dialog says so instead of failing.

## Development

See [CONTRIBUTING.md](CONTRIBUTING.md) for building, tests, lints and the branch/PR workflow. [CLAUDE.md](CLAUDE.md) records architecture decisions and benchmark results.

## Credits

- Icons: [Phosphor Icons](https://phosphoricons.com) (regular weight, MIT), plus a few drawn in the same style (CC0). Sources, versions and hashes: [crates/app/assets/icons/README.md](crates/app/assets/icons/README.md).
- Icon rendering: [resvg / usvg](https://github.com/linebender/resvg) (Apache-2.0 or MIT) and [tiny-skia](https://github.com/linebender/tiny-skia) (BSD-3-Clause).
- Fonts: [Inter](https://github.com/rsms/inter) and [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) (SIL Open Font License 1.1, in `crates/app/assets/fonts/`).

## License

[GPL-3.0-or-later](LICENSE).
