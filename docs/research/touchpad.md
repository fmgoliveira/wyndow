# Touchpad gestures (T51, step 1)

**Status: not measured yet. No go or no-go.** The program below is ready for one session on the owner's laptop (Yoga 9i Pro). The limit is D61.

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

None yet.
