# Contributing to Wyndow

Bug reports and small fixes are welcome. For anything that changes behaviour, look, timing, config keys, commands, IPC messages or dependencies, **open an issue first**: these are decided by the maintainer and recorded in [docs/DECISIONS.md](docs/DECISIONS.md).

## Reporting a bug

Include your Windows version, monitors and scaling, the app involved, and what you did. For a window that is not tiled or tiles badly, add the output of `wyndow debug window | Out-String` with the cursor over it. The log is `%LOCALAPPDATA%\wyndow\wyndow.log`; run with `--verbose` to get more. Check both for window titles you would rather not share.

## Setting up

You need Windows 11, [rustup](https://rustup.rs) and the Visual Studio Build Tools with the C++ workload. The toolchain is pinned in `rust-toolchain.toml`.

```
cargo build --release
cargo run -p wyndow -- --config docs/examples/config.yaml
cargo test --workspace
cargo fmt --check
cargo clippy --workspace -- -D warnings
cargo bench -p wyndow-core            # layout benchmarks
cargo run -p wyndow-bench --release   # performance harness; moves windows on your screen
```

Quit GlazeWM, komorebi and any other Wyndow before running it.

## Rules

- **The resource budget is a feature.** A change to runtime code states its measured numbers and keeps the [budgets](docs/ARCHITECTURE.md#budgets).
- **No polling.** Every wait is on a kernel object, and threads block when there is no work.
- **No allocation on hot paths**: the input hook, the WinEvent callback, layout and the per-frame animation step.
- **`unsafe` only in `wyndow-platform`**, each block with a `// SAFETY:` comment.
- **No new dependencies** beyond those listed in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#crates) without discussing them.
- **Never leave windows hidden.** Code that cloaks, hides or moves a window goes through the restore guard.
- Colours, sizes and timings come from [docs/design/tokens.yaml](docs/design/tokens.yaml).
- A new config option goes into the Rust types, `docs/config.schema.json`, `docs/CONFIG.md` and `docs/CONFIG_REFERENCE.md` together. Regenerate the schema with `cargo run -p wyndow -- schema > docs/config.schema.json`.
- `docs/reference/glazewm-config.yaml` must keep loading.

## The documents

| File | What it holds |
|---|---|
| [docs/DECISIONS.md](docs/DECISIONS.md) | What is decided and what is open |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Threads, modules, data flow, Windows APIs, budgets |
| [docs/DESIGN.md](docs/DESIGN.md) | Visual and motion design |
| [docs/CONFIG.md](docs/CONFIG.md), [docs/CONFIG_REFERENCE.md](docs/CONFIG_REFERENCE.md) | Config design notes and reference |
| [docs/IPC.md](docs/IPC.md) | Named pipe and WebSocket protocols |
| [docs/research/](docs/research/) | Measurements behind the animation and hook choices |
| [tasks/](tasks/) | The specs Wyndow was built from |

`CLAUDE.md` holds the working rules for AI coding agents.
