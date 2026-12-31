# Projects and media

- **Projects.**
  - **New project** (Ctrl+N, or the start screen): name, folder, resolution (1080p, 1440p, 4K, 720p, vertical 1080×1920 / 1440×2560, or custom) and frame rate. Create saves `<folder>/<name>/<name>.void` and opens it. The resolution and frame rate drive the preview, the timeline and export ("Match project" is the default export size and rate); change them later with **Project settings…** in the properties panel.
  - **Older and newer Void Editors.** A newer Void Editor opens projects from older ones. The other way round does not always work: this version saves project format 22, which 1.1.0 and older refuse to open. Keep a copy of a project if you may need to go back.
  - Saved as human-readable `.void` files (RON) with Ctrl+S / Ctrl+Shift+S; Ctrl+O opens, File → Close project (or **Close project** in the properties panel with nothing selected) returns to the start screen (no default key, bind `close_project` in `keymap.toml` if you want one), and `void-editor project.void` opens one from the command line. Dropping a `.void` file on the window opens it.
  - Everything is restored: tracks, clips and links, in/out marks, track volume/mute/solo, clip volume, fades and speed, export settings, playhead, timeline zoom and scroll, and the proxy resolution.
  - Media is stored relative to the project file (and absolute as a fallback) and checked by a content fingerprint, so a project folder can be moved together with its footage. Missing or replaced files open a relink window: locate one file and the others from the same folder are offered too. Clips are never dropped; offline clips show on the timeline until relinked. Proxies and waveforms are found again without being rebuilt, even after media moves.
  - **Autosave** writes in the background 2 s after an edit (and at least every 30 s while editing) to `~/.local/share/void-editor/autosave/`, never over your project file. After a crash, the next start offers to restore it.
    If an autosave fails (a full disk, a folder that went away), the editor says so and tries again every 15 seconds.
  - **Version history** (File > **Version history…**; no default key, bind `version_history`) lists earlier states of the project: one is kept at each save and every 5 minutes while you edit, with its time, number of clips, length and last edit. **Restore** goes back to one; the project as it is now is kept as a version first, and your file only changes when you save. **Open as copy** opens one as a new, unsaved project. Media files are only referred to, never copied or changed. Versions are in `~/.local/share/void-editor/versions/` (Windows: `%LOCALAPPDATA%`): all of the last 3 hours, then one per hour for 2 days, then one per day, at most 100 versions or 100 MB per project and 500 MB for all projects. They belong to the project file's place, so a project you move or rename starts a new list. Turn them off in Preferences > General > **Version history**.
  - The window title shows the project name with `•` when there are unsaved changes; closing, New and Open ask to save first. The start screen lists the last 10 projects.
- **Media types.** Video (mp4, mkv, mov, avi, webm), audio (mp3, wav, opus, ogg, flac, m4a, aac; cover art is ignored) and images (png, jpg, jpeg, webp, gif, including animated GIFs).
  - Images keep their transparency and are letterboxed (never stretched) into the project frame, in the preview and in export; so is any source with a different aspect ratio.
  - Videos and photos stored lying down (from a turned phone) come in upright. Projects made before 1.3.0 show them upright too.
  - A still image is placed with the **Image length** from the properties panel (5 s by default) and can be dragged to any length.
  - Remove media with the trash icon on its row, right-click → **Remove from project**, or select it and press Delete. If clips use it you're asked first, and the clips are removed with it (undoable).
  - Each media row shows a thumbnail: a frame of the video, the image itself, or a speaker for audio files. Images show their resolution only ("1920×1080 · image").

## Templates

For videos that always start the same way, set a project up once and use **File > Save as template**. It keeps the frame size and rate, the tracks with their names and volumes, the caption style in use, and the look of your text (of the selected text clip, else of the first title): new text in projects made from it looks the same. To include an intro and an outro, select their clips on the timeline first; they are put one after the other, so you can insert your footage between them.

**File > New from template** lists your templates, with **New project**, **Rename** and **Delete**. The New project window also has a **Template** choice once you have one. You can still change the size and frame rate there.

Templates remember where the intro and outro files are; they don't copy them. If a file is gone, the project is still created, and the missing-media window asks where it went. Templates are kept in the data folder under `templates` (on Linux `~/.local/share/void-editor/templates`).
