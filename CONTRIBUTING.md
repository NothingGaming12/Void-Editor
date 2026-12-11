# Contributing

Thanks for helping with Void Editor. It started as one creator's tool, so smooth scrubbing and playback come before new features. Please open an issue before starting anything large. By taking part you agree to the [Code of Conduct](CODE_OF_CONDUCT.md). Security problems go through [SECURITY.md](SECURITY.md), not public issues.

## Build on Linux (Arch / Artix)

```sh
sudo pacman -S --needed rust clang pkgconf ffmpeg rubberband libva mesa vulkan-radeon alsa-lib cmake vulkan-headers shaderc spirv-headers glslang
cargo build --release
cargo run --release -- path/to/video.mp4
```

Other GPUs use `vulkan-intel` or the NVIDIA driver instead of `vulkan-radeon`. `espeak-ng` is optional (text to speech). FFmpeg 9.1 is tested. Details: [building from source](docs/guide/building.md).

## Build on Windows

The Windows port is in progress: it builds and runs with software decoding. The full checklist, with the reason for each step, is section 2.2 of [docs/windows-port.md](docs/windows-port.md). In short, you need:

- Git for Windows (`core.autocrlf false`, `core.longpaths true`) and long paths enabled
- Visual Studio 2022 Build Tools (C++ workload), Rust (`stable-x86_64-pc-windows-msvc`), CMake and LLVM (`LIBCLANG_PATH`)
- an FFmpeg 9.1 **GPL shared** build with `include\`, `lib\` and `bin\` (`FFMPEG_DIR`, and `bin` on `PATH`)
- Rubber Band from vcpkg (`RUBBERBAND_DIR`, and its `bin` on `PATH`)
- the Vulkan SDK, only for GPU captions

```powershell
cargo build --release --no-default-features   # no Vulkan SDK needed
cargo build --release                         # with GPU captions; set CARGO_TARGET_DIR to a short path
```

## Checks

CI runs the `--no-default-features` form (no Vulkan captions). Run **both** forms before opening a pull request:

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo clippy --all-targets --locked --no-default-features -- -D warnings
cargo test --locked
cargo test --locked --no-default-features
```

Tests that need `ffmpeg`, `espeak-ng`, a model or a GPU skip when it is missing. The colour regression test (`crates/render/tests/known_colors.rs`) renders on the GPU; CI uses Mesa's software Vulkan.

## Conventions

- Formatting follows `rustfmt.toml` (120 columns); run `cargo fmt` before committing.
- Public items get doc comments. Keep commits focused.
- Timeline time is integer flicks (`void_core::Time`), never floats.
- Preview and export share one compositor; a visual feature needs a test comparing the two.
- No keyframes: animation is made of blocks, lanes, presets or generated pieces.
- A change to the `.void` format may need a `VERSION` bump, a migration and a fixture.
- UI code takes colours, sizes, widgets and icons from the design system ([docs/design-system.md](docs/design-system.md)).
- New dependencies must be GPL-3.0 compatible (MIT, Apache-2.0, BSD and zlib are all fine); update [THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md).

[CLAUDE.md](CLAUDE.md) holds the full rules and architecture notes.

## Benchmarks

Changes to decoding, rendering, compositing, playback or per-frame UI work must be benchmarked before and after, on the same machine in the same session. Use your own footage (`testclips/` is ignored by git).

```sh
cargo run --release -p void-bench -- all <files...>                  # decode throughput, seek latency
cargo run --release -p void-bench -- color <file> --frame 300        # colour accuracy vs FFmpeg
cargo run --release -- <file> --bench-play 20 --bench-start 0        # real-window playback
cargo run --release -- <file> --bench-scrub 8                        # real-window scrubbing
```

## Opening a pull request

1. Fork the repository and branch from the latest `main`: `git switch -c fix-short-description origin/main` (also `feat-...`, `docs-...`).
2. Commit, run the checks above and push your branch.
3. Open a pull request with `main` as the base. Do not stack it on another open pull request's branch.
4. Fill in the template: what changed, how you tested it and, for performance-sensitive work, the benchmark numbers.

`main` only changes through reviewed pull requests. Contributions are licensed under [GPL-3.0-or-later](LICENSE), like the project.
