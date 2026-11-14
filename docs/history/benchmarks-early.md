# Early benchmarks and playback investigations

Phase 0-2 benchmark tables and the high-bitrate playback investigation. Moved verbatim out of CLAUDE.md; see [README](README.md). The text is unchanged.

## Benchmarks (RX 9070 XT, 1080p, Phase 0)
| Clip | HW decode | HW + download | SW decode (16 thr) | Exact seek HW p50/p95 | SW p50/p95 |
|---|---|---|---|---|---|
| HEVC 60 fps, 2 s GOP | 890 fps | 357 fps | 523 fps | 86 / 148 ms | 165 / 263 ms |
| H.264 120 fps, 1 s GOP | 981 fps | 411 fps | 1262 fps | 61 / 123 ms | 59 / 111 ms |

Takeaways:
- Sequential playback has a lot of headroom.
- Frame-accurate seeks on the originals take 60–150 ms (decoding up to 119 frames from the keyframe), which is too slow for scrubbing. This confirms the proxy + keyframe-first + cache plan.
- The VAAPI → CPU download (`av_hwframe_transfer_data`) costs ~1.5 ms/frame. Try `av_hwframe_map` or DMA-BUF → Vulkan import before relying on it.

## Benchmarks (Phase 1, real window, 144 Hz display)
- Playback (`--bench-play 15`): **0 late, 0 skipped frames** on both clips with HW and SW decode. A/V offset is within ±5 ms. UI holds a steady 144 Hz (max frame ~8 ms).
- Scrub (`--bench-scrub`, a fast drag moving ~4 source frames per UI frame), measured as frames behind the playhead (p50/p95):
  - HEVC 60 original: 64 / 205
  - H.264 120 original: 47 / 133
  - **540p all-intra proxy: 4 / 7**, so the proxy tracks the mouse within about one UI frame.
- Proxy candidates (60 fps HEVC source, VAAPI encode at ~11× realtime):

| Proxy | GB/hour | Exact seek HW p50/p95 |
|---|---|---|
| 960×540 all-intra, qp 30 | 6.7 | **1.5 / 2.5 ms** ← chosen |
| 960×540 all-intra, qp 24 | 12.7 | 2.2 / 3.1 ms |
| 1280×720 all-intra, qp 24 | 17.7 | 4.2 / 5.2 ms |
| 960×540 GOP 8, qp 24 | 4.3 | 5.3 / 8.7 ms |

**Proxy format decision:** H.264 all-intra 960×540 at qp ~30, VAAPI encode and decode, source fps, no audio, color tags copied from the source (values below are for the OBS clips):
`ffmpeg -vaapi_device /dev/dri/renderD128 -hwaccel vaapi -hwaccel_output_format vaapi -i IN -vf scale_vaapi=w=960:h=540:out_range=tv:out_color_matrix=bt709 -c:v h264_vaapi -g 1 -qp 30 -an -color_range tv -colorspace bt709 -color_primaries bt709 -color_trc bt709 -chroma_sample_location left OUT.mp4`

### Lessons learned
- The audio device clock advances in callback-sized steps (10–20 ms). Interpolate it with wall time, or video frames come due in pairs and get skipped.
- Hold the clock on play/seek until the first frame of the new generation is decoded. Otherwise playback starts with late frames.
- While scrubbing, every UI frame issues a seek. Show any frame *newer than the one on screen*, not only the exact current target, or nothing ever displays mid-drag.
- edition 2024 reserves `gen`, so name it `generation`.
- The F3 overlay shows **UI work time** (inside `ui()`, ≤2 ms measured) and shows the frame interval only while repainting continuously. When paused, egui sleeps until input, so intervals there are idle time, not stalls.
- One HEVC play run showed a stalled clock (356/900 frames presented, 0 late) and it did not reproduce in later runs. The audio callback now logs gaps over 100 ms; watch for `audio callback gap` warnings.

## Benchmarks (Phase 2, timeline, 144 Hz display)
Playback (`--bench-play 12`, stats after the first second): **LATE 0, skipped 0, 0 slow decodes, queue full (33), clock rate ×1.0000**:
- 60 fps HEVC, 120 fps H.264 and 120 fps HEVC on a 60 fps timeline.
- Back-to-back clips across a clip boundary.
- **Under full CPU load** (16 busy loops): LATE 0 on 60 and 120 fps timelines.
- 120 fps timeline on a 144 Hz display: LATE 0. 5–15 skips per 11 s are inherent, because 120 fps isn't a divisor of 144 Hz.

Scrub (`--bench-scrub 10`, drag ≈ 67 ms of video per UI frame, 9.6× realtime; forward for half, then back over the same stretch). Values are the picture's distance behind the playhead, p50/p95:
| Source | Forward | Backward |
|---|---|---|
| 540p all-intra proxy (60 or 120 fps) | **67 / 117 ms (1.0 / 1.8 UI frames)** | **67 / 117 ms** |
| HEVC 60 original (2 s GOP) | 233 / 817 ms | 517 / 1800 ms |
| H.264 120 original (1 s GOP) | 375 / 875 ms | 267 / 850 ms |
| HEVC 120 (synthetic, 2 s GOP) | 600 / 1325 ms | 492 / 1767 ms |

Proxies track the mouse within one UI frame. Originals are GOP-bound, especially backward, which is the reason for Phase 4. Keyframe-aware seeking cut original forward lag ~3× (HEVC 60: 750 → 233 ms). Scrubbing originals shows ~1% UI frames over 20 ms, likely VAAPI decode/download contending with present on the same GPU. Proxies show 0.

### HEVC investigation (the 356/900 run)
- 12 repeated runs of the Phase 1 build (6 × 60 fps HEVC, 6 × synthetic 120 fps HEVC): 11 clean. The one failure (120 fps, LATE 174, video 383 ms behind) coincided with a parallel `cargo build`, so the 6-frame queue starved under CPU load.
- **Fixed** with the 32-frame queue plus the buffer pool. HEVC at 60/120 fps now plays with LATE 0 even with all 16 threads busy.
- The original 356/900 run (0 late, clock advancing slowly) never reproduced. `clock_rate` is now measured (×1.0000 in all runs) and audio callback gaps over 100 ms are logged. If it recurs, the overlay (F3) shows `clock ×…`.
- Test clip: `ffmpeg -vaapi_device /dev/dri/renderD128 -hwaccel vaapi -hwaccel_output_format vaapi -i "testclips/testclip h.264 120fps.mp4" -t 120 -c:v hevc_vaapi -b:v 12M -g 240 -c:a copy hevc120.mp4`. Ask for a real 120 fps HEVC OBS clip if one becomes available.

## High-bitrate playback (dual-audio clip investigation)
`testclips/testclip 120fps h.264 dual audio.mp4` is H.264 High 1080p120 with a 1 s GOP, no B-frames and **2 AAC streams**. It is **199 Mbps average** (9.2 GB for 6:08), 33× the other clips. OBS's quality-based rate control tracks scene complexity: **16 Mbps for 0–30 s, 40 Mbps for 30–60 s, then 135–342 Mbps**.

**Symptom:** playback was smooth for about a minute, then laggy, with video drifting further behind audio (9.8 s by the end).

**Root cause:** the hardware decoder's bitstream throughput. VAAPI H.264 on the RX 9070 XT caps at about **21–26 MB/s compressed (~170–210 Mbps)**: HW decode fps × average frame size lands there in every window. At 60 fps timeline speed the decoder must still decode all 120 source frames per second (P-frames are references), so above ~200 Mbps it falls behind. Ruled out:
- Disk: 2.9 GB/s direct reads, file already in page cache.
- The second audio stream: identical with `--max-audio-streams 1`, clock rate 1.0000.
- Frame cache and memory: the cache is idle during playback.
- UI work: ≤ 4 ms.

Thumbnails (VAAPI at the time) added UI hitches but did not cause the slowdown.

Full clip, 60 fps timeline (`--bench-play 368 --bench-start 0 --bench-log`):
| Decoder | Late frames | Timeline fps decoded in heavy windows | A/V at end |
|---|---|---|---|
| VAAPI (before fix) | 13,426 | 45–67 (needs 60) | −9.8 s |
| Software, 16 threads | 0 | 60, queue ~30 | −2 ms |
| **Adaptive (fix)** | **0** | 60 | −6 ms |

Decode throughput, heavy section 60–120 s (needs 120 fps):
| Source | VAAPI | Software |
|---|---|---|
| H.264 original (~270 Mbps) | 92 fps | **351 fps** |
| HEVC 168 Mbps (re-encode) | 128 fps | 145 fps |
| HEVC 343 Mbps (re-encode) | 72 fps | 101 fps (neither keeps up) |

**Fixes (pipeline bugs):**
1. **Adaptive decoder per source** (`DecoderPolicy` in `engine/src/video_thread.rs`). After a 120-frame warm-up, playback measures decode cost over 120-frame windows. If hardware uses more than 80% of the frame budget *and* the queue drops below half, it tries software, measures again and keeps the faster one. The choice is remembered per source (`decoder switches` in the stats). `VOID_NO_ADAPT=1` pins the initial choice.
2. **Drift catch-up.** The player publishes its clock. If production falls more than 3 frames behind, the worker skips to clock + 250 ms instead of showing every frame late, so A/V can't drift (−1.8 ms instead of −10.5 s with VAAPI pinned; `catch-ups` in the stats).
3. **Thumbnails use software decode, capped at 2 threads.** Keyframes only, so they're cheap. This keeps the hardware decoder and the CPU free for playback.

**Recording guidance (OBS):** use CBR or VBR with a cap rather than low-QP CQP, which spikes past 300 Mbps in busy scenes.
- **H.264: 50–100 Mbps** recommended. Up to ~150 Mbps stays on hardware decode. Higher still plays via the software fallback (~350 fps at 270 Mbps), at a cost of several CPU cores.
- **HEVC: 40–80 Mbps** recommended, **≤ ~120 Mbps** to play originals. Above ~150 Mbps neither decoder sustains 1080p120.
- For YouTube, 1080p60/120 masters above ~100 Mbps add no visible quality after YouTube re-encodes.

Proxies (Phase 4, 540p all-intra) remove the dependence on source bitrate for playback and scrubbing. Proxy generation should decode with the faster decoder: software for high-bitrate H.264.

Diagnostics added: `--bench-start SECS`, `--bench-log` (per-second: position, shown/s, late, skipped, decode/s, decode max, queue min, UI work max), `--max-audio-streams N`, and a per-30 s window breakdown in `void-bench decode`.
