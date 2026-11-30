# Wyndow

A tiling window manager for Windows 11, written in Rust. It reads your GlazeWM config, places new windows where the cursor is, and animates what it does, while trying to use as little memory and CPU as possible.

Wyndow started as a replacement for GlazeWM on its author's own PC. It is young: read [Known limitations](#known-limitations) before relying on it.

## Features

- **No layout modes.** A new window splits the tile under the cursor, Hyprland dwindle style. Drag a tiled window by its title bar to re-insert it somewhere else.
- **Scrolling workspaces.** Any workspace can switch to a strip of columns, and each monitor scrolls on its own.
- **Animations** for opening, closing, moving, resizing, workspace switches, scrolling and focus, each with its own curve or spring. Windows are animated through live DWM thumbnails.
- **GlazeWM compatible.** A GlazeWM 3 `config.yaml` loads as it is: workspaces, keybindings, binding modes, window rules and effects.
- **Scratchpads**, floating and ignore rules, presel, equalize and rotate.
- **Live reload.** Save the config and it applies. A file with a mistake keeps the old config and tells you.
- **Scriptable** through a command line client and a [named pipe](docs/IPC.md).
- **Small.** One process, no async runtime, no polling. The [budgets](docs/ARCHITECTURE.md#budgets) for memory, CPU and latency are checked in CI.

There is **no built-in bar**. For bars, Wyndow serves a [subset of GlazeWM's WebSocket IPC](docs/IPC.md#glazewm-compatible-websocket), enough for [Nutch](https://github.com/fmgoliveira/nutch).

## Requirements

- Windows 11 23H2 or later, x64.
- GlazeWM and komorebi must not be running: they manage the same windows, and GlazeWM uses the same port (6123).

## Install

No release has been published yet, so for now [build from source](#build-from-source).

Releases come as an installer on the [releases page](https://github.com/fmgoliveira/wyndow/releases). It installs for your user only, needs no administrator rights, adds a Start menu entry and, unless you untick it, puts `wyndow` on your `PATH`. The installer is not signed, so Windows SmartScreen may warn about it: choose **More info**, then **Run anyway**. Each release lists the installer's SHA-256 if you want to check the download.

## First run

Wyndow reads `%USERPROFILE%\.config\wyndow\config.yaml`.

- **Coming from GlazeWM:** quit GlazeWM and start Wyndow. On the first start it copies `%USERPROFILE%\.glzr\glazewm\config.yaml` to its own path. GlazeWM's file is never written to.
- **Starting fresh:** there are **no built-in keybindings**, so put a config in place first. This fetches the [example config](docs/examples/config.yaml):

  ```powershell
  New-Item -ItemType Directory -Force "$env:USERPROFILE\.config\wyndow" | Out-Null
  Invoke-WebRequest https://raw.githubusercontent.com/fmgoliveira/wyndow/main/docs/examples/config.yaml -OutFile "$env:USERPROFILE\.config\wyndow\config.yaml"
  ```

The installer also puts the example config in `%LOCALAPPDATA%\Programs\Wyndow\config.example.yaml`.

Then run `wyndow`. It has no window of its own, only a tray icon whose menu reloads the config, opens it, pauses Wyndow, sets **Start with Windows** (off by default) and exits.

With the example config:

| Keys | Action |
|---|---|
| `Win` + arrows | Move the window |
| `Win` + `Shift` + arrows | Move the focus |
| `Win` + `1`…`9` | Show a workspace |
| `Win` + `Shift` + `1`…`9` | Send the window to a workspace |
| `Win` + `Shift` + `Space`, `Win` + `T` | Float, tile |
| `Win` + `F`, `Win` + `M` | Fullscreen, minimize |
| `Win` + `Ctrl` + `R` | Resize mode (arrows or `HJKL`, `Esc` to leave) |
| `Win` + `Shift` + `Q` | Close the window |
| `Win` + `Shift` + `P` | Pause |
| `Win` + `Shift` + `E` | Exit Wyndow |

## Configuration

- [Configuration reference](docs/CONFIG_REFERENCE.md): every key, its default and an example, and every command.
- [JSON Schema](docs/config.schema.json): for completion in your editor. The example config already points to it.
- `--config <path>` or the `WYNDOW_CONFIG` variable use another file.

## Command line

```
wyndow [--config <path>] [--verbose]
wyndow command <command...>      # wyndow command focus --direction left
wyndow query <monitors|workspaces|windows|focused|binding_modes|config_path>
wyndow subscribe <event...>
wyndow debug window [--hwnd <n>] # why a window is or is not managed
wyndow recover                   # show windows left hidden by a killed instance
wyndow schema                    # print the config's JSON Schema
```

`wyndow.exe` has no console of its own, so PowerShell only waits for its output when it is used: `wyndow query windows | Out-String`. The protocol is in [docs/IPC.md](docs/IPC.md).

## Troubleshooting

- **The log** is `%LOCALAPPDATA%\wyndow\wyndow.log`. Start with `--verbose` for more.
- **A window is not tiled, or tiles badly:** put the cursor over it and run `wyndow debug window | Out-String`. The reply names the rule or reason.
- **Windows are missing after Wyndow was killed:** run `wyndow recover`. Starting Wyndow again does the same.
- **A launcher bound to the Windows key misbehaves** (for example `Win`+arrow opens it): start it after Wyndow, for example from `general.startup_commands`, so that its keyboard hook comes first.
- **Bars do not connect:** port 6123 is taken, usually by GlazeWM. Quit it and restart Wyndow.

## Known limitations

- **Windows running as administrator are not managed.** Wyndow runs without elevation and Windows does not let it move them. They are left alone and logged once. Whether to offer an elevated start is not decided.
- **One performance budget is not met:** the time from a window appearing to it being tiled has a 99th percentile of about 6 ms on the CI runner, over the 5 ms budget, so the *Perf budgets* workflow is currently red.
- **Limited hardware testing.** Wyndow is developed and measured mainly on one laptop. Unusual multi-monitor and mixed-scaling setups are the likeliest place for bugs.
- **The GlazeWM IPC is a subset.** Only what Nutch uses is served; other GlazeWM clients, such as full-featured bars, may not work.
- **Config differences from GlazeWM:** windows are always hidden by cloaking (`hide_method: hide` is treated as `cloak`), and a `regex` that is not a valid regular expression never matches. Regexes are ASCII-only for classes such as `\w`.
- **Some apps are not animated:** UWP apps such as Settings move without animation.
- **Cloaking uses an undocumented Windows interface**, as GlazeWM does, so a Windows update can break it.

## Build from source

You need [rustup](https://rustup.rs) and the Visual Studio Build Tools with the C++ workload. The Rust version is pinned in `rust-toolchain.toml` and installed on first use.

```powershell
git clone https://github.com/fmgoliveira/wyndow
```

```powershell
cd wyndow
```

```powershell
cargo build --release -p wyndow
```

The program is `target\release\wyndow.exe`, a single file you can copy anywhere. [docs/RELEASING.md](docs/RELEASING.md#installer) says how to build the installer.

## Uninstall

Installed with the installer: uninstall **Wyndow** from Settings, Apps. It exits Wyndow and removes the program, its `PATH` entry and its Start with Windows setting.

Built from source: turn off **Start with Windows** in the tray menu, choose **Exit**, then delete `wyndow.exe`.

Either way the config stays in `%USERPROFILE%\.config\wyndow` and the log in `%LOCALAPPDATA%\wyndow`.

## License

[MIT](LICENSE).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) and, for vulnerabilities, [SECURITY.md](SECURITY.md). The design is written down: [decisions](docs/DECISIONS.md), [architecture](docs/ARCHITECTURE.md), [visual design](docs/DESIGN.md).
