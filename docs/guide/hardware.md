# Hardware notes

Developed and benchmarked on an AMD Ryzen 7 5800X with a Radeon RX 9070 XT (Mesa radeonsi/RADV, VAAPI H.264/HEVC/AV1) under Hyprland/Wayland, with 1080p60 and 1080p120 OBS recordings.

- **Decoding.** Hardware decoders have a fixed bitstream throughput, about 170–210 Mbit/s for H.264 on this GPU. Above that, Void Editor falls back to software decoding.
- **High-bitrate HEVC.** At 1080p120 above ~150 Mbit/s it can't be decoded in real time by either decoder. Such sources are flagged "heavy" in the media list, get their proxy first, and play from it (720p by default) with 0 late frames.
- **OBS CBR 80 Mbit/s** (H.264, 1080p120, 1 s keyframes, no B-frames) plays from the original on the hardware decoder with about 2× headroom (232 fps decode against 120 needed).
- **Export speed.** 2.2–2.6× realtime at 1080p60 with VAAPI (H.264 or HEVC), 1.5–1.9× at 1080p120; decoding high-bitrate originals is the limit. Overlay tracks decode in parallel: about 1.7× with two 1080p layers and 1.25× with three.
- **Default export bitrates.** *Balanced* (and Advanced's default) is 24 Mbit/s H.264 / 16 Mbit/s HEVC at 1080p60, scaled by pixel count and frame rate (40 / 28 Mbit/s at 1080p120). *Small file* is half of that and *High quality* double. That's about 2× YouTube's upload recommendation, because YouTube re-encodes everything and fast game footage needs the headroom.
- **Recording settings.** For editing originals directly, record at 50–100 Mbit/s (H.264) or 40–80 Mbit/s (HEVC).

Other GPUs should work through wgpu (Vulkan) and VAAPI, but haven't been tested. Windows support is planned.

## Experimental NVIDIA support

**Experimental, untested, please report bugs** ([open an issue](https://github.com/NothingGaming12/Void-Editor/issues/new)).

Void Editor can decode with NVIDIA's NVDEC (through FFmpeg's CUDA hwaccel) and encode with NVENC (`h264_nvenc`, `hevc_nvenc`, and `av1_nvenc` on RTX 40 and newer). This code was written from FFmpeg's documentation and the VAAPI path, and **has never run on a real NVIDIA GPU**: the developer only has an AMD card.

- It needs the NVIDIA driver (`libcuda`, `libnvidia-encode`) and an FFmpeg built with `--enable-ffnvcodec` (`--enable-cuda`, `--enable-nvdec`, `--enable-nvenc`); Arch's `ffmpeg` package is. Nothing extra is needed to build Void Editor, and without the driver or those FFmpeg parts NVIDIA simply shows as unavailable.
- Frames go through system memory (downloaded after decoding, uploaded by NVENC), like VAAPI's: simple and robust rather than fastest.
- Preferences → **Hardware acceleration** chooses the backend for decoding and for encoding separately: **Auto** (default), VAAPI, NVIDIA (experimental), Software. Auto uses the first backend that works in the order VAAPI, NVIDIA, software, so it never picks NVIDIA over a working VAAPI; on an NVIDIA-only machine it uses NVIDIA. The section shows what was detected and has **Re-detect**.
- Detection really opens each backend (a tiny decode and encode, each with a timeout) once, and caches the answer per machine (`~/.cache/void-editor/hw-detect.ron`), so start-up isn't slowed down. A machine without an NVIDIA driver, without VAAPI, or without either starts normally.
- If the chosen backend doesn't work, the next one is used and the status bar says so. If a hardware decoder fails in the middle of a file, that file continues in software; if a hardware encoder fails during an export, the export restarts in software (when "Fall back to software" is on, the default).
- NVENC exports use preset p5 with high-quality tuning, two-pass (quarter resolution), spatial AQ, and VBR or CBR at the dialog's bitrate. H.264 on NVENC is limited to 4096 px per side; the export dialog says so instead of failing.
