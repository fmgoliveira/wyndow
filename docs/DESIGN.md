# Design

Every visual value lives in `docs/design/tokens.yaml`. Code reads tokens through `wyndow_core::config::Theme`; never hard-code a colour, size, curve or duration.

## Principles

1. **Native first.** Borders, corners and transparency use DWM attributes, which cost nothing at rest. Wyndow draws its own pixels only for transient overlays.
2. **Motion explains state.** Every animation shows where a window came from or went. Nothing animates for decoration and nothing loops.
3. **Fast by default.** Durations are 120–260 ms. Hotkey-driven motion is interruptible and never queues: a new target retargets from the current position and velocity.
4. **Zero cost at rest.** No token may need a continuously running effect: no rotating gradients, pulsing borders or cursor-following blur.
5. **One source of truth.** WM, overlays and any future settings UI read the same token names.

## Colour tokens

| Token | Default | Used for |
|---|---|---|
| `color.accent` | `#8dbcff` | Focused border, presel indicator, scratchpad edge, resize guide |
| `color.inactive` | `#a1a1a1` | Unfocused borders |
| `color.urgent` | `#ff8a80` | Border of a window flashing for attention (`FlashWindowEx`) |
| `color.floating` | accent at 60 % | Border of a focused floating window |
| `color.backdrop` | black at 35 % | Dim layer behind an open scratchpad |
| `color.surface` | `#1e1f24` at 92 % | Toasts, pills, the resize-guide ratio label |
| `color.on_surface` | `#e6e6e6` | Text on surfaces |
| `color.error` | `#ff6b6b` | Config error toast accent |

Colour syntax: `#rrggbb`, `#rrggbbaa`, or `<colour>@<percent>` for alpha; `$token` references another token.

## Shape and space

| Token | Default | Note |
|---|---|---|
| `border.width` | `native` | Fixed thin DWM border, free. A number is opt-in (T35): four thin click-through windows per managed window, drawn just inside its edge in the border colour (none where `window_effects` turns the border off), redrawn only when its size or colour changes. While a window animates, the sides follow its proxy, square-cornered |
| `border.fade_ms` | 120 | Focus colour crossfade via `DWMWA_BORDER_COLOR` |
| `corner.style` | `rounded` | `square`, `rounded`, `small_rounded` |
| `radius.overlay` | 8 px | Wyndow's own surfaces |
| `gap.inner` / `gap.outer` | 4 px / 0 px | Scaled with DPI when `gaps.scale_with_dpi` |
| `gap.smart` | false | One window on a workspace gets no gaps |
| `scroll.column_width` | 50 % | New column width in scroll mode |
| `scratchpad.size` / `.edge` | 70 % × 70 % / top | Size and slide-in edge |

## Motion

A curve is a cubic bezier `[x1, y1, x2, y2]` or a spring `{stiffness, damping}` (damping is the damping ratio). Springs keep velocity across interruptions and suit hotkey moves; beziers suit fades.

| Event | Animates | Curve | Duration |
|---|---|---|---|
| `window_open` | scale 0.92 → 1, opacity 0 → 1 | `curve.decelerate` | `fast` |
| `window_close` | scale 1 → 0.92, opacity 1 → 0 | `curve.accelerate` | `fast` |
| `window_move`, `window_resize` | rect | `spring.snappy` | until rest |
| `workspace_switch` | depth: the earlier workspace shrinks to 0.85 and darkens behind the later one, which slides along `axis` (or slide/fade/none) | `curve.emphasized` | `slow` |
| `scroll` | strip offset | `spring.snappy` | until rest |
| `scratchpad_in` / `_out` | slide from `scratchpad.edge`, backdrop fade | decelerate / accelerate | `base` |
| `overview_open` / `_close` | zoom between the displayed workspace and the overview | `curve.emphasized` | `slow` / `base` |
| `focus_border` | border colour | `curve.linear` | `border.fade_ms` |

When Windows' "Animation effects" setting is off (`SPI_GETCLIENTAREAANIMATION`), `animations.enabled` defaults to false unless the config sets it.

What does not animate:

- Windows that are fullscreen, maximized, minimized, ignored or hung, UWP windows (D30), and every window on a monitor that has a fullscreen window.
- A new window that was not settled: floating windows and dialogs, windows with `settle --ms 0`, windows shown again after being hidden. They are on screen before Wyndow hears of them, so a fade-in would blink.
- Windows already open at startup, and everything after a monitor, resolution or work area change.
- A window sent to a workspace that is not on screen.

When a strip scrolls, its columns slide on the `scroll` curve, drawn only on their own monitor. A column leaving the view stays hidden at the end; one coming in is shown.


A workspace later in the config comes in from below, an earlier one from above; with `axis: horizontal`, from the right and the left. Proxies are top-most, so for the length of an animation they cover floating windows that do not move. A border fades only between two colours of Wyndow's own.

Close through the app's own X cannot animate the closing window (it is gone before Wyndow hears of it); its neighbours still animate into the gap. Close through Wyndow's `close` command animates first, then posts `WM_CLOSE`. A window that stays open is shown again (D31).

## Tray

One fixed icon, the app's, dimmed while paused. Both are drawn by `crates/wyndow/assets/icon.py` and built into the executable. A click or right click opens: Reload config, Open config file, Pause or Resume, Start with Windows, Exit.

## Overlays

Each overlay is a small window of its own on the Events thread, so an overlay on screen costs no GPU device, thread or frame, and none at all when gone. Drawn ones (indicator, guide, pill, toast) are click-through, top-most layered windows holding one bitmap, sized to what they show: a monitor-sized one would cost 33 MB on a 4K screen. Direct2D and DirectWrite are loaded to draw a pill or toast and released at once. Scroll edge previews take clicks, sit at the bottom of the z-order and show a thumbnail that DWM keeps live.

| Overlay | When | Look | Default |
|---|---|---|---|
| Presel indicator | After `presel --direction` | Target's half filled `overlay.presel_fill`, `overlay.presel_edge` accent edge | On |
| Resize guide | In a binding mode named `resize` | `overlay.resize_guide` accent line on the split being moved, ratio in a pill | On |
| Scratchpad backdrop | Scratchpad open | `color.backdrop` over the monitor | On |
| Scroll edge previews | Scroll mode, partly visible columns | Cropped live thumbnail with `overlay.scroll_preview_scrim`; a click scrolls the column into view. Gone while that monitor animates | On (`overlays.scroll_previews: false` turns it off) |
| Binding-mode pill | A binding mode is active | `color.surface` pill, top centre, mode name | On (`overlays.binding_mode_pill: false` turns it off) |
| Toast | Config reload error (and success if enabled) | `color.surface`, `radius.overlay`, bottom-right, `overlay.toast_timeout` | Errors only |
| Workspace preview | `toggle-overview`, usually held (`lwin..`) | Over the work area of the monitor under the cursor, a backdrop that blurs what is behind (acrylic, D21) under `overlay.preview_backdrop`: its workspaces, each on a `color.surface` card with its windows apart by `overlay.preview_spacing`, all cornered as `overlay.preview_corners`, top to bottom, each `overlay.preview_row` high at most, as live thumbnails of their layout (a strip's columns side by side, as they are), the displayed one ringed `color.accent`. Zooms out of the displayed workspace (`overview_open`) and back into it (`overview_close`), or into the one clicked. Dragging a window moves its thumbnail with the cursor, rings the card under it as the displayed one is ringed, and shows where it would land like the insert preview | On |
| Insert preview | Mouse drag of a tiled window | Like the presel indicator, over where the window would land | On |

Text: `text.family` at `text.size` via DirectWrite. Pills and toasts are `overlay.pill_height` high and as wide as their text, up to half the work area; a toast carries a `color.error` or `color.accent` stripe. Sizes scale with the monitor's DPI.
