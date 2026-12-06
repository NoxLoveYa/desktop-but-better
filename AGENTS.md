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
- Measure before and after every performance-relevant change (one run each; see "Working fast").

## Safety

- **Never kill or restart `explorer.exe` without the owner's explicit OK for that run.** Never start `explorer.exe`
  from an agent shell (`Start-Process explorer`, `explorer.exe`): agent shells run in a job that kills its children when
  the command ends, so explorer dies again or comes up broken (black taskbar, no wallpaper, no Alt+Tab). To restart
  it, start it outside the job through Task Scheduler:
  `schtasks /create /tn dbb-restart-explorer /tr C:\Windows\explorer.exe /sc once /st 23:59 /it /f`,
  `schtasks /run /tn dbb-restart-explorer`, then `schtasks /delete /tn dbb-restart-explorer /f`. Check with
  `dbb --diag` that the shell pid's parent is not our shell.
- The Windows taskbar must always be restorable.
- Restore it on normal exit, on panic, on crash, and on logoff/shutdown.

## Rust

- Use `cargo check` for quick checks.
- Never use `--release` for iteration.

### Code size (every change, owner 2026-12-06)

Keep the code split as you write it; nobody runs a split pass after you. Every agent that writes or changes Rust code in
`crates/` or `tools/` keeps these limits in the files it touches, in the same commit:

- **Files: at most 500 non-blank lines**, tests included. Aim for about 400 so the next change fits. A file your change
  pushes past 500 is split by you, before you commit: move a coherent part into a child module (`foo.rs` →
  `foo/mod.rs` + `foo/<part>.rs`), never a grab bag.
- **Functions: at most 80 lines** (test functions at most 120). A longer one is split into named steps called in the
  same order; keep early returns, guard drops and message order exactly as they were.
- **Unit tests live in a sibling file**: `foo.rs` has `#[cfg(test)] mod tests;` and the tests are in `foo/tests.rs`
  (or `tests.rs` beside a `mod.rs`). A test file past 500 lines becomes `tests/` with one file per topic.
- **Visibility**: an item a new sibling needs becomes `pub(super)` (or `pub(crate)` if a sibling outside the parent
  needs it), never wider. Old paths other code imports keep working through a re-export.
- **No dead code**: no `#[allow(dead_code)]` or `#[allow(unused_imports)]` on a module. Delete what is unused, or
  mark it `#[cfg(test)]` when only tests use it.
- `cargo fmt -p <crate>` on the crates you touched, before the commit.
- **Check before you report**: run `powershell -File tools\style\check.ps1` from the repo root (files over 500
  non-blank lines, then code functions over 80 and test functions over 120, via `tools\style\fnlen.py`). Pass the
  files or folders you touched to check only those files. A report with a file over 500 or a function over the limit
  in a file you touched is not done; put the script's result line in the report. The one known exception is the
  settings key table `dbb-settings` `rows` `set`, which may stay as it is.
- A split is a pure move: no behaviour change, the test list stays the same.

## Builds and tests

Repo root: `E:\project\desktop-but-better`. One Cargo workspace (root `Cargo.toml`, one `Cargo.lock`): libraries in `crates/`,
tools in `tools/`, experiments in `spikes/`. Code layout and the restructure plan: `docs/code-structure.md`.
Every member shares the root `target/` through `.cargo/config.toml`
(also: dev debug info reduced to line tables, dependencies at `opt-level = 1`, `rust-lld` as linker). Never set a
per-crate `target-dir` or `CARGO_TARGET_DIR`; that would compile wgpu, egui and `windows` again for each crate.

- Iterate with `cargo check` (`cargo check --workspace` or `-p <crate>`). Run a tool with `cargo run -p glass-lab`,
  `-p glass-preview` or `-p live-backdrop`.
- Test only what you changed (owner, 2026-12-04): per task, `cargo test -p <crate>` and `cargo clippy -p <crate>` for
  the crates you touched, once at the end. The full suite (`cargo test --workspace`, `cargo clippy --workspace
  --all-targets`, the glass-lab PNG hash check, desktop self-tests and gate re-runs) runs only at milestones, when the
  coordinator asks for it. Do not re-run gates or PNG checks that your change cannot affect.
- Desktop tests (anything that opens windows, moves the mouse or captures the screen) only when the brief asks for
  them.
- While the owner uses the PC (for example a game on the main monitor), desktop tests may run only on the **secondary
  monitor**: every window we create goes there and never activates or takes the foreground (`WS_EX_NOACTIVATE`,
  `SW_SHOWNOACTIVATE` / `SWP_NOACTIVATE`, no `SetForegroundWindow`), screen capture targets only that monitor, and
  nothing moves the mouse or sends input (`SendInput`, `SetCursorPos`). Tests that need input, activation or the
  primary monitor wait. Builds and GPU tests run at idle priority with 2 jobs
  (`cmd /c "start /low /b /wait cargo ... -j 2"`).
- Dependency versions and features live in `[workspace.dependencies]` of the root `Cargo.toml`; members use
  `workspace = true`. A new `windows` feature is added there, never in a member. The libraries build wgpu with DX12 only;
  only `glass-lab` adds `vulkan`. Never run `cargo update` without asking: a changed `png` or `image` version can
  change the PNG hashes.
- Run builds in the foreground with a long shell timeout. A clean build of the workspace takes a few minutes
  (before the move: 137 s for glass-preview and glass-shader); use a timeout of 300000 ms for the first build after a
  clean, and 900000 ms otherwise. An incremental rebuild after a one-line change takes
  1 to 2 s, a `cargo check` under 1 s.
- Never poll with `Start-Sleep` loops. If a command moved to the background, wait for its completion notice.
- Stop `glass-preview.exe` and `live-backdrop.exe` before rebuilding (`Stop-Process -Name glass-preview,live-backdrop -ErrorAction SilentlyContinue`);
  Windows locks the running exe and the link fails.
- No `--release` for iteration.
- Changing anything in `.cargo/config.toml` that reaches rustc (linker, profiles) rebuilds all dependencies once
  (about 1 to 1.5 minutes). Do not toggle it back and forth.
- Desktop self-tests (`glass-preview --snapshot`, `--drop-test`, the `live-backdrop` gates) open windows on the real
  desktop. Run them only when the brief asks, once, at the end. Never while the owner is using the PC.

## Working fast (owner, 2026-12-04)

Time matters as much as rigour. Spend effort where it changes the result.

### Scope

- Make the smallest change that fully solves the task. No unrequested refactors, renames, reformatting of untouched
  files, or doc rewrites.
- Touch only the files the task needs. Batch related small fixes into one task and one commit.
- When a choice changes the outcome, ask. Do not build two alternatives to compare unless asked.
- Match rigour to the stage. `spikes/`: prove or kill the idea with one clear measurement; no regression gates unless
  the output itself is the point. `crates/`: tests for new behaviour, clippy clean. `tools/`: it builds and runs.

### Reading

- Grep for the symbol and read the function or the doc section you need. Do not read whole large files or docs when
  one section answers the question.

### Verifying: the ladder

Stop at the lowest rung that covers the change:

| change | verify with |
|---|---|
| docs, comments, READMEs | nothing (no build) |
| move or rename, no logic | `cargo check -p <crate>`, then `cargo test -p <crate>` once |
| logic in one crate | `cargo check -p` while editing; `cargo test -p <crate>` (filter by test name when only some tests are relevant) and `cargo clippy -p <crate>` once at the end |
| shader or look (`dbb-glass` shaders, params) | the above plus one `glass-lab` run of the affected mode; PNG hashes only when the brief says the output must not change |
| performance-relevant | one before and one after measurement, same command |
| milestone (coordinator asks) | full suite: workspace test and clippy, PNG check, desktop self-tests |

- Run each expensive check (GPU tests, PNG renders, bench, desktop gates) at most once per task, and only if the change
  can affect it. Do not re-measure numbers the change cannot move: cite the earlier result and its commit.
- No `cargo clean` and no rebuilding "to be sure". If a result looks stale, touch the changed file.
- Desktop and gate runs: the shortest run that answers the question (fewest runs and cycles). When a gate clearly
  fails, stop and report; do not repeat it hoping for a pass.

### Debugging

- Time-box it: after two failed attempts at a root cause, stop, report what was ruled out and propose options.

### Reporting

- Short: what changed (files), the check lines that matter, open issues and decisions needed. Do not restate the brief.
- Update only the doc section the change makes wrong. No history paragraphs unless asked.

### Coordinating agents

- Keep briefs short: point to the doc section instead of repeating it.
- Run independent work in parallel; give each agent disjoint files.
- Commit per finished task with `git commit -- <paths>` (add new files first), so parallel work never mixes.
