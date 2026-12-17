# Temporal anchors in Briev

**Design proposal · 17 December 2026 · Open for discussion**

An anchor names a temporal relationship that a program can refer to.
The programmer specifies which events count and what timing matters.
The compiler and target choose a realization that preserves those choices.
All syntax below is illustrative. This proposal reserves no keywords and
makes no claim that the current compiler implements it.

## Start with the thermal monitor

The [thermal monitor](../../examples/readme/thermal-monitor.rbv) has two
clocks. Briev schedules replay samples at 1.6-second intervals using a
browser wake-up event. The browser's animation frames drive reactive
evaluation. A user can also
request one sample while paused. Those are three distinct causes of work.

Suppose the replay could be expressed directly in Briev.

```text
anchor sampling = 1.6s;

node replay @sampling [playing][true] {
    advance();
    term;
}
```

The example sketches a call to the existing sample transition. The language
design still needs to settle how a timed node shares that transition with
the manual button. The button should remain available independently.
The alarm should remain an ordinary reactive node. Changing the threshold
must still trip it while replay is paused.

Under the proposed model, a tick grants **one opportunity** to fire. The
guard decides eligibility at that instant. The goal describes completion.
A goal spanning several firings does not grant extra ticks. Multiple nodes
can observe the same tick without consuming each other's opportunity.
Existing conflict, ordering and synchronization rules still apply.

## What exactly are we counting?

```text
anchor simulation = 60fps;
anchor cpu        = 16MHz;
anchor timer      = cpu / 256;
anchor serial     = 115200baud;
anchor sampling   = 1.6s;
```

| Declaration | Meaning | What still needs to be known |
|---|---|---|
| `60fps` | 60 logical frames per second | Whether to track simulation steps or actual presentation events |
| `16MHz` | 16 million cycles per second | Which oscillator or device counter supplies the edges |
| `cpu / 256` | One tick per 256 source cycles, or 62,500 Hz at 16 MHz | Source edge, reset and phase |
| `115200baud` | 115,200 symbols per second | Line coding, framing and the clock used to transmit or recover symbols |
| `1.6s` | A repeating interval of 1,600 ms in an anchor declaration | Origin, clock and pause behavior |

A cycle count such as `100cyc` is a duration only relative to a named
domain. At a fixed 16 MHz it spans 6.25 µs. A frequency change can alter
elapsed time without altering the cycle count. Equal nominal rates do not
make two clocks synchronous. A derived divider should preserve its parent
domain and edge relationship.

Baud alone cannot determine payload throughput. On a binary UART with
one start bit, eight data bits and one stop bit, a continuous 115,200-baud
stream carries at most 11,520 payload bytes per second. A receiver should
use the peripheral's actual readiness event to consume a byte.

## Timing contract

Keep these facts separate in the semantic model, even if common forms
infer some of them.

- **Source and domain.** Monotonic time, a presentation callback, an
  oscillator, a peripheral or a deterministic virtual clock.
- **Cadence.** A period, a rate or a relationship to source events.
  Represent rational periods exactly through lowering. A 60 Hz simulation
  should not accumulate the error of repeatedly adding 16 ms.
- **Origin and phase.** Choose the first eligible tick and its offset.
  For periodic time, compute releases from the origin and tick number.
  Callback completion must not silently shift later releases.
- **Delivery.** Define what happens when the guard is false, execution
  overruns, or the host suspends delivery.
- **Guarantee.** Distinguish a requested cadence, an observed cadence and
  a proven bound under explicit assumptions. Surface resolution, jitter,
  clock tolerance and unsupported requirements.

For example, consider this provisional spelling.

```text
anchor control = 1kHz;

node regulate @control [sensor.ready][pressure <= limit] within 250us {
    // Perform one control step.
    term;
}
```

The period is 1 ms. The proposed deadline is 250 µs from the scheduled
release to commit of that firing, including dispatch delay. A firing that
starts 200 µs late has 50 µs left. Satisfying the guard does not prove that
deadline. Whether the goal must also be reached by then is a separate
requirement.

[The current SPEC](../../spec/SPEC.md) already defines guards and goals
(§9), progress watchdogs (§10.3), reference scheduling (§12.3) and
trigger sources and response latency (§13). A watchdog can detect stalled
progress. A latency bound can constrain when a change is noticed.
Neither establishes a completion bound. Resolve the meaning and placement
of `within` before adopting this spelling. Compare a dedicated `anchor`
declaration with a typed source bound through `trg` and `@`.

## Missed releases and the first experiment

For the monitor, try an elapsed-time clock that starts on Play, waits a
full period and restarts on resume. This requires an explicit lifecycle
binding beyond the guard in the sketch. Pausing cancels the pending
release. A manual step leaves the scheduled phase alone.

| Virtual time | Event | Expected behavior under this policy |
|---|---|---|
| 0 s | Play at 61 °C | Schedule the first sample |
| 1.6 s | Release | Read 82 °C and latch on reactive evaluation |
| 2.0 s | Pause | Cancel the 3.2 s release |
| 3.2 s | Still paused | No sample |
| 4.0 s | Manual step | Read 68 °C, still latched until acknowledged |
| 5.0 s | Resume | Next release at 6.6 s |
| 10.0 s | Host wakes after suspension | Coalesce releases at 6.6, 8.2 and 9.8 into one advance to 61 °C, report two missed releases |
| 11.4 s | Next release | Advance once to 82 °C on the original phase |

Coalescing here advances the recorded trace by one sample. Skipping to
the latest sample could hide a spike. In a real acquisition system, use
buffered samples or an explicit loss signal if every crossing matters.
A simulation may instead require bounded catch-up. A controller may need
a fault on the first missed release. Never silently substitute one policy
for another or run unbounded catch-up on the UI thread.

## Candidate realizations

| Profile | Potential source | Constraint |
|---|---|---|
| Native `.bv` | Monotonic OS timer or virtual scheduler | OS wake-up precision alone cannot prove a deadline |
| Rendered `.rbv` | Browser timer for elapsed time, animation callback for presentation | Background throttling and variable refresh must be observable |
| Accelerated `.abv` | Host submission, device events or counters | A counter need not synchronize devices or workgroups |
| Silicon `.sbv` | Clock input, divider or clock enable | Verify timing closure and safe clock-domain crossings |
| Electronics `.ebv` | Oscillator and peripheral constraints | Include tolerance and the physical source model |
| Assembly `.bad` | Target counter or compare register | Account for counter width, wraparound and access privileges |

Cross-domain data transfer needs an explicit protocol or proof. A shared
rate alone cannot establish safe sampling. If a target lacks a required
guarantee, report the unmet requirement and the available capability.
Do not silently downgrade it to best effort.

## Implementation and review order

1. Decide whether anchors are typed trigger sources or a separate declaration.
   Settle guard sampling, phase ownership, simultaneous events and the
   distinction between frame opportunities and elapsed-time steps.
2. Build a virtual-clock reference experiment. Replay the trace above without
   sleeping. Test false guards, coincident ticks, slow consumers, zero and
   negative rates, divider overflow, counter wrap and long-run rational drift.
3. Prototype the monitor on native and browser hosts. Compare the same input
   trace, including pause, hidden tabs, manual stepping and threshold changes.
   Reject the design if behavior depends on an incidental CSS animation or
   if removing the timer changes the independent alarm guard.
4. Expose source, scheduled and actual release, guard result, commit time,
   missed count and blocking reason in a reactive inspector. Keep observed
   timings separate from guarantees.
5. Extend to device clocks only with target-specific evidence. Test exact and
   inexact dividers, independent clocks of equal nominal rate, unsupported
   deadlines and an explicit crossing protocol before promising portability.

The first decision for the author is whether Play should start a fresh
interval or join an already-running clock. Both are useful. A periodic
source with a guard naturally implements the latter. The monitor trace
above deliberately exercises the former.

Related [work plan](../plans/2026-12-17-074726-temporal-anchors.md) and
[current browser frame behavior](web-host-boundary-decision-record.md).
