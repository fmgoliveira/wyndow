# The 1.x promise

From 1.1.0, the first stable release, what you build on Wyndow keeps working until 2.0. Wyndow is a personal project: this is an intention, not a warranty.

## Will not break in 1.x

- **Config keys** and the meaning of their values ([reference](CONFIG_REFERENCE.md)).
- **Commands** and their arguments.
- **Command line subcommands**: `command`, `query`, `subscribe`, `debug window`, `recover`, `schema`, `--version`, and the `--config` and `--verbose` options.
- **Named pipe** requests, replies and events ([IPC](IPC.md)).
- **WebSocket fields** served to GlazeWM clients ([IPC](IPC.md#glazewm-compatible-websocket)).
- **The config's path**: `%USERPROFILE%\.config\wyndow\config.yaml`.

"Not break" means not removed, not renamed, no other meaning and no other type. New keys, commands, fields, events and enum values may appear, so **clients must ignore what they do not know**.

## Deprecation

A key or command that is to be dropped keeps working for the rest of 1.x, with a warning that names its replacement. It goes in 2.0.

## May change in any version

- Default values that only affect looks or timing (`theme`, `animations`). Each change is noted in the [changelog](../CHANGELOG.md).
- Log text.
- The output of `wyndow debug window`.
- `restore.bin`, `session.bin` and the copy of the last good config.
- The `bench` build feature.

## Not promised

- Compatibility with every GlazeWM version. GlazeWM 3 configs are the target.
- Behaviour that depends on undocumented Windows interfaces ([D21](DECISIONS.md)), after a Windows update.

## How it is checked

[`stability-1.txt`](stability-1.txt) lists every config key with its type, an example of every command and argument, and every query and event. A [test](../crates/wyndow-core/tests/stability.rs) fails when a line no longer holds, and when something new is missing from the list.
