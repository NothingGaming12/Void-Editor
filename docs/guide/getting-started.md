# Getting started

This page takes you from nothing to a finished video: install, bring in your footage, cut it, add captions and export. No technical knowledge needed. Each step links to a page with more detail.

![Void Editor with a short project: the preview at the top, the timeline below it, captions on the track above the video](../screenshot.png)

## 1. Install

**Windows 10 or 11**

1. Download `void-editor-<version>-windows-x64-setup.exe` from the [latest release](https://github.com/NothingGaming12/Void-Editor/releases/latest).
2. Double-click it. Windows may say "Windows protected your PC" because the program isn't signed: choose **More info**, then **Run anyway**.
3. Click through the installer. It needs no administrator rights. Void Editor is then in the Start menu, and double-clicking a `.void` project opens it.

Keep your graphics driver up to date (from AMD, NVIDIA or Intel). More in [Installing on Windows](install-windows.md).

**Linux**

- **Any distribution:** download the AppImage from the [latest release](https://github.com/NothingGaming12/Void-Editor/releases/latest), then in a terminal: `chmod +x void-editor-*-x86_64.AppImage` and `./void-editor-*-x86_64.AppImage`. Nothing else to install.
- **Arch, Artix and similar:** the AppImage, or build the package from the repository ([Installing on Linux](install-linux.md#aur-packages-arch-artix-and-derivatives)). It is not on the AUR yet.

For the smoothest playback you want your graphics card's video driver: on AMD and Intel that is Mesa with VAAPI, which most distributions install by default.

The first time it starts, Void Editor asks which keyboard shortcuts you want (its own, or ones that feel like Premiere, DaVinci Resolve, CapCut and others) and offers a short tour. You can change both later.

## 2. Start a project and import your footage

1. On the start screen choose **New project…**. Give it a name, pick a folder, a size (1080p for normal videos, **vertical 1080×1920** for Shorts) and a frame rate, then **Create**.
2. Bring in your files: drag them from your file manager onto the window, or press **Ctrl+I** (the **Import** button at the top of the Media list). Videos, audio and images all work.
3. Drag a file from the Media list onto the timeline at the bottom, or double-click it to add it at the end.

A recording from OBS with several audio tracks (game, microphone) gets one timeline track per audio track, so you can turn each up or down on its own.

Void Editor saves a backup copy of your project every few seconds while you work. Press **Ctrl+S** to save the project itself.

## 3. Watch and cut

- **Space** plays and pauses. Click or drag on the ruler above the tracks to jump around; the picture follows your mouse.
- **Left / Right arrow** steps one frame; hold **Shift** for one second.
- **S** splits the clip at the playhead (the purple line).
- Click a piece to select it, then **Delete** removes it and leaves a gap, or **Shift+Delete** removes it and closes the gap.
- Drag a clip's edge to shorten or lengthen it; drag the clip to move it.
- **Ctrl+Z** undoes, **Ctrl+Shift+Z** redoes. Nothing is ever lost from your original files: editing only changes the project.
- **=** and **-** zoom the timeline in and out; **\\** fits the whole video.

Press **F1** at any time for the list of every shortcut, with a search box. More in [Timeline and editing](editing.md).

## 4. Add captions

Void Editor writes captions from speech on your own computer. Nothing is uploaded.

1. Press **Ctrl+Shift+C**, or the captions button in the tool bar just above the timeline.
2. Pick the **audio track with your voice** (your microphone track), the language, and a model. **Small** is the default and a good choice.
3. The first time, the model has to be downloaded once (the dialog shows its size and asks first). This is the only download the program ever makes.
4. Click **Generate**. The dialog shows how far it has got and how many words it has found; **Cancel** stops it.

The captions appear as text clips on a track above your video. Click one to change its words, or pick a style (bold outline, boxed, Shorts pop, karaoke and more) for all of them at once. More in [Overlays, text, shapes and captions](overlays-and-text.md).

## 5. Export

1. Press **Ctrl+M** or the **Export** button at the top right.
2. Pick *Small file*, *Balanced* or *High quality*, a file name and a folder. Everything else is under **Advanced**.
3. Click **Export**. It runs in the background with a percentage and the time left, so you can keep working. The finished file is checked before it is kept; if anything goes wrong, no broken file is left behind.

For YouTube, *Balanced* or *High quality* at "Match project" size is right. For Discord, open **Advanced**, tick **Size limit** and pick *Discord 10 MB*. For a vertical Short from a normal video, tick (under **Advanced**) **Also export a vertical 9:16 version**. More in [Export](export.md).

## Where your files are

Your projects and exported videos are wherever you saved them. Void Editor's own files:

| What | Linux | Windows |
|---|---|---|
| Settings and shortcuts | `~/.config/void-editor/` | `%APPDATA%\void-editor` |
| Backup copies (autosave), crash reports, caption models | `~/.local/share/void-editor/` | `%LOCALAPPDATA%\void-editor` |
| Caches (proxies, waveforms, reversed clips) | `~/.cache/void-editor/` | `%LOCALAPPDATA%\void-editor` |

Caches are rebuilt by themselves when needed, so they are safe to delete; **Preferences > Storage** (Ctrl+,) shows how big each one is, with a **Clear** button. **Preferences > About** has buttons that open each folder.

## If something goes wrong

- **The program closed unexpectedly.** Start it again: it offers to restore the backup of your project, and it may offer a crash report (which stays on your computer unless you choose to share it).
- **A video plays badly, shows the wrong colours or won't play.** Start the editor with hardware decoding turned off: in **Preferences > Hardware acceleration** set Decoding to **Software** (then restart), or on Linux start it with `void-editor --sw`. If that helps, please report it.
- **Captions are slow.** They run on the graphics card when it supports Vulkan, otherwise on the processor, which is slower but gives the same result. On Windows, updating the graphics driver usually brings Vulkan back.
- **A file moved or was renamed.** When you open the project, a window asks you to find it; find one and the others from the same folder are found too.
- **Settings got into a strange state.** **Preferences > Reset all settings…** puts everything back to the defaults (your shortcuts and saved caption styles are kept).
- **Report a problem.** **Help > Report a bug** builds a report with the details that help (version, graphics card, recent log lines) and lets you read and edit all of it before you open the issue page yourself. Nothing is sent by the program.
