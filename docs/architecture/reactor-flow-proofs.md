# Reactor flow proofs

`brievc reactor-proof program.bv` checks the source with the normal frontend
and then explores a closed hosted reactor. It is a report. Findings leave
acceptance and native lowering to the existing compiler rules.

The model starts from explicit top-level scalar initializers and keeps the
state referenced by top-level reactive nodes. It evaluates guards before
each firing and interprets supported assignments in source order. The first
fragment covers Bool and Int, with integers and arithmetic limited to the
signed 32-bit range so the model avoids target-dependent integer widths.
Bodies may contain simple assignments followed by a plain `term;`, or
fall through. An accessed value outside this fragment produces `unknown`.
Calls, local bindings, bootstrap and beginprogram entry, runtime input,
watchdogs, residency, and explicitly asynchronous or grouped scheduling
require a wider model. The report is scoped to hosted `.bv` programs.

| Result | Evidence |
|---|---|
| Quiescent exit | The reachable state has no true guard. Closed hosted execution exits under [SPEC §11.5](../../spec/SPEC.md#115-local-and-process-completion). |
| Unreachable node | The unique reachable trajectory closed at quiescence or repeated a state without firing the node. A partial search produces no absence claim. |
| Repeatable cycle | The same state occurs twice and the intervening firings are listed. Whether repetition violates the intended goal depends on the program. |
| Co-enabled state | Multiple guards are true in the same reachable state. The report lists known common writes and read/write overlaps. Scheduling beyond this state is unknown. |
| Unknown | The model encountered an unsupported construct or reached its 4,096-state limit. |

The [Mermaid view](../../src/mermaid.rs) shows source-level references. It
can help locate a witness reported by the proof pass.

## Virtual time as a model helper (2026-12-26, blood-adoption P6)

The @Hz / release-arithmetic path is inert at execution time: `Reactor`
(`src/reactor.rs`) reads `reactor_speed`, which `build_from_program` always
leaves `None` (no source syntax sets it), `run_reactor_continuous` is not
called from the interpreter's run path, and the native backends mention
`is_async` only in linkage/strategy (`src/backend/llvm/strategy.rs`). The
SPEC §13.3 semantics themselves are pure functions over supplied elapsed
time (`lib/std/periodic.bv`).

Decision: no `--sim-clock` runtime mode (a second clock over an inert
scheduler is a maintenance tax — the plan's P6 reject-if). Virtual time
lands as the coalescing monitor model in `lib/std/simclock.bv`
(`simclock_new`/`simclock_advance`/`simclock_poll`/`simclock_restart`),
usable from test blocks and the seeded property machinery; pinned by
`tests/fixtures/simclock_model.bv` + `tests/simclock_model.rs` (including
a mutation control that removes the skipped-release accounting and
requires the pins to fail, and a byte-identical-output determinism check
across repeated runs).

Trigger to revisit: source syntax for @Hz/`reactor_speed` lands and the
reactor becomes a live scheduler — then thread a virtual clock through
`Reactor::last_fired` (`Instant` -> `u64` ns source) instead of building a
new mode; the simclock invariants remain the oracle either way.
