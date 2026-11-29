# Working on Wyndow

Wyndow is a tiling window manager for Windows 11 that replaces GlazeWM. Its priorities are, in order: lowest possible RAM and CPU, correct tiling for every app, layout-free tiling driven by the cursor, and rich animations. Read these before any task:

1. `docs/DECISIONS.md`: what is decided and what is still open. Never contradict a **Decided** row. Never implement a **Pending** row: ask.
2. `docs/ARCHITECTURE.md`: threads, modules, data flow, Windows APIs per feature, and the **budgets**.
3. `docs/DESIGN.md` and `docs/design/tokens.yaml`: every colour, size, curve and duration. Do not hard-code values that exist as tokens.
4. `docs/CONFIG.md`: the config schema. A new option goes into the Rust types, the generated JSON schema and this doc in the same PR.
5. `docs/reference/glazewm-config.yaml`: the owner's real GlazeWM config. It must keep loading (T07 has a test for it).
6. `tasks/`: every task spec. Each `tasks/Txx.md` has a matching GitHub issue titled `Txx · ...`.

## Rules

- **Ask, don't invent.** If the issue, the docs or the code do not answer a question that changes behaviour, look, timing, config keys, commands, IPC messages or dependencies: stop and ask in the issue. Write a comment that starts with `QUESTION:`, add the `needs-decision` label, and keep working on the parts that do not depend on it. Private helper names, file layout inside a module and test structure are yours to choose.
- **Resource budget is a feature.** Every PR that touches runtime code states the measured numbers listed in the PR template. A PR that breaks a budget in `docs/ARCHITECTURE.md#budgets` is not done.
- **No polling.** Every wait is on a kernel object: window messages, channels, waitable timers, overlapped I/O, directory change notifications. No `sleep` loops, no `PeekMessage` spin, no periodic timers. If the event API named in the issue does not work, ask before falling back.
- **No work when idle.** Threads block. The Animator thread and the GPU devices exist only while animating and for `perf.device_idle_release` after.
- **No allocation on hot paths** (input hook, WinEvent callback, layout, per-frame animation step) unless the issue allows it.
- **`unsafe` lives in `platform`.** Every other module is safe Rust. Each `unsafe` block has a `// SAFETY:` comment.
- **No new heavy dependencies** (an async runtime such as tokio, a GUI toolkit, a WebView, serde_json alternatives, anything that adds a thread) without asking. Allowed without asking: the crates listed in `docs/ARCHITECTURE.md#crates`.
- **Scope.** Do only what the issue lists under "In scope". Write anything else you find as a new-issue proposal in a comment.
- **Never leave windows hidden.** Any code that cloaks, hides or moves a window off its rect must go through `platform::cloak` / the restore guard (T14), so a crash or exit puts every window back.
- **Done means:** builds on `windows-latest` CI; `cargo fmt --check` and `cargo clippy --workspace -- -D warnings` are clean; unit tests cover the pure logic; every acceptance criterion of the issue is checked off in the PR description; the docs say what the code does.

## Commands

```
cargo build --release
cargo run -p wyndow -- --config docs/examples/config.yaml
cargo run -p wyndow -- command focus --direction left     # CLI client, once T13 exists
cargo test --workspace
cargo bench -p wyndow-core                                 # layout benchmarks, once T09 exists
cargo run -p wyndow-bench --release                        # perf harness, once T15 exists
```

Run Wyndow only when GlazeWM and komorebi are not running: both manage the same windows, and Wyndow's WebSocket uses GlazeWM's port 6123.
