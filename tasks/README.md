# Tasks

Each `Txx.md` has a matching GitHub issue titled `Txx · <title>`. Work them in dependency order. Phase 0 ends with a go/no-go on the animation approach (T02) before Phase 4 starts; Phase 2 is the point where Wyndow can replace GlazeWM day to day.

| # | Task | Phase | Area | Depends on |
|---|---|---|---|---|
| T01 | Scaffold the Cargo workspace and CI | 0 | infra | — |
| T02 | Spike: animation proxy and composition API | 0 | research | T01 |
| T03 | Spike: idle cost of hooks and the cloak API | 0 | research | T01 |
| T04 | Platform: windows, monitors and batched placement | 1 | platform | T01 |
| T05 | Events thread: WinEvent hooks and the shared wait | 1 | platform | T03, T04 |
| T06 | Input thread: keyboard hook, chords and binding modes | 1 | platform | T03, T07 |
| T07 | Config: types, YAML, GlazeWM compatibility and schema | 1 | core | T01 |
| T08 | Model: monitors, workspaces, windows and states | 1 | core | T01 |
| T09 | Layout tree: cursor-directed insert, gaps and benches | 1 | core | T08 |
| T10 | Core loop and window rules: manage, unmanage, startup | 1 | core | T04, T05, T07, T08, T09 |
| T11 | Window commands | 1 | core | T06, T10 |
| T12 | Workspaces and monitors, GlazeWM semantics | 1 | core | T10, T11 |
| T13 | Named-pipe IPC and the CLI client | 1 | core | T10 |
| T14 | Crash safety and window restore | 1 | platform | T04, T10 |
| T15 | Perf harness and CI budget gates | 1 | infra | T10, T13 |
| T16 | Settle and enforce for new windows | 2 | core | T10 |
| T17 | Minimum sizes | 2 | core | T09, T10 |
| T18 | Multi-monitor, DPI, hotplug and sleep | 2 | core | T12 |
| T19 | Window effects: borders, corners, transparency, title bar | 2 | platform | T07, T10 |
| T20 | Hot reload | 2 | core | T05, T07, T10 |
| T21 | Tree operations: presel, equalize, rotate, cross-monitor move | 2 | core | T09, T11 |
| T22 | GlazeWM-compatible WebSocket for Nutch | 3 | ipc | T12, T13 |
| T23 | Animator thread and device lifecycle | 4 | render | T02, T10 |
| T24 | Curves, springs and retargeting | 4 | core | T01 |
| T25 | Move, resize and swap animations | 4 | render | T23, T24 |
| T26 | Open and close animations | 4 | render | T16, T25 |
| T27 | Workspace switch animations | 4 | render | T12, T25 |
| T28 | Focus border fade | 4 | render | T19, T23, T24 |
| T29 | Animation rules and the OS animation setting | 4 | render | T25 |
| T30 | Scroll layout: model and toggle | 5 | core | T09, T12 |
| T31 | Scroll rendering: cloaking, edge previews and scroll animation | 5 | render | T23, T25, T30 |
| T32 | Overlays: presel, resize guide, binding-mode pill and toasts | 6 | render | T20, T21, T23 |
| T33 | Scratchpads | 6 | core | T12, T25, T32 |
| T34 | `wyndow debug window` | 6 | cli | T13, T16 |
| T35 | Thick borders (opt-in) | 6 | render | T32 |
| T36 | Mouse drag to re-insert tiled windows | 6 | core | T32 |
| T37–T41 | Niri-style workspaces | 7 | core, render | see each file |
| T42–T47 | The 1.0.0 fixes, see [RELEASE_1_0.md](RELEASE_1_0.md) | 1.0.0 | several | see the plan |
| T48 | Interactive overview | later | core, render | T40, T41 |
| T49 | Sticky floating windows | later | core | T12, T27 |
| T50 | Bind workspaces to monitors by name | later | core, platform | T18 |
| T51 | Touchpad gestures that follow the fingers | later | platform, render | T24, T27, T31 |
| T52 | Touchpad gestures, the feature | 1.1 | core, platform, render | T48, T51 |
| T53 | Commands on unused touchpad swipes | after 1.1 | core, config | T52 |

T42 to T47 have no issues: they land together in one pull request.

Not scheduled: settings app (P6), elevated launch (P3).
