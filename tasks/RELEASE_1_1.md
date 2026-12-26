# Plan for 1.1

Four features, built one after the other, in one pull request (owner, 2026-12-26). It stays unmerged until 1.0.0 is out and the owner says so: `main` is under release-candidate testing until 2027-01-08 at the earliest.

| Order | Task | Issue | What |
|---|---|---|---|
| 1 | T48 | #39 | Interactive overview |
| 2 | T49 | #40 | Sticky floating windows |
| 3 | T50 | #41 | Bind workspaces to monitors by name |
| 4 | T51 | #42 | Touchpad gestures: the spike, and the feature only after a go |
| 5 | T52 | #44 | Touchpad gestures: the feature (approved by the owner, 2026-12-26) |

## Branches

- **Integration branch:** `claude/project-thread-6g0306`. Only its owner (the planning thread) pushes to it.
- Each task: `git fetch origin claude/project-thread-6g0306`, reset your own branch to it before the first commit, work, push **your own** branch. Do not open a pull request. Report the branch and commit to the planning thread, which reviews and merges it. The next task starts after that.
- A bug in the release candidate is fixed on `main` first, on its own. The owner then merges `main` into the integration branch.

## Who edits what

The tasks run one at a time, so each one edits every file it needs, `README.md` included.

- `CHANGELOG.md`: add to the section `## 1.1.0 (unreleased)`. Leave the 1.0.0 section alone.
- `docs/DECISIONS.md`: the owner's answers to T49, T50 and T51 are recorded before those tasks start. T48 records its own.
- `docs/stability-1.txt`: additions only. Nothing listed may change or go (`docs/STABILITY.md`).
- The version in `Cargo.toml` does not change.

## Where each check runs

As in [RELEASE_1_0.md](RELEASE_1_0.md#where-each-check-runs). While the tasks were built, `ci.yml` and `perf.yml` also ran on `claude/**` pushes; that ended with the pull request.

What needs the owner's PC, and nothing else does:

| Task | What | His time |
|---|---|---|
| T50 | `wyndow query monitors` shows the names of his monitors | One command |
| T51 | Recording swipes and measuring CPU, with one script that says what to do on the screen | About 5 minutes, once |

## Rules for every task

- `CLAUDE.md` applies. The spec is the scope: propose anything else in the report.
- A question that changes behaviour goes to the planning thread before the code is written.
- Do not disable, skip or loosen a test or a budget to get green.
- Report: branch, commit, what each acceptance criterion was checked with, what was not verified, and measured budgets.

## T51

The spike changes nothing outside `crates/spike-touchpad` and the documents. The owner's session on his laptop is one program that:
1. checks that the touchpad reports as a precision touchpad, and stops if not;
2. says on the screen what to do next, and counts down;
3. measures CPU with one finger moving for 60 seconds, without and then with the registration;
4. records about two minutes of three- and four-finger swipes;
5. writes one results file, without window titles or keys.

It is built and tried with synthetic reports before he is asked. If the limit in T51 is not met, the planning thread brings him the numbers and the feature is not built.
