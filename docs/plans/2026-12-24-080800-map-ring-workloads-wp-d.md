---
schema: "codex-work-plan/v1"
created_at: "2026-12-24T08:08:00+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "9ef08370b15683e385cc8793b5c3a86d7242e46a"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-24-075823-benchmark-validity-completion.md", "docs/plans/2026-12-23-221831-benchmark-workload-validity.md", "docs/architecture/benchmark-strategy.md"]
---

# map/ring workload matching (W1)

## Purpose

Make the `hash_ops_idio` and `ring_buffer` benchmark pairs measure the same
work as their Briev sources, so the next runtime baseline can use their ratios
without a structural-comparator caveat.

## Scope

Only `benchmarks/hash_ops_idio_c.c`, `benchmarks/hash_ops_idio.bv` (comments),
`benchmarks/ring_buffer.bv`, and `benchmarks/ring_buffer_c.c` plus this record.
No compiler, harness, result-table, or other benchmark edits; W3/W4 own shared
harness and baseline files.

## Approach

- `hash_ops_idio_c.c` mirrors the Briev `HashMap` constructor capacity `N` and
  rehash-on-full behaviour, with 64-bit keys/values and 1-byte occupancy. The
  remaining Briev 8-byte occupancy width is recorded as an explicit compiler
  target in both source headers instead of pretending the pairs are byte-for-byte
  identical.
- `ring_buffer.bv` / `ring_buffer_c.c` become BOUND-driven and perform a
  symmetric fill, then one dequeue and one enqueue per iteration (FIFO, dequeue
  first so the full ring's head slot is read before reuse). Both advance
  `head` and `tail` across multiples of CAP, accumulate dequeued payloads, print
  the running checksum every 5M operations, and print a final checksum derived
  from the accumulated payloads and current ring slots. The obsolete claim that
  two reactive transactions run async is removed: the ordered pair runs in one
  reactive loop, which is the exact C loop shape and avoids implicit or
  explicit concurrency not needed to measure the ring path.
- `ring_buffer_runtime` is left untouched because it is a plain BOUND loop with
  no ring state and does not share the ring source role.

## Alternatives rejected

- Keeping C at capacity `2*N`/byte occupancy was rejected because the Briev map
  constructor uses capacity `N` and i64 occupancy; a capacity mismatch hides
  which side's table strategy wins.
- Keeping the enqueue-only ring was rejected because head never advances, wrap
  has no consumer-visible effect, and the workload measures stores rather than
  FIFO ring traffic.
- Two concurrently firing reactive nodes were rejected because their ordering
  would be a race unless a phase machine serialized them; the serialized form
  would add reactor overhead not present in the C reference.

## Verification

- Build both Briev workloads and both C references with the harness link/build
  flags; compare outputs at BOUND=5, BOUND=7, BOUND=5000000, and the timed
  geometry, requiring non-empty matching output at BOUND=7/5M.
- Inspect the linked binaries/LLVM to confirm the ring dequeue load and
  rehash/table work are retained rather than folded away.
- Run focused harness correctness (`build_and_bench.sh <name>`) for both rows;
  `git diff --check`; `cargo fmt --all -- --check`; and `praetor validate` on
  changed source paths. Full suite/re-baseline are owned by W4.

## Results (2026-12-24)

- `hash_ops_idio_c.c`: C reference now uses capacity `N` (zero capacity maps to
  256 as in `HashMap::init`), linear probing, and the same rehash-on-full path
  as `std/collections.bv`; occupancy stays a 1-byte column. Briev matching
  output verified at BOUND=0, 5, 7, 5,000,000, 1,048,577, and 50,000,000
  (`/tmp/wp_d_verify1/h{b,c}_*`, all `cmp` clean). Warm 5M user time: Briev
  0.080-0.084s vs C 0.078-0.079s (about 1.03-1.06x), with the remaining
  24-vs-17 bytes/slot occupancy width recorded as the explicit Briev target.
- `ring_buffer.bv` / `ring_buffer_c.c`: the pair now initializes the first
  HALF (`CAP / 2`) of the ring, then performs one dequeue and one enqueue per
  BOUND step. Head and tail therefore address different slots and wrap
  independently at CAP; both sides print the dequeued-payload checksum every
  5M steps and a final live-ring checksum. Briev matching output verified at
  BOUND=0, 1, 5, 7, 512, 1024, 1,048,577, 5,000,000, and 50,000,000
  (`/tmp/wp_d_verify2/r{b,c}_*`, all `cmp` clean; BOUND=5 output `19`,
  BOUND=7 `34`, BOUND=5,000,000 2 lines, BOUND=50,000,000 11 lines). Warm 50M
  user time: Briev 0.069-0.082s vs C 0.072-0.083s (parity). Linked disassembly
  at the timed bound retains distinct masked indices for the ring load
  (`add (%r14,%rdx,8),%r12`) and tail store (`mov %r13,(%r14,%rax,8)`), and
  the init retains the unrolled 16-store half-fill loop.
- Focused harness correctness: `bash benchmarks/build_and_bench.sh
  --correctness hash_ops_idio` and `... ring_buffer` both report MATCH at
  BOUND=5 and BOUND=50,000,000.
- Cross-package handoff: `ring_buffer` now honors `BOUND` instead of fixing
  `TOTAL=50,000,000`. The parallel harness-classification package currently
  declares `ring_buffer` in `BENCH_FIXED_WORK` (and `tests/benchmark_compile.rs`
  in `FIXED_WORK`); integration must remove it there so geometry reports the
  real `BOUND=...` instead of `WORK=fixed(BOUND ignored)`. Gate tests still
  pass either way because membership permits a BOUND-reading source. The
  `docs/architecture/benchmark-strategy.md` `ring_buffer` row (still describing
  a folded while-loop) and the old `build_and_bench.sh` fixed-work comment also
  need the same harness-owner update.
- `git diff --check` clean; `cargo fmt --all -- --check` is blocked only by
  pre-existing unformatted lines in the parallel WP-F
  `tests/benchmark_compile.rs` edits; `praetor validate --warn --target
  benchmarks` reports only pre-existing `rbv_ir_check.py` / `intel_ptl/harness.py`
  complexity findings. No compiler or harness source was edited by this package.

## Integration (2026-12-24)

- Removed `ring_buffer` from `BENCH_FIXED_WORK` (`benchmarks/build_and_bench.sh`)
  and `FIXED_WORK` (`tests/benchmark_compile.rs`). The BOUND-driven source now
  reports `Geometry: BOUND=...`; the fixed-work rows are the six remaining
  fixed sources (`ws_frame` etc.).
- The harness test that asserted fixed-work geometry on the default fixture now
  names `ws_frame`; a new control asserts a BOUND-driven row reports
  `Geometry: BOUND=50 REPS=1 CAP=1s` and never `WORK=fixed`.
- `hash_ops_idio` capacity note verified: a 4-entry probe into a capacity-4
  HashMap kept `cap == 4` (the Nth insert sees `count = N-1`), so the
  rehash-on-full branch is mirrored in both sources but not taken by the
  N-insert workload. Both source comments now say so instead of claiming
  growth fires.
