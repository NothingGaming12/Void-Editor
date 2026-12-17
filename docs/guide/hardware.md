# Hardware notes

Developed and benchmarked on an AMD Ryzen 7 5800X with a Radeon RX 9070 XT (Mesa radeonsi/RADV, VAAPI H.264/HEVC/AV1) under Hyprland/Wayland, with 1080p60 and 1080p120 OBS recordings.

- **AV1 on VAAPI.** AV1 decodes on the GPU through FFmpeg's own `av1` decoder (FFmpeg would otherwise pick libdav1d, which runs on the processor). Frames, timestamps and seeks are identical to libdav1d's (checked frame by frame with `void-bench decode-compare` on 8- and 10-bit VAAPI and SVT-AV1 files). Compared with before, decoding a 1080p60 AV1 file is about twice as fast and uses about a tenth of the CPU. A stream the GPU can't decode (AV1 4:4:4, the High profile) quietly opens in libdav1d with every thread. H.264 and HEVC decode exactly as before.
- **Decoding.** Hardware decoders have a fixed bitstream throughput, about 170–210 Mbit/s for H.264 on this GPU. Above that, Void Editor falls back to software decoding.
- **High-bitrate HEVC.** At 1080p120 above ~150 Mbit/s it can't be decoded in real time by either decoder. Such sources are flagged "heavy" in the media list, get their proxy first, and play from it (720p by default) with 0 late frames.
- **OBS CBR 80 Mbit/s** (H.264, 1080p120, 1 s keyframes, no B-frames) plays from the original on the hardware decoder with about 2× headroom (232 fps decode against 120 needed).
- **Export speed.** 2.2–2.6× realtime at 1080p60 with VAAPI (H.264 or HEVC), 1.5–1.9× at 1080p120; decoding high-bitrate originals is the limit. Overlay tracks decode in parallel: about 1.7× with two 1080p layers and 1.25× with three.
- **Default export bitrates.** *Balanced* (and Advanced's default) is 24 Mbit/s H.264 / 16 Mbit/s HEVC at 1080p60, scaled by pixel count and frame rate (40 / 28 Mbit/s at 1080p120). *Small file* is half of that and *High quality* double. That's about 2× YouTube's upload recommendation, because YouTube re-encodes everything and fast game footage needs the headroom.
- **Recording settings.** For editing originals directly, record at 50–100 Mbit/s (H.264) or 40–80 Mbit/s (HEVC).

Other GPUs should work through wgpu (Vulkan) and VAAPI, but haven't been tested.

## Windows: D3D11VA decoding

On Windows, videos decode on the GPU through **D3D11VA** (Direct3D 11 video acceleration), which works on AMD, NVIDIA and Intel GPUs alike. Tested on the RX 9070 XT (Adrenalin driver).

- **Codecs.** At start-up a tiny frame of each codec is decoded on the GPU (once; the answer is cached per driver and FFmpeg build): H.264, HEVC, AV1 and VP9 on the RX 9070 XT. The log line `hardware backends: D3D11VA decode yes (H.264 HEVC AV1 VP9)` and Preferences → Hardware acceleration → Detected hardware show the list. 10-bit HEVC decodes on the GPU too.
- **Fallback, per file.** A file in another codec (ProRes, images, ...), or one the GPU rejects (H.264 4:4:4, a profile or size it doesn't support), decodes in software with every CPU thread; that is expected and only logged. If the GPU decoder fails in the middle of a file, that file continues in software from the next frame and the status bar says so. Playback and export never stop because of it.
- **Same pictures as software.** GPU-decoded frames are copied to system memory and are bit-identical to software decoding (checked frame by frame, seeks included, on H.264, HEVC 8- and 10-bit, AV1, VP9, odd sizes and variable frame rate).
- **Less CPU.** Playing a 1080p120 H.264 original takes about 0.4 CPU cores instead of 2.6 with software decoding, and 4K60 about 0.6 instead of 2.5, with no late frames (measurements in `docs/windows-port.md`, W4 results).
- **Choosing.** Preferences → Hardware acceleration → Decoding: **Auto** (D3D11VA, then NVIDIA, then software), D3D11VA, NVIDIA (experimental), Software. `--sw` on the command line forces software decoding for one run. The playback source in the performance overlay (F3) names the decoder that runs, for example "original (hardware decode: D3D11VA h264)" or "(software decode: software hevc)", and Detected hardware shows "Decoding now".
- **Not yet on Windows:** proxies and reversed clips still decode and encode on the CPU (x264). Exports encode on the GPU, below.

## Windows: AMD AMF encoding

On Windows, exports encode on AMD GPUs through **AMF** (`h264_amf`, `hevc_amf`, `av1_amf`). Tested on the RX 9070 XT. Nothing to install: the AMF runtime comes with the Adrenalin driver.

- **Detection.** At start-up each codec is really encoded for a moment (once; cached until the driver, the GPU or FFmpeg changes). The log line says `AMD AMF encode H.264 HEVC AV1`, and Preferences → Hardware acceleration → Detected hardware shows the same. AV1 needs an RX 7000 or newer.
- **Choosing.** Preferences → Hardware acceleration → Encoding: **Auto** (AMF, else software), AMD AMF, NVIDIA (experimental), Software. The export dialog's Encoder row shows which one an export will use. On Windows, NVENC runs only if you pick it.
- **Same dialog.** Size, frame rate up to 120 fps, bitrate, VBR or CBR, size limit and the 2-second keyframe interval all apply as with the software encoders. Exports are 8-bit on every encoder; there is no 10-bit option.
- **Limits.** H.264 up to 4096×4096; HEVC and AV1 up to 8192×4352. AV1 needs a width that is a multiple of 8 (it would otherwise pad the picture). On the RX 9070 XT, HEVC needs at least 384×128 and AV1 at least 320×128. Anything outside these exports in software, and the status bar says why.
- **Fallback.** If AMF fails part way, the unfinished file is deleted and the export starts over in software, with a notice (when "Fall back to software" is on, the default).
- **Speed.** On the RX 9070 XT, 1.6 to 4.9 times as fast as software at the same settings, with roughly half the CPU left free: 1080p120 gameplay exports at 1.54× (H.264), 1.40× (HEVC) and 1.18× (AV1) realtime, against 0.60×, 0.32× and 0.53×.
- **Quality.** Close to software at the bitrates the presets use. AMF files can be up to 30% bigger, because x264 and x265 often stop below the bitrate you asked for. For the smallest file at low bitrates, pick Software. Full numbers: [windows-port.md](../windows-port.md#w5-results-branch-windows-w5-amf-encode-amd-amf-export-encoding).

## Experimental NVIDIA support

NVIDIA hardware decoding and encoding (NVDEC/NVENC) is still marked experimental. It has been reported working by testers on Windows 11 with an RTX 2050 and an RTX 5060 Ti. Linux with NVIDIA and other cards are still untested; bug reports are welcome ([open an issue](https://github.com/NothingGaming12/Void-Editor/issues/new)).

Void Editor can decode with NVIDIA's NVDEC (through FFmpeg's CUDA hwaccel) and encode with NVENC (`h264_nvenc`, `hevc_nvenc`, and `av1_nvenc` on RTX 40 and newer). This code was written from FFmpeg's documentation and the VAAPI path; the developer only has an AMD card.

- It needs the NVIDIA driver (`libcuda`, `libnvidia-encode`) and an FFmpeg built with `--enable-ffnvcodec` (`--enable-cuda`, `--enable-nvdec`, `--enable-nvenc`); Arch's `ffmpeg` package is. Nothing extra is needed to build Void Editor, and without the driver or those FFmpeg parts NVIDIA simply shows as unavailable.
- Frames go through system memory (downloaded after decoding, uploaded by NVENC), like VAAPI's: simple and robust rather than fastest.
- Preferences → **Hardware acceleration** chooses the backend for decoding and for encoding separately: **Auto** (default), VAAPI, NVIDIA (experimental), Software (on Windows: D3D11VA for decoding and AMD AMF for encoding instead of VAAPI). Auto uses the first backend that works in the order VAAPI, NVIDIA, software, so it never picks NVIDIA over a working VAAPI; on an NVIDIA-only machine it uses NVIDIA. (Windows: D3D11VA, NVIDIA, software for decoding; AMD AMF, software for encoding, and NVENC only when you choose it.) The section shows what was detected and has **Re-detect**.
- Detection really opens each backend (a tiny decode and encode, each with a timeout) once, and caches the answer per machine (`~/.cache/void-editor/hw-detect.ron`; Windows: `%LOCALAPPDATA%\void-editor\hw-detect.ron`), so start-up isn't slowed down. A machine without an NVIDIA driver, without VAAPI, or without either starts normally.
- If the chosen backend doesn't work, the next one is used and the status bar says so. If a hardware decoder fails in the middle of a file, that file continues in software; if a hardware encoder fails during an export, the export restarts in software (when "Fall back to software" is on, the default).
- NVENC exports use preset p5 with high-quality tuning, two-pass (quarter resolution), spatial AQ, and VBR or CBR at the dialog's bitrate. H.264 on NVENC is limited to 4096 px per side; the export dialog says so instead of failing.
