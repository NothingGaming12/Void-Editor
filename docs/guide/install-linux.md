# Installing on Linux

Download the AppImage, or build it yourself.

## System requirements

- A 64-bit x86 processor with AVX2 (2013 or newer).
- glibc 2.28 or newer for the released AppImage: Debian 10, Ubuntu 20.04, Fedora 29, RHEL 8 and everything later.
- A Vulkan or OpenGL driver. Vulkan is recommended (it also runs auto captions on the GPU).
- Recommended: a VAAPI driver for hardware video (Mesa on AMD and Intel; see [hardware](hardware.md)).

## AppImage

One file, nothing to install. From the [latest release](https://github.com/NothingGaming12/Void-Editor/releases/latest) (under **Assets**), download `void-editor-1.0.0-x86_64.AppImage` and `SHA256SUMS` into the same folder. The name is that of 1.0.0; a later release has its own version number in it.

Check the download, then make it executable and run it:

```sh
sha256sum -c --ignore-missing SHA256SUMS
chmod +x void-editor-1.0.0-x86_64.AppImage
./void-editor-1.0.0-x86_64.AppImage
```

The first command must print `void-editor-1.0.0-x86_64.AppImage: OK`. If it says `FAILED`, delete the file and download it again. The files are not code-signed; some antivirus programs may flag them by mistake.

- It carries its own FFmpeg (libraries, `ffmpeg`, `ffprobe`), Rubber Band and espeak-ng.
- Graphics and video drivers come from your system: Vulkan or OpenGL, and `libva` with your VAAPI driver.
- `curl` (update check, caption models) and, for file dialogs, an XDG desktop portal, `zenity` or `kdialog` also come from your system.
- An AppImage you build yourself needs a glibc at least as new as the machine that built it.
- Running an AppImage needs FUSE (`fuse3`). Without it, add `--appimage-extract-and-run` to the command.

### Application menu entry (optional)

The AppImage does not add itself to your application menu. To add it, run this in the folder with the download:

```sh
mkdir -p ~/Applications ~/.local/share/applications ~/.local/share/icons/hicolor/256x256/apps
mv void-editor-1.0.0-x86_64.AppImage ~/Applications/void-editor.AppImage
(cd "$(mktemp -d)" && ~/Applications/void-editor.AppImage --appimage-extract usr/share/icons/hicolor/256x256/apps/void-editor.png >/dev/null && cp squashfs-root/usr/share/icons/hicolor/256x256/apps/void-editor.png ~/.local/share/icons/hicolor/256x256/apps/)
cat > ~/.local/share/applications/void-editor.desktop <<EOF
[Desktop Entry]
Type=Application
Name=Void Editor
Exec="$HOME/Applications/void-editor.AppImage" %F
Icon=void-editor
Categories=AudioVideo;Video;AudioVideoEditing;
StartupWMClass=void-editor
EOF
```

To update, click **Update now** in the editor ([Updating](updating.md)): the file keeps its name, so the menu entry keeps working. Or replace `~/Applications/void-editor.AppImage` with the newer file yourself. To remove it, delete that file, the `.desktop` file and the icon.

### Building the AppImage

Build it yourself with `scripts/build-appimage.sh` (needs the [build dependencies](building.md) and `espeak-ng`), or the portable one with `scripts/build-appimage-portable.sh` in a container (the command is at the top of the script). The result is in `dist/`.

## AUR packages (Arch, Artix and derivatives)

| Package | What it builds |
|---|---|
| `void-editor` | the latest release |
| `void-editor-git` | the latest `main` |

The packages are in the repository and will be published to the AUR when possible; AUR registration is currently closed. Until then, build from a checkout:

```sh
cd packaging/aur-git
makepkg -si
```

The same commands in `packaging/aur` build the latest release instead of `main`. Both use the system FFmpeg and Rubber Band. Optional: `espeak-ng` (text to speech), `zenity` or `kdialog` (file dialogs without a portal). Compiling takes several minutes.

When Arch moves to a new FFmpeg version, rebuild the package.

## From source

See [building](building.md): install the packages listed there, then `cargo build --release`.

## Where your files are

The AppImage, the packages and a build from source use the same places: settings in `~/.config/void-editor/`, caption models and autosaves in `~/.local/share/void-editor/`, caches in `~/.cache/void-editor/`. Removing the package or the AppImage leaves them.
