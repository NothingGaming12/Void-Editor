# Contributing

## Build

Install the system packages listed in the [README](README.md#building-arch--artix), then:

```sh
cargo build --release
```

## Checks (the same ones CI runs)

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

- Formatting follows `rustfmt.toml` (120 columns). Run `cargo fmt` before committing.
- The colour regression test (`crates/render/tests/known_colors.rs`) renders on the GPU. Without a Vulkan adapter it prints `SKIPPED`; CI uses Mesa's software Vulkan (lavapipe) so it still runs.
- The timeline gesture tests (`crates/app/src/timeline.rs`, `gesture_tests`) drive the real widget headlessly and need no display.

## Benchmarks

Changes to decoding, rendering or playback must be benchmarked before and after. Use your own footage; `testclips/` is ignored by git.

```sh
cargo run --release -p void-bench -- all <files...>                  # decode throughput, seek latency
cargo run --release -p void-bench -- color <file> --frame 300        # colour accuracy vs FFmpeg
cargo run --release -- <file> --bench-play 15 [--bench-log]          # real-window playback
cargo run --release -- <file> --bench-scrub 10                       # real-window scrubbing
```

## Workflow

- `main` is only updated through pull requests.
- Each phase or fix gets its own branch: `phase-N-name`, `fix-short-description`, or `docs`.
- Open a pull request against `main` that says what changed, how it was tested and, for performance-sensitive work, includes benchmark numbers.
- Keep commits focused, and keep code documented: public items get doc comments.
- Rust dependencies must be GPL-3.0 compatible (MIT, Apache-2.0, BSD and zlib are all fine).
