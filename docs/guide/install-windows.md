# Installing on Windows (preview)

The Windows port is [in progress](../windows-port.md): there is no installer or release download yet. Today you build the portable zip yourself. Void Editor needs 64-bit Windows 10 or 11 and a processor with AVX2 (2013 or newer).

## Portable zip

On a Windows machine set up as in [the port plan's checklist](../windows-port.md#22-windows-setup-checklist-fresh-windows-11), in PowerShell:

```powershell
. .\scripts\windows-env.ps1
.\scripts\package-windows.ps1 -Verify
```

Unzip the result anywhere and run `void-editor.exe`. The zip carries FFmpeg (libraries, `ffmpeg.exe`, `ffprobe.exe`), Rubber Band and the C++ runtime; nothing is installed or written outside the folders listed below.

## Graphics drivers and Vulkan

- The editor draws through your graphics driver (Vulkan or DirectX 12; current AMD, NVIDIA and Intel drivers have both).
- **Vulkan is optional.** It only makes auto captions faster (whisper on the GPU). `vulkan-1.dll` comes with the graphics driver and is loaded the first time captions start, not when the editor starts, so the editor runs on a PC without it. There, Preferences > Captions and the Generate captions dialog show "Use the GPU" greyed out, and captions run on the processor (slower, same result).
- If captions should run on the GPU but the option is greyed out, update the graphics driver from AMD, NVIDIA or Intel (Windows Update's generic drivers sometimes lack Vulkan).
- A `vulkan-1.dll` placed next to `void-editor.exe` is loaded first. Don't copy one there: a wrong or broken copy makes Vulkan unavailable (the editor still runs, on the processor).

## Where files go

| What | Folder |
|---|---|
| Settings, keymap, theme, recent projects | `%APPDATA%\void-editor` |
| Caption models, autosaves, crash files, speech files | `%LOCALAPPDATA%\void-editor` |
| Caches (proxies, waveforms, reversed clips, render queue) | `%LOCALAPPDATA%\void-editor` |

Earlier preview builds kept models, autosaves and crash files in `%APPDATA%`; the first start of a newer build moves them (no model is downloaded again). Preferences > About lists the folders with buttons to open them.
