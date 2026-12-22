# Installing on Windows

## System requirements

- 64-bit Windows 10 or 11. **Windows 10 has not been tested** on a real machine.
- A processor with AVX2 (2013 or newer).
- A current graphics driver from AMD, NVIDIA or Intel. NVIDIA hardware decoding and encoding (NVDEC/NVENC) is still marked experimental. It has been reported working by testers on Windows 11 with an RTX 2050 and an RTX 5060 Ti. Linux with NVIDIA and other cards are still untested; bug reports are welcome.

## Download

Get these from the [latest release](https://github.com/NothingGaming12/Void-Editor/releases/latest) (under **Assets**):

| File | What it is |
|---|---|
| `void-editor-1.0.0-windows-x64-setup.exe` | the installer (recommended): installs for you only, no administrator rights |
| `void-editor-1.0.0-windows-x64.zip` | the portable version |
| `SHA256SUMS` | checksums, to [check the download](#checking-the-download) |

The names here are those of 1.0.0; a later release has its own version number in them.

## Checking the download

Put `SHA256SUMS` in the same folder as the download, open PowerShell in that folder and run:

```powershell
$file = "void-editor-1.0.0-windows-x64-setup.exe"
(Get-FileHash $file).Hash -eq ((Select-String -Path SHA256SUMS -SimpleMatch $file).Line -split '\s+')[0]
```

`True` means the file is the one published. `False` means it is damaged or changed: delete it and download it again. For the portable version, put the zip's name in the first line.

## Installer or portable zip

Both hold the same files: the editor, FFmpeg, Rubber Band, the C++ runtime and the licences. Neither needs anything else installed.

| | Installer (`void-editor-<version>-windows-x64-setup.exe`) | Portable zip (`void-editor-<version>-windows-x64.zip`) |
|---|---|---|
| Administrator rights | not needed, installs for you only | not needed |
| Goes to | `%LOCALAPPDATA%\Programs\Void Editor` (you can change it) | wherever you unzip it |
| Start menu | yes, and a desktop shortcut (ticked by default) | no |
| Double-click a `.void` project | opens in Void Editor | no |
| Update | [Update now](updating.md) in the editor, or run the newer installer | replace the folder |
| Remove | Settings > Apps > Installed apps | delete the folder |

Settings, caches and caption models are in the same place for both ([below](#where-files-go)), so you can switch from one to the other.

## Using the installer

1. Run `void-editor-1.0.0-windows-x64-setup.exe`. Windows will probably [warn you about it](#windows-protected-your-pc).
2. Accept the licence (GPL-3.0), keep or change the folder, untick the desktop shortcut if you don't want one, and choose Install.

**Updating:** close the editor and run the newer installer; it replaces the old version in the same folder. An older installer refuses to run over a newer version: uninstall first if you really want to go back.

**Uninstalling** asks whether to also remove your settings, caches and downloaded caption models. The default is No. Your projects are never deleted, and neither are autosaves: any `.void` file in the data folder stays even if you choose Yes.

From a script: `/VERYSILENT` installs without questions (`/DIR="C:\path"` is optional; the desktop shortcut is made unless you add `/MERGETASKS="!desktopicon"`). `unins000.exe /VERYSILENT` in the install folder uninstalls and keeps your data; add `/REMOVEDATA=1` to remove it.

## Using the portable zip

1. Right-click `void-editor-1.0.0-windows-x64.zip`, choose **Extract All**, and pick a folder you can write to.
2. Open the extracted folder and run `void-editor.exe`. Windows may [warn you](#windows-protected-your-pc) the first time.

## "Windows protected your PC"

The installer and the editor are not code-signed, so Microsoft SmartScreen reports an "unknown publisher": there is no certificate that says who made them. If you got the file from the release page and its [checksum matches](#checking-the-download), choose **More info**, then **Run anyway**. A browser may also hold the download back; choose to keep the file. On PCs with Windows 11's Smart App Control turned on, unsigned programs are blocked with no such choice.

**Antivirus programs** sometimes flag new unsigned programs by mistake, especially ones that run other programs, as the editor does with FFmpeg. If yours does, [check the hash](#checking-the-download), then report the false positive to the antivirus maker and [open an issue](https://github.com/NothingGaming12/Void-Editor/issues). Don't turn the antivirus off.

## Graphics drivers and Vulkan

- The editor draws through your graphics driver (Vulkan or DirectX 12; current AMD, NVIDIA and Intel drivers have both).
- **Vulkan is optional.** It only makes auto captions faster (whisper on the GPU). `vulkan-1.dll` comes with the graphics driver and is loaded the first time captions start, not when the editor starts, so the editor runs on a PC without it. There, Preferences > Captions and the Generate captions dialog show "Use the GPU" greyed out, and captions run on the processor (slower, same result).
- If captions should run on the GPU but the option is greyed out, update the graphics driver from AMD, NVIDIA or Intel (Windows Update's generic drivers sometimes lack Vulkan).
- A `vulkan-1.dll` placed next to `void-editor.exe` is loaded first. Don't copy one there: a wrong or broken copy makes Vulkan unavailable (the editor still runs, on the processor).

## Building them

On a Windows machine set up as in [the port plan's checklist](../windows-port.md#22-windows-setup-checklist-fresh-windows-11), in PowerShell:

```powershell
.\scripts\package-windows.ps1 -Installer -Verify
```

This writes the zip, the installer and a `.sha256` file for each into `dist\`. Without `-Installer` it builds only the zip. The first run downloads Inno Setup 6.7.3, checks its hash and unpacks it into the build folder; nothing is installed on your system.

## Where files go

| What | Folder |
|---|---|
| Settings, keymap, theme, recent projects | `%APPDATA%\void-editor` |
| Caption models, autosaves, crash files, speech files | `%LOCALAPPDATA%\void-editor` |
| Caches (proxies, waveforms, reversed clips, render queue) | `%LOCALAPPDATA%\void-editor` |

Earlier preview builds kept models, autosaves and crash files in `%APPDATA%`; the first start of a newer build moves them (no model is downloaded again). Preferences > About lists the folders with buttons to open them.
