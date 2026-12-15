# Building (Arch / Artix)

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
  Any shaderc works, including 2026.5 and newer: whisper.cpp's shaders include one file twice, which newer SPIRV-Tools refuse, so the build adds the missing include guard itself (`packaging/whisper/ggml-vulkan-shaders.cmake`, switched on by the repository's `.cargo/config.toml`). Run Cargo from inside the checkout so that file is picked up.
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
