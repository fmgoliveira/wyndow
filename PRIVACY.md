# Privacy policy

Effective 2 January 2027. This policy covers every released version of Wyndow, the tiling window manager published at [github.com/fmgoliveira/wyndow](https://github.com/fmgoliveira/wyndow).

**In short:** Wyndow has no telemetry, no analytics, no accounts and no update check. It makes no connections to the internet, and its developer receives nothing from your PC. What it stores stays in files on your PC, which you can read and delete.

## What Wyndow reads

To tile windows and run your shortcuts, Wyndow reads, while it runs:

- **Window metadata:** each window's title, class, program name, process id, position, size, style and state. Titles can contain personal information, such as the name of a document or a web page. They are used for your window rules and given to the local programs described under [Network and local connections](#network-and-local-connections).
- **Monitors:** their names, device ids, sizes and positions.
- **Input:** keys and mouse input, matched against your keybindings, the cursor's position and, if you turn gestures on, touchpad contacts. What you type is not logged, stored or sent.
- **Its config file,** and a GlazeWM config if it finds one on its first run, which it copies.

Animations and previews show live pictures of windows that Windows itself draws. Wyndow does not capture, store or send what is in them.

## What Wyndow stores

Everything is on your PC, under your own Windows account:

| Where | What |
|---|---|
| `%LOCALAPPDATA%\wyndow\wyndow.log` and `wyndow.log.1` | The log, described below |
| `%LOCALAPPDATA%\wyndow\restore.bin` | Window handles, process ids and positions, to put windows back after a crash |
| `%LOCALAPPDATA%\wyndow\session.bin` | Which window was on which workspace, as handles, process ids and hashes of names. It holds no titles. Written from version 1.0 on |
| `%LOCALAPPDATA%\wyndow\last-good-*.yaml` | A copy of the last config that loaded. Written from version 1.0 on |
| `%USERPROFILE%\.config\wyndow` | Your config, unless you keep it elsewhere |
| The registry's `Run` key of your account | The path of `wyndow.exe`, only if you turn on **Start with Windows** |

## The log

- **Normally,** the log has starts and exits, config reloads, warnings and errors. These can include file paths (which may contain your Windows user name), parts of your config and the names of programs that run as administrator. It does not have window titles.
- **With `--verbose`,** it also has debugging details. These include the title, class and program name of each window when Wyndow starts to manage it. This applies only to a run that you start with `--verbose`, and is off by default.
- **Rotation:** when `wyndow.log` reaches 1 MB, it is renamed to `wyndow.log.1`, which replaces the earlier one. The two files together take about 2 MB at most.
- **Retention:** there is no time limit. Entries stay until rotation replaces them or you delete the files. Titles logged by a `--verbose` run also stay until then.

The log is never sent anywhere. If you attach it to a bug report, check it for titles and paths first: GitHub issues are public.

## Network and local connections

Wyndow sends nothing over the internet. It answers other programs on the same PC, such as a status bar, in two ways:

- **A named pipe,** `\\.\pipe\wyndow`, open only to your Windows account on this PC. `ipc.pipe: false` in the config turns it off.
- **A WebSocket** on `127.0.0.1:6123`, which other computers cannot reach. It refuses requests from web pages, but any program on your PC can connect to it. `ipc.glazewm_compat: false` turns it off.

Programs that connect can read window metadata, titles included. What they, and the programs that your config starts, do with data is up to them and their own policies. Downloading Wyndow from GitHub or with winget is covered by [GitHub's](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement) and [Microsoft's](https://privacy.microsoft.com/privacystatement) policies.

## Your choices, deletion and uninstalling

- Start Wyndow without `--verbose` to keep titles out of the log.
- `general.restore_workspaces: false` clears the workspace record and stops writing it (version 1.0 and later).
- To delete the log and the records, exit Wyndow from its tray icon and delete the folder `%LOCALAPPDATA%\wyndow`. It is made again the next time Wyndow starts.
- **Uninstalling** removes the program, its `PATH` entry and its Start with Windows setting. It **does not** remove `%LOCALAPPDATA%\wyndow` or `%USERPROFILE%\.config\wyndow`. Delete both folders to remove everything.

## Changes and contact

Changes to this policy are published on this page, and its [history](https://github.com/fmgoliveira/wyndow/commits/main/PRIVACY.md) shows each one. For questions, [open an issue](https://github.com/fmgoliveira/wyndow/issues), which is public. To report a security problem, see [SECURITY.md](SECURITY.md).
