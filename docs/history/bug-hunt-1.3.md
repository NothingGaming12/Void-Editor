# Bug hunt after 1.2.2 (bug-hunt)

What a night of testing with synthetic files found. The pull request has the ranked list and the known limits. Fixes have tests beside them.

## Media
- **Turned pictures** (`void_media::orientation`). Phones store a video lying down with a display matrix, and a photo with an EXIF orientation. Both were ignored, so they came in sideways. `Orientation` (swap, flip x, flip y) is read once per file and applied where a frame leaves the decoder, so preview, proxies, thumbnails, export and freeze frames agree. Quarter turns and mirrors only; other angles are left as stored. Frames of a turned video are turned on the CPU (see below for the cost). Projects saved before learn the upright size when they open (`media_link::upright_size`), and proxies of turned files get a key of their own.
- **Turning 4K60 in time** (batch-1.3). A 4K60 picture has 16.7 ms and the GPU takes about 9 of them, so the first version dropped frames (HEVC: 368 of 540 shown, LATE 46, then software decoding). Now the turn reads the decoder's picture directly, works in 16x16 squares with SSE2 on up to 6 threads, writes into recycled buffers (new memory is touched in order first, since the system hands it out page by page), and the download of a turned video keeps its buffer. A turn takes 1.7 ms into recycled and 3.9 ms into new memory. Rotated 4K60 HEVC and H.264 play in hardware with LATE 0. Play pressed within the first second or two after launch can still jump once by a few pictures, while the encoders are being probed on the same GPU. `cargo test --release -p void-media turn_speed -- --ignored --nocapture` measures the turn.
- **Streams that start apart** (`AudioDecoder::late`, `stream_offset`). Each stream was played from its own first sample. In a file whose sound starts later than its picture (a trimmed or remuxed recording) that moved the sound. Offsets over 0.1 s are now kept as silence, or as the video's late start. Smaller ones are encoder delay and are left, so ordinary files sound exactly as before. `late_start` gives reversed renders the same rule.

## Editing
- Speed changes and trims of linked clips that do not start together (a sound that leads its picture) keep them in sync. Ripple trims never overlap. A reversed ramp never plays before the start of its file. Removing a track refits its transitions. One reversed frame sped up plays from the same end.
- `crates/core/tests/random_edits.rs` runs 200 repeatable sessions of 160 random edits: after each edit the project is one `repair()` has nothing to say about, clips that were in sync still are, and every undo state is exactly what it was. `VOID_EDIT_SESSIONS=6000` takes two minutes in a release build.
- Reversing or splitting linked clips of different length was left open here and is done in batch-1.3: see [speed-and-reverse.md](speed-and-reverse.md).

## Undo, recovery, settings
- **Importing is an undo step** ("Import media"). Before, undoing the edit before an import also removed the media.
- **Ids are never used twice.** Thumbnails, waveforms and decoders are kept by id, so media imported after an undo could show another file's pictures. `History::skip_used_ids` runs before each edit; undo itself still restores exactly.
- **A failed autosave** (a full disk, a folder that went away) is shown and tried again every 15 s, and a restored autosave is deleted only after its replacement is written. A crashed session is also recognised when its process number has been given to another program (`process_alive_since`).
- **Settings or shortcuts that can't be read** were replaced by the defaults at the next save. The file is now copied to `settings.broken.toml` / `keymap.broken.toml` first, and the status line says so.

## Export
- The final check decoded MKV files with frame-counted timestamps. At some lengths two frames rounded to the same number and a good export was thrown away. It now uses the file's own clock.
