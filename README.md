# desktop-but-better

A native Rust replacement for the Windows taskbar: a top bar and a dock, with a Liquid Glass-inspired look. No webview. Built for minimal CPU, memory and GPU use.

## Status

Phase 1 (planning): hiding and restoring the Windows taskbar, no GUI yet.

## Layout

One Cargo workspace (root `Cargo.toml`, one `Cargo.lock`, one shared `target/`):

```text
crates/   libraries
  dbb-glass/       the glass renderer: look, blur, z-ordered scene (wgpu only, no Windows API); has its own README
  dbb-win/         Windows plumbing (DPI, windows, input, surface, text)
tools/    developer tools
  glass-lab/       headless PNG renders, look checks and benchmarks of dbb-glass
  glass-preview/   live preview and tuning tool (egui panel, glass bubble on the desktop)
spikes/   experiments
  live-backdrop/   live-backdrop spike
docs/     design records and plans (start with docs/code-structure.md)
```

Build and run (from the repo root; the code layout and the build rules are in
[`AGENTS.md`](AGENTS.md) and [`docs/code-structure.md`](docs/code-structure.md)):

```text
cargo check --workspace                                       # quick check while editing
cargo test --workspace                                        # unit, doc and GPU tests (GPU tests need an adapter)
cargo doc -p dbb-glass --no-deps --open                       # the library API
cargo run -p dbb-glass --example render_png                   # smallest use of the library: one glass to a PNG
cargo run -p glass-lab                                        # renders and checks (PNGs in tools/glass-lab/out/)
cargo run -p glass-preview                                    # the live preview
```

## Note on design

The look is inspired by Apple's Liquid Glass. This project ships no Apple assets (icons, fonts, images) and is not affiliated with Apple.

## License

GPL-3.0-only. See [LICENSE](LICENSE).

## Credits

See [CREDITS.md](CREDITS.md).
