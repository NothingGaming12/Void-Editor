# Void Editor

<img src="assets/logo/png/void-editor-128.png" width="128" height="128" alt="Void Editor logo (pixel art)" style="image-rendering: pixelated">

A fast, native video editor written in Rust, built for smooth scrubbing and playback. Made for editing long recordings with overlays and sound effects, and vertical shorts. No Electron, no web view.

![Void Editor](docs/screenshot.png)

## Features

- GPU decoding and rendering, with automatic background proxies; export always uses the originals
- Multi-track timeline with ripple editing, adjustable track height, undo history and fully remappable shortcuts (presets for other editors)
- Overlays, animated text, shapes, colour correction and LUTs
- Clip effects (blur, sharpen, film grain, chromatic aberration, vignette, glow) and a set of transitions from dissolves to glitch
- Built-in and custom themes, with any accent colour, and three experimental looks: Liquid Glass, Frutiger Aero and Cozy Pixel ([themes and looks](docs/guide/themes.md)). Liquid Glass: Not affiliated with or endorsed by Apple.
- Zoom, camera follow, blur, shake and speed ramps, all without keyframes
- Offline auto captions (whisper.cpp), silence removal, sound-effects browser for your own sounds, music ducking and text to speech
- Background export queue, 16:9 and 9:16 in one click, and fit-under-a-size-limit export
- Autosave, crash recovery, version history, project templates and relinking of moved media
- One-click updates for the AppImage and the Windows installer
- No telemetry and no account: the daily update check is the only automatic network request; Discord presence and statistics stay local and can be turned off ([privacy](docs/guide/privacy.md))

## Install

New to it? [Getting started](docs/guide/getting-started.md) walks through installing, cutting, captions and export.

Download from the [latest release](https://github.com/NothingGaming12/Void-Editor/releases/latest):

- **Windows:** `void-editor-<version>-windows-x64-setup.exe`, the installer (recommended; installs for you only, no administrator rights), or `void-editor-<version>-windows-x64.zip`, the portable version. [How to install](docs/guide/install-windows.md).
- **Linux:** `void-editor-<version>-x86_64.AppImage`. [How to install](docs/guide/install-linux.md).

## Build from source (Arch / Artix)

```sh
sudo pacman -S --needed rust clang pkgconf ffmpeg rubberband libva mesa vulkan-radeon alsa-lib cmake vulkan-headers shaderc spirv-headers glslang
git clone https://github.com/NothingGaming12/Void-Editor && cd Void-Editor
cargo build --release
cargo run --release -- path/to/video.mp4
```

More detail, and other GPUs: [building](docs/guide/building.md).

## Links

- Website and downloads: <https://void.nothing-gaming.site>
- Documentation: <https://void-docs.nothing-gaming.site> (the same pages are in [docs/guide/](docs/guide/README.md))
- [Changelog](CHANGELOG.md), [contributing](CONTRIBUTING.md), [security](SECURITY.md)

## How it's made

I design Void Editor and test and review all of it myself, and every release is hand-tested on real Linux and Windows hardware before it goes out. I use Claude Code as a coding assistant to help write much of the code, which is why Claude shows up in the contributors list. It's free and open source under GPL-3.0-or-later, and [issues and feedback](https://github.com/NothingGaming12/Void-Editor/issues) are welcome on GitHub.

## License

[GPL-3.0-or-later](LICENSE). Components from others are listed in [THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md).
