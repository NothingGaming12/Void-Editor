# Linux packaging

AUR packages (`packaging/aur`, `packaging/aur-git`) and an AppImage (`scripts/build-appimage.sh`). No application code changed.

## Decisions

- **AppImage bundles** FFmpeg (libraries and the `ffmpeg` / `ffprobe` programs), Rubber Band, espeak-ng with `espeak-ng-data`, and their dependencies. The libraries and programs must come from one FFmpeg build (the app links one and runs the other for proxies and export), and distributions differ in FFmpeg major version, so the host's cannot be used. Rubber Band is linked directly. espeak-ng is small and otherwise text to speech would be missing on most systems.
- **AppImage does not bundle** `libva*`, `libdrm`, `libvdpau`, OpenCL, the Vulkan loader, libglvnd, Wayland, `libxkbcommon`, X11, ALSA, glibc or libstdc++: they load or must match the host's GPU drivers and session. `curl`, `zenity` / `kdialog` and `dbus-send` are host programs.
- **rpath, not `LD_LIBRARY_PATH`**: linuxdeploy sets `$ORIGIN` rpaths, so host programs the editor starts are unaffected. `AppRun` only prepends `usr/bin` to `PATH` and sets `ESPEAK_DATA_PATH`.
- **`libleancrypto` is shipped unpatched**: it segfaults at load after linuxdeploy's patchelf rewrites it. The script restores the original file and runs every bundled program as a smoke test.
- **whisper.cpp CPU flags are pinned** to x86-64-v3 in all packaged builds. Left alone, ggml uses `-march=native`, or no AVX at all when `SOURCE_DATE_EPOCH` is set (makepkg sets it).
- **`options=('!lto')`** in the PKGBUILDs: makepkg's LTO flags produce C objects Rust cannot link.
- **AppStream id** `io.github.nothinggaming12.voideditor`; the desktop file keeps the name `void-editor.desktop`, which Wayland matches against the app id.

## Limits

- The AppImage needs the build machine's glibc or newer (2.44 when built on Artix, December 2026). A portable build needs an older build system with FFmpeg 9.1 built for it.
- A published AppImage carries GPL binaries, so the release must offer their corresponding source; license files and a version list are in `usr/share/licenses/` inside the image.

## Test results (2026-12-11, 5800X, RX 9070 XT, `env -i`)

- Bundled `ffmpeg`: VAAPI encode and decode of H.264, HEVC and AV1.
- App: VAAPI decode selected; proxy made by the bundled `ffmpeg` with `h264_vaapi`; export of an 8 s clip complete (480 frames, VAAPI H.264).
- `--bench-play 20` on the CBR 80 clip: LATE 0, underruns 0, 0 UI frames over 20 ms.
- The portal's file chooser opens; the captions window finds an installed model and offers the download without one.
