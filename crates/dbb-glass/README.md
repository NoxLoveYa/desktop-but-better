# dbb-glass

The glass renderer of desktop-but-better: a Liquid Glass-inspired look (no Apple assets) on wgpu. It holds the glass
parameters (`GlassParams`), the blur chain, the glass pass, the single-glass renderer and the z-ordered layer scene
(`layers`, `plan`), plus the port of the original web demo (`reference`). It uses no Windows API and no `unsafe`.

The shaders are in `shaders/` and are compiled in with `include_str!`. The GPU tests are in `tests/` and need an adapter.

The documentation of the pipeline, the look, the parameters and the layers still lives in the tool README,
[`tools/glass-lab/README.md`](../../tools/glass-lab/README.md), until the library docs move here (see
[`docs/code-structure.md`](../../docs/code-structure.md), work package 7).

Run the CLI with `cargo run -p glass-lab`, the live tool with `cargo run -p glass-preview`, and the tests with
`cargo test -p dbb-glass`.