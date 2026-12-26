# From release candidate to release

Version 1.1.0 is the first stable release. `1.0.0` was published only as a candidate, `v1.0.0-rc.1`; the owner decided on 2026-12-26 to put the 1.1 features in as well, and to release on the day the candidate passes their check.

## Cut a candidate

1. The pull request is merged and `CI` and `Perf budgets` are green on `main`.
2. `Cargo.toml` says `version = "1.1.0-rc.1"`.
3. `git tag v1.1.0-rc.1`, then `git push origin v1.1.0-rc.1`. The workflow tests the installer and publishes a pre-release. winget is not involved.

## Install it

Download `wyndow-1.1.0-rc.1-x64-setup.exe` from the [releases page](https://github.com/fmgoliveira/wyndow/releases) and run it over the installed version. It stops Wyndow and starts it again. `wyndow --version | Out-String` should say `1.1.0-rc.1`.

## Check it

Tests cover these too; this is the check on real monitors, apps and fingers.

1. **Overview:** open it, click a window on another workspace, open it again and drag a window to another workspace. `Esc` closes it.
2. **Sticky:** float a window, run `toggle-sticky`, change workspace. It stays, on top.
3. **Monitor names:** set `bind_to_monitor` of one workspace to a name from `wyndow query monitors | Out-String`, or to `internal` with the laptop's screen on. Then disconnect that monitor and connect it again.
4. **Gestures:** set `gestures: { enabled: true }` and Windows' three- and four-finger swipes to Nothing. The swipes start promptly.
5. **Restart:** with windows on three workspaces, end `wyndow.exe` in Task Manager and start it again. Every window is back on its workspace.

`pwsh scripts/rc-report.ps1` reads the log and the process for errors and memory; it changes nothing.

| Sign | What it means |
|---|---|
| A window is lost, or `wyndow recover` was needed | Stops the release |
| A panic in the report, or Wyndow is gone | Stops the release |
| Windows on the wrong workspace after a restart, dock or sleep | Stops the release |
| Shortcuts stop working, or a launcher opens on releasing Win | Stops the release |
| Memory above 12 MB when idle | Stops the release |
| One app tiles badly | Fix with a rule if there is one; does not stop it |
| Something looks wrong but recovers by itself | Judge it; usually the next patch release |

## Release

A fix that changes the program means another candidate. Otherwise, when the owner says so: set the version without `-rc.1`, date the changelog, tag it, and wait for the Release workflow.

To submit it to winget from your PC, install komac with `winget install RussellBanks.Komac`, [create a classic token](https://github.com/settings/tokens/new?scopes=public_repo&description=komac) with only `public_repo`, store it with `komac token update`, and run `.\scripts\winget-submit.ps1`. Follow the pull request it opens: the first one is reviewed by hand and asks for Microsoft's contributor agreement. Add `winget install fmgoliveira.Wyndow` to the README once it is merged.
