# Blood provenance and adoption record

This note is the canonical index of what Briev took from
[anomalyco/blood](https://github.com/anomalyco/blood) and what it did not.
The research and the phase-by-phase execution record remain in
[the adoption research](../../.opencode/plans/2026-12-26-blood-adoption-research.md)
and [the adoption plan](../plans/2026-12-26-blood-adoption-plan.md).

## Source pin and attribution

| | |
|---|---|
| Upstream | <https://github.com/anomalyco/blood> (`dev` branch) |
| Snapshot | `ba9c35bb9e3e3d6dbcdc4bcb030f88851f117a48`, 2026-12-26 11:58:51 +0000 |
| License | MIT |
| Reviewed | 2026-12-26; local clone at `/home/randozart/Desktop/Projects/blood-ref` was a reading convenience, not a durable reference |

Blood is pre-alpha and explicitly not yet promising backward compatibility
before 1.0, so its document and source paths may move. Cite the pinned
commit (URL pattern
`https://github.com/anomalyco/blood/blob/ba9c35bb9e3e3d6dbcdc4bcb030f88851f117a48/<path>`),
not the live `dev` branch. This record borrows ideas only: no Blood code or
dependency is incorporated, and the Briev implementations are their own.

Code comments tagged `(blood-adoption P<n>)` carry a date and a phase tag —
they state a local decision, not the lineage. Lineage lives in this note.

## Adopted — landed in Briev

| Blood idea (at the pin) | Briev landing | Adaptation delta |
|---|---|---|
| **Pain-before-workaround ritual** — `docs/compiler-workflow.md`: file a `pain` issue before working around a tooling flaw | `98953ef8b` (P1): `AGENTS.md` Working Rules, pain rule | Record goes to `BUGS.md` or the owning plan; the ratchet-vs-merge-base idea was audited and dropped because Briev ratchets are already one-way |
| **Compile-time budgets** — `docs/blood-defaults.md`: comptime stops at 50M steps / 1M allocs, override via `@budget` | `a0a792559` (P2): `COMPTIME_TXN_MAX_ITER = 1000` and remedy-naming error in `src/macros/eval.rs`; `BROWSER_KERNEL_MACRO_BUDGET = 256`; SPEC §18.4; `tests/comptime_budgets.rs` | Named the existing `:=` convergence cap instead of inventing a syntax; `--macro-budget` stays default `0` (unlimited) because the measured baseline showed in-tree comptime fixtures use under 100 instructions. No allocation budget yet |
| **Cache-key soundness invariants** — `docs/invariants.md`: absent reads are inputs, evidence keyed as data, keys derived from outputs | `0d7566614` (P3): three invariants into [incremental-compilation.md](incremental-compilation.md); two more into [test-runner.md](test-runner.md); `KEY_VERSION = test-fingerprint-v1` in `src/test_cache.rs` | Design invariants and one gap fixed (the native fingerprint base key had no domain version). The query store itself was not ported — see below |
| **Seeded property tests, shrinking, replay tokens** — `docs/guide/testing.md`, `pkg/verify/pbt.blood` (`TrialOptions`, `shrink_replays = 256`), `pkg/verify/shrink.blood` | `d6f378dac` (P4): `test domain (seed: Int)`, `tape.Pick#`/`tape.Span#` over SplitMix64, shrinker (lower extreme + binary search, 256 re-runs), `b1v_` hex-JSON token, `--seed`/`--replay`/`--regress`; SPEC §8.11; `src/test_engine.rs`; `tests/property_replay.rs` | Blood's `u64`/`bt1_` token became `Int`/`b1v_`; `tape` is bound by the typechecker only inside seeded blocks; no `--fuzz` time-boxed search; `--regress` file mode added; runs on the reference interpreter |
| **Bounded model-checking library** — `pkg/verify/model.blood` (`Model<S, A>`), `pkg/verify/break_gate.blood`, `docs/guide/testing.md` (`Proof<A>` lattice, drivers) | `ebfba78d7` (P5): `lib/std/verify.bv` (`verify_explore`, BFS), lattice `Proved`/`Bounded`/`Violated(fail, steps)`/`Unknown(reason)`; `tests/verify_model.rs` mutation control; SPEC §17.3 | Concrete `Int`-encoded model instead of Blood's generic trait model and spec algebra; only the `explore` driver is implemented (no `liveness`, `conform`, `linearizable`); `Sampled` is omitted; the witness is the shortest action list; invoked from ordinary test blocks via `--domain`, no new CLI mode. Writing the fixture also exposed and fixed a Briev interpreter parity bug (a `defn` name used as a value) |
| **Virtual-time clock for tests** — `docs/guide/concurrency.md` (`SimClock`, deterministic tasks) | `e7b01d288` (P6): `lib/std/simclock.bv`, a coalescing monitor model over Briev SPEC §13.3 release arithmetic; `tests/simclock_model.rs`; SPEC §13.3 note; [reactor-flow-proofs.md](reactor-flow-proofs.md) | `--sim-clock` runtime mode was rejected: the @Hz path has no source-set `reactor_speed` and the interpreter `Reactor` is not on the run path, so a virtual-time engine would be a facade. Revisit when a live @Hz scheduler exists |

## Recorded but not adopted

| Blood idea | Disposition and reason |
|---|---|
| Ownership without lifetimes — `docs/features/ownership-spec.md` | Not adopted. Its frame/lifetime freedom rules collide with Briev's layout-independence doctrine (SPEC §2.1, Golden Rule 21). Briev stages its own [verified summaries](semantic-transparency.md) for borrowed arguments |
| Services as layers — `docs/guide/effects.md` (`needs` / `provide`) | Briev stages [registered environment bindings](semantic-transparency.md#9-environmental-dependencies) and per-import substitution. Blood’s service syntax is not adopted. |
| Incremental query store — `docs/invariants.md`, `compiler/query/cache/resident.blood` | Not ported. Invariants only (P3). A resident compiler session is a prospective experiment in the native-readiness roadmap, workstream 8a |
| Reusable native object cache — `compiler/emit/cc/objcache.blood` | Prospective experiment only (roadmap workstream 8b), runs after profiling shows emission/LLVM/linking dominates |
| Arena allocation reuse / refusal tests — `compiler/own/arena_lift_tests.blood` | Prospective experiment only (roadmap workstream 6), gated on a measured allocation-cost gap |
| Scoped tasks and Blood's concurrency model — `docs/guide/concurrency.md` | Not adopted; Briev's concurrency is reactor-based. Briev stages lexical cancellation and conditional cleanup for task handles independently of the reactor |
| Refinement types (`u64 where self <= 100`) and `@derive` — `docs/guide/language.md` | Not adopted; bounds stay in Briev contracts and macros remain as designed |
| No-SMT prover posture and self-hosted compiler — `compiler/prove/README.md`, `compiler/README.md` | Philosophy deltas, not adopted. Briev keeps Z3 in the verify path and its own compiler architecture |

## Maintenance

When a parked or prospective item above lands or is dropped, update its row
in the same commit. Cite Blood with the pinned commit above; if a newer
snapshot is read, update the pin and note the prior one. The native-readiness
roadmap holds the prospective performance experiments
([roadmap](../plans/2026-12-26-155304-native-readiness-and-proof-roadmap.md)).
