---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T11:59:43+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "2cc0f95e268f399c7fd0d38493a24c2f46a86b5f"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-02-typed-hir.md", "docs/plans/2026-11-04-typed-hir-h3-h5-execution.md", "docs/plans/2026-11-30-233021-plugin-scheduler-ownership.md", "docs/plans/2026-12-15-110926-software-hold-hir-activation.md"]
---

# hir-authority-and-native-stability

## Purpose

Finish the H3–H5 migration with one validated semantic program shared by build, check, test, and native emission. Maintain native correctness and performance throughout.

## Approach and alternatives

Inventory remaining AST dependencies, then transfer authority one consumer at a time. Use software hold as the first end-to-end migration. Preserve a parity oracle until each consumer has independent evidence of coverage.

- A single cutover would bundle fidelity, proof and emission failures. Keeping dual semantic implementations indefinitely would preserve drift. Transfer authority in slices, with a named compatibility boundary and an exit test for each slice.

## Scope and documentation

Compiler frontend, proof and effect consumers, interpreter, native LLVM emission and the remaining backend adapters. Update the architecture reference with each authority transfer. Update SPEC §9.4.2 only when additional hold behavior is implemented and verified.

## Verification

- Record the current coverage census and freeze fixtures. Run repository gates, applicable emitter and device checks, and compare performance against a source-bound baseline before retiring each compatibility boundary.

## Baseline

Local `main` is at `2cc0f95e2`. HIR is the default LLVM path, with an AST
opt-out and per-statement AST fallback. Backend analysis builds HIR from
the transformed AST. Build, check and test each call the software hold
pass. It reads HIR and projects edits back to AST before contract checking.
The test interpreter loads AST. The hold commit passed 4,498 quick-gate
tests, complementary conformance, and native hold controls in both modes.
These results establish the starting point for the migration. They do
not establish full HIR coverage or a performance baseline.

See the [original HIR design](2026-11-02-typed-hir.md), the
[H3–H5 execution record](2026-11-04-typed-hir-h3-h5-execution.md), the
[plugin scheduler plan](2026-11-30-233021-plugin-scheduler-ownership.md),
and the [software hold activation plan](2026-12-15-110926-software-hold-hir-activation.md).

## Implementation sequence

1. **Measure where AST still owns a decision.** Trace build, check and
   test through plugin expansion, contract checking, analysis, interpreter
   execution and LLVM emission. Record each semantic consumer's input,
   owner and reason for fallback. Reuse the HIR unsupported audit,
   statement counters and parity fixtures. For each target lane, record
   the number of successfully exercised programs and callables,
   native-HIR and fallback counts, and the reason for every exclusion.
   Prove the census detects a deliberately forced fallback. This inventory
   is the first handoff and determines the order of later ports.
2. **Establish one checked semantic boundary.** Share frontend preparation
   and HIR construction across the three entry points while preserving
   their existing project-resolution and test behavior. Resolve lexical
   binding identities and source locations. Make types, effects and proofs
   belong to the HIR revision that produced them. Inventory late plugin
   edits and check that each is either read-only or invalidates and
   rechecks the affected facts before consumption. Prove this with a
   positive early edit and a negative late edit that would otherwise leave
   a stale fact.
3. **Move software hold end to end.** First preserve the current Boolean
   subset. Give compiler-generated writes fresh identities, check them
   with the same contracts as authored writes, and make scheduling and
   observation consume the same lowered body. Retire the hold-specific AST
   projection when those consumers and the reference interpreter have
   parity. Then extend proofs for scoped locals, instance state, chained
   laws and convergent updates. Use call effects and alias evidence to
   distinguish writes that preserve the invariant from unresolved writes.
   Treat concurrent or host-visible observation as a separate proof
   obligation. SPEC §9.4.2 remains the acceptance contract.
4. **Retire native fallback by statement and expression family.** Resolve
   missing semantic facts in the frontend and keep physical layout in the
   target. First close each family under direct native HIR emission,
   including generic and member bodies. Then remove its duplicate AST
   analysis and emitter after the corpus has a positive coverage floor
   and zero fallback for that family. Use the same evidence to migrate
   the remaining target adapters. Retire the global AST opt-out only
   after the supported consumers meet their exit criteria.

Native correctness fixes advance in parallel with this sequence. Review
the contracted-call fix in PR #258 for issue #257, then prioritize #254,
which needs proof of initializer provenance and external escape. Keep
the confirmed signed-zero CLI bug as a separate regression. Avoid
coupling any of these fixes to a compiler-wide cutover.

## Evidence required for each transfer

- Match acceptance, rejection and diagnostic locations across supported
  entry points. Cover startup, an observed activation, close-then-clear,
  mutually exclusive paths, stale facts across calls, and a known
  contradiction for the hold slice. Keep a negative control for every new
  verifier or census gate.
- Run the quick gate, complementary conformance sweep, build and Praetor
  checks. Run full before pushes touching shared analysis. For emitter
  work, compare compatible LLVM IR using `benchmarks/hir_emit_ab.sh` while
  the AST oracle is available. Follow with observable-output parity and
  emitted-IR validation for the affected native and WebAssembly paths.
  Run the existing device checks for device-sensitive changes.
- Before a performance-sensitive implementation, record a clean release
  baseline for all runtime benchmarks under the repository protocol.
  Include compile time, runtime and binary size where the slice can
  affect them. Use the locked baseline worktree for controlled A/B.
  Explain any emission difference and attach same-geometry correctness
  checks before using timing to decide whether to flip a consumer.
- A consumer transfer is disproved by a diagnostic or output regression,
  stale HIR facts after an edit, unaccounted fallback, reduced corpus
  coverage, or a reproduced performance regression. Keep the existing
  authority until the failing case is addressed. Capture evidence per
  commit so unrelated failures remain distinguishable from regressions.

Delegate the read-only census and bounded fixture reviews through the local
VITRIOL provider. Use the reported model identity in the work record and
verify the findings against source and local commands. Parallelize only
independent consumers after the shared boundary is agreed.

## Results and evidence

This plan records the migration sequence. The first implementation
deliverable is the AST-dependency inventory and its coverage controls.

## Change history

- 2026-12-15T11:59:43+01:00 — Plan created before implementation.

## 2026-12-15 — Initial AST-dependency inventory

Measured at `5b7280a05`. The last compiler source change was `2cc0f95e2`.
Both compiler binaries passed `brievc freshness`. Build probes used copied
fixtures, the repository config and standard library, and `BRIEV_HIR_AUDIT=1`.
The release runs checked artifact generation. Debug runs read the existing
statement counters after LLVM generation and counted two source locations
with GDB. Each successful row represents one build. Callables are the
**pre-typecheck HIR audit count**, including imported helpers. LLVM
definitions include generated runtime functions. These counts describe
different stages and cannot be divided to obtain coverage percentages.

| Lane and fixture | Build result | Audit callables | LLVM definitions | Seen / native / paired fallback | Legacy `let` visits / operand-adapter visits |
| --- | --- | ---: | ---: | --- | --- |
| Native, `tests/tier1/iter_chain_multi.bv` | LLVM IR | 218 | 106 | 607 / 605 / 0 | 6 / 227 |
| Native software hold startup and dynamic activation regression | LLVM IR | 218 | 100 | 574 / 572 / 0 | 0 / 198 |
| wasm32 LLVM, `iter_chain_multi.bv` with `--triple wasm32-unknown-wasi` | LLVM IR | 218 | 90 | 607 / 605 / 0 | 6 / 227 |
| Webstack, `tests/fixtures/generic_wasm_scan.rbv` | LLVM IR | 162 | 37 | 223 / 223 / 0 | 0 / 164 |
| LLVM GPU host, `examples/gpu/scale.abv` with `--backend gpu` | LLVM IR | 177 | 42 | 133 / 133 / 0 | 0 / 62 |
| SPIR-V, `examples/gpu/scale.abv` | SPIR-V and runner | 177 | — | No LLVM statement counters | — |
| PTX, `examples/gpu/scale.abv` with `--backend ptx` | PTX and runner | 177 | — | No LLVM statement counters | — |
| CIRCT, `examples/silicon/sensor_die.sbv` | MLIR for one hardware module | 0 | — | No LLVM statement counters | — |
| Electronics, `examples/electronics/led_blinker.ebv` | KiCad schematic and CSV | 1 | — | No LLVM statement counters | — |
| VM, `tests/tier1/iter_chain_multi.bv` | Excluded, VM rejected lists and loops | 218 | — | No emitted bytecode | — |
| VM, scalar `plus_one` with `--no-std` | Excluded, helper references failed typecheck | 13 | — | No emitted bytecode | — |

The probes exercised artifact emission. Device execution and timings were
outside this inventory. The silicon fixture has ports and no callable
bodies. It cannot serve as a positive callable floor for a CIRCT migration.
The `.bad` compiler has its own parser and was outside the Briev HIR
pipeline probes. Full command output, fixtures, debugger script and binary
fingerprints are in `/tmp/briev-hir-census.nGHVNZ`.

### Where AST retains authority

| Consumer | Present dependency and removal criterion |
| --- | --- |
| Frontend | [Build](../../src/compile.rs), [check and test](../../src/pipeline.rs) separately run syntax expansion and AST typechecking. Build and test invoke Typed plugins at different points relative to lifecycle lowering. Establish a shared boundary with tested phase order and acceptance parity. |
| Contracts and effects | `check_types` calls the [AST typechecker](../../src/typechecker/mod.rs). Build also runs AST body verification, protocol checks and resource summaries. [Backend analysis](../../src/backend/mod.rs) selects many HIR results but still passes AST into reclamation and derives overwrite loops and destination ownership through AST. Transfer each fact producer together with its consumer. |
| Plugin edits | [Build](../../src/compile.rs) supplies mutable AST at Typed, Normalized, Verified, Allocated and Provenanced. [Stage validation](../../src/macros/actions.rs) checks certain declaration kinds and annotations. Record the effects of body edits and verify rechecking or invalidation at the phase where each edit is admitted. |
| Interpreter and hold | [The test engine](../../src/test_engine.rs) loads and executes AST. [Software hold](../../src/hir/software_hold.rs) currently projects the derived writes onto AST before contract checking. Move this feature to the shared validated body once both consumers can read it. |
| Native LLVM and Webstack | [Callable pairing](../../src/backend/llvm/mod.rs) and [emission](../../src/backend/llvm/emit_hir_stmt.rs) still need source statements. The [operand adapter](../../src/backend/llvm/emit_expr.rs) can convert HIR expressions to AST inside a successful native statement. Port one expression family at a time and measure the actual adapter calls. |
| Other targets | [Dispatch](../../src/compile.rs) hands CIRCT AST and dependency facts, hands electronics an analyzed netlist, hands GPU package generation AST and analysis, and hands the VM typed AST. Give each lane its own positive work unit before requiring zero legacy consumption. |

### Counter controls and next implementation

`emit_body_statement` and `emit_children_pair` increment fallback when
a paired HIR statement declines. A missing pair is outside that count,
and pure inserts affect `seen` without entering the two paired outcomes.
The debugger's legacy `let` breakpoint counts one matched AST arm. Its
operand-adapter breakpoint counts visits to conversion, including an
attempt that might fail. Neither breakpoint counts every use of AST.

The existing three focused emitter tests passed. Their forced `Other`
statement increments paired fallback from zero to one. The absent-pair
control emits through AST with all three paired counters zero. The
length-mismatch control rejects the pair. The generic fixture gives an
end-to-end control for the coverage blind spot, with zero paired fallback
and positive legacy and adapter visits. The local VITRIOL worker, reported
as Lapis Occultus, identified the unpaired and scope-mismatch blind spots.
The counters, insert accounting and adapter observations above were checked
independently.

The next implementation slice is an opt-in LLVM coverage report that
records pair rejection, AST-only entry and operand conversion at their
decision sites. Keep successful inserts and skipped inserts distinct
from paired statement outcomes. Require a positive paired-work floor, a
forced paired fallback, and a forced missing-pair case before treating
the report as a gate. Start with native LLVM and Webstack. The other
target lanes need evidence from their own emitter entry points.
