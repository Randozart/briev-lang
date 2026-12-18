# Plan: next steps after b8mid — compiler work + engine continuation

**Date:** 2026-12-18
**Depends on:** b8mid commit `a049f9f`, #309 (OPEN), #280 (OPEN).

## Findings

### The b8mid coupling to #309

The b8mid gather now does `g_bact8[...] = Load#(...)` — an **implicit Int→Float** assignment. `Load#` returns `Int` (typechecker line 5211: "reads W bytes as an integer"). There is **no float-returning load intrinsic**. So the gather is bit-identical **only because** #309's current behavior (implicit = bitcast = `f32::from_bits` = bit-preserving float copy) is in place.

**If #309 is resolved with option (b)** (reject implicit Int→Float, require explicit casts), the b8mid gather will **break** — it will need `Load#(...) as Data as Float` (the bitcast lane) or a new float-returning load intrinsic.

### Compiler work that "neatly merges"

1. **Float-returning load intrinsic** (`LoadFloat#` or make `Load#` return the pointee type for typed pointers). This would let the b8mid gather avoid the implicit Int→Float coupling entirely. This is a clean, self-contained compiler feature.

2. **#309 resolution** (option (a) or (b)). This is the actual defect — the implicit Int→Float coercion lowers as bitcast instead of numeric. The compiler side needs to decide the design (a: numeric lane, b: reject implicit).

3. **#280** (GPU lane: resident device arrays + re-armable counted work). This is the last open engine blocker for the GPU path. It's a compiler feature (device memory residency), not something I can do directly.

### Engine work (my scope)

1. **Q20-C (n_draft=5)**: 10 `qb5_acc_*` + `qb5_row`, 5-lane batch phases (`b4in/b4out/b4gu/b4dn/bh4`), generator changes in `tools/gen_q17_mtp.py`. This is the next engine feature.

2. **Q20-C prefill batch-8**: `rlisten` changes (`rph=20` hardcode) for multi-turn prefill.

3. **GPU lane** (after #280): quantized kernels using `a4p_reuse` as baseline.

## Plan

### Compiler side (file issues / handoff)

1. **File a new issue** for the float-returning load intrinsic (or document that `Load#` should return the pointee type for typed pointers). This is the clean "merge" that would decouple the b8mid gather from #309.

2. **Track #309** — when the compiler side decides (a) or (b), update the b8mid gather accordingly. If (b), the gather needs `Load#(...) as Data as Float`. If (a), the gather stays as-is (implicit = numeric = correct).

3. **Track #280** — the GPU lane blocker. When it lands, revisit the quantized kernels.

### Engine side (my scope)

1. **Q20-C (n_draft=5)** — the next engine feature. Scope: 10 `qb5_acc_*` kernels + `qb5_row` dispatcher, 5-lane batch phases, generator changes.

2. **Q20-C prefill batch-8** — `rlisten` changes for multi-turn prefill.

3. **GPU lane** (after #280) — quantized kernels.

### Invariants

- **I1**: b8mid token parity (already verified: `760 6511 314 9338 369 2972 57590 159034 248046`).
- **I2**: b8mid coupling to #309 is documented and tracked (not a silent dependency).
- **I3**: Q20-C preserves the Q18 token chain (bit-identical when disabled via env gates).
- **I4**: No engine behavior change until Q20-C is implemented and verified.

## GRIND tasks (after operator confirms)

### Compiler side
- [ ] File issue: float-returning load intrinsic (or document `Load#` pointee-type return)
- [ ] Track #309 decision (a/b) and update b8mid gather if needed
- [ ] Track #280 (GPU lane)

### Engine side
- [ ] Scope Q20-C (n_draft=5): 10 `qb5_acc_*` + `qb5_row`, 5-lane batch phases
- [ ] Implement Q20-C (generator changes + kernels)
- [ ] Verify Q20-C token parity + timing
- [ ] Commit Q20-C

## Recommendation

**Q20-C first** (engine side, my scope). The compiler side (#309, #280, float-load intrinsic) is handoff work — file the issues and track them, but don't block the engine on them. Q20-C is the next concrete win that I can execute directly.
