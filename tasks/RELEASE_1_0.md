# Plan for 1.0.0

Six fixes (T42 to T47), one pull request, then a release candidate ([docs/RELEASE_CANDIDATE.md](../docs/RELEASE_CANDIDATE.md)). T48 to T51 are later features and not part of this.

| Task | What | Wave | Starts from |
|---|---|---|---|
| T46 | Performance gate | 1 | integration branch |
| T45 | Release setup | 1 | integration branch |
| T43 | Visible startup failures | 1 | integration branch |
| T42 | Workspaces survive a restart | 1 | integration branch |
| T44 | First run | 2 | integration branch with T43 merged |
| T47 | Stability promise, README, changelog | 3 | integration branch with all others merged |

## Branches

- **Integration branch:** `claude/project-thread-6g0306`. It holds these specs. Only its owner (the planning thread) pushes to it.
- Each task: `git fetch origin claude/project-thread-6g0306`, reset your own branch to it before the first commit, work, push **your own** branch. Do not open a pull request. Report the branch and commit to the planning thread.
- **Merge order:** T46, T45, T43, T42, T44, T47. A task that finishes early waits; the owner merges in this order and resolves conflicts.
- When T47 is merged and CI is green, the owner opens the one pull request to `main`.

## Who edits what

| File | Owner | Others |
|---|---|---|
| `README.md`, `CHANGELOG.md` | T47 | Do not touch. Put the sentence you need in your report |
| `docs/DECISIONS.md` | integration owner | Do not touch. The rows are already there when you start |
| `crates/wyndow/src/main.rs` | T43: `load_config`, `fail`, `run` up to `Core::new`. T45: `main`'s match and `USAGE`. T42: opening the session and passing it to `Core` | Keep to your part |
| `crates/wyndow/src/core.rs` | T42: `adopt_existing`, end of `apply`. T43: toasts, `reload_config` | Keep to your part |
| `crates/wyndow-core/src/config/{raw,mod}.rs`, `docs/config.schema.json` | T42 only | No other task adds a key |
| `crates/wyndow-bench/`, `perf.yml`, `tools/perf.ps1` | T46 | T42 adds one new file and its registration |
| `.github/workflows/release.yml`, `packaging/`, `docs/RELEASING.md` | T45 | |
| `docs/CONFIG.md`, `docs/CONFIG_REFERENCE.md` | the task that changes the behaviour | One paragraph each |

## Where each check runs

| Check | Linux container | Windows CI | Francisco's PC |
|---|---|---|---|
| `cargo test -p wyndow-core`, `cargo fmt --check` | yes | yes | |
| `cargo clippy --workspace --target x86_64-pc-windows-msvc -- -D warnings` (`rustup target add` it first; checks, does not link) | yes | yes | |
| Platform tests, desktop tests, binary size | no | yes | |
| `wyndow-bench` behaviour scenarios and budgets | no | yes (`Perf budgets`) | |
| Install, upgrade, uninstall (T45's script) | no | yes | |
| Shown-to-tiled p99 on real hardware (T46) | no | no, too noisy | yes, once, about 5 minutes |
| How the startup toast and first run look | no | screenshot only | glance during the release candidate |

CI normally runs only on `main` and on pull requests. On the integration branch `ci.yml` and `perf.yml` also run on `claude/**` pushes, so each task branch gets Windows CI. The owner removes that before the pull request is merged.

No task may ask Francisco to test anything by hand. If something cannot be automated, say so in the report.

## Rules for every task

- `CLAUDE.md` applies. The spec is the scope: propose anything else in the report.
- A question that changes behaviour goes to the planning thread before the code is written.
- Do not disable, skip or loosen a test to get green.
- Report: branch, commit, what each acceptance criterion was checked with, measured budgets for runtime changes, and the sentences for README and changelog.
