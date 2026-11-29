# T03 · Idle cost of hooks and the cloak API

Measured on 2026-11-29 with `crates/spike-hooks` (throwaway), on Windows 11 26H2 build 26300.10075 (Core Ultra 7 155H), GlazeWM and komorebi not running.

## Method

One process, run once per scenario, with:

- a thread holding a `WH_KEYBOARD_LL` hook (it only counts; no key is read);
- two threads, each with out-of-context `SetWinEventHook`s for the events in `ARCHITECTURE.md#windows-apis-per-feature`. Both receive the same events. One forwards everything to a consumer thread standing in for Core; the other first drops `EVENT_OBJECT_LOCATIONCHANGE` unless `idObject == OBJID_WINDOW` and the window is top-level.

Wakeups are context switches of each thread (`NtQuerySystemInformation`); CPU is `QueryThreadCycleTime`. Idle and video ran for 10 minutes. **Typing and mouse ran for 2 minutes each, not the 10 the task asks**, with real input; the owner could not type for 10 minutes.

## Wakeups per second

| Thread | Idle | Typing | Mouse moving | Video in browser |
|---|---|---|---|---|
| Keyboard hook | 0.000 | 63.1 | 0.000 | 0.000 |
| WinEvent hook, no filter | 0.437 | 174.2 | 2784 | 0.265 |
| WinEvent hook, filter | 0.470 | 175.3 | 2781 | 0.292 |
| Core stand-in, no filter | 0.157 | 71.1 | 1018 | 0.110 |
| Core stand-in, filter | 0.152 | 58.5 | 31.4 | 0.107 |

| Events per second | Idle | Typing | Mouse moving | Video |
|---|---|---|---|---|
| Keyboard callbacks | 0 | 24.7 | 0 | 0 |
| WinEvent callbacks | 0.152 | 62.3 | 926 | 0.097 |
| Passed on by the filter | 0.148 | 50.0 | 28.6 | 0.093 |

| CPU, % of one core | Idle | Typing | Mouse moving | Video |
|---|---|---|---|---|
| Keyboard hook | 0.000 | 0.095 | 0.000 | 0.000 |
| WinEvent hook, no filter | 0.001 | 0.125 | 1.250 | 0.000 |
| Core stand-in, no filter | 0.000 | 0.047 | 0.515 | 0.000 |
| Core stand-in, filter | 0.000 | 0.041 | 0.018 | 0.000 |

### WPR cross-check

A WPR CPU trace covered the idle run. Counting `CSwitch` events into the same five threads (`spike-hooks etl`) gave 0.000, 0.437, 0.470, 0.157 and 0.152 wakeups/s, identical to the in-process counters.

## Findings

1. **The keyboard hook costs nothing when no key is pressed.** About 2.6 wakeups per callback while typing.
2. **The `LOCATIONCHANGE` filter does not reduce the hook thread's wakeups**: out-of-context events are delivered before the callback can reject them. It does protect Core: 1018 to 31 wakeups/s while the mouse moves, 71 to 59 while typing, no real change at idle.
3. **Mouse movement is the expensive case.** `LOCATIONCHANGE` for the cursor (`idObject == OBJID_CURSOR`) arrives about 900 times a second and wakes the hook thread about 2,800 times a second, 1.25 % of a core, for as long as the mouse moves.
4. **Idle is not literally zero.** The WinEvent thread woke 0.44 times a second with no input. The events behind it were window activity of other processes: windows being destroyed, a bar app moving its window, a music player renaming its window, and Explorer's tray. There were about three wakeups per callback; it was not checked that every wakeup belongs to an event.
5. **A video added nothing over idle.** The browser fired no stream of `LOCATIONCHANGE` while it played.

Open for the owner: whether finding 4 is acceptable under the "0 wakeups per second with no input and no window events" budget.

Proposal for T05, not tested: hook `LOCATIONCHANGE` per managed process (`idProcess`) instead of globally, and measure whether that avoids the cursor events of finding 3.

## Cloaking

### Interface

Undocumented shell COM interfaces (D21), as used by GlazeWM:

| Name | GUID |
|---|---|
| `CLSID_ImmersiveShell` (class, used as `IServiceProvider`) | `C2F03A33-21F5-47FA-B4BB-156362A2F239` |
| `IApplicationViewCollection` (also the service id) | `1841C6D7-4F9D-42C0-AF41-8747538F10E5` |
| `IApplicationView` | `372E1D3B-38D3-42E4-A15B-8AB2B178F513` |

### Call sequence

1. `CoInitializeEx(COINIT_APARTMENTTHREADED)`.
2. `CoCreateInstance(CLSID_ImmersiveShell, CLSCTX_ALL)` as `IServiceProvider`.
3. `QueryService(IID_IApplicationViewCollection, IID_IApplicationViewCollection)`.
4. `IApplicationViewCollection::GetViewForHwnd(hwnd, &view)`: vtable slot 6, counting `IUnknown`'s three.
5. `IApplicationView::SetCloak(1, 2)` to cloak, `SetCloak(1, 0)` to uncloak: vtable slot 12.

`DWMWA_CLOAKED` reads 2 (cloaked by the shell) while cloaked and 0 after. GlazeWM re-creates the interfaces and retries once when a call fails, for Explorer restarts. The spike does not.

Source, at commit `5709ad0a`: [`com.rs`](https://github.com/glzr-io/glazewm/blob/5709ad0a3c7c386bbc3e38166a865ffc12937515/packages/wm-platform/src/platform_impl/windows/com.rs) (interfaces) and [`native_window.rs`](https://github.com/glzr-io/glazewm/blob/5709ad0a3c7c386bbc3e38166a865ffc12937515/packages/wm-platform/src/platform_impl/windows/native_window.rs) (`set_cloaked`). GlazeWM is GPL-3.0: take the interface facts, not its code.

### Taskbar and Alt-Tab

Checked by the owner with Notepad and Zen, cloaked from another, non-owning process: **a cloaked window stays in the taskbar and in Alt-Tab.**

So `general.show_all_in_taskbar: true` needs nothing. For `false`, GlazeWM additionally calls `ITaskbarList::DeleteTab` when hiding and `AddTab` when showing ([`platform_sync.rs`](https://github.com/glzr-io/glazewm/blob/5709ad0a3c7c386bbc3e38166a865ffc12937515/packages/wm/src/commands/general/platform_sync.rs)). That was not tried here, nor was cloaking an elevated window.

## Reproduce

```
cargo build --release -p spike-hooks
pwsh crates/spike-hooks/scenarios.ps1
```
