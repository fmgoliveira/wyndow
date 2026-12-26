# Touchpad gestures (T51, step 1)

**Status: built (T52), and inside the limit of D61.** The finished gestures cost 0.16 % of one core while one finger moves. The spike itself was inconclusive, one part short of a go: too few thumbnail frames were recorded.

Until then, swipes can already send keyboard shortcuts: [Touchpad swipes](../CONFIG_REFERENCE.md#touchpad-swipes).

## Running it

```
cargo run -p spike-touchpad --release
```

About six minutes. Wyndow can stay running: it reads only the keyboard with Raw Input, and leaves the program's tool window alone. The program writes `touchpad-results.txt` in the current directory, with the verdict on top. It holds no window titles and no keys.

`--synthetic` runs the same session without a touchpad, in under a minute, and gives no verdict. CI runs it as a test.

## Method

| Part | What happens |
|---|---|
| Device | Stops unless a precision touchpad is listed and three resting fingers decode from its reports |
| Settings | Saves `HKCU\...\PrecisionTouchPad` before and after the owner sets three- and four-finger swipes to Nothing |
| CPU | 12 rounds of three 5 s blocks, one finger circling: no receiver, one receiver process, eight. The order rotates |
| Key delay | 100 injected keys in each of four blocks, registration off and on, to a keyboard hook on the receiving thread |
| Swipes | 16 prompted swipes, recorded raw and decoded, with a thumbnail following the fingers |

A receiver does what the Input thread would do below three fingers: reads the report and its contact count, and returns.

**CPU** is counted in timestamp-counter cycles, and each round's blocks are compared with each other, so that slow drift cancels:

- *One receiver:* its process plus the growth of `csrss.exe`, where Windows' raw input thread runs. Quiet, but it would miss cost charged elsewhere.
- *Per receiver of eight:* the growth of the busy time of all processors, divided by eight. It misses nothing and is noisy, which eight receivers make up for. A fixed cost of the first registration is divided too, so this does not replace the first.

**Go** needs the first to be at most 0.5 % of one core with its whole 95 % interval, and the second on average. **No-go** if either interval is wholly above. Otherwise **inconclusive**.

A round is discarded and repeated if the pointer stopped, the pace of the finger differed by more than a quarter between its blocks, a receiver got no reports, or the one receiver's cycles read as zero.

The spec asks for 60 s without and then 60 s with. Each condition still gets 60 s, but in alternating blocks: one long block each cannot tell 0.5 % of a core from the machine doing something else.

## What is not covered

- The hook that times keys is the first in the chain, so the delay is that of the thread, not of other programs' hooks.
- The registration is measured in processes of their own, not on Wyndow's thread, which is already asleep in the same kind of wait.
- A thumbnail frame counts as missed when the gap between two compositor flushes is over one and a half of the usual one.

## Results

One session on the owner's laptop, 2026-12-26: Lenovo 83E2 (Windows calls the family Yoga Pro 7 14IMH9), 22 processors, on the charger, two external monitors, Wyndow 1.0.0-rc.1 running. The touchpad sends 143 reports a second with one finger.

| Check | Limit | Measured | Result |
|---|---|---|---|
| CPU, one receiver and `csrss.exe` | 0.5 % of one core, whole interval | 0.431 ± 0.061 | pass, by 0.008 |
| CPU, whole machine, per receiver of eight | 0.5 % on average | -7.351 ± 15.516 | says nothing, see below |
| Key delay p99, registration on | 2 ms | 0.144 ms (off: 0.180 ms) | pass |
| Thumbnail | 1 missed frame in 300 | 0 of 187 | not enough frames |
| Windows' gestures on Nothing | kept out | no reaction, focus kept | pass |
| Swipes recognised as asked | - | 16 of 16 | |

- **The whole-machine check did not work.** Other programs used 1.0 to 9.8 cores, far more than the effect. Its average is below the limit only by chance, so the program's "Go" for the CPU rests on the first row alone.
- **Cost charged elsewhere is probably small.** In the eight rounds without the worst noise (1 to 6, 11 and 12), the `System` process grew by 0.03 % of a core per receiver of eight (standard error 0.03). These rounds were picked after seeing the data. Added to the first row it gives about 0.46 %, still inside, with less certainty than the first row suggests.
- **The cost exists only while a finger is on the touchpad.** Without touch there are no reports.
- **Reading the setting.** On Nothing, `ThreeFingerSlideEnabled` and `FourFingerSlideEnabled` are 0. Before the session both were 0xffff, with key codes in the `*KeyParams` values, which looks like custom shortcuts.

### The finished feature

`feature-check.ps1` on the same laptop, 2026-12-26, one finger circling, blocks of 10 s, all of `wyndow.exe`:

| Gestures | Blocks, % of one core | Mean |
|---|---|---|
| off | 0.764, 0.859, 1.079, 0.748 | 0.862 |
| on | 1.672, 1.639, 1.974, 1.851 | 1.784 |

- **They cost 0.92 ± 0.27 % of one core more, over the limit of D61.** The receiver of the spike took 0.44 %. It was measured while other programs kept the processor busy, and its loop is simpler; which of the two makes the difference is not known.
- **The 0.86 % with gestures off is not from the touchpad reports.** Windows sends a `LOCATIONCHANGE` event for every move of the cursor, and the Events thread wakes for each, also with `focus_follows_cursor` off. This is so in 1.0.0-rc.1 and with any mouse.
- **Feel:** the owner found every gesture right, the scrolling strip and the overview included.

### After reading in batches

The same check on the same day, with the reports of one or two fingers read every 30 ms (D62):

| Gestures | Blocks, % of one core | Mean |
|---|---|---|
| off | 0.446, 0.502, 0.497, 0.393 | 0.460 |
| on | 0.676, 0.657, 0.594, 0.560 | 0.622 |

- **They cost 0.16 ± 0.09 % of one core more, inside the limit.** Memory did not go up (private working set 3.16 to 3.18 MB, commit 4.65 to 4.60 MB, in CI).
- Both rows are lower than in the first run, for reasons not known, so only the differences compare.
- **Not checked:** whether a swipe still starts as promptly. It can start up to 30 ms later than in the build the owner tried.
