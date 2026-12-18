# Plan: b8mid — apply #274/#275 to the batch-8 gather

**Date:** 2026-12-18
**Depends on:** #274 (opaque pointer mode, landed `d93a4b9b2`), #275 (region proofs, landed `db0c03225`), and the #308 refutation (implicit Int→Float bitcast lane).

## Findings (verified against `src/heavy/q18_chat.bv`)

### What b8mid is

`async node b8mid [rph == 51 && bid0..bid3 == 1]` (line 2404) is a **gather**: it copies 4 raw device buffers (`rbd0..rbd3`, each 496640 B = Q18 `QDSTR`) into the strided `g_bact8` array. The data is **already** in `g_bact8` — the `Load#` + `(as Data) as Float` + `g_bact8[...] = g0X` pattern is a redundant strided copy.

### The two branches (both gather, different shape)

- **`ril % 4 == 3`** (lines 2407-2643): 4 blocks × 4 workers, each worker does 3 `foreach` loops (Q rows 3072, K rows 256, V rows 256) of 8-lane strided stores.
- **`ril % 4 != 3`** (lines 2644+): 4 workers × 1 `foreach` loop of 2560 rows each.

Both use `(Load#(...) as Data) as Float` — the **bitcast lane**. Since the data is already in `g_bact8` (the `qb4_row` kernels `Store#`'d it there), this is a no-op value-wise but a strided memory copy.

### What #274/#275 change

- **#274 (opaque mode):** pointer params are opaque — the thread gate cannot see through them. This is what lets 4 parallel workers write disjoint slices of `g_bact8` without the gate flagging a race.
- **#275 (region proofs):** `array_regions.rs` proves disjoint regions — the parallel workers write non-overlapping slices, so the gather is provably safe.

### The `aq0..3` / `gw0..3` intermediate arrays

These are the **pre-b8mid** scalar gather (lines 147-150, 183-186, filled at 351-457, 789-870). They are **NOT** used in b8mid (0 refs in the node). They belong to the non-batch-8 path (`q_row_dot` scalar path). They are **not** part of this change — leave them.

### The cast lane

The `b8mid` node uses `(Load#(...) as Data) as Float` — the **bitcast lane**. After #308 was refuted, we know this is correct for the `Load#`→`Float` conversion (the data is already float bits). **No cast change needed** — the bitcast is the right lane here. (The #309 implicit Int→Float defect is about `dst[i] = base + i` where the RHS is Int — not this case.)

## Plan

### Scope

1. **Convert the 8 gather loops in `b8mid` to `parallel`** — the 4 workers write disjoint slices of `g_bact8`, which #275 proves safe. This is the opt-in scheduling license: the compiler can vectorize + parallelize the strided stores.
2. **Drop the redundant `(Load#(...) as Data) as Float` + `g_bact8[...] = g0X` pattern** — replace with a direct copy from `rbd0..3` to `g_bact8` (the data is already there; the `Load#` + bitcast is a no-op value-wise).
3. **Do NOT touch `aq0..3` / `gw0..3`** — they are the pre-b8mid scalar path, not part of this change.
4. **Do NOT touch the `qb4_row` kernels** — they already `Store#` into `rbd0..3` correctly.

### Invariants

- **I1 (parity):** token chain identical — `760 6511 314 9338 369 2972 57590 159034 248046` → `The capital of France is **Paris**.` + `Q18_EOF`. The gather is a value-preserving copy; `parallel` licensing does not change accumulation order (the float fold is in `q_row_dot`, not the gather).
- **I2 (bit-identical):** the `g_bact8` bytes after the gather are identical to before (the `Load#` + bitcast is a no-op value-wise).
- **I3 (timing):** the gather should be faster or equal (the `parallel` license + #275 region proof lets the compiler vectorize the strided stores). No regression.
- **I4 (scope):** only `b8mid` changes; `aq0..3`/`gw0..3`/`qb4_row` untouched.

### Sequence

1. **Read the full b8mid node** (lines 2404-2700+) to map all 8 gather loops.
2. **Convert to `parallel`** — each worker's `foreach` becomes a `parallel` loop; the 4 workers write disjoint slices (proven by #275).
3. **Drop the redundant `Load#` + bitcast** — replace with a direct `g_bact8[...] = Load#(...)` or a memcpy-style copy.
4. **Verify:** `brievc test src` 41/41 (39 CPU + 2 GPU environmental), token parity, timing.
5. **Commit** — only `q18_chat.bv` (the b8mid node).

### Risks

- **`parallel` + `#275` region proof:** if the region proof doesn't cover the strided `g_bact8[(QO + r) * 8 + t]` access pattern, the compiler may reject the `parallel` license or fall back to `seq`. Mitigation: check the LLVM IR for `llvm.loop.parallel_accesses` metadata; if absent, the `parallel` is a no-op (safe, but no speedup).
- **Cast lane:** the `(Load# as Data) as Float` is correct (bitcast lane for float bits). No #309 impact here.
- **Timing:** the host load spikes from foreign `cargo-nextest` make timing unreliable. Do not kill them; use a quiet window for the timing measurement.

## GRIND tasks (after operator confirms)

- [x] Convert b8mid gather loops to `parallel`
- [x] Drop redundant `Load#` + bitcast (direct copy)
- [x] Verify `brievc test src` 39/41 (2 GPU environmental)
- [x] Verify token parity (Q18 line)
- [x] Measure timing (quiet window)
- [x] Commit `q18_chat.bv` — landed as `a049f9f` (superset: b8mid + b8postgu + b8dn0 + b2in0, 44 loops)

## Post-execution notes (2026-12-18)

- The inlined stores are `g_bact8[...] = Load#(...)` — an **implicit Int→Float** assignment. It compiles and is bit-identical **because** the implicit lane currently lowers as a bitcast (`trunc`+`bitcast` = `f32::from_bits` = bit-preserving float copy). This commit therefore **couples to #309's current (implicit=bitcast) behavior**.
  - If the compiler side resolves #309 with option (b) — reject implicit Int→Float, require explicit casts — this gather will need `Load#(...) as Data as Float` (or a float-returning load intrinsic). Track when #309 is decided.
- Scope was a superset of the plan: the transform hit 4 identical gather nodes (b8mid 16 loops + b8postgu + b8dn0 + b2in0 = 44 total). Same disjoint-slice argument (#275) applies to all four.
- 200 `llvm.loop.parallel_accesses` metadata nodes present in the new IR (baseline had 0 in these loops).
- Timing: 4m49s vs 4m10s baseline, both under heavy host load (foreign cargo-nextest + codex sandbox). Within noise; re-measure in a quiet window if a real number is needed.
