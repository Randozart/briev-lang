# Plan: close #308 (invalid), file the real defect, unblock b8mid

**Date:** 2026-12-18
**Depends on:** RESEARCH note `.opencode/plans/2026-12-18-1500-out-keyword-research.md`

## Summary of findings (verified)

1. **#308 is a misdiagnosis.** My probe wrote `(base as Data) as Float` / `dst[i] = base + i`
   (implicit Int→Float), both of which lower as the **bitcast Data lane** (`f32::from_bits`).
   The "garbage" value was the correct bitcast result, not a write-loss.
2. **Cross-defn `Ptr<Float>` writes WORK** with explicit `as Float` (numeric lane = `sitofp`).
   Verified: Experiment D passes (`buf[0] == 100.0`).
3. **`out` is orthogonal** — an observability pin (DCE/folding), not an effect declaration.
   Not needed for the engine.
4. **A real defect exists:** implicit Int→Float element assignment lowers as bitcast
   (`trunc`+`bitcast`), inconsistent with explicit `as Float` (numeric `sitofp`).
   Typechecker admits it via `construction_accepts_numeric` (`src/typechecker/mod.rs:2197`),
   but the LLVM emitter takes the Data lane (`src/backend/llvm/emit_expr.rs` implicit path).
5. **b8mid is unblocked** — use explicit `as Float`; #275 region proofs cover parallel workers.

## Work items

### 1. Close issue #308 (invalid / misdiagnosed)

- Add a comment to #308 explaining the `from_bits` bitcast lane + Experiment D positive evidence.
- Close with label `invalid` or `wontfix` (the behavior is by design — the Data lane is
  bit-preserving per `casting-protocol.md:45-54`).

### 2. File a NEW issue: implicit Int→Float coercion lowers as bitcast

- Title: "Implicit Int→Float element assignment lowers as bitcast (trunc+bitcast), not numeric (sitofp)"
- Minimal repro: Experiment F vs G (`dst[i] = base + i` vs `dst[i] = (base + i) as Float`).
- LLVM evidence: `trunc i64→i32` + `bitcast i32→float` vs `sitofp i64→float`.
- Decision wanted: (a) implicit coercion takes the numeric lane (`IntToFloat`), or
  (b) typechecker rejects implicit Int→Float (explicit cast required — "disclosed special
  treatment", consistent with the `#`-marker rule and `Int * Float` type error at
  `src/typechecker/mod.rs:130`).
- Label: `bug` (inconsistent lowering) or `design` (needs a ruling).

### 3. Fix my untracked test `briev-lang/tests/tier1/ptr_crossdefn_write.bv`

- Option A: rewrite with `as Float` (numeric lane) so it pins the POSITIVE behavior
  (cross-defn `Ptr<Float>` writes work with explicit cast).
- Option B: delete it (the bitcast probe is a false positive; the positive case is
  already covered by Experiment D).
- **Prefer A** — it documents that cross-defn pointer writes work, with the correct lane.

### 4. Unblock engine work (b8mid / decoder dedup)

- No compiler prerequisite remains. Use explicit `as Float` in the engine's pointer writes.
- #275 region proofs (`array_regions.rs`) cover the parallel-worker case (disjoint regions).
- Proceed with GRIND task 3 (apply #274/#275 to b8mid) once the operator confirms.

### 5. Optional docs line (non-blocking)

- Add a one-line caution in `docs/architecture/casting-protocol.md` or SPEC §14.2:
  "`(n as Data) as Float` = `from_bits` (bitcast), NOT numeric; use `n as Float` for
  numeric conversion."

## Invariants

- **I1**: #308 closed with the bitcast explanation + positive evidence.
- **I2**: New issue filed with minimal repro + LLVM evidence + decision request.
- **I3**: `tests/tier1/ptr_crossdefn_write.bv` rewritten (or deleted) — no false-positive test.
- **I4**: b8mid unblocked — explicit `as Float` works; #275 covers parallel case.
- **I5**: No engine behavior change yet (GRIND task 3 pending operator confirmation).

## Sequence

1. Close #308 (comment + close).
2. File new issue (bitcast vs numeric lane inconsistency).
3. Rewrite `ptr_crossdefn_write.bv` with `as Float` (or delete).
4. Confirm b8mid unblocked (operator decision on the new issue's design ruling).
5. (Optional) Docs line.

## GRIND tasks (after operator confirms)

- [ ] Close #308
- [ ] File new issue
- [ ] Rewrite/delete `ptr_crossdefn_write.bv`
- [ ] Verify briev-infer test suite (39/41 CPU, 2 GPU environmental)
- [ ] (Pending operator ruling) Apply explicit `as Float` to b8mid (GRIND task 3)
