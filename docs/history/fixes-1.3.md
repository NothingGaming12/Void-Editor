# Fixes after 1.2 (fixes-1.3)

## The selection box of a lifted caption
Two bottom-anchored texts on screen at once are stacked: the compositor lifts the upper one above the lower (`text-and-captions.md`, "stacked text"). The preview handles used the unlifted layout, so the box, the hit area and the start of a drag sat below the text. `Player::text_shifts` now returns the lift the compositor uses (the same function, so they cannot drift apart), and `preview_handles` keeps it beside each text's size (`TextPlace`). Screenshot target: `caption-stack`.

## File names in other scripts
The bundled fonts (Inter, JetBrains Mono, egui's fallbacks) have no CJK, Thai, Hebrew or colour emoji. Bundling them would add tens of megabytes, so `egui_system_font_provider` (egui's own crate) is used: a character no loaded font covers is looked up in the operating system's fonts (DirectWrite on Windows, fontconfig on Linux, loaded at run time, so it is no new link dependency) and that font is added behind ours. Nothing already covered changes. A system without a font for a script still shows boxes. Text clips in the video use `void-text`, which already had its own system fallback. egui does not reorder right-to-left text; that is unchanged. Where fontconfig knows no font at all (a bare container; CI found it) the crate panics on its own thread and again in the asker: that is caught once, and such characters stay boxes as they were.

**Only when needed** (`style::SystemFonts`). eframe's `system_fonts` feature lists the fonts at every start. With it on, scrubbing cost 0.4 ms more UI work per frame (p50 2.5 against 2.1 ms, three runs each, always the same way round) even with no such character on screen. Asked for at the first missing character instead, scrubbing measures as before (2.07 and 2.12 against 2.12 and 2.15 ms). The first lookup took 9 ms on Windows, later ones 1 to 2 ms, each once per character and run.

## `void-bench` on short clips
The generators took their footage from 10 s into the clip. On a shorter clip a `usize` subtraction wrapped round and the loop never ended. `footage_window` now starts short clips at 0, and the loops use saturating arithmetic.

## The busy core at idle is AMD's driver (not fixed)
Seen on Windows 11 with an RX 9070 XT, driver 26.12.1 (32.0.32031.5009): one thread at about 100 % of a core while the editor does nothing.

- **Which thread:** unnamed, its start address inside `amdvlk64.dll`. The editor's own threads are at 0 %, and it presents no frames.
- **Which API:** the same on Direct3D 12 (`WGPU_BACKEND=dx12`), where the thread belongs to `amdxc64.dll`. With `WGPU_BACKEND=gl` nothing spins.
- **Not our code:** a bare winit + wgpu window that clears three frames and then stops stays at 0 %. The same window with a single three-vertex draw call sits at 94 to 100 %. Of our code it contains nothing.
- **What does not help:** present mode (Fifo, Immediate), frame latency 1, ending on frames without a draw, minimising the window, software video decoding, the system title bar, reduced effects, turning off implicit Vulkan layers, renaming the program. Mailbox is not offered by this driver.

The only thing that avoided it was OpenGL, which we do not switch to: the whole preview path is tuned and tested on Vulkan. `WGPU_BACKEND=gl` is there to try by hand. It was measured on one machine and one driver version; whether other AMD drivers or a Radeon setting (Anti-Lag, overlay, recording) matter was not tested, since that means changing the owner's driver settings.

## A test that failed now and then
`a_decoder_failing_mid_file_continues_in_software...` expected exactly one notice in a queue that the `guard` panic tests, running beside it, also write to. It now ignores theirs.
