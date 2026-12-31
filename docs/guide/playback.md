# Playback and scrubbing

- **Playback.** Hardware-decoded (VAAPI on Linux for H.264, HEVC and AV1; D3D11VA on Windows), with audio as the master clock and frame-accurate seeking. 60 and 120 fps sources play without late frames, even under full CPU load.
- **Uneven frame rates.** Screen and phone recordings often store no picture while nothing moves. They play smoothly too; in such a gap the next picture is shown.
- **Rotated video.** Videos and photos taken with a turned phone are shown upright, up to 4K60 without late frames.
- **Adaptive decoding.** If the hardware decoder can't keep up with a very high bitrate source, playback switches that source to software decoding automatically.
- **Proxies.** Generated automatically in the background as all-intra H.264 (VAAPI) at 540p, 720p (default) or 1080p, with the heaviest sources first. Export always uses originals. Press **P** to toggle proxies.
  - **Scrubbing** uses the proxy, so the picture keeps up with the mouse. When you stop on a frame, the full-quality original replaces it.
  - **Playback** uses the **original** whenever it can sustain the timeline frame rate, so playback is full quality. Only sources that can't (e.g. very high-bitrate HEVC) play from their proxy.
  - A **"proxy"** badge in the preview shows whenever you're not seeing full quality, and the F3 overlay says what playback is decoding, with which decoder (for example `original (hardware decode: VAAPI av1)` or `software decode: software libdav1d`), and why.
- **Scrubbing.** Latest-wins seeking with a frame cache, keyframe-aware decode-or-seek decisions, and preview frames during fast drags. With proxies the picture stays about one UI frame behind the mouse, whatever the source codec or bitrate.
- **Colour.** Correct BT.601/709/2020 matrices, limited/full range and chroma siting. A regression test checks pixel values against FFmpeg.
