# Security

## Reporting a vulnerability

Please do not open a public issue. Use **Report a vulnerability** on the repository's [Security tab](https://github.com/fmgoliveira/wyndow/security). Only the latest version gets fixes.

## What Wyndow can do on your PC

- It installs a low-level keyboard hook to run your keybindings. Keys are matched against the config and are not stored or sent anywhere.
- It runs as your user, without elevation.
- Its named pipe, `\\.\pipe\wyndow`, accepts the current user on this PC only.
- Its WebSocket listens on `127.0.0.1:6123` only and refuses browsers (any request with an `Origin` header). Any local program can still connect to it, and commands include `shell-exec`. If you do not use a bar, turn it off with `ipc.glazewm_compat: false`.
- The config can start programs (`shell-exec`), so treat a config from someone else like a script.
