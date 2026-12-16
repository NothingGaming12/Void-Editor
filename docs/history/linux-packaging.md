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

- An AppImage built with `scripts/build-appimage.sh` alone needs the build machine's glibc or newer (2.44 when built on Artix, December 2026). The released one is built differently: see below.
- A published AppImage carries GPL binaries, so the release must offer their corresponding source; license files and a version list are in `usr/share/licenses/` inside the image.

## The release AppImage (`scripts/build-appimage-portable.sh`)

Built by [release.yml](../../.github/workflows/release.yml) in the `manylinux_2_28` container: **AlmaLinux 8, glibc 2.28, gcc 14**. How to release: [RELEASING.md](../RELEASING.md).

**Why this base.**

| Base | glibc | Verdict |
|---|---|---|
| Arch, as in CI | 2.44 | runs on rolling distributions only |
| ubuntu-22.04 runner | 2.35 | leaves out Debian 11 and RHEL 9; its SVT-AV1 and Vulkan headers are too old and it has no FFmpeg 9.1 or `glslc`, so nearly everything has to be built from source anyway |
| Debian 11, Ubuntu 20.04 | 2.31 | no longer supported, gcc 10 or older |
| **AlmaLinux 8** | **2.28** | supported until 2029, a current gcc that links what its old libstdc++ lacks statically, and the lowest glibc that GitHub's Node 24 actions run on in a container |
| CentOS 7 | 2.17 | end of life, and the actions do not start in it |

**What is built from source** is in [packaging/appimage/sources.txt](../../packaging/appimage/sources.txt), each with its SHA-256: FFmpeg 9.1 with x264, x265, SVT-AV1, dav1d, Opus and LAME; Rubber Band with FFTW and libsamplerate (the same FFT and resampler as Arch's package); espeak-ng with pcaudiolib. The build fails if any other library of the build system ends up in the AppImage, or if anything asks for a glibc above 2.28.

**Differences from the Arch-built AppImage.** Its FFmpeg has the codecs the editor uses, not everything Arch enables: no JPEG XL, no `https` input, no 10-bit x265. Text-to-speech previews play through ALSA, like the editor's own sound, not directly through PulseAudio. libva is compiled against 2.14, because FFmpeg built against 2.21 or newer needs a function (`vaMapBuffer2`) older hosts lack.

## Test results (2026-12-11, 5800X, RX 9070 XT, `env -i`)

- Bundled `ffmpeg`: VAAPI encode and decode of H.264, HEVC and AV1.
- App: VAAPI decode selected; proxy made by the bundled `ffmpeg` with `h264_vaapi`; export of an 8 s clip complete (480 frames, VAAPI H.264).
- `--bench-play 20` on the CBR 80 clip: LATE 0, underruns 0, 0 UI frames over 20 ms.
- The portal's file chooser opens; the captions window finds an installed model and offers the download without one.

## Release builds in Actions

Dry runs of `release.yml` on 2026-12-14, private repository, standard runners:

| Job | Time | Notes |
|---|---|---|
| Version and notes | 6 s | |
| AppImage, no caches | 64 min to the link step | 45 min of it are the libraries: FFmpeg 12, FFTW 11, shaderc 10, SVT-AV1 5, x265 3 |
| AppImage, libraries cached | 22 min | |
| AppImage, everything cached | 4-5 min | |
| Test the AppImage | 1 min | |
| Windows zip and installer, no Cargo cache | 20 min | FFmpeg, Rubber Band and the Vulkan SDK came from CI's caches |
| Draft release (gathering only) | 12 s | |

| File | Size |
|---|---|
| AppImage | 55.0 MB (needs glibc 2.28, GLIBCXX_3.4.22) |
| Windows installer | 80.5 MiB |
| Windows zip | 125.3 MiB |
| AppImage sources | 61.8 MB |
| FFmpeg source | 12.6 MB |
| Licence texts | 1 MB or less |

A run with warm caches on the Linux side costs about 50 billed minutes while the repository is private (Windows counts double).

`scripts/test-appimage.sh` passed on Ubuntu 26.04 (glibc 2.43) with software Vulkan: all software encoders, speech, and the editor opening H.264 and AV1 clips. Hardware video and real sound output are not covered by it.

**whisper.cpp and new shader compilers.** With shaderc 2026.5 the editor does not link: `undefined symbol: set_rows_f32_i32_rte_data` and 15 more of that family. SPIRV-Tools 2026.5 refuses those shaders because they set `RoundingModeRTE` twice; whisper.cpp's shader generator prints that, leaves the shader out and carries on, and Cargo hides the message. The release build pins shaderc 2026.4.

**Fixed for every build (polish-1).** The cause is a missing include guard: `copy_to_quant.comp` includes `rte.glsl` and then `generic_binary_head.glsl`, which includes it again (the rope shaders do the same through `rope_params.glsl`), so 26 shaders declare `spirv_execution_mode(... RoundingModeRTE ...)` twice. Older glslang merged the two; SPIRV-Tools 2026.5 refuses the 16 that run through the optimizer (`-O`, which validates), exactly the 16 missing `set_rows_*_rte` symbols. `packaging/whisper/ggml-vulkan-shaders.cmake` adds the guard: `.cargo/config.toml` sets `CMAKE_PROJECT_ggml_INCLUDE` to it, whisper-rs-sys passes every `CMAKE_*` environment variable to CMake as `-D`, and CMake includes the file right after `project("ggml")`. It edits only whisper-rs-sys's private copy of the sources (`OUT_DIR/whisper.cpp`, refused anywhere else), is idempotent and is plain CMake, so Windows runs it too. The AUR PKGBUILDs export the same variable explicitly. Nothing to download, nothing to downgrade, no vendored crate.

Alternatives rejected: a `[patch.crates-io]` copy of whisper-rs-sys (14 MB of vendored C++ to change three lines), a `glslc` wrapper found through `CMAKE_PROGRAM_PATH` (a shell script is also found on Windows, where it cannot run, and Cargo's `[env]` cannot be per platform), a pinned or vendored glslc (a download, and the AUR would need its own), skipping validation (the duplicate execution mode is invalid SPIR-V; the driver could reject it later).

Proof without SPIRV-Tools 2026.5 on the machine (this machine has shaderc 2026.4, spirv-tools 1.4.363): ggml's own `vulkan-shaders-gen` run over every `.comp` with a strict `glslc` wrapper that refuses a preprocessed shader with two `spirv_execution_mode` lines: unpatched sources 26 rejected (18 `set_rows_*_rte`, 8 rope `_rte`), patched 0 rejected, all 2179 shaders compiled. A clean `cargo build --release` links all 18 `set_rows_*_rte_data` symbols.

**When to remove it.** When a whisper-rs-sys update brings a whisper.cpp whose `rte.glsl` has its own guard (llama.cpp upstream), the CMake file stops patching and prints `rte.glsl has its own include guard now` (visible with `cargo build -vv`). Then delete `packaging/whisper/ggml-vulkan-shaders.cmake`, the `[env]` entry in `.cargo/config.toml` (and the file if it is empty), and the `CMAKE_PROJECT_ggml_INCLUDE` export in both PKGBUILDs. The shaderc pin in `packaging/appimage/sources.txt` can go independently.

## Source of the bundled libraries (2026-12-16)

The AppImage already published the source of everything it builds. The Windows packages published only FFmpeg's own source, although the Gyan "full" build compiles about 90 libraries into it. Each release now carries one `src-*` archive per library (`packaging/third-party-sources.json`, `release.py sources`) and a `SOURCE-MANIFEST.txt`.

- Commits are fetched with a depth-1 `git fetch` and `git archive`, with the machine's git settings ignored, so the tar is the same on Windows and Linux. Its uncompressed SHA-256 is pinned; gzip bytes depend on the zlib.
- Libraries the Gyan README gives no version for were identified from strings in the DLLs (gnutls 3.8.13, nettle 4.0, glib 2.90.1, openssl 3.6.5, ...) and taken from the MSYS2 source packages of the build's date; those not provable are marked `best`.
- 139 archives, about 900 MB: fetched and verified in about 30 s on the 5800X. No cache.
- Left out: GCC and MinGW-w64 runtime libraries (runtime exceptions), the MSVC runtime, Rust crates, and gyan.dev's unpublished patches and build scripts.

## One sources bundle, winget and Scoop (1.0.0 preparation, 2026-12-16)

The rc.1 release page had 152 files: 139 of them were the `src-*` archives, which buried the three downloads. The licences require the sources to be available from the same place as the binaries, not one file each, so `release.py sources` now packs them into **one** `void-editor-<version>-third-party-sources.tar`:

- Each archive is still fetched and checked against its pin first; a mismatch fails the job as before.
- A plain tar, no recompression (the archives are compressed already): names sorted under one top folder, owner 0/0 with no names, modes 0644/0755, every time set to `SOURCE_DATE_EPOCH` (the commit's time, set by `gather-release.sh`). Two fetches on Linux gave the same SHA-256. 899 MB, about 30 s with the downloads.
- `SOURCE-MANIFEST.txt` stays a release file of its own and a copy goes inside the bundle; it names the bundle and lists each file with version, licence, upstream URL and SHA-256 (of the file itself, after unpacking). `release.py check-sources DIR` reads the bundle back against the manifest; `gather-release.sh` runs it and expects exactly 11 files plus `SHA256SUMS`, and the draft job compares the uploaded count with that.
- The Windows `FFmpeg-SOURCE-OFFER.txt` and the release notes name the bundle.

Release page: 12 files (was 152). The winget and Scoop manifests are templates in `packaging/winget` and `packaging/scoop`; `scripts/make-package-manifests.py <tag>` fills them in from a published release's `SHA256SUMS`. Submission steps are in [RELEASING.md](../RELEASING.md).
