# Installing on Linux

Two packages, or build it yourself. Void Editor needs a 64-bit x86 processor, a Vulkan or OpenGL driver, and for hardware video a VAAPI driver (Mesa on AMD and Intel; see [hardware](hardware.md)). The packaged builds expect a processor with AVX2 (2013 or newer).

## AppImage

One file, nothing to install. Download `void-editor-<version>-x86_64.AppImage` from the releases page, then:

```sh
chmod +x void-editor-*-x86_64.AppImage
./void-editor-*-x86_64.AppImage
```

- It carries its own FFmpeg (libraries, `ffmpeg`, `ffprobe`), Rubber Band and espeak-ng.
- Graphics and video drivers come from your system: Vulkan or OpenGL, and `libva` with your VAAPI driver.
- `curl` (update check, caption models) and, for file dialogs, an XDG desktop portal, `zenity` or `kdialog` also come from your system.
- The released AppImage needs glibc 2.28 or newer: Debian 10, Ubuntu 20.04, Fedora 29, RHEL 8 and everything later. One you build yourself needs a glibc at least as new as the machine that built it.
- Running an AppImage needs FUSE (`fuse3`). Without it, add `--appimage-extract-and-run` to the command.

Build it yourself with `scripts/build-appimage.sh` (needs the [build dependencies](building.md) and `espeak-ng`), or the portable one with `scripts/build-appimage-portable.sh` in a container (the command is at the top of the script). The result is in `dist/`.

## AUR (Arch, Artix and derivatives)

| Package | What it builds |
|---|---|
| `void-editor` | the latest release |
| `void-editor-git` | the latest `main` |

The packages are not on the AUR yet. Until they are, build from a checkout:

```sh
cd packaging/aur-git
makepkg -si
```

`packaging/aur` (the release package) works once a release is tagged. Both use the system FFmpeg and Rubber Band. Optional: `espeak-ng` (text to speech), `zenity` or `kdialog` (file dialogs without a portal). Compiling takes several minutes.

When Arch moves to a new FFmpeg version, rebuild the package.

## From source

See [building](building.md): install the packages listed there, then `cargo build --release`.

## Where your files are

Both packages use the same places: settings in `~/.config/void-editor/`, caption models and autosaves in `~/.local/share/void-editor/`, caches in `~/.cache/void-editor/`. Removing the package or the AppImage leaves them.
