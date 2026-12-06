# Registers and typed asm — research + proposal

**2026-12-06** · deep-research note (Markdown only; no code, config or gate changed).
Supersedes the earlier sketch in `2026-12-06-register-and-asm-intrinsics-design.md`
(that note's verdicts stand; this one has the evidence and a smaller proposal).

> "What if we raise some ASM operations to intrinsics, and Register/Reg as a fundamental
> type — so you can enjoy Briev's safety while manipulating ASM operations and CPU
> registers?"

**Answer in one paragraph.** Raising ISA ops to intrinsics is right, but the register
question is already answered twice in this repo — once well (`.bad`: portable names,
pins, clobbers, an allocator, register contracts) and once accidentally (`Asm#`: a
constraint string hardcoded to `=&r`). The clean move is therefore **not** a `Reg` type.
It is to make the *register facts* one config (already begun in
`config/bad-registers.dbvl`), and to give `Asm#` the operand model that `.bad` already
proves works, so the ISA ops that are currently blocked (`ClMul#`, `Crc32#`, `Pdep`) can
be table rows instead of Rust arms. `.bad` stays the surface for register-heavy code;
`.bv` gets typed asm operands and two physical-register intrinsics. `reg` on the CPU
lane is retired with a diagnosis, not silently ignored.

---

## 1. Method

Repo first (code, config, tests, prior plans), then the two external design records that
have actually shipped this feature to millions of lines: Rust's `asm!` (its Reference is
the most complete public statement of the *UB rules* and the *operand model*) and GCC's
local register variables (the oldest, and the cautionary tale). LLVM's constraint model
is cited by name (its LangRef is one multi-MB page; the constraint letters and
`llvm.read_register`/`write_register` are stable and well known). No source, config or
gate was modified.

---

## 2. The decisive local finding: Briev has *two* register surfaces, not none

| Surface | What it knows | Where |
|---|---|---|
| `.bad` (Briev Assembly Dialect) | portable register file `r0-r15/sp/pc`, per-target physical token, **caller/callee/ro properties**, `alias`, `let p = pin r5`, `let x = r5` / `r5 = x` boundary copies, `raw clobbers r3, r4 { … }`, `declarations { uart: r2; … }` file-level pins, an allocator that reads `roles`/`clobbers`, and contracts like `[r10 preserved]` / `[r0 valid]` | `config/bad-registers.dbvl:1-20`, `config/bad-isa.dbvl:1-30`, `docs/architecture/bad-dialect.md:288-330` |
| `Asm#` in `.bv` | a target-lowered abstract-op table (**2 rows**: `Prefetch`, `Rdtsc`) and a raw template mode; constraints fixed at `=&r` + `r`… + `~{memory}`; **no** direction, class, clobber or named-register fact | `config/asm-lowering.dbvl:1-18`, `src/backend/llvm/intrinsics.rs::emit_asm` |
| `reg` (the keyword) | **memory-hint fact on three lanes**: `MemHint::Reg` (CIRCT/FPGA), `MemSpace::Register` (accel/kernel plan), electronics; **inert on LLVM** | `src/backend/circt/mem_policy.rs:23`, `src/analysis/kernel_plan.rs:630`, `src/hir/electronics.rs:7043` |
| Physical-register constraints | the backend **already emits** a full named contract, hardcoded twice, for syscalls: `"={rax},{rax},{rdi},{rsi},{rdx},{r10},{r8},{r9},~{rcx},~{r11},~{memory}"` | `src/backend/llvm/mod.rs:2825`, `src/backend/llvm/intrinsics.rs:3403` |

Three consequences:

1. **The capability exists; the interface doesn't.** `SysCall#` proves the backend can
   emit named registers + clobbers + a memory clobber. `Asm#` just isn't allowed to say
   any of it.
2. **`.bad` is the register surface.** It was built for exactly this, is deliberately a
   *separate dialect* ("never enters the .bv pipeline", `bad-dialect.md:7-12`), and its
   design already made the two hard calls: registers are a **config fact** (portable
   name → physical token + property) and clobbers are a **declared contract**
   ("undeclared clobbers are the author's contract", `bad-dialect.md:318-321`).
3. **`reg` is the one piece that lies.** It means something on three lanes and nothing
   on the lane that emits CPU code. That is the defect to close, whichever way.

**Blast radius is small.** `Asm#` has 3 call sites in `lib/` (2 abstract in
`lib/std/asm.bv`, 1 doc mention) and raw-mode uses only in RV64 kernel examples
(`examples/*.b.bv`) — precisely the hand-written-kernel case `.bad` exists for.

---

## 3. External prior art

### 3.1 Rust `asm!` — the operand model that shipped

From the Reference (`doc.rust-lang.org/reference/inline-assembly.html`):

- **Five operand directions**: `in`, `out`, `lateout`, `inout`, `inlateout`, plus the
  `in expr => out expr` form. `lateout`/`inlateout` exist purely so the allocator can
  reuse a register: "*the register allocator can reuse a register allocated to an `in` …
  You should only write to the register after all inputs are read, otherwise you may
  clobber an input*". Briev's blanket `=&r` (early-clobber) is the pessimistic version of
  the same hazard — correct, but it burns a register on every operand.
- **Register classes are identifiers, not types**: `reg`, `reg_abcd`, `reg_byte`,
  `xmm_reg`, `ymm_reg`, `zmm_reg`, `kreg`, `x87_reg`, `mmx_reg`, `tmm_reg`, `vreg`,
  `vreg_low16`, `preg`, `sreg`, `dreg`, `qreg`, `freg`, `vsreg`… Each maps to an **LLVM
  constraint code** (`r`, `Q`, `q`, `bq`, `x`, `v`, `Yk`, `w`, `f`, `t`, `a`…).
- **A class ↔ value-type matrix is mandatory**: e.g. `xmm_reg` accepts
  `i32 f32 i64 f64 i128 i8x16 i16x8 i32x4 i64x2 f32x4 f64x2`, gated by target feature
  (`sse`, `avx`, `avx512f`). Passing an `__m128i` to `reg` is a **compile error**.
- **Explicit registers are strings** (`in("eax")`), and the compiler enforces
  *alias equivalence* (`eax` ≡ `rax`), *overlap* (`al` conflicts with `ax`), and
  *duplicate-operand* errors — all `compile-time`.
- **Reserved registers are rejected for I/O with a reason**: `sp`, `bp`, `xzr`, `tp`,
  `gp`, `pc`, `r18` (OS-reserved), `vrsave`, … Each has a documented cause.
- **`clobber_abi("C")`** derives the clobber set from the calling convention and is
  *updated as architectures gain registers* — strictly better than a hand list.
- **`options`**: `pure`, `nomem`, `readonly`, `preserves_flags`, `noreturn`, `nostack`,
  `att_syntax`, `raw` — with **compile-time checks**: `nomem` ⊕ `readonly`; `pure`
  requires an output *and* `nomem`/`readonly`; `noreturn` forbids outputs.
- **The UB rules** (the part Briev's doctrine must copy): registers not declared as
  outputs must be unchanged on exit; no unwinding out; memory access identical to FFI
  unless `nomem`/`readonly`; the block is a **black box** (may be duplicated, deduped,
  reordered); stack rules; `preserves_flags` enumerates the flags; x86 DF must be clear;
  the x87 stack must be unchanged unless all eight are clobbered.
- **"Necessary but not sufficient"**: the compiler never checks the assembly itself —
  "*a typographical error may be sufficient to make a program unsound*", and the rules
  are explicitly non-exhaustive.
- **Only scalar/SIMD types are allowed as operands** — structs are rejected outright.

### 3.2 GCC local register variables — the cautionary tale

`gcc.gnu.org/onlinedocs/gcc/Local-Register-Variables.html`:

- "*Defining a register variable **does not reserve** the register. Other than when
  invoking the Extended asm, the contents of the specified register are **not
  guaranteed**.*"
- "*If they appear to work, it is only **happenstance**, and may stop working … due to
  (seemingly) unrelated changes in surrounding code*."
- The **only supported use** is specifying registers for Extended asm operands.
- Using it to influence allocation is "*discouraged*" — the register name is at best a
  hint.

That is the empirical case for two of my verdicts: `reg` may **not** be a speed hint
(Rule 2), and a `Reg` *value* that outlives the asm block has no guarantee at all.

### 3.3 LLVM

- Inline-asm constraints: `r` (GPR), `x` (XMM/vector), `v` (any vector), `k` (mask),
  `f` (FP), `i`/`n` (immediate), `m`/`g` (memory/any), modifiers `=`, `+`, `&` (early
  clobber), `~{reg}` (clobber), `{reg}` (fixed register). Briev's `SysCall#` emission is
  a hand-written instance of exactly this grammar.
- `llvm.read_register.*` / `llvm.write_register.*` take a **string** register name and
  are the typed way to touch a physical register without inline asm. This is the
  implementation route for the two intrinsics proposed in §5.
- LLVM's own guarantee is the same as Rust's: it enforces the *constraints*, not the
  *instructions*.

### 3.4 `.bad` — the prior art inside the repo (most important)

`.bad` already made these calls, and they are the ones this proposal adopts:

| Decision | `.bad`'s form | Source |
|---|---|---|
| Registers are config, never Rust | `config/bad-registers.dbvl` rows + `bad-isa.dbvl` templates | `bad-dialect.md:21,50` |
| Special-register knowledge is ISA data | "*`zero` etc. lives in ISA lowering templates, never in register logic*" (Rule 15) | `bad-dialect.md:56-57` |
| Clobbers are declared, not inferred | `clobbers r0, r1` per row; `raw clobbers r3, r4 { … }`; "*undeclared clobbers are the author's contract*" | `bad-isa.dbvl:17-20`, `bad-dialect.md:318` |
| Pinning is a *binding*, not a type | `let p = pin r5` (assignments write the register, no copy); `declarations { uart: r2; }` | `bad-dialect.md:313-323` |
| Register contracts are checkable | `[r10 preserved]`, `[post: rN preserved]` verified against the caller/callee property in the table | `bad-dialect.md:20,76`, `bad-registers.dbvl:6-9` |
| Missing target = loud error | "*A target ABSENT from a row = the register does not exist on that target … never a silent remap*" | `bad-registers.dbvl:10-12` |
| Sub-registers deferred | "*Width: MVP 64-bit only; subregisters deferred (clean later extension)*" | `docs/plans/2026-09-21-bad-assembly-dialect.md:58` |

So the "register type" question was answered as: **a portable name bound to a physical
token, with properties, consumed by an allocator and a contract checker** — inside a
dialect whose whole job is hand-written machine code.

---

## 4. The design space, scored against the doctrine

| # | Design | Verdict |
|---|---|---|
| A | `Reg` as a fundamental **value** type (`let r: Reg<XMM> = …`) | **Reject.** Types are protocol+metadata (AGENTS.md pillar); a register is a *location* + *class*. Values would need identity/aliasing/lifetime (a second memory model), and a storable `Reg` breaks the guarantee (GCC §3.2). Rust allows only scalars/SIMD as operands for the same reason |
| B | `Reg` as a **type-level tag** resolved through the casting graph (`Reg<Xmm>` with `spec Bits: 128`) | **Reject as a type; adopt as a derivation.** The class is computable from the value's width+protocol (`Float4 : Bits { spec MaxBits: 128 }`, `lib/std/types/float.bv:18`). A written tag duplicates a fact — Rule 26's failure shape |
| C | **Asm operand contract**: direction + class + clobbers + options, classes from a config table | **Adopt.** This is what Rust ships, what `.bad` already does, and what `SysCall#` already emits. Unblocks `ClMul#` |
| D | **Two physical-register intrinsics** (`ReadPhysReg#`/`WritePhysReg#`) over a *portable* name table | **Adopt (one new intrinsic pair).** `llvm.read_register`; names are data, so Rule 15 holds. Avoids the `Asm#` raw-mode clobber trap for sp/tp/pstate/cycle |
| E | `reg` on `.bv` as a real **pin** (named constraint + ABI save/restore) | **Reject on `.bv`; retire with a diagnostic.** GCC's docs kill it (§3.2), `.bad` is the supported home, and the three lanes that already consume `reg` treat it as a *fact*, not a pin |
| F | **Model register blocks as MMIO** (`@addr` + `VolatileLoad#/Store#`) | **Already exists** (`.cbv` `@addr`, `VolatileLoad#`); not a substitute for ISA register operands |

Two further doctrinal checks on C:

- **Rule 14 (stdlib is the extension mechanism) / `.bad`'s own precedent**: `ClMul#` is
  *one table row per target* plus a class column — not a new Rust arm per instruction.
  The hardware-expressiveness plan says it outright: "*Missing rows are **data
  additions**, not Rust changes*" (`docs/plans/2026-09-30-hardware-manipulation-expressiveness.md` §L1).
- **Rule 3 (disclose special treatment)**: raw asm stays the only undisclosed-by-shape
  path, and it is already `Asm#`-tagged and `observable: true`.

---

## 5. Proposal: one register model, two surfaces

**D1. One register table, one home.** Promote
`config/bad-registers.dbvl`'s model to `config/registers.dbvl` (the `.bad` file becomes
an alias or moves): per portable name — per-target token, **class**, and property
(`caller`/`callee`/`ro`/`reserved`/`not-for-io`). Absent target = does not exist = loud
error (keep `.bad`'s rule). This is the *only* new data; everything else reads it.

**D2. `Asm#` abstract rows gain `roles`, `classes`, `clobbers`, `options`.** Exactly the
`.bad` row schema, already proven: `roles d1,u2,u3` gives direction (and therefore the
constraint prefix: `r`, `=r`, `+r`, `=&r` only where the role demands early clobber),
`classes` gives `r`/`x`/`k`/`f`/`i`, `clobbers` gives `~{…}`, `options` gives
`nomem`/`pure`/`preserves_flags`. `emit_asm` builds the string from the row instead of
hardcoding `=&r,r,…,~{memory}`. **No parser change** for this half — the ops stay
`Asm#("ClMul", a, b)` and the facts live in the table.

**D3. Class selection is derived, and only overridable when ambiguous.** The operand's
resolved LLVM type picks the class (`<2 x i64>`/`i128`/128-bit float → vector class; a
64-bit int → GPR; a float → FP class), mirroring Rust's class↔type matrix (§3.1) with the
matrix read from the casting graph rather than a second table. The row's `classes` field
exists for the genuinely ambiguous case, and a mismatch is a compile error whose fix is
the cast.

**D4. Raw mode gains a declared clobber string, and nothing else.** `Asm#("raw", tmpl,
"clobbers=xmm1,flags", ops…)` — a *string* operand, so zero grammar change, and the
author's obligation becomes checkable-by-listing even though correctness stays declared
trust. Raw mode keeps its "you own the fallout" contract, now visible in the ledger.

**D5. Two physical-register intrinsics, portable names only.**
`ReadPhysReg#("sp")` / `WritePhysReg#("tp", v)` resolve through D1's portable names
(`sp`, `tp`, `pc`, `flags`, `cycle`) → per-target physical + `llvm.read_register`/
`write_register`. Named `PhysReg` (not `Register`) because `read_register` is already the
repo's MMIO idiom (`docs/architecture/features/within.md:42`); the intrinsic is about the
*machine register file*, the MMIO name is about a *device register block*.

**D6. `reg` on `.bv`: retire with a diagnosis.** On the CPU lane, `reg let` currently
compiles silently and pins nothing (experiment in the superseded note §1.1). Replace it
with an error that names the two supported forms and their lanes:

> `reg` has no meaning on the LLVM CPU lane: the allocator owns register choice. For a
> declared pin inside hand-written machine code use `.bad`'s `let p = pin r5` or
> `declarations { uart: r2; }`; for a value that must ride a physical register through
> `Asm#`, declare it in the asm operand contract. On the accel/CIRCT lanes `reg` remains
> a memory-space hint.

The three lanes that already consume it keep working (they treat it as a fact); only the
silent no-op disappears.

**D7. `.bad` remains the register-heavy surface, and `.bv` reaches it through the
existing boundary.** No new interop: a `.bad` defn with a C-ABI signature is already
callable via `frgn … from #System`/GLUE, and its register contracts stay inside `.bad`
where the allocator and the checker live. This is the "safety while manipulating
registers" the question asks for — it exists, it is just one dialect over and under-
documented.

### What this deliberately does *not* do

- No `Reg` type, no register values in the type system (A/B).
- No `reg` for speed (Rule 2; GCC's docs agree).
- No sub-register width model in the MVP — `.bad` already defers it
  (`2026-09-21-bad-assembly-dialect.md:58`); `Asm#` inherits the deferral rather than
  inventing a second one.
- No attempt to prove register liveness or clobber completeness: liveness is the
  allocator's; clobber completeness is a **declared trust** and belongs in the
  verification ledger next to `axiom`.

---

## 6. Work packages (each shippable, data-first)

| # | Package | Files | Pinned by |
|---|---|---|---|
| P1 | `config/registers.dbvl`: portable name → per-target token + class + property; `.bad`'s table becomes an alias; a loader test that every shipped triple resolves or is absent | `config/registers.dbvl`, `config/bad-registers.dbvl` | `every_portable_register_resolves_per_triple` (positive floor: ≥ 18 names × 4 triples) |
| P2 | `asm-lowering.dbvl` schema + `emit_asm` builds constraints from `roles`/`classes`/`clobbers`/`options`; no `=&r` default | `config/asm-lowering.dbvl`, `src/backend/llvm/intrinsics.rs::emit_asm` | `asm_rows_build_their_constraints` (per row: expected letters), plus a **constraint-literal ratchet** so hardcoded letters can only disappear |
| P3 | `ClMul#` as the first vector-class row (x86 `x`/`pclmulqdq`, aarch64 `pmull`, with software fallback in `std/checksum.bv`) | table + registry + `lib/std/checksum.bv` | `clmul_matches_a_software_reference` (tier1, both lanes) — retires the audit's BLOCKED row |
| P4 | `ReadPhysReg#`/`WritePhysReg#` through D1's names | registry + emitter + interpreter | `read_phys_reg_resolves_portable_names` + an unknown-name diagnostic listing the valid set |
| P5 | `reg` retirement diagnostic on `.bv`; accel/CIRCT lanes untouched | `src/backend/llvm/normalizer.rs` or the modifier check | `reg_is_rejected_on_the_llvm_lane_with_a_remedy` (asserts the message names `.bad` and the accel lanes) |
| P6 | Docs: SPEC §17.5 (asm operand contract), `bad-dialect.md` cross-link, `backend-contracts.md` row | `spec/SPEC.md`, `docs/architecture/bad-dialect.md`, `docs/architecture/backend-contracts.md` | prose checklist + the `.bad` link resolves |

Order matters only in that P2 needs P1's class column and P3 needs P2. P4 and P5 are
independent.

**The one arithmetic that decides P5**: the superseded note's experiment (a `reg let`
compiles silently, no constraint, no diagnostic) is the defect; the diagnostic is the
fix, and it costs one match arm.

---

## 7. Failure modes this design must keep visible

| Failure | Evidence | Mitigation here |
|---|---|---|
| Incomplete clobber list → a neighbour value vanishes | Rust: clobbers are the author's; GCC: the register "is not guaranteed" | declared list is *required* for raw mode, and the table owns it for abstract ops; incompleteness is a ledgered trust, reviewed as a soundness defect |
| Narrow value in a wide register → upper bits undefined (and x86 high-byte hazards) | Rust Reference (`asm.register-operands.smaller-value`) | derive the class from the operand width; a narrower value than its class is a diagnostic, not a warning |
| Reserved register used for I/O (`sp`, `bp`, `tp`, `xzr`) | Rust's "not for I/O" table | D1's `reserved`/`not-for-io` property → compile error with the reason |
| Callee-saved register crossed by a call without save/restore | Rust's `clobber_abi`; GCC's "choose a saved register" advice | `clobbers` + the property; `clobber_abi`-equivalent is a *derived* default from the target table |
| Two asm blocks assumed adjacent / executed once | Rust's black-box rule | statement in SPEC that the block may be duplicated or moved (Briev already treats intrinsics as calls) |
| A typo in the template assembles into something else | Rust: "necessary but not sufficient" | nothing can prove it; keep raw mode the disclosed escape and never let a table row hide a physical-register name that the allocator doesn't know (`bad-isa.dbvl:17-20` already says this) |
| `Reg` value escaping the block | GCC §3.2 | designed out (no `Reg` values) |
| `reg` used as a speed hint | GCC: "discouraged"; Rule 2 | designed out (D6) |

---

## 8. Open questions for the owner

1. **Does `Asm#` survive at all, or should `.bv` asm move wholesale into `.bad`?** My
   read: survive — `SysCall#` and the two table ops show the intrinsic path is the right
   home for *one-instruction, typed* operations, while `.bad` owns sequences and
   register-heavy bodies. But retiring raw mode entirely is defensible and would shrink
   the trust surface.
2. **Class table granularity**: one `gpr64` class, or Rust-style per-target sets
   (`reg_abcd`, `reg_byte`)? The narrower classes are what make `xchg al, ah`-style code
   expressible; the wider one is what makes the table small. `.bad` chose wide.
3. **Should `WritePhysReg#` be `observable`?** A cycle-counter read is; an `sp` write is
   not, but it perturbs the frame the compiler believes in — likely needs a contract
   obligation rather than an observability flag.
4. **`clobber_abi` equivalent**: derive from `config/targets.*` (the ABI table) or keep a
   per-target row in `registers.dbvl`? Deriving is DRY; a row is auditable.
5. **Does `.bad` become importable from `.bv` as a linkable object with its register
   contracts checked at the boundary** (making "safety while manipulating registers"
   compose across the boundary), or is C-ABI `frgn` enough? The former is a larger,
   interesting question and probably its own plan.

---

## 9. Sources

**Repo (file:line)**
`config/bad-registers.dbvl:1-20` (portable file, properties, absent-target rule) ·
`config/bad-isa.dbvl:1-30` (row shape, `roles`, `clobbers`, reg/imm) ·
`config/asm-lowering.dbvl:1-18` (2 rows; constraints are the compiler's, not the row's) ·
`src/backend/llvm/intrinsics.rs::emit_asm` (`=&r`…`~{memory}`) ·
`src/backend/llvm/mod.rs:2825` and `src/backend/llvm/intrinsics.rs:3403` (hardcoded
syscall constraint strings, duplicated) · `src/backend/circt/mem_policy.rs:23`
(`MemHint::Reg`) · `src/analysis/kernel_plan.rs:630` (`MemSpace::Register`) ·
`lib/std/types/float.bv:18` (`Float4 : Bits`, `MaxBits: 128`) ·
`lib/std/asm.bv` (2 abstract `Asm#` call sites) ·
`examples/{timer,kernel}_rv64.b.bv` (the raw-mode users) ·
`docs/architecture/bad-dialect.md:7-12,20,56-57,288-330` ·
`docs/plans/2026-09-21-bad-assembly-dialect.md:21,50,58` ·
`docs/plans/2026-09-30-hardware-manipulation-expressiveness.md` §L1 ·
`docs/architecture/features/within.md:42` (the MMIO `read_register` idiom) ·
`docs/architecture/machine-entry.md:20-22` (`bootstrap node`, `node @ vector`).

**Web**
Rust Reference, *Inline assembly* — operands (in/out/lateout/inout/inlateout), register
classes and their LLVM constraint codes, the class↔type matrix, explicit-register alias
and overlap errors, the reserved-register table, `clobber_abi`, `options` and their
compile-time checks, the UB rules, "necessary but not sufficient":
https://doc.rust-lang.org/reference/inline-assembly.html
GCC, *Specifying Registers for Local Variables* — "does not reserve the register", "not
guaranteed", "only happenstance", the one supported use, and the discouraged
allocation-hint use: https://gcc.gnu.org/onlinedocs/gcc/Local-Register-Variables.html
LLVM Language Reference — inline-asm constraint codes (`r`/`x`/`v`/`k`/`f`/`i`/`n`/`m`,
`=`/`+`/`&`/`~{}`/`{}`) and `llvm.read_register`/`llvm.write_register`:
https://llvm.org/docs/LangRef.html
