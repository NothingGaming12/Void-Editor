# Proxies and playback source policy

Phase 4 proxies and the playback source policy. Moved verbatim out of CLAUDE.md; see [README](README.md). The text is unchanged.

## Proxies (Phase 4)
**Format:** H.264 all-intra, **QP 34**, long side 960 px, source fps, source colour tags, no audio, VAAPI encode (libx264 fallback). QP 34 instead of 30 cuts size 37% (heavy 1080p120: 20.1 → 12.6 GB/hour), and seeks are slightly faster (1.7 ms p50). Paused frames come from the original anyway (below), so proxy quality only matters while moving.

**Generation** (`engine/src/proxy.rs`, `ProxyManager`):
- **Runs the `ffmpeg` CLI** as child processes (`nice -n 15 ionice -c 3`), not the libraries in-process. That's battle-tested (VAAPI filter graphs, muxing), cancellable, crash-isolated and easy to parallelise. Shotcut and Kdenlive do the same.
- Children get `PR_SET_PDEATHSIG` (Linux) so they die with the app, even on SIGKILL. Windows needs a job object (Phase 9).
- **Two parallel segments** for sources of 60 s or more, split just before a keyframe:
  - The first part is decoded in hardware, the rest in software. The HW share is a per-codec prior: HEVC 0.42, H.264 0.2.
  - Segments are concatenated with `-c copy`, which is exact because every proxy frame is a keyframe.
  - Heavy HEVC builds at 1.3× realtime this way, against 0.6–0.85× for either decoder alone.
- **Cache:** `~/.cache/void-editor/proxies/<stem>-<fnv64(canonical path, size, mtime, PROXY_VERSION)>.mp4`. Files are written as `.partial` and renamed; stale partials are removed at startup. Bump `PROXY_VERSION` when the format changes.
- **Queue order:** `playback_risk(codec, bitrate, fps)` = bitrate × √(fps/60) / real-time capacity (HEVC 150, AV1 150, H.264 600 Mbit/s, others 100). Highest risk goes first. Risk above 1 shows **"heavy, may stutter until ready"** in the media list.

**Playback/scrub integration** (`video_thread.rs`):
- Decoders, decoder policy and cache entries are keyed by (source, proxy?).
- `Player::set_proxies(ready, enabled)` is pushed whenever `ProxyManager::changes()` moves. Decoders whose choice changed are dropped.
- **At rest, the original replaces the proxy.** After a proxy frame for an exact paused target, the worker waits `REFINE_DELAY` (120 ms) for new commands, then decodes the original frame. The decode checks for new commands between frames and aborts, so it never blocks a new scrub.
- **Fixed-size output:** the renderer draws into a project-size output (`draw_into`) and keeps plane textures for two frame sizes, so proxy ↔ original swaps don't recreate textures.
- **Catch-up lands on the next keyframe** (`keyframe_at_or_after`) instead of clock + 250 ms. That's 4× smoother raw playback of heavy originals while their proxy builds.
- **UI:** media-list status (ready / % / queued / failed / heavy), right-click to rebuild or delete a proxy, **P** or the transport chip toggles proxies, and the F3 overlay shows whether the frame on screen is a proxy or the original.

**Benchmarks** (all four proxies are frame-exact: frame counts and timestamps match the source; there's no visual offset at the segment boundary):
| Source | Proxy build | Proxy size |
|---|---|---|
| HEVC 1080p120 335 Mbit/s, 3:00 (synthetic heavy) | 141 s, **1.3× realtime** | 12.6 GB/hour |
| H.264 1080p120 199 Mbit/s dual audio, 6:08 | 103 s, 3.6× | 10.7 GB/hour |
| HEVC 1080p60 6 Mbit/s, 1:52 | 9.4 s, 12× | 4.6 GB/hour |
| H.264 1080p120 6 Mbit/s, 4:08 | 35 s, 7× | 8.2 GB/hour |

Heavy HEVC 120 fps (`--bench-play 30 --bench-start 20`, `--bench-scrub`):
| | Raw | With proxy |
|---|---|---|
| Playback, 60 fps timeline | 218/1740 frames shown, A/V −458 ms (870 frames / −74 ms after the keyframe catch-up) | **1740/1740, LATE 0**, decode max 14 ms |
| Playback, 120 fps timeline | 481/3481, A/V −1274 ms | **3480/3481, LATE 0** |
| Scrub forward (p50/p95 behind playhead) | 1108 / 1608 ms, UI 91 Hz | **67 / 117 ms (1 UI frame)**, 144 Hz |
| Original shown at rest | — | ~1.5 s, the real cost of one exact frame of this original; the proxy shows meanwhile |

- **Other clips with proxies:** scrubbing is 67/100–117 ms behind the playhead (forward and backward). The original frame appears 194 ms after the playhead rests. Playback has LATE 0 with decode max 3–4 ms, against up to 27 ms from originals.
- **Known:** a single ~42 ms UI frame occurs while the heavy HEVC original decodes for the at-rest frame (VAAPI contention). The picture is static at that moment, so it isn't visible.

## Proxy quality and playback source policy (fix-playback-quality)
**Why:** playing from 540p proxies upscaled to 1080p was visibly soft. Playback should be full quality whenever the hardware can manage it.

**Playback source policy** (`video_thread.rs`: `playback_media`, `DecoderPolicy::too_slow`):
- **Playback** decodes the **original** unless the source is *heavy* (`playback_risk` > 1, e.g. HEVC 1080p120 above ~150 Mbit/s) or *too slow*. Too slow means the HW/SW trial settled and even the faster decoder's cost stayed over 80% of the frame budget while the queue drained. In both cases playback uses the proxy, if ready; otherwise the original with keyframe catch-up.
- **Scrubbing** uses the proxy as before. The original replaces it after the playhead rests (`REFINE_DELAY`, interruptible).
- **Play start:** the clock is held until the first original frame decodes (measured 6–23 ms), so there's no A/V drift and no hitch.
- **Pause** keeps the full-quality frame on screen (no re-seek through the proxy). Only if the frame on screen is a proxy frame (heavy sources) does it seek, so the at-rest swap happens.
- Once settled, the policy only watches for "too slow". It no longer re-trials HW/SW, which had looped: 35 switches in one run before the fix.
- **Indicators:** every `VideoFrame` carries `proxy: bool`. The preview shows a **"proxy <res>"** badge for proxy frames. F3 shows `playback: original (hardware decode)` / `original (software decode)` / `proxy (heavy source)` / `proxy (original too slow)`.

**Proxy resolution setting** (`ProxyResolution`, default **720p**):
- Stored as `proxy_resolution` in `~/.config/void-editor/settings.toml` (`app::settings`). Change it in the properties panel (nothing selected) or with `--proxy-res` for one run.
- Resolution is part of the cache key and the file name (`<stem>-720p-<hash>.mp4`, `PROXY_VERSION` 2). At startup and on change, `remove_other_resolutions` deletes proxies at other resolutions and pre-v2 files. A change also aborts the running build and re-queues every known source.

Benchmarks on the four 1080p120 clips (`void-bench proxy` with `VOID_PROXY_RES`, `void-bench decode/seek` on the proxy, `--bench-scrub 8` with `--proxy-res`):
| | 540p | **720p** | 1080p |
|---|---|---|---|
| Decode (HW + download), ms/frame | 1.2–1.9 | 1.8–2.2 | 3.7–5.5 |
| Exact seek p50 / p95, ms | 1.2–2.0 / 2.5–2.7 | 2.0–3.0 / 2.8–3.5 | 3.2–6.0 / 4.5–9.1 |
| Scrub lag p50 / p95 (fwd) | 67 / 117 ms (1.0 / 1.8 UI frames) | **67 / 117 ms (1.0 / 1.8)** | 83–100 / 200–283 ms (1.2–1.5 / 3.0–4.2) |
| Build speed (heavy HEVC / 199 Mbit/s H.264 / CBR 80 / 6 Mbit/s) | 1.3× / 3.6× / 5.7× / 7.9× | 1.3× / 3.6× / 5.5× / 7.0× | 1.2× / 3.2× / 4.1× / 4.7× |
| Disk, GB/hour (same order) | 12.6 / 10.7 / 9.3 / 8.2 | 17.3 / 14.4 / 12.8 / 10.7 | 37.0 / 30.9 / 26.2 / 18.7 |

**Decision: 720p.** Scrubbing is identical to 540p and builds are just as fast; disk use is about +37%. 1080p roughly doubles size again and noticeably hurts scrubbing at the p95. All 720p proxies are frame-exact (frame counts and timestamps match the source).

**OBS CBR 80 Mbit/s clip** (`testclip 120fps cbr80.mp4`): H.264 High L5.0, 1080p120, 1 s GOP, no B-frames, 2 AAC streams. Per-second bitrate is 69–91 Mbit/s (mean 80.0, σ 4.1), so it's steady. Decode: HW 232 fps, SW 775 fps. Raw HW playback (adaptation pinned): 3/3 runs with LATE 0 and the queue full. One earlier run had a 16-frame burst, right after the file was copied in (cold cache).

**Playback with the new policy** (40 s from 20 s, 60 / 120 fps timelines, 720p proxies): **LATE 0 in all 8 runs.**
- 6 Mbit/s HEVC 60: original (HW).
- 199 Mbit/s H.264 dual audio: original. HW on the 60 fps timeline. On the 120 fps timeline the decoder trial picks SW, with one switch.
- CBR 80: original (HW).
- Heavy HEVC 335 Mbit/s: proxy 720p.

A/V offset stayed within ±7 ms, play-start latency was 6–23 ms, and there were 0 UI frames over 20 ms. Pausing original-played clips kept the full-quality frame (no proxy flash). Heavy HEVC swaps to the original ~2.4 s after pausing.

**Scrubbing unchanged vs Phase 4:** 67 / 100–117 ms behind the playhead on every clip. The original appears 146–181 ms after the playhead rests, or ~1.9 s for heavy HEVC.
