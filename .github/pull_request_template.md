## What and why

<!-- What this changes and why. Link the issue: "Closes #123". -->

## How it looks

<!-- For anything visible (animations, overlays, borders): a short clip, before and after. Write "n/a" otherwise. -->

## Resource budget

<!-- For runtime changes: idle private working set, idle wakeups/s and the latency numbers from `wyndow-bench` (T15). Before T15 exists, Task Manager "Memory (private working set)" after 60 s idle. Write "n/a" for docs or tooling. -->

## Checklist

- [ ] `cargo fmt --check`, `cargo clippy --workspace -- -D warnings` and `cargo test --workspace` pass
- [ ] Unit tests for new pure logic
- [ ] Colours, sizes and timings come from `docs/design/tokens.yaml`
- [ ] New config keys are in the types, the JSON schema and `docs/CONFIG.md`
- [ ] Every acceptance criterion of the issue is checked off below
- [ ] Docs updated where behaviour changed
