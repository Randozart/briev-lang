---
schema: "codex-work-plan/v1"
created_at: "2026-12-23T22:18:31+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "a30a38a2e748c8270c4ce1a918986e1a549151f6"
supersedes: []
superseded_by: []
related:
  - "docs/plans/2026-12-23-213002-runtime-rebaseline-and-c-parity.md"
  - "benchmarks/results/2026-12-23-runtime-rebaseline.md"
---

# Benchmark workload validity repairs (WP-C)

## Purpose

Repair workload definitions whose current outputs do not observe the work they
claim to measure, and stop treating `queue_drain_idio`'s counter-only
cross-reference as C parity.

## Scope

Only benchmark workload sources and their reference C sources:
`arena_bump`, `linked_list`, `stack_push_pop`, and `queue_drain_idio`.
Harness mechanics and compiler code are owned by the parallel work packages.
No benchmark names, language syntax, strategy keywords, or C flags are changed.

## Approach

1. `arena_bump`: retain the bump-allocator loop, then compute a checksum over
   the initialized arena slots on both sides and print it. This forces the
   backing stores to remain observable rather than letting Clang fold the C
   loop to `sum += i`.
2. `linked_list`: use each allocated node's value and, after building, both
   traverse and reclaim every node symmetrically. Print both the build sum and
   the traversal checksum so allocation, linking, loading, and reclamation are
   observed and outputs cannot be empty at small bounds.
3. `stack_push_pop`: capture each popped value into a checksum and print it at
   the periodic boundary and at completion on both sides, so the destructive
   extract is not discarded and small-bound runs produce comparable output.
4. `queue_drain_idio`: classify it as a Briev-native correctness workload with
   no matched C performance reference; do not let a counter-only control be
   cited as C parity. The harness owner will exclude its ratio from C-parity
   timing.

## Meaningful alternatives and tradeoffs

- Threading a value through the hot loop would observe `Store#`/`Load#` but
  could still be forwarded by both optimizers; post-loop memory checksums make
  the arena backing store itself observable.
- Removing the linked-list reclamation to make it faster was rejected: it makes
  Briev faster only by doing less work than the C reference.
- Adding volatile accesses or user strategy keywords was rejected: observation
  must come from ordinary language semantics and matching C behavior.

## Affected contracts and documentation

- Update workload header comments to state exactly what is observed.
- Record the quarantine/classification in the benchmark result record's existing
  correction section if needed; historical result tables stay untouched.

## Verification

- Rebuild each changed `.bv` and C reference with the harness's exact flags.
- Run BOUND=5 and a non-multiple bound (for example BOUND=7) first; verify exact
  outputs and no diagnostics.
- Run the focused harness correctness path for the four names at a small bound.
- Run `cargo fmt --check` (no Rust changes expected) and inspect `git diff
  --check`; report any harness-level exclusion not owned here.


## Results (2026-12-23)

- `arena_bump`: both sides now checksum only initialized 64-byte arena slots
  after the loop (`BOUND=5` output `0\n10\n10`; `BOUND=7` matches). The C
  disassembly retains a store per iteration and a post-loop checksum scan
  instead of folding to `sum += i`.
- `linked_list`: both sides build, observe, traverse, and reclaim the same
  linked list; `BOUND=5` and `BOUND=7` each produce `10\n10` and `21\n21`.
  Tail-call optimization turns both build and release recursions into loops.
- `stack_push_pop`: the destructive pop is captured into an observable sum;
  `BOUND=5` produces `10`, `BOUND=7` produces `21`, and `BOUND=5000000`
  produces one `12499997500000` record on both sides.
- `queue_drain_idio`: classified in its source header as a Briev-native
  correctness workload with no matched C reference. Harness enforcement (do
  not publish a C-parity timing ratio against `queue_drain_sym_c`) remains for
  the harness owner; it cannot be expressed in the workload file alone.
- Focused checks: Briev release builds of the three repaired `.bv` files
  succeeded; C references compiled with the harness flags; the focused
  `build_and_bench.sh --correctness <name>` path reported MATCH for all three;
  `git diff --check` is clean. `praetor validate --warn --target benchmarks`
  reported no diagnostics for the changed workloads; its non-zero exit is from
  pre-existing `benchmarks/rbv_ir_check.py` and
  `benchmarks/intel_ptl/harness.py` complexity findings. Full workspace gates
  were left to integration because the shared tree contained concurrent harness
  edits.


## Integration follow-up (2026-12-24)

- `56cb1684a` completes the harness side of the `queue_drain_idio`
  quarantine: native-only build path, no C reference build, no ratio/winner;
  the row reports Briev timing and `PASS`.
- Post-fix single-sample BOUND=5,000,000 harness checks matched outputs for
  `arena_bump`, `linked_list`, and `stack_push_pop`; the repaired arena C
  reference now retains the allocated stores and checksum work. Final full
  gate: 5641 passed / 24 skipped.
