---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T22:52:20+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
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
