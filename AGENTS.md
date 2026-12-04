# AGENTS.md

Guidance for AI agents working in this repository.

desktop-but-better is a native Rust shell for Windows (top bar and dock) with a Liquid Glass-inspired look. No webview. License: GPL-3.0-only.

## Clean room (non-negotiable)

- Seelen UI (https://github.com/eythaann/Seelen-UI, AGPL-3.0) is a reference for techniques only.
- Never copy, paraphrase line by line, or port Seelen UI code.
- Agents that write code here must not open Seelen UI's source. They work from the specs in `docs/` and Microsoft's documentation.
- Only design/spec work may study Seelen UI. It describes behaviour in its own words.
- Credit every technique or fix learned from another project in `CREDITS.md`.

## Performance first

- Event-driven design. No polling loops.
- Near-zero idle CPU, small memory footprint.
- Measure before and after every performance-relevant change.

## Safety

- The Windows taskbar must always be restorable.
- Restore it on normal exit, on panic, on crash, and on logoff/shutdown.

## Rust

- Use `cargo check` for quick checks.
- Never use `--release` for iteration.
