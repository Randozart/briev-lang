---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T22:52:20+01:00"
timezone: "Europe/Amsterdam"
status: "done"
baseline_commit: "3f1b1c7f732ac97a308ea8a01cf7376e3ae65cd9"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-14-223748-native-validation-recovery.md"]
---

# process-global-ownership

## Purpose

Reclaim provably process-private global initialization allocations after their final use on hosted native exits.

## Approach and alternatives

First make global initialization allocation IDs and their uses visible to both reclamation walks. Distinguish process-private globals from the existing callable-boundary escape roots while preserving their joint treatment for callable proofs. Lower only proven initializer-site ownership, keeping the node region and its bounded live set independent. Reuse managed program-end and normal return boundaries after last observable uses.

- Treat initializer ownership as a distinct process-boundary proof. A whole-process frame that adopts unrelated allocations can produce a clean exit report while allowing unbounded live heap. Removing suspension without proving privacy can reclaim published storage prematurely.
- The existing AST and HIR walks register global types but schedule analysis from callable body roots. Model initializer expressions and the stores to globals before attempting lowering. Preserve the callable proof's existing conservative handling of globals and external roots.
- First prove the simple initializer case. Reassignments, allocation aliases that reach unknown consumers, explicit release and realloc must all participate in the proof if supported. Leave sites with unknown provenance under their existing behavior.

## Scope and documentation

The candidate sources are the AST/HIR reclamation walks and their shared graph, the LLVM reclamation lowering and runtime, and native ownership fixtures. Keep existing comments about suspension for unknown callees and borrowed destinations. Update llvm-memory-management and BUGS when the proof and both exit paths are verified. No language or layout change is required.

## Verification

- Reproduce 24 direct and 128 indirect bytes lost in a process-global List<Int>, with zero Memcheck errors for the otherwise matching local fixture. Test both emitters and O0/O3, normal return and endprogram across calls, multiple nodes and borrowed or published aliases, early exit, and a live-memory bound. Run the existing reclamation runtime and parity suites, quick, complementary conformance, full, Praetor and relevant Kani checks.

## Results and evidence

At 3f1b1c7f7, both fixture variants print 18 with BOUND=1. The global list yields 24 direct and 128 indirect bytes lost. The local variant yields zero Memcheck errors. Both obtain post-init entry regions. LLVM enters the frame in main, suspends tracking for initialization, restores the frame at the init marker, and finishes the tracked scopes at program end. The longer queue also leaks under the barrier path with neither entry-region flag set. This rules out a repair limited to changing how the post-init flag is selected.

Falsification: reject a proof or lowering if it reclaims a borrowed/published alias, misses a normal return or managed early exit of a proved initializer, changes observable output, or retains transient per-iteration allocations. Measure resident memory while running as well as allocations at exit. Keep the matched local/global baseline logs for comparison.

## Change history

- 2026-12-14T22:52:20+01:00 — Plan created before implementation.

### 2026-12-15 — Managed exits and foreign retention

The original `endprogram` fixture and a reactor that converges and
returns each print `18` and lose 24 direct and 128 indirect bytes in
both emitters. A source `main` that prints the same value and returns
normally loses 128 direct bytes with optimized linking. The smaller
loss is specific to that linked binary. Removing initialization
suspension in a scratch copy of the original fixture's LLVM IR removed
both losses and preserved output, demonstrating that the runtime can
drain the tracked initializer allocations.

A C negative control retains a Briev initializer's `Malloc#` pointer and
registers an `atexit` callback that reads it after `main` returns. Both
emitters print `retained=41` with zero Memcheck errors. Forcing a whole
process frame in the emitted IR makes both variants read freed storage
in the callback while reporting that all heap blocks were freed. Keep
this distinct from the private initializer regression. A zero-leak
count cannot establish sound ownership.

For the next implementation slice, build initializer expressions and
their stores in the existing frontend graph. Propagate initializer
identity through consuming roots and check reachability from foreign
arguments, exported storage, and unknown destinations. An unrelated
foreign call with no reachable alias is insufficient to refute privacy.
Carry the resulting provenance to the initializer's emitted allocations,
including those in an inlined constructor. Release proven records on
both managed exits after observable uses. Exercise the private and
retained controls together before changing any default. Shape and
storage placement remain compiler decisions.

## 2026-12-17 — Implemented slice

Implemented `borrow`/`consume` `frgn` parameter annotations and a shared
process-global initializer proof. Direct process-global initializer allocations
are reclaimed on normal and early managed exits when no `consume` or unannotated
object-pointer foreign boundary can retain them; unannotated boundaries are
diagnosed at the call site. Non-direct initializers keep the historical
suspend/restore boundary. The proof is mirrored in both the AST and HIR
reclamation plans and checked by the parity gate, and the LLVM direct/bridge
foreign emitters now convert boxed pointer handles using the recorded value
width instead of an invalid i64-to-ptr call signature.

Evidence: `tests/process_global_ownership.rs` covers direct initializer reclamation
with a malloc/free leak probe, normal and early exits, `borrow`/`consume` FFI
controls, and an old-behavior control that fails the leak probe when initializer
reclamation is disabled. Existing reclamation and parity suites passed, together
with the #254 owner-review gates.
