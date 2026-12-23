---
schema: "codex-work-plan/v1"
created_at: "2026-12-23T08:27:24+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "28d6556d0"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-23-082026-integer-division-proof-default.md", "docs/plans/2026-12-21-085316-compiler-correctness-by-stage.md"]
---

# Integer division proof obligation — implementation

## Purpose

Implement the 2026-12-23 SPEC §2.4 default: integer `/` and `%` require a
proven nonzero divisor; unproven dynamic divisors are compile-time errors;
proven divisions lower directly; explicit fallback remains opt-in.

## Approach and alternatives

1. In the typechecker's binary-operation check, use the existing proof engine
   and path facts (`ctx.known_facts`, constants, guards, contracts, ranges) to
   discharge `divisor != 0`. Keep a focused diagnostic for a literal zero and
   for an unproven dynamic divisor that names the fix.
2. Keep the proof source in the existing checked frontend rather than adding a
   second backend proof. Because the compile pipeline typechecks every source
   program, remove the source integer-division runtime guard from LLVM lowering
   once the frontend rejects every unproven division. Keep float division IEEE.
3. Update the regression tests that currently pin the runtime trap, add tests
   for guard/contract/trap-guard proofs and for unproven rejection, then run the
   focused compiler and corpus tests to find stdlib/benchmark divisions that
   need proofs or guards.

Alternatives rejected: retaining the runtime guard after the proof obligation
(adds a branch and leaves a dead failure path); attaching a new proof node to
the AST (unnecessary while the checked frontend is the authority); returning a
Result from `/` (changes operator typing and all source).

## Scope and documentation

Code: `src/typechecker/mod.rs`, `src/backend/llvm/emit_expr.rs`, affected tests,
and any stdlib/benchmark source that needs an explicit guard or contract.
Documentation: keep SPEC §2.4 as the normative source; update code comments
that describe the old guard. No syntax change.

## Verification

- Focused typechecker tests: literal zero, unproven dynamic divisor, guarded
  divisor (`when d != 0`), trap-fallthrough (`when d == 0 { trap; }`), contract
  `[d != 0]`, float division unaffected.
- Build/IR evidence: proven integer division emits `sdiv`/`srem` with no zero
  compare or `llvm.trap`; float emits bare `fdiv`.
- Run the compiler quick gate, the complementary conformance selection, and
  affected runtime/benchmark tests; record any migration needed in stdlib or
  benchmarks. Run the full gate before pushing shared analysis changes.

## Results and evidence

- 2026-12-23T08:27:24+01:00 — Plan created before implementation. Baseline
  `28d6556d0` contains the normative SPEC update only.

- 2026-12-23 — Implementation landed in the checked frontend and LLVM emitter:
  `require_proven_nonzero_integer_divisor` enforces SPEC §2.4; short-circuit
  `&&`/`||` facts reach the right operand; `TypeError::UnprovenIntegerDivision`
  names the missing proof and fix. The LLVM source-level zero-divisor guard and
  its helper were removed, so proven integer `/` and `%` emit directly. The
  linear prover now derives reversed-difference nonzeroness from a strict order
  (`lo < hi` implies `hi - lo != 0`) without a runtime guard.
- Migrations: `HashMap` methods re-establish the positive-capacity invariant
  in `lib/std/collections.bv`; `periodic_due_ms`/`periodic_carry_ms` state
  `[period_ms > 0]`; `histogram_record` guards `next.width <= 0`;
  `view_aligned` states `align > 0`; the streaming host guards `period <= 0`;
  inline typechecker HashMap fixtures state the same guards. Float division is
  unchanged.
- Evidence: focused `float_division_ieee` 6/6, `short_circuit_division` 1/1,
  `ir_skeleton` 21/21 pins, prover guard-flow tests 8/8, HashMap typechecker
  fixtures 2/2; conformance sweep 1/1 (91.99 s); quick gate 4,876/4,876 pass.
  Full gate recorded separately after this slice.
- Follow-up migration after the full gate: `lib/saltpetre/exec.bv` shape
  helpers state the positive extents and divisors they already require
  (`kw`, `group`, `stride`/`sh`/`sw`, output extents/planes, reduce/slice/
  gather/split/concat/pad axes, transpose dimensions and resize `channels`);
  `lib/saltpetre/yunet.bv` checks `stride`/`cols`. Valid paths are unchanged;
  invalid zero/negative extents return the function's `Err` or `trap` instead
  of reaching LLVM poison. `saltpetre_conformance` passes its golden bits.
- Final quick gate after the stdlib migration: 4,877/4,877 passed. Full gate
  is recorded in the next entry.

## Amendment 2026-12-23T11:40:01+01:00 — top-level `const`/`init` initializers

Probing the new obligation exposed a pre-existing frontend gap: `check_top_level`
did not typecheck `TopLevel::Constant` or `TopLevel::Init` payloads, so
`const Z: Int = 1 / 0;` and `init Z: Int = 1 / 0;` passed `brievc check` and
`brievc build`. The obligation applies to those expressions too. Route constant
initializers through the same single-binding `let` check (synthetic
`Statement::Let`), check `init` value/body statements with `current_output_type`
set to the declared type, and add negative tests for both forms. This is a
general frontend fix, not a division-only special case.

The same probe found a second division-specific compiler crash: a `$`
compile-time expression (`$let x = 1 / 0;`) panicked in `src/macros/eval.rs`.
Its integer `/` and `%` arms now use `checked_div`/`checked_rem` and return
actionable compile-time diagnostics for zero or overflow. A unit test covers
both operators.

## Final verification

- Focused: `float_division_ieee` 8/8 (including const/init rejection and
  direct-emission checks); `short_circuit_division` 1/1; prover guard-flow
  8/8; `compile_time_integer_division_zero_is_diagnosed` 1/1.
- Quick gate after top-level const/init typechecking:
  `target/gate-results/20261223T105129Z-1a06984055b4/manifest.json` — 4,878
  passed, 0 failed.
- Full workspace gate after the `$` evaluator diagnostic fix:
  `bash scripts/gate.sh full` — 5,608 passed, 0 failed, 24 skipped
  (839.272 s). The full run has no manifest; its result is recorded here.
