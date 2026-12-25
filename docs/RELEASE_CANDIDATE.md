# From release candidate to 1.0.0

## Before the first candidate: the owner's part

1. **komac**, for submitting 1.0.0 to winget from your PC. Run `winget install RussellBanks.Komac`. [Create a classic token](https://github.com/settings/tokens/new?scopes=public_repo&description=komac) with only `public_repo`, then store it on the PC with `komac token update`. Nothing goes into the repository.
2. **One measurement**, on the candidate's code. Quit Wyndow, let the PC settle for a minute, then run `pwsh tools/perf.ps1 -Only open-close` in the checkout and keep your hands off the keyboard and mouse. It builds for a minute or two and measures for about 15 seconds. Then start Wyndow again. On 2026-12-25, before the candidate, three runs gave a p99 of 14.8, 3.4 and 0.7 ms against the budget of 5, and medians of 0.54, 0.45 and 0.37 ms.

Candidates do not go to winget, so step 1 can wait until 1.0.0.

## Cut a candidate

1. The 1.0.0 pull request is merged and `CI` and `Perf budgets` are green on `main`.
2. Set `version = "1.0.0-rc.1"` in `Cargo.toml`, run `cargo build`, commit, and push `main`.
3. `git tag v1.0.0-rc.1`, then `git push origin v1.0.0-rc.1`. The workflow tests the installer and publishes a pre-release. winget is not involved.

## Install it

Download `wyndow-1.0.0-rc.1-x64-setup.exe` from the [releases page](https://github.com/fmgoliveira/wyndow/releases) and run it over the installed version. It stops Wyndow and starts it again. `wyndow --version | Out-String` should say `1.0.0-rc.1`.

From 0.2.0 the workspaces are flattened one last time: that version did not record them.

## Once, on the first day (about 5 minutes)

Tests cover these too; this is the check on real monitors and apps.

1. With windows on three workspaces, end `wyndow.exe` in Task Manager and start it again. Every window is back on its workspace.
2. Break the config (delete a quote), then restart Wyndow. It runs, and a toast names the error. Undo it, and the toast goes.
3. Turn on Start with Windows and restart the PC.

## Then just use it, for two weeks

Work as usual, including at least a few docks and undocks, sleeps, and monitors with different scaling. There is nothing to log by hand. If something goes wrong, note the time and one line about it.

Once a week run `pwsh scripts/rc-report.ps1` and post its output. It reads the log and the process; it changes nothing.

| Sign | What it means |
|---|---|
| A window is lost, or `wyndow recover` was needed | Stops 1.0.0 |
| A panic in the report, or Wyndow is gone | Stops 1.0.0 |
| Windows on the wrong workspace after a restart, dock or sleep | Stops 1.0.0 |
| Shortcuts stop working, or a launcher opens on releasing Win | Stops 1.0.0 |
| Memory above 12 MB when idle, or handles growing from week to week | Stops 1.0.0 |
| One app tiles badly | Fix with a rule if there is one; does not stop it |
| Something looks wrong but recovers by itself | Judge it; usually 1.0.1 |

## Another candidate or 1.0.0

- A fix that changes the program means `rc.2`, and **one more week** from there. A fix in the documents does not.
- Release 1.0.0 when two weeks have passed since `rc.1`, one week since the last candidate, nothing in the table stops it, and the measurement above is within 5 ms. If it is over, run it twice more: once over out of three is a busy PC, twice is a bug to look into.
- Then set the version to `1.0.0`, date the changelog, tag `v1.0.0`, wait for the Release workflow, and run `.\scripts\winget-submit.ps1`. Follow the pull request it opens: the first one is reviewed by hand and asks for Microsoft's contributor agreement. Add `winget install fmgoliveira.Wyndow` to the README once it is merged.
