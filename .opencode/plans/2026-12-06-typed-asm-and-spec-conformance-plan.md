# Typed asm, register facts, and spec conformance — plan

**2026-12-06** · status: PROPOSED · supersedes the proposal in
`.opencode/plans/2026-12-06-register-asm-research-and-proposal.md` (which keeps the
research; this adds the work breakdown, the spec backlog and the gates).

Two tracks, one gate:

- **Track A — spec conformance.** The C-intrinsic tier landed 27 intrinsics and SPEC
  §17.4 documents their semantics, but the *inventory* was never brought into SPEC.
  Measured today: **76 of 160 registered intrinsics do not appear in `spec/SPEC.md`** at
  all. They drift because only the *syntax reference* is machine-gated
  (`src/vocab.rs:702-712`); nothing checks SPEC.
- **Track B — typed asm + register facts.** The proposal: make register facts one config,
  give `Asm#` the operand model `.bad` already proves works, add two physical-register
  intrinsics, retire the inert `reg`, and state the prove/check/declare boundary.

The **gate is the point**: after A5, a new intrinsic cannot land without a SPEC line, so
"the other stuff we added" can never again be something to remember.

---

## 0. Owner decisions (2026-12-06)

Recorded so no later step re-litigates them. Each names the package it constrains.

| # | Decision | Consequence |
|---|---|---|
| D2 | **Raw mode survives.** | B4 adds the optional clobber string; raw stays the disclosed escape; no `.bad` migration of the RV64 examples |
| D3 | **`WritePhysReg#("sp")` is allowed, and must be checkable with an obligation.** | New: a `frame defn` contextual modifier + `check_frame_defns` balance checker (B5b), modelled on `checkfree` (`src/typechecker/mod.rs:5594`, invoked at `:6627`; the modifier is a one-line contextual-keyword addition at `src/parser/definitions.rs:1545`). `sp` writes are illegal without it |
| D4 | **§17.5/§17.6 sit under the existing §17.** | No renumbering; §17.3's stale "§18 intrinsics" cross-ref is corrected to §17.5 in the same edit |
| D5 | **Wide register classes.** | B1/B2 ship `gpr64`/`vec128`/`fp`/`mask`/`flags`; narrow per-target sets (`reg_abcd`, `reg_byte`, `vreg_low16`) stay unmodelled until a consumer needs one |
| D6 | **`ClMul#` ships as a bare intrinsic**, not an `axiom` wrapper. | B3 delivers the intrinsic + table rows + a stdlib *caller* in `std/checksum.bv`; no tautological contract is invented to justify a wrapper (SPEC rejects `[true][true]`, `SPEC.md:2262`) |
| D1 | **Shift counts — SETTLED: total semantics, not masking** (2026-12-06, landed as C1–C5). | A count at or beyond the width yields 0 for `<<` and the sign fill for `>>`; a readable count ≥ width is a compile error; a count typed `Int in 0..W` emits no clamp. Masking was rejected on evidence — it makes `x << 64 == x`, the footgun the change exists to remove. SPEC §17.4 + §15.4c state it; `docs/architecture/register-and-asm.md` records why |

---

## 1. Why the two tracks belong together

Rule 13 (documentation maintenance in plans) says every plan must say which docs change.
The I/O-verified version of that rule is a test. The C-intrinsic programme wrote §17.4 and
updated the syntax reference — but the reference is gated (`vocab.rs` doc test) and SPEC is
not, so the parts that only SPEC carries (normative semantics, lane availability, the
`as`-conversion contract) drifted immediately: §17.4 exists, and 76 other names do not.

Track B adds a new normative surface (asm operands, register classes, the axiom boundary).
If it lands without the gate, it inherits the same debt in the same week. So A5 (the gate)
is a prerequisite for B, not a follow-up.

---

## 2. Ground truth (verified this session)

| Fact | Evidence |
|---|---|
| 160 intrinsics registered; **76 absent from SPEC** | `REGISTERED_INTRINSICS` vs `spec/SPEC.md` (python diff, 2026-12-06) |
| The syntax reference **is** gated: every registered name must appear there | `src/vocab.rs:702-712` (`master_syntax_reference_covers_every_keyword_and_intrinsic`) |
| SPEC is **not** gated by anything | grep: no test reads `spec/SPEC.md` for intrinsic coverage |
| §17.4 is a `##` heading among `###` siblings | `spec/SPEC.md:4106` vs `:3976,4045,4077` |
| The abstract-asm table is one loader + one row type | `src/config.rs:213-262` (`AsmLowering`, `AsmOpEntry { arity, lowerings }`, `ConfigDb::from_quoted_str`) |
| A row is `Op: "arity"; "target:template"; …`; a field **without** a colon is skipped today — so `.bad`-style fields (`roles …`) can be added without breaking existing rows | `src/config.rs:243-260` |
| `emit_asm` builds one hardcoded constraint string for every op | `src/backend/llvm/intrinsics.rs:3247-3261` (`=&r` + `r`×N + `~{memory}`) |
| `emit_asm` also **panics** on unknown op/arity rather than diagnosing | `intrinsics.rs:3312-3326` |
| `.bad` already has the register model **and** a preservation checker | `src/backend/bad/registry.rs:292-340` (`RegProp` + `property()`), `src/backend/bad/contracts.rs:155-200` |
| `.bad` contracts are entry points, reusable by name | `contracts.rs:32` `check_label_contracts`, `:74` `check_inline_contract` |
| Per-name lane remedies already exist (the asm/register work extends them) | `src/backend/normalizer.rs:126` `lane_hint` |
| Backend-conditional rejections have a house-style channel | `src/backend/capabilities.rs:269` `validate_program` (what/why/fix) |
| `reg` is honoured on three lanes, **inert** on LLVM | `src/backend/circt/mem_policy.rs:23`, `src/analysis/kernel_plan.rs:630`, `src/hir/electronics.rs:7043`; experiment: a `reg let` on x86_64 compiles silently, no pin, no diagnostic |
| The backend already emits a full named-register contract for syscalls (twice) | `src/backend/llvm/mod.rs:2825`, `src/backend/llvm/intrinsics.rs:3403` |

---

## 3. Track A — SPEC conformance

### A1. One inventory section, grouped by family (not 76 paragraphs)

Add **§17.5 "Intrinsic inventory and lane availability"** after §17.4. Shape:

1. **The rule** (normative): every `Name#` is compiler-known, registered in
   `src/intrinsic_signatures.rs`, and *available per lane*; a lane that cannot lower one
   must reject it with a remedy (`lane_hint`), never silently.
2. **A family table**: 12 rows, each listing the names and one line of semantics —
   operators-as-intrinsics, bit manipulation, float math, float semantics, memory,
   pointer, collection/op identities, atomics (`Atomic*#` + `*At#` ordering word),
   portable SIMD, GPU/SIMT, OS/process/env/dynlib, control/observability.
   The table carries `[legacy]` markers for `Get#`, `Insert#`, `Length#` (the syntax
   reference already marks them; SPEC must not present them as current).
3. **Five normative statements** where the family line is not enough:
   - *Atomics*: the trailing ordering word (`relaxed`/`acquire`/`release`/`bartered`/`seq`)
     and what `AtomicLoadN#`/`StoreN#`/`*At#` add over C11.
   - *Portable SIMD*: `Simd*#` are **memory-to-memory** element-wise ops, not value ops.
   - *GPU builtins*: geometry ids are lane-scoped; `Barrier#` is a control barrier.
   - *Op identities* (`At#`/`Slice#`/`InsertAt#`/`ExtractFrom#`/`CopyFrom#`/`Count#`/
     `Iter#`/`Step#`/`IsEnd#`/`Current#`/`Append#`/`Prepend#`): they dispatch to the
     receiver's declared `op`, so their semantics are the type's, not the compiler's.
   - *OS boundary* (`SysCall#`, `SysConf#`, `EnvGet#`, `Spawn*#`, `Dl*#`, `HttpFetch#`,
     `ShellCmd#`): observable, host-dependent, and the only family whose behaviour is not
     a function of its arguments.
4. **Fix the heading level** of §17.4 (`##` → `###`) so §17.x is one series.

### A2. Close the two normative holes §17.4 leaves open

- **Shift counts** (`<<`/`>>` when the count ≥ width). Today: poison, undocumented —
  §17.4 says rotate is total and says nothing about shifts, so a reader may infer shifts
  are safe. **Decision required (D-SHIFT):** mask to `bits-1`, or make
  `0 <= n < bits` a **contract precondition**. Recommendation: *precondition + explicit
  statement* — masking hides an off-by-width class and the contract machinery is the
  differentiator; rotate is already total via `RotateLeft#`, so nothing is lost.
- **`as` vs `ToIntSat#`**: §17.4 states it; add the one sentence that `as` is a
  *narrowing* operator whose out-of-range behaviour is a poison the contracts must
  rule out (so a `checkfree`-style obligation is the fix, not a runtime test).

### A3. The gate (A5 above, listed here because it is what makes A1 durable)

Extend the existing doc test, in the same spirit as the syntax-reference one:

```rust
// src/vocab.rs — alongside master_syntax_reference_covers_every_keyword_and_intrinsic
// every registered intrinsic must appear in the SPEC (inventory + semantics).
assert!(missing.is_empty(), "spec/SPEC.md is missing: {missing:?}");
assert!(REGISTERED_INTRINSICS.len() >= 160, "positive floor");
```

The same test should require the §17.5 family table to mention each name, which is what A1
produces. A **ratchet** is unnecessary here (it is an equality, not a budget).

### A4. What Track A is *not*

- Not a rewrite of §17.1–§17.3.
- Not a per-name tutorial: the tutorial is `learn-briev/`, the reference is the syntax
  table, SPEC carries *normative* statements only.
- Not a renumbering: §17.5/§17.6 sit under the existing §17 (which is already the
  "what is a primitive, not a frame property" section); renumbering would invalidate
  cross-references in `docs/` for a cosmetic gain. (Open question Q4.)

**Track A size**: ~150 lines of SPEC + a 20-line test. Mechanical, and the gate is the
deliverable that outlives it.

---

## 4. Track B — typed asm and register facts

Numbering follows the research note's P1–P6, with the SPEC deliverables folded in
(B0/B6).

### B0 — the decision record (no code)

Land the research note's decisions as a short architecture doc
(`docs/architecture/asm-and-registers.md`, ~120 lines): the two surfaces (`.bad` owns
register-heavy bodies; `Asm#` owns one-instruction typed ops), the class/type derivation,
the prove/check/declare boundary (§6 below), and the rejected alternatives (`Reg` values,
`reg` as a speed hint, per-instruction Rust arms). Every later change cites a section.

### B1 — one register table (`config/registers.dbvl`)

- Promote `src/backend/bad/registry.rs:292-340`'s loader to a neutral module
  (`src/registers.rs`), re-exported for `.bad`; **move**, not copy (Rule 17).
- Add a **class** column (`gpr8/16/32/64`, `vec128/256/512`, `fp`, `mask`, `flags`, `x87`,
  `mmx`) and a `reserved`/`not-for-io` property. `.bad` keeps its portable names
  (`r0–r15/sp/pc`) and gains classes where they are not derivable from the name.
- Absent target = does not exist = loud error (keep `.bad`'s rule,
  `bad-registers.dbvl:10-12`).

**Tests**: `every_portable_register_resolves_per_triple` (floor ≥ 18 names × 4 triples);
`reserved_registers_are_rejected_with_a_reason`; `unknown_register_lists_the_known_set`.

### B2 — the row schema (`config/asm-lowering.dbvl` + `emit_asm`)

- Extend `AsmOpEntry` (`src/config.rs:214`) with `roles` (`d1,u2,u3`), `classes`, `clobbers`,
  `options` — the `.bad` row vocabulary (`bad-isa.dbvl:17-20`), parsed from the same
  quoted fields (a colon-less field is already skipped, so old rows keep working).
- `emit_asm` (`intrinsics.rs:3247`) builds the constraint string from the row:
  direction → prefix (`r`, `=r`, `+r`, `=&r` only where a role demands early clobber),
  class → letter (`r`/`x`/`v`/`k`/`f`), clobbers → `~{…}`, options → memory/flags
  behaviour. The hardcoded `=&r`…`~{memory}` disappears for table ops; raw mode keeps
  its current string plus the optional clobber argument (B4).
- **New checked fact**: the compiler owns the template, so it can scan it for register
  tokens and assert each is an operand or in `clobbers`. This is the "checked, not
  declared" upgrade Rust cannot do (`asm!` templates live in user source).
- Replace the `panic!`s at `intrinsics.rs:3312` with capability-style diagnostics where
  the frontend can see the call (keep panic as last resort).

**Tests**: `asm_rows_build_their_constraints` (per row, expected letters);
`asm_row_template_registers_are_declared` (the scanner, with a positive floor);
`constraint_literal_ratchet` (hardcoded letters in `emit_asm` may only disappear).

### B3 — `ClMul#` as the first vector-class row

x86_64 `pclmulqdq` (x-class), aarch64 `pmull` (AES feature), riscv64 **absent** → the
table's "no row = capability error"; `lib/std/checksum.bv` keeps the portable software
path and selects the intrinsic where available. Retires the audit's BLOCKED row.

**Tests**: `clmul_matches_a_software_reference` (tier1, both lanes, pinned vectors);
`clmul_is_absent_on_riscv_with_a_remedy`; `clmul_simd_abi` (the value is `<2 x i64>`/`i128`
at the boundary — the class derives it).

Per **D6** it is a bare intrinsic: no `axiom defn` wrapper, because the only contract one
could state for a carry-less product is a tautology the SPEC already refuses. Trust is
disclosed by the `#` tag and the table row, and the stdlib caller is an ordinary `defn`
whose own contract (if any) is about *its* inputs, not about pretending the ISA is proved.

### B4 — raw mode gains a clobber string

`Asm#("raw", template, "clobbers=xmm1,flags", ops…)` — a string argument, so no grammar
change; the list is validated against B1's names, and an unknown name is a diagnostic
listing the valid set. The author still owns correctness; they no longer own *invisibility*.

**Tests**: `raw_asm_clobbers_are_validated`; `raw_asm_without_clobbers_still_compiles`
(the escape hatch is not gated harder than today).

### B5a — `ReadPhysReg#` / `WritePhysReg#`

Portable names only (`sp`, `tp`, `pc`, `flags`, `cycle`) resolved through B1 →
`llvm.read_register`/`write_register`. Named `PhysReg` because `read_register` is already
the repo's MMIO idiom (`docs/architecture/features/within.md:42`) and the two must not be
confused. `ReadPhysReg#("cycle")` is observable (the value is not a function of the
program); `ReadPhysReg#("sp")`/`("flags")` are not. Writes to `sp` are admitted but gated
by B5b.

**Tests**: `read_phys_reg_resolves_portable_names`; `unknown_phys_reg_lists_valid_names`;
`physreg_cycle_is_observable` (DCE keeps it).

### B5b — the `frame defn` obligation (owner decision **D3**)

`sp` is the one register the compiler's own model depends on, so a write is legal only
where the author has **declared the obligation** and the compiler can **check** it. The
shape is `checkfree`'s, which is the repo's precedent for "a modifier that turns an
assumption into a checked obligation".

**Surface.**

```briev
frame defn push_args(n: Int) [n >= 0] -> Int {
    let sp0: Int = ReadPhysReg#("sp");     // the entry capture — exactly one, before any write
    WritePhysReg#("sp", sp0 - n);          // depth +1
    …                                      // body; sub-calls allowed (the C ABI keeps sp)
    WritePhysReg#("sp", sp0);              // depth back to 0
    term 0;
};
```

**Rules the checker enforces** (`check_frame_defns`, walked with the same scoped-statement
helper `checkfree` uses so the diagnostic can name the offending site):

1. A body containing `WritePhysReg#("sp", …)` must carry the `frame` modifier. Without it:
   *"a body may not write `sp` without declaring the frame obligation — add `frame` to the
   defn, or move the stack manipulation to `.bad`"*.
2. Exactly one entry capture (`let x = ReadPhysReg#("sp")`) before the first write, on every
   entry path.
3. Depth accounting inside the body: a write to a **non-capture** value is `+1`; a write of
   the **capture** value is `−1`; depth may never go negative, and must be `0` at every
   `term`/`return` and at every block exit. (Lexical counting, exactly `.bad`'s
   `push`/`pop` balance rule — `src/backend/bad/contracts.rs:155-200` — not a CFG proof:
   it is sound for nesting and refuses anything it cannot pair.)
4. A write of a value the checker cannot identify as the capture (e.g. a different local) is
   rejected unless it is one of the paired `+1` writes inside the discipline: *"`sp` is
   restored to a value other than the entry capture — restore `sp0`, or declare the
   intent in a `.bad` body"*.

**Why a modifier and not a contract clause.** The obligation is a *control-flow* property
(balanced on every exit), not a predicate over the result; `[pre][post]` over parameters
cannot express it, and inventing a bare contract atom would need prover semantics the
checker already has structurally. The modifier also *discloses* the intent (Rule 3) — a
reader sees `frame` and knows the body owns its stack.

**Tests**: `frame_defn_balanced_restore_is_accepted`;
`unbalanced_sp_write_is_rejected` (write without restore → error naming the write);
`sp_write_without_frame_modifier_is_rejected` (and the message names `.bad`);
`frame_capture_must_dominate_every_write`; `frame_defn_without_sp_write_is_allowed`
(the modifier is a promise, not a requirement to act).

### B6 — `reg` retirement on the LLVM lane + SPEC §17.6

- A `capabilities::validate_program` rule (`src/backend/capabilities.rs:269` channel):
  on the LLVM backend, `reg` on a `let` is an error naming the two supported forms
  (`.bad` `pin`/`declarations`; `Asm#` operand contract) and noting that the accel/CIRCT
  lanes keep it as a memory-space fact. The three existing consumers are untouched.
- **SPEC §17.6 "Typed assembly and physical registers"**: the operand model (direction,
  class, clobber, options), the class↔type derivation, the reserved set, the
  prove/check/declare boundary, and the `reg` rule. One page, and A5's gate forces the new
  intrinsic names in.

**Tests**: `reg_is_rejected_on_the_llvm_lane_with_a_remedy` (asserts the message names
`.bad` and the accel lanes); `reg_still_works_on_accel_lanes` (a kernel-plan fixture).

### B7 — evidence

`gate.sh quick` per package; `gate.sh full` before push; determinism (backend-touching);
`scripts/cross_target_ir.sh` (every class row must resolve on every shipped triple or be
absent); Praetor on `src/backend/llvm`, `src/backend/bad`, `src/config.rs`, `src/registers.rs`.

---

## Invariants

| # | Invariant | Pinned by |
|---|---|---|
| INV-1 | Every registered intrinsic names itself in `spec/SPEC.md` (inventory), and the count floor holds | `spec_covers_every_registered_intrinsic` (+ floor 160) |
| INV-2 | Every registered intrinsic also appears in the syntax reference (the pre-existing gate) | `master_syntax_reference_covers_every_keyword_and_intrinsic` |
| INV-3 | No table op lowers with a hardcoded constraint string: constraints come from the row | `asm_rows_build_their_constraints` + `constraint_literal_ratchet` |
| INV-4 | Every register token that appears in a table template is an operand or declared in `clobbers` | `asm_row_template_registers_are_declared` |
| INV-5 | Every portable register resolves on every shipped triple, or is absent there (never silently remapped) | `every_portable_register_resolves_per_triple` |
| INV-6 | Reserved registers are rejected for asm I/O with a stated reason | `reserved_registers_are_rejected_with_a_reason` |
| INV-7 | `ClMul#` equals the software reference at pinned vectors, on both lanes | `clmul_matches_a_software_reference` |
| INV-8 | Physical-register names are validated; unknown names list the valid set | `unknown_phys_reg_lists_valid_names` |
| INV-9 | `reg` on the LLVM lane is an error naming the remedy; accel lanes still honour it | `reg_is_rejected_on_the_llvm_lane_with_a_remedy`, `reg_still_works_on_accel_lanes` |
| INV-12 | A body that writes `sp` must be a `frame defn`; the diagnostic names `.bad` | `sp_write_without_frame_modifier_is_rejected` |
| INV-13 | Inside a `frame defn`, `sp` depth never goes negative and is 0 at every exit; every write is either a paired `+1` or a restore of the entry capture | `unbalanced_sp_write_is_rejected`, `frame_capture_must_dominate_every_write` |
| INV-14 | `frame` is a contextual keyword only: an identifier named `frame` still works outside the modifier position | `frame_is_contextual_not_reserved` (a fixture using `frame` as a variable) |
| INV-10 | Shift-count out-of-range behaviour is stated in SPEC, and — if the precondition option is chosen — a provably out-of-range count is a compile error | `spec_states_shift_count_semantics` (prose check: the sentence exists) + `shift_count_out_of_range_is_rejected` (a compile-fail fixture) |
| INV-11 | Cross-target: 0 failures on every shipped triple | `scripts/cross_target_ir.sh` |
| INV-16 | A range type is constructed only from a proof — a literal inside the bound, or guards establishing **both** halves — and a reassignment carries the same obligation | `range_literal_inside_bound_constructs`, `range_literal_at_upper_bound_is_rejected`, `range_construction_under_a_guard_is_accepted`, `range_construction_with_half_a_guard_is_rejected`, `range_construction_without_a_guard_names_the_fix`, `guarded_reassignment_is_accepted`, `unguarded_reassignment_names_the_obligation` |
| INV-17 | A range binding's bound is a prover path fact in **both** executors, so a consumer spends it instead of re-checking | `range_typed_let_assumes_its_bound_as_a_path_fact`, `untyped_let_adds_no_bound_fact`, `range_typed_let_reaches_the_body_prover_state` |
| INV-18 | Shift counts are total: a readable count at or beyond the width is a compile error, a dynamic count is clamped and selected, a range-typed count emits no clamp | `literal_shift_at_the_width_is_rejected`, `literal_shift_inside_the_width_is_accepted`, `range_typed_count_is_accepted`, `untyped_dynamic_count_is_accepted`, `tests/tier1/shift_total.bv` + `.golden` |
| INV-21 | Raw-mode `asm` is a DECLARE surface: a declared clobber reaches the constraint string, and a malformed or empty list is refused | `backend::llvm::intrinsics::raw_clobber_tests::*` |

**Invariant numbering.** Rows INV-1…INV-14 are the plan's original set. INV-16/17/18
and INV-21 were added as the C-track and the raw-clobber rule landed.
`docs/architecture/register-and-asm.md` cites the same properties under its own
labels — its INV-15 *is* INV-9 here (`reg`), its INV-19 is INV-5/INV-6
(registers), its INV-20 is INV-12/INV-13 (`frame`), its INV-21 is INV-21. This
table is canonical; a commit message that says "INV-15" for the `reg` rule means
INV-9.


Falsification protocol for the doc gates (INV-1/2/10): delete one name from SPEC (and one
sentence) and watch each test fail, then restore — the same discipline the C-intrinsic W0
tripwires were proved with.

---

## Track C — the shift-count bound type (full extent, supersedes A2's zeroing stopgap)

**Owner intent:** plan the end state, not a temporary semantic. So A2's "zero now, type
later" is replaced by: build the bound type, and use zeroing only as the *transitional*
behaviour for counts that are not yet typed.

**C1. Generalise the bound form, don't invent a second one.** `Type::IndexIn(coll, carrier)`
already binds a value to a container's count (`src/typechecker/mod.rs:545,2985,3803,4811`).
Add `Type::RangeIn(lo, hi, carrier)` — `Int in 0..64` — sharing its representation with the
carrier (no ABI change, no new casting edge: it *is* an `Int` with a fact). Rejected
alternative: `Bit<6>` as a narrow unsigned type, because narrow-bit arithmetic would have to
define wrapping/saturation first — a second numeric semantics for one use case.

**C2. Construction is a guard, discharged by the prover (the `checkfree` pattern).**
`let n: Int in 0..64 = raw;` requires a dominating guard `0 <= raw < 64`; the prover
discharges it exactly as it discharges subscripts today. No runtime check, no new proof
machinery — the fact `n < 64` is then available to the shift.

**C3. Shift typing.** `Shl`/`Shr` accept a count whose type is `RangeIn(0, W)` or a literal
in range. Lowering: with the fact available, emit the bare `shl`/`ashr` (Rule 25 — the proof
removes the guard). For an *untyped* dynamic count, emit the zeroing form (`icmp ult` +
`select`, Swift's semantics) so untyped code is total and cross-target identical, and emit a
**warning** naming the bound type; tighten to an error once the corpus is typed
(warn-the-default / error-when-needed, the keyword taxonomy's rule).

**C4. What this buys over the stopgap.** Zig's guarantee with Briev's mechanism: the
obligation is discharged where the value is *created*, not at every shift; no annotation at
shift sites; no runtime cost once guarded; and the zeroing fallback means no program is ever
UB in the meantime.

**C5. Work packages** (each a commit, each with a named test):
1. `Type::RangeIn` + parser (`Int in lo..hi`) + casting-graph erasure to the carrier —
   `range_type_erases_to_int_in_the_abi`.
2. Prover fact: `x : RangeIn(lo, hi)` ⇒ `lo <= x < hi` at every use —
   `range_fact_discharges_a_guard`.
3. Construction checker (guard must dominate) with the fix in the diagnostic —
   `range_construction_requires_a_dominating_guard`, `range_construction_without_guard_is_rejected`.
4. Shift typing + lowering: typed count emits no select; untyped emits the zeroing select —
   `typed_shift_count_emits_no_select`, `untyped_shift_is_zeroing_and_target_independent`,
   `shift_count_literal_out_of_range_is_rejected`.
5. SPEC: §17.4 sentence + the `RangeIn` form in the type section; corpus typing sweep
   (warn first), then the tighten-to-error commit.

**Risk.** The parser/typechecker/prover surface is real (4 commits before codegen changes);
the mitigation is that every step is additive and the zeroing fallback keeps the language
total throughout, so no commit leaves a UB window.

---

## Landed 2026-12-06 (this plan's first wave)

| Item | Commit | Evidence |
|---|---|---|
| A1 + A3 — SPEC §17.5 inventory + the section-scoped coverage gate | `7dc230043` | whole-file gate PASSED falsification (it also sees §17.4), so the slice is load-bearing |
| B6 — `reg` rejected where no lane consumes it | `a714bf8ef` | `reg let x = 1` on LLVM now reports the diagnostic with both escapes; CIRCT still accepts; falsified |
| C1 — `Int in lo..hi` (reuses `Constrained`) | `f8af9d7b0` | parse/normalize tests; `alloca i64` proves erasure; falsified |
| C2 — prover fact in BOTH executors | `2e38db1da` | corpus A/B identical (8330 proven / 391 unproven / 11 files) |
| C4a — literal count ≥ width rejected | `8d32f74c1` | sized-scalar suite caught a first draft that erased `Int<8>` too |
| C3 — guard-based construction | `59698e102` | half-guard rejected; the first test passed for the wrong reason and was rewritten |
| C4b — total shift lowering + proven-count elision | `a258d40a0` | 13 clamps → 11 on the typed-count fixture; `3<<64 = 0`, `-8>>64 = -1` |
| B0 — decision record (prove/check/declare, D1–D6) | `d9cbb1415` | two measured corrections recorded (register table already config; `llvm.clmul` absent from LLVM 18/19) |
| B4 — raw asm clobber declarations | `daf108985` | `"=&r,r,~{memory},~{rax}"` emitted; 4 parse tests; falsified |
| B5a — `ReadPhysReg#`/`WritePhysReg#` | `a09cb3844` | `={rsp}` / `={rcx},{rcx}`; tier1 fixture; three gates (lane set, SPEC, master reference) each fired as designed |
| B2 — asm operand classes | `e21086a0e` | float operand → `x` at its own width; cross-target sweep caught the x86-only fixture |
| B5b — `frame defn` + sp balance | `6097c1a99` | four tests, three falsified; end-to-end frame opens and restores sp |
| B3 — `ClMul#` | HELD | recorded in `docs/architecture/register-and-asm.md`: LLVM 18 has no `llvm.clmul`, per-target forms need an ungated feature, and the halves need the `Mul#`/`MulHigh#` convention settled. Prerequisite: a per-target feature gate |
 cross-target sweep 176 programs × 3 triples, 0 failures; determinism clean |

**Measured corrections to this plan's assumptions:**

- **B1 does not need a new file.** The register table already exists as
  configuration (`config/bad-registers.dbvl`) with a working loader; B1 is a
  shared accessor (portable ⇄ per-target spelling ⇄ preservation ⇄ class),
  folded into B5a. Rationale in `docs/architecture/register-and-asm.md`.
- **B3 cannot use `llvm.clmul`.** CI installs Ubuntu 24.04's clang (LLVM 18) and
  the LLVM 19.1.0 IR changelog has no `clmul`; the per-target intrinsics are the
  version-safe route, and the 2×-width result needs B2's `vec128` class first.
- **A2's stopgap is moot.** D1 settled as total semantics + the range type, so
  there is no "zero now, type later" phase.

---

## Sequencing

```
B0 decision record ──► B1 table ──► B2 rows ──► B3 ClMul# ─────────► B7 evidence
                                   ├► B4 raw clobbers
                                   └► B5a physreg intrinsics ──► B5b frame obligation
B6 reg retirement  (needs B5a's remedy text, otherwise independent)
A1 §17.5 inventory ──► A3 gate ──► (B6's §17.6 lands under the same gate)
A2 D-SHIFT default (D1 open; unblocks INV-10, independent of B)
```

B5b is the only package that touches the **frontend** (one contextual keyword at
`parser/definitions.rs:1545` + one checker at `typechecker/mod.rs:6627`). Everything else
is table data, one emitter, or docs — which is why B5b is worth isolating in its own
commit: it is the piece a reviewer should read closely.

Ship-alone candidates: **A1+A3** (pure docs + gate, high value, low risk) and **B6's
`reg` diagnostic** (one rule; removes a silent no-op).

---

## Risks and mitigations

| Risk | Mitigation |
|---|---|
| Track A bloats SPEC into a tutorial | family table + 5 normative statements; per-name prose only where semantics are non-obvious |
| The new SPEC gate blocks unrelated work | the gate demands *names*, which the family table supplies in one edit per family |
| B2 touches the only asm path in the backend | `asm-lowering.dbvl` has 2 rows: the blast radius is 2 rows + 3 call sites; raw mode is untouched until B4 |
| Class derivation becomes a second type system | derive from the resolved type; a row's `classes` field is an override for the ambiguous case only (Rule 26) |
| The template-register scanner produces false positives (labels, immediates, `$N`) | scan against B1's token table per target, skip `$N`/`$`-escapes/`.section`-style directives; on ambiguity prefer "not a register" (the scanner's failure mode must be quiet, since `clobbers` remains the author's obligation) |
| Physical-register writes break the frame model | **D3**: `sp` writes require `frame defn` + the balance check (B5b); the checker refuses any write it cannot pair, so an unbalanced body cannot compile |
| `reg` rejection breaks an existing `.bv` program | grep says the only `reg` uses are accel/CIRCT/electronics fixtures; the LLVM error names the remedy |

---

## Open questions for the owner

**Answered 2026-12-06** — see §0: D2 keep raw mode, D3 allow `sp` writes behind a
checkable obligation (`frame defn`), D4 under §17, D5 wide classes, D6 bare `ClMul#`.

**Still open:**

1. **D1 — shift counts.** Default written into A2/INV-10: **mask to `bits-1` at codegen,
   plus a compile error for a literal count ≥ width**. The alternative (contract
   precondition `0 <= n < bits`) was withdrawn as the recommendation because it would
   retroactively burden every dynamic shift site in the corpus with a proof obligation,
   and unproven obligations fail the gate. If you prefer the precondition, A2's text and
   INV-10's compile-fail fixture are the only two things that change.

**Defaults accepted unless you say otherwise** (recorded here, not re-asked):
ABI clobber sets derived from the target table rather than hand-listed; `ReadPhysReg#("cycle")`
observable and `("sp")`/`("flags")` not; the `reg` retirement message names both `.bad`
forms and the accel/CIRCT lanes.

---

## Definition of done

1. `spec/SPEC.md` covers every registered intrinsic (COUNT == 160 names present), §17.4's
   heading level is fixed, §17.5 (inventory + lane availability + 5 normative statements)
   and §17.6 (typed asm/registers) exist, and the shift-count sentence is either present
   or D-SHIFT is recorded as an owner decision with its rationale.
2. The SPEC gate fails if any registered intrinsic is missing, and it has been
   falsified once (name deleted → red → restored).
3. `config/registers.dbvl` is the one register table; `.bad` reads it through the same
   loader; every shipped triple resolves or is absent, and the cross-target sweep is 0/0.
4. `asm-lowering.dbvl` rows carry `roles`/`classes`/`clobbers`/`options`; `emit_asm` derives
   every constraint from the row; the template-register scanner is green and the
   constraint-literal ratchet has no unregistered hardcoding left in table paths.
5. `ClMul#` equals the software reference on both lanes, and is a capability error with a
   remedy on riscv64.
6. `ReadPhysReg#`/`WritePhysReg#` resolve portable names; unknown names list the valid set;
   `sp` writes compile **only** inside a `frame defn`, and the balance checker accepts the
   balanced form and rejects the three malformed ones (no modifier, unbalanced, wrong
   restore value).
7. `reg` on the LLVM lane is an error naming the `.bad` remedy; the accel/CIRCT lanes are
   unchanged; a fixture proves both.
8. `docs/architecture/asm-and-registers.md` exists and is cited by §17.6 and
   `backend-contracts.md`; BUGS.md records anything found on the way.
9. `gate.sh quick` per package, `gate.sh full` before push, determinism clean,
   cross-target 0/0, Praetor clean on every changed directory.
