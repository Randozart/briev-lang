# C-intrinsic tier completion — implementation plan

**2026-12-05** · status: PROPOSED (awaiting owner confirmation of §11 decisions)
**Origin:** `.opencode/plans/2026-12-05-c-intrinsic-gap-audit.md` (research note)
**Covers:** every finding in the audit — 11 missing intrinsics, the 4 defects, the 3-tier
verdicts (add / stdlib / reject), the per-lane matrix, and the test infrastructure that
would have caught the one live defect.

---

## 0. Intent

Briev's intrinsic surface is strong where C has nothing (per-triple syscalls, volatile/MMIO,
element-addressed atomics, SIMT, reactor clocking) and thin where C is strongest: the **ALU
and memory tier** — the dozen operations that every C compiler exposes as a builtin, that
C23 standardised as `<stdbit.h>` + `<stdckdint.h>`, and that LLVM already implements as
first-class intrinsics.

This plan completes that tier, fixes the defects the audit found, and — most importantly —
adds the **mechanical invariants** that make "gate membership ⇔ lowering arm" true instead of
aspirational. The scope discipline is the doctrine's, not preference: only operations that
are (a) one hardware instruction, (b) type-generic, and (c) required when `lib/std` does not
exist become intrinsics. Everything else lands in `lib/std` or `config/asm-lowering.dbvl`.

**Success is not "more intrinsics".** Success is: `rotate_left(x, 0)` stops being poison,
`bswap` stops being 8 instructions, overflow becomes detectable without hand-written guards,
and no admitted intrinsic can ever again emit an undefined symbol.

---

## 1. Doctrine constraints (read before reviewing any decision)

| Rule | Consequence for this plan |
|---|---|
| **2 — maximum efficient default** | Every addition starts from what codegen already does best. `ByteSwap#`/`RotateLeft#` exist because the default (shift/or) is *slow and wrong at the edge*, not because a keyword would help |
| **3 — no obfuscation of special treatment** | Each new name is `PascalCase#`, declared in the registry, documented in the syntax reference; nothing hides behind ordinary syntax |
| **6 — additive only** | New arms and new `matches!` lists; existing arms (esp. the `Max`/`Min` int branch) are not restructured |
| **14 — stdlib is the extension mechanism** | 9 capabilities are explicitly *not* intrinsics (§3.3) |
| **15/19/23 — no type-name, name, or vocabulary matching** | Lowering dispatches on the operand's resolved LLVM type and width, never on a Briev type name; no algorithm recognition |
| **22 — no implicit concurrency** | Unaffected (no reactor change) |
| **25 — proofs license optimization** | `Assume#`/`Unreachable#` are rejected (§3.4). `AddWouldOverflow#` is the *runtime* fact a contract may then consume |
| **26 — emission facts travel with the value** | Every new lowering reads its width from `ctx.int_bits` / the resolved LLVM type and records the value's width via the existing channel — no hardcoded `i64` in a `wasm32`-reachable path |

**Non-negotiables for every wave:** interpreter is the reference (Rule 5); gate ⇔ arm;
every name gets an arity entry; no `todo!()`; docs in the same commit.

---

## 2. Scope

### 2.1 In scope

| Tier | Item | Verdict |
|---|---|---|
| A1 | `RotateLeft#` / `RotateRight#` | INTRINSIC |
| A2 | `ByteSwap#` | INTRINSIC |
| A3 | `MulHigh#` / `UMulHigh#` | INTRINSIC |
| A4 | `AddOverflow#` / `SubOverflow#` / `MulOverflow#` + `*WouldOverflow#` predicates | INTRINSIC |
| A5 | `ToIntSat#` / `ToUIntSat#` | INTRINSIC |
| A6 | `Copysign#` | INTRINSIC |
| A7 | `RoundEven#` / `Trunc#` / `Round#` | INTRINSIC |
| A8 | `IsNaN#` / `IsInf#` / `IsFinite#` | INTRINSIC |
| A9 | `MemMove#` | INTRINSIC |
| A10 | `MemCmp#` | INTRINSIC (borderline — §5 D-A10) |
| A11 | `Log#` / `Log2#` / `Exp2#` / `Tanh#` / `Atan2#` (+ `Pow#` fix) | INTRINSIC (lane already exists) |
| W5 | `inf` / `-inf` / `nan` values usable without the Data lane | LANGUAGE + STDLIB |
| D1–D4 | `Pow#` undefined symbol; rotate-n=0 poison; `fptosi` out-of-range poison; `-1e30` sentinels | DEFECTS |
| T0 | Invariant tests (gate⇔arm, registry↔const↔docs, probe arity) | INFRASTRUCTURE |
| M1 | Per-lane sync (SPIR-V / webstack / PTX / interpreter) | INFRASTRUCTURE |

### 2.2 Out of scope (recorded so it is not re-litigated)

- `Assume#`/`Unreachable#`/`Expect#`/`Trap#`/`Alloca#`/`OffsetOf#`/`va_arg`/`setjmp` (§3.4).
- SIMD masked-load/gather/scatter family (§3.3 — lane decision, `2026-09-20-gpu-dialect-beyond-cuda`).
- `ClMul#`/`Pdep#`/`Pext#`/`Crc32#` as *intrinsics* (§3.3, with a hard finding: the `Asm#`
  operand model cannot express them — §9 R3).
- Any new unsigned integer type (`MulHigh#` supersedes the need — §5 D-A3).
- Benchmark/tuning work: this plan makes no timing claim (§8.5).

---

## 3. Verdicts (the whole audit, triaged)

### 3.1 Add as intrinsics (11 families, 27 names)

A1 `RotateLeft#` `RotateRight#` · A2 `ByteSwap#` · A3 `MulHigh#` `UMulHigh#` ·
A4 `AddOverflow#` `SubOverflow#` `MulOverflow#` `AddWouldOverflow#` `SubWouldOverflow#`
`MulWouldOverflow#` · A5 `ToIntSat#` `ToUIntSat#` · A6 `Copysign#` ·
A7 `RoundEven#` `Trunc#` `Round#` · A8 `IsNaN#` `IsInf#` `IsFinite#` ·
A9 `MemMove#` · A10 `MemCmp#` · A11 `Log#` `Log2#` `Exp2#` `Tanh#` `Atan2#`

(That is 27 names across 11 families; `Pow#` is repaired, not added.)

### 3.2 Add to `lib/std` on top of the new intrinsics

| Capability | Home | Why not an intrinsic |
|---|---|---|
| `saturating_add`/`saturating_sub`/`saturating_mul` | `lib/std/bits.bv` (beside `abs`/`popcount`) | `AddOverflow#` + select is 2 ops; one source of truth |
| `leading_ones`, `trailing_ones`, `first_leading_one`, `bit_width`, `bit_floor`, `bit_ceil` | `lib/std/bits.bv` | `ctlz`/`cttz` of `~x` + arithmetic |
| `parity` | `lib/std/bits.bv` | `Popcount#(x) & 1` |
| `memcmp`-as-declared-fn if `MemCmp#` is deferred | `lib/std/…` | see D-A10 |
| fixed-width `rotl32`/`rotr32`/`bswap32` shims | `lib/std/bits.bv` | one-line wrappers over the new intrinsics, preserving existing call sites |
| `double_bits`-style helpers already present | unchanged | they keep the Data lane; the new predicates remove the *silent* nan/inf branches |

### 3.3 Deferred / not-intrinsic, with the blocker recorded

| Item | Verdict | Reason / blocker |
|---|---|---|
| `ClMul#` | **BLOCKED** | PCLMUL operates on XMM. `emit_asm` emits constraints `"=&r,r,…,~{memory}"` only (`src/backend/llvm/intrinsics.rs:2743-2780`) — there is no register-class column in `config/asm-lowering.dbvl`. Revisit only with a table schema extension |
| `Pdep#`/`Pext#` | **DEFER** | `r`-constraint GPR ops (BMI2), but they need a target-feature gate and clang's path is `@llvm.x86.bmi.*` (x86-only intrinsic names). Portable BDD fallback belongs in stdlib first |
| `Crc32#` | **DEFER** | SSE4.2 CRC32 is GPR-expressible but feature-gated; software CRC in `lib/std/checksum.bv` is the semantic |
| SIMD masked load/store, gather/scatter, splat, reduce | **DEFER (lane)** | Contiguous vector work must be the auto-vectorizer's (Rule 2). Only computed-index and boundary-masked access are irreducible; that is an index-analysis decision, not an intrinsic list |
| `AtomicMin#`/`AtomicMax#`/`AtomicNand#` | **STDLIB** | CAS loop; Briev already exceeds C11 (`*At`, `LoadN`/`StoreN`) |
| `Prefetch#`, `Rdtsc#` | **DONE** | `config/asm-lowering.dbvl` rows + `lib/std/asm.bv` wrappers — the precedent for the three deferred asm rows |

### 3.4 Rejected, with rationale (so they stay rejected)

`__builtin_assume` / `__builtin_unreachable` → an unchecked fact is anti-thesis; the backend
already emits `llvm.assume` from *proved* guards (13 sites under `src/backend/llvm/`), and
the author-facing equivalent is a contract clause or `axiom defn` (`spec/SPEC.md:2266-2269`),
visible in the verification ledger.
`__builtin_expect` → cost model / `config/ir-lowering.toml`, not semantics.
`__builtin_trap` → `term` + `Error#` + `lib/std/os/debug.bv` already cover it.
`alloca`/VLA → fixed arrays are stack slots; `Malloc#`/`Alloc#` + `lib/std/memory/arena.bv`;
GPU scope members use `shared`.
`offsetof` → reflection (`::Bytes`, `::Size`) + `AddressOf#`.
`constant_p`/`types_compatible_p`/`classify_type`/`object_size` → `$defn` metaprogramming + `::`.
`setjmp`/`longjmp`/`va_arg` → `Result`/`Option`/`term`/`defer` + variadic `frgn`.
`__builtin_bit_cast` → the Data lane already is it (`(f as Data) as Int`).

---

## 4. Baseline facts (verified this session)

| # | Fact | Evidence |
|---|---|---|
| B1 | Registry has **133** `=> Some(Signature {` arms, plus a parallel `REGISTERED_INTRINSICS` list and a third `declared_min_arity` table — three hand-maintained sources | `src/intrinsic_signatures.rs:45,1156,1319` |
| B2 | The admission gate is name-only; nothing checks that an admitted name has a lowering arm | `src/backend/llvm/normalizer.rs:272-276` |
| B3 | `Pow` is admitted (B2) but absent from both float lanes ⇒ falls to `emit_external_call` ⇒ `call i64 @Pow(i64 …)` while the registry infers a `Float` result | `src/backend/llvm/intrinsics.rs:502,528,4257`; registry `Pow#` arm |
| B4 | `Shr`/`Shl` emit raw `ashr`/`shl` — shift count ≥ width is LLVM **poison**; no masking, no contract obligation | `src/backend/llvm/intrinsics.rs:829-830` |
| B5 | `lib/std/bits.bv` `rotate_left` is `(x << n) \| (x >> (64-n))` ⇒ poison at `n == 0` | `lib/std/bits.bv:51-57` |
| B6 | Three divergent rotate implementations exist because one intrinsic does not | `lib/std/ffi/xxhash.bv:47,168`; `lib/std/net/sha1.bv:42` (+ rationale at `sha1.bv:14-16`) |
| B7 | Briev **tuples are malloc'd heap images**, not SSA aggregates ⇒ a tuple-returning intrinsic would allocate per call | `src/backend/llvm/emit_expr.rs:4288-4370` (`emit_tuple_materialize`: `call ptr @malloc`) |
| B8 | `Bool` resolves to LLVM `i8`; a Bool result is `zext i1 → i8` in an `i8` register | `src/casting/graph.rs:406`; existing Bool-returning arms at `intrinsics.rs:1874,2421,3811,3832` |
| B9 | `llvm.abs` / `llvm.memcpy` / `llvm.memset` declarations already exist with attribute group `#1`; `emit_memcpy` is a shared helper | `src/backend/llvm/emit_toplevel.rs:1322-1331`; `src/backend/llvm/helpers.rs:3147` |
| B10 | Toolchain: local clang 23.1.5, CI installs distro clang (≥18); repo tested LLVM 14–18 ⇒ `llvm.is.fpclass` (17+) is available, `llvm.fptosi.sat` (13+) is available | `clang --version`; `.github/workflows/*.yml`; `docs/architecture/fixes/2026-06-29-list-allocation.md:108` |
| B11 | `int fptosi` is emitted with no range/NaN handling | `src/backend/llvm/emit_expr.rs:8305-8322` |
| B12 | `Float` reinterpretation works both ways through the Data lane (tested) | `tests/daily_use_smoke.rs:197-225` |
| B13 | The intrinsic probe derives probes from declared `parameters`; arms with `vec![]` probe as zero-arg and are classified "arity reject" (expected-fail noise) | `scripts/intrinsic_probe.py` (`probe_src`) |
| B14 | Declaring `parameters` enforces **exact type equality** in the typechecker ⇒ polymorphic arms must keep `vec![]` + `declared_min_arity` | `src/typechecker/mod.rs:2753-2800` |
| B15 | `tests/tier1/*.golden` pins stdout; the corpus runner compiles+links+runs every fixture with the harness's clang flags | `tests/daily_use_smoke.rs:396-447` |
| B16 | `Asm#` constraints are integer-only, fixed `=&r` + one `r` per operand + `~{memory}` | `src/backend/llvm/intrinsics.rs:2743-2790` |
| B17 | SPIR-V has a GLSL.std.450 ext-inst path with per-op helpers (`glsl_exp`, `glsl_sqrt`, `glsl_fabs`, `glsl_fma`) and a name gate | `src/backend/spirv/builder.rs:313-360`; `src/backend/spirv/lower.rs:1428`; `src/backend/spirv/normalizer.rs:76-120` |
| B18 | The accel partition has its own kernel-safe intrinsic list (a fourth list to keep in sync) | `src/hir/accel.rs:270-295` |

---

## 5. Design decisions

Each decision states the alternative that was rejected, so a reviewer can argue with one
paragraph instead of re-deriving the whole space.

### D-A1 `RotateLeft#`/`RotateRight#` → `llvm.fshl`/`llvm.fshr`

```llvm
%r = call i64 @llvm.fshl.i64(i64 %x, i64 %x, i64 %n)   ; rotate left
%r = call i64 @llvm.fshr.i64(i64 %x, i64 %x, i64 %n)   ; rotate right
```

**Why the intrinsic even though clang "recognises" rotate idioms:** clang's matcher requires
the exact `(x << n) | (x >> (W-n))` shape *and* it is applied late; the stdlib's variant is
already wrong at `n == 0` (B5), so the idiom recogniser is being asked to rescue undefined
behaviour. `fshl` defines the count modulo the width, which is the semantics C23
`stdc_rotate_left` standardised. Rejected alternative: define `<<`/`>>` counts by masking —
that is a *separate* language decision (D-SHIFT) and does not fix the three implementations.

### D-SHIFT Shift-count semantics for `<<`/`>>` (language decision, paired with D-A1)

Today: poison ≥ width (B4). Options: (i) mask to `bits-1` at codegen (C-free, one `and`
folded away when the count is a constant; changes existing programs' UB into a defined
wrap), (ii) keep poison and make `0 <= n < bits` a **contract precondition** enforced by the
prover. **Recommendation: (ii) + document**, because (i) hides a class of off-by-width bugs
and the contract machinery is the language's differentiator. Either way `RotateLeft#` removes
the *rotate* edge case, so this decision does not block W1.

### D-A2 `ByteSwap#` → `llvm.bswap`, width from the operand's resolved LLVM type

```
%b = call i32 @llvm.bswap.i32(i32 %x32)   ; then widen to the register representation
%b = call i64 @llvm.bswap.i64(i64 %x64)
```

Not endian-typed: **no** `ToBigEndian#`/`FromBigEndian#`. Those are policy names that need a
target fact and would smuggle a mode in through a name. `ByteSwap#` swaps the value's own
width, exactly like `__builtin_bswap`/`u64::swap_bytes`/`@byteSwap`. Width comes from
`ctx.int_bits` and the resolved LLVM type (Rule 26), never a literal `i64`.

### D-A3 `MulHigh#`/`UMulHigh#` → `mul i128` + shift + trunc (there is no `llvm.umulh`)

```llvm
%a2 = zext i64 %a to i128        ; UMulHigh: zext / MulHigh: sext
%b2 = zext i64 %b to i128
%p  = mul i128 %a2, %b2
%h  = lshr i128 %p, 64           ; UMulHigh: lshr / MulHigh: ashr
%r  = trunc i128 %h to i64
```

Widening width is `2 * ctx.int_bits` (wasm32: `i32 → i64`), so this is generic by
construction. LLVM selects `umulh`/`smulh` (aarch64), `mulx` (x86), `mulhu`-style sequences
elsewhere. Rejected alternatives: (a) a new unsigned integer type — a language change far
larger than the problem; (b) `MulWide#(a,b) -> (Int, Int)` — B7 makes a tuple return a
malloc, so the low half would allocate to be thrown away. Two names, no tuples.

### D-A4 Overflow: **value intrinsics + predicate intrinsics**, not tuples

```briev
let r: Int   = AddOverflow#(a, b);       // the wrapped result  (extractvalue 0)
let ov: Bool = AddWouldOverflow#(a, b);  // the flag           (extractvalue 1 → zext i8)
```

Both lower from the *same* `llvm.sadd.with.overflow.i64` (`{i64, i1}`) call, each taking a
different `extractvalue`. Both are `IntrNoMem|IntrSpeculatable`, so EarlyCSE/GVN merge the
pair at a shared site ⇒ one `add` + one overflow flag. **B7 is the reason for the split**: a
`(Int, Bool)` return would `malloc` per call, which defeats the entire point.

Six names is more surface than one, but each is a distinct *question* an author asks
("give me the result" vs "would this overflow"), and GCC ships both forms
(`__builtin_add_overflow` and the `_p` predicate). Rejected: out-parameter (stack slot, not
the by-value style); `Result<Int, Overflow>` (allocates, and overflow is not an error).
Signedness: `Int` is signed (`sdiv`, `icmp slt`), so `sadd/ssub/smul.with.overflow` only.
An unsigned family would need a unsigned type that does not exist — `UMulHigh#` covers the
one place where the bit pattern genuinely needs unsigned arithmetic.

### D-A5 `ToIntSat#`/`ToUIntSat#` → `llvm.fptosi.sat`/`llvm.fptoui.sat`

```llvm
%r = call i64 @llvm.fptosi.sat.i64.f64(double %x)
```

Saturing is the *Rust* `as` semantics and the only total contract available: `fptosi` is
poison for NaN and out-of-range (B11), and the current `as` path is therefore a C-style UB
leak in a language that promises none. `ToInt#` keeps its truncate-and-hope meaning (that is
what `ToInt#` is for); the new names are explicit. NaN saturates to 0 in `fptosi.sat`.

### D-A6 `Copysign#` → `llvm.copysign` (binary float)

`Fabs#` already exists, so half of float sign manipulation has an intrinsic. `copysign` is
the identical cost class and is needed by `float_fmt` (`-0`/`-inf` formatting, B12 area) to
stop re-deriving the sign bit by hand.

### D-A7 `RoundEven#`/`Trunc#`/`Round#` → `llvm.roundeven`/`llvm.trunc`/`llvm.round`

Unary float; join the existing `is_float_unary` list (`src/backend/llvm/intrinsics.rs:502`)
which already gives `llvm.<name>.<f32|f64>` for one word. `RoundEven#` replaces the 12-line
`round_even` float→int→modulo dance (`lib/std/tensor_util.bv:45-54`) with one instruction and
the correct rounding mode semantics (the current one happens to be right for the ONNX path,
but it is derived, not guaranteed).

### D-A8 `IsNaN#`/`IsInf#`/`IsFinite#` → `llvm.is.fpclass` with masks 3 / 0x102 / 0x0FC

```llvm
%i = call i1 @llvm.is.fpclass.f64(double %x, i32 3)     ; NaN  (sNaN|qNaN)
%i = call i1 @llvm.is.fpclass.f64(double %x, i32 258)   ; Inf  (neg|pos = 0x102)
%i = call i1 @llvm.is.fpclass.f64(double %x, i32 252)   ; Finite (all but NaN/Inf = 0x0FC)
%b = zext i1 %i to i8
```

Requires **LLVM ≥ 17** (B10: local 23, CI ≥18, repo baseline 18). Recorded fallback if the
floor ever has to drop: `fcmp uno x, x` for NaN, `fcmp oeq (fabs x, 0x7FF0…)` for Inf, and
`and(ord, not inf)` for Finite. Rejected alternative: `x != x` in stdlib — works for NaN,
but cannot express Inf/Finite without the Data lane, and it reads as an accident.

### D-A9 `MemMove#` → `llvm.memmove`, mirroring `emit_copy`

New `emit_memmove` beside `emit_memcpy` (`src/backend/llvm/helpers.rs:3147`); the intrinsic
body is `emit_copy` with the other helper. This is a **correctness** addition, not a
performance one: `Copy#` is `memcpy`, whose overlapping behaviour is undefined, and Briev's
zero-copy slices (`docs/architecture/slicing.md`) make overlap a designed-for situation.

### D-A10 `MemCmp#` → declared libc `memcmp` call (the one borderline row)

There is no `llvm.memcmp`; the lowering is `declare i32 @memcmp(ptr, ptr, i64)` + `sext i32 →
i64`, which is exactly how `printf`/`memcpy`-family symbols already enter the module. Returns
C's tri-state `Int` (`<0/0/>0`) so it composes with sort/bsearch; **not** a `Bool`.
If the owner prefers a smaller surface (D10 in §11), this row moves to stdlib as a
`Ptr<Bit<8>>` loop — the only row in Tier A that survives that move.

### D-A11 Float-unary family completion + `Pow#` repair

`Log`, `Log2`, `Exp2`, `Tanh` join the unary list; `Pow`, `Atan2`, `Copysign` join a new
float-**binary** list. The existing `is_float_binary` block is `Max|Min` and contains an int
branch (`llvm.smax/smin`) — Rule 6 forbids restructuring it, so the new binary float math
gets its **own** list above it, float-only by construction (no int fallthrough).

`Pow#` (B3) is repaired by that same arm: `llvm.pow.f32/f64`. This is the single highest-value
fix in the plan — it turns an undefined symbol into a one-instruction intrinsic.

`Tanh`/`Atan2` have **no LLVM intrinsic** in the versions this repo targets (LangRef has no
`llvm.atan2`, and no `llvm.tanh` across the tested 14–23 range). They must be
emitted as **float-ABI libm calls** — `%r = call double @tanh(double %x)` / `@atan2(double,double)`
with their own `declare` line — and **never** through `emit_external_call`, which formats every
argument as `i64` and types the result `Int` (B3: that is precisely the `Pow#` defect). SPIR-V has
GLSL.std.450 `Tanh`/`Atan2`, so the GPU lane gets the real instruction.

Also fix the registry `return_kind` for the float-math names: `Pow#` is currently `Inferred`
while `Exp#` is `Native("Float")`; the repaired `Pow#` and the new `Atan2#`/`Copysign#`/
`Round*#`/`Trunc#` follow `Exp#`.

### D-A12 Declarations and typeless-but-typed dispatch

- Every new LLVM declaration goes in `emit_declares` with attribute group `#1`
  (`emit_toplevel.rs:1299`), sorted by family like the existing block.
- Polymorphic arms keep `parameters: vec![]` (B14: typed parameters enforce exact equality
  and would reject `Int32`/`Bit<32>`/`Float64` callers) **plus** a `declared_min_arity`
  entry (B13/B14).
- Return kinds: arithmetic/bit → `Inferred`; float math → `Native("Float")`;
  predicates → `Native("Bool")`; memory → `Inferred`/`Exact(void)` per `Copy#`/`Fill#`.

### D-W5 Float values: intrinsics-free by default, literals behind an owner decision

`(0x7F800000 as Data) as Float` is tested and works (B12). So this is a **discoverability**
gap, not an expressiveness one. Plan: (i) document the lane in the syntax reference;
(ii) add `lib/std/constants.bv` `FLOAT_INF`, `FLOAT_NEG_INF`, `FLOAT_NAN` (and `Float64`
siblings) built through that lane; (iii) **optional**, owner-gated: lex `inf`/`nan` as float
literals. Do not reserve a word unilaterally — `inf` is a plausible identifier.

### D-T0 Test infrastructure (the part that prevents recurrence)

1. **gate ⇔ arm invariant** — a unit test in `src/backend/llvm/normalizer.rs` that, for every
   name in `REGISTERED_INTRINSICS ∩ build_supported_ops()`, generates a minimal program and
   asserts the IR contains **no** `call i64 @<Name>(` (the `emit_external_call` signature).
   A *documented* allowlist covers the three names intentionally routed there
   (`Length#`, `Get#`, `Insert#`). This is the test that would have caught `Pow#` (B3).
2. **registry ↔ const ↔ docs invariant** — a test that `include_str!`s
   `src/intrinsic_signatures.rs`, extracts `"Name#" =>` arms, and asserts set-equality with
   `REGISTERED_INTRINSICS` and with the names listed in
   `docs/reference/MASTER-SYNTAX-REFERENCE.md` §3. Three hand-maintained lists become one
   checked source.
3. **probe arity** — teach `scripts/intrinsic_probe.py` to synthesise placeholder arguments
   from `declared_min_arity` when `parameters` is empty, so a new `vec![]` arm produces a real
   probe instead of an "arity reject" that masks a regression (B13).
4. **per-lane negative test** — every new name must appear in *some* lane's supported set or
   in a lane's documented reject list; a name that is in neither fails `cargo test`.

**Falsifiability note (the AGENTS.md "positive floor" rule):** each invariant asserts a
minimum count (e.g. `assert!(names.len() >= 150)`), so an empty parse fails instead of
passing.

---

## 6. Semantics contract (the table reviewers should read first)

| Name(s) | LLVM form | Edge semantics that MUST be documented | Return |
|---|---|---|---|
| `RotateLeft#`/`RotateRight#` | `llvm.fshl/fshr.<int_llvm>` with `(x, x, n)` | count is defined **modulo width** (n=0 ⇒ x; n≥W ⇒ x) | Inferred |
| `ByteSwap#` | `llvm.bswap.<width>` | swaps the operand's own width; no endian policy | Inferred |
| `MulHigh#`/`UMulHigh#` | widen ×2, `mul`, shift, trunc | signed vs unsigned high half; low half is plain `*` (wraps) | Inferred |
| `*Overflow#` | `llvm.s{add,sub,mul}.with.overflow.<w>`, extract 0 | result is the **wrapped** value; no trap | Inferred |
| `*WouldOverflow#` | same call, extract 1 → `zext i8` | pure predicate; identical evaluation to the value form | Bool |
| `ToIntSat#`/`ToUIntSat#` | `llvm.fptosi.sat`/`fptoui.sat` | NaN ⇒ 0; ±∞ ⇒ MIN/MAX; saturation, never poison | Inferred (Int) |
| `Copysign#` | `llvm.copysign.<float_ty>` | magnitude of arg0, sign of arg1 (incl. −0 and NaN sign) | Inferred (Float) |
| `RoundEven#` | `llvm.roundeven.<float_ty>` | half-to-even, independent of FP env (the IEEE default) | Inferred (Float) |
| `Trunc#` | `llvm.trunc.<float_ty>` | toward zero; does **not** convert to Int | Inferred (Float) |
| `Round#` | `llvm.round.<float_ty>` | half **away from zero** (C `round`, not `rint`) | Inferred (Float) |
| `IsNaN#` | `llvm.is.fpclass.<ty>`, `3` | true for sNaN and qNaN | Bool |
| `IsInf#` | `llvm.is.fpclass.<ty>`, `258` | ±∞ | Bool |
| `IsFinite#` | `llvm.is.fpclass.<ty>`, `252` | everything except NaN/±∞ | Bool |
| `MemMove#` | `llvm.memmove.p0.p0.i64` | overlap-safe; mirrors `Copy#` arity | void/`Inferred` per `Copy#` |
| `MemCmp#` | `declare i32 @memcmp` + `sext` | unsigned-byte lexicographic; tri-state | Int |
| `Log#` `Log2#` `Exp2#` `Tanh#` | `llvm.log/log2/exp2` (+ libm for tanh) | domain: `Log#` ≤0 ⇒ NaN/−∞ per IEEE, **not** a contract error | Native Float |
| `Atan2#` `Pow#` | `Pow#` → `llvm.pow.<ty>`; `Atan2#` → **float-ABI** libm `call double @atan2(double,double)` (see D-A11) | quadrant/negative-base semantics per IEEE | Native Float |

These become the `spec/SPEC.md` §17 additions and the syntax-reference rows.

---

## Invariants

Numbered properties this work must satisfy, each pinned by a named test. A change that
breaks one of these is a regression even if every benchmark is green. Every test asserts a
**positive floor** (a minimum count) so an empty scan fails instead of passing.

| # | Invariant | Pinned by |
|---|---|---|
| INV-1 | The registry's match arms, `REGISTERED_INTRINSICS`, and the syntax-reference inventory name the same set of intrinsics (133 → 160) | `registry_const_and_reference_agree` (`src/intrinsic_signatures.rs` tests) |
| INV-2 | Every name admitted by the LLVM gate has a lowering arm in the emitter (no admitted name can fall through to `emit_external_call`) | `admitted_intrinsics_lower` (`src/backend/llvm/normalizer.rs` tests) |
| INV-3 | Every registered non-variadic intrinsic either declares `parameters` or has a `declared_min_arity` entry | `every_intrinsic_declares_arity` |
| INV-4 | Rotation is total at the width boundary: `RotateLeft#(x, 0) == x`, `RotateLeft#(x, W) == x`, for a pinned vector of x in both directions | `intrinsic_rotate` (tier1 golden) + `rotate_left_is_total` |
| INV-5 | ByteSwap is an involution at each operand width (16/32/64): `ByteSwap#(ByteSwap#(x)) == x` | `intrinsic_byteswap` (tier1 golden) |
| INV-6 | `MulHigh#`/`UMulHigh#` equal `(a*b) >> W` computed in 2W-bit precision; the signed and unsigned halves differ exactly where the operands' signs differ | `intrinsic_mulhigh` (tier1 golden) |
| INV-7 | The overflow pair is consistent: on a non-overflowing pair `AddOverflow#(a,b) == a + b` and every `*WouldOverflow#` is false; on an overflowing pair the predicate is true and the value is the wrapped result | `intrinsic_overflow` (tier1 golden) |
| INV-8 | `ToIntSat#` is total: NaN ⇒ 0, +∞ ⇒ `I64_MAX`, −∞ ⇒ `I64_MIN`, clamping at the edges — never a poison conversion | `intrinsic_toint_sat` (tier1 golden) |
| INV-9 | Each new intrinsic lowers to its LLVM instruction (or its declared libm symbol) and the IR contains **no** `call <ty> @<Name>(` for it | `new_intrinsic_shapes` (`src/backend/llvm/tests.rs`) |
| INV-10 | Every new name has a disposition on every lane: implemented, or rejected with a capability diagnostic naming the fix | `every_new_intrinsic_has_lane_disposition` |
| INV-11 | No `-1e30`/`1e30` float sentinel stands in for ±∞ anywhere in `lib/std` or `examples/gpu` | `no_float_sentinel` |
| INV-12 | `Pow#` emits `@llvm.pow`, never `@Pow` (the live defect's regression pin) | `pow_emits_llvm_pow` |
| INV-13 | Every new intrinsic is implemented in the interpreter (the reference), not left on the `UnsupportedIntrinsic` default | `every_new_intrinsic_has_interpreter_arm` |
| INV-14 | The width channel stays at zero cross-target debt (wasm32/aarch64) after every wave | `scripts/cross_target_ir.sh` + `tests/cross_target_baseline.rs` |

**Falsification protocol for INV-1/2/3/13** (they are source-text tripwires, not proofs):
each must fail when its subject is removed. During W0 I remove the `Pow` arm, watch
`admitted_intrinsics_lower` fail, and restore it; the same is done once for INV-1 (delete one
name from the const) and INV-3 (delete one arity row).

---

## 7. Work breakdown

Each wave is one commit (or a small, ordered stack). Every wave's "done" includes the
per-commit checklist. Waves are independent after W0 unless noted.

### W0 — Foundations and the live defect (do first; unblocks everything)

| Step | Change | Files |
|---|---|---|
| W0.1 | Repair `Pow#`: new float-binary lane (`Pow`, `Atan2`, `Copysign`) using `llvm.<op>.<f32\|f64>`, plus float-ABI libm calls for `Atan2`; float-only guard; set `Pow#`'s `return_kind` to `Native("Float")` | `src/backend/llvm/intrinsics.rs` (new list above `is_float_binary`); `src/intrinsic_signatures.rs` |
| W0.2 | Declare `llvm.pow/copysign` and float-ABI `@atan2`/`@tanh` (`call double @atan2(double,double)`, never `emit_external_call`) | `src/backend/llvm/emit_toplevel.rs:1299` |
| W0.3 | Gate⇔arm invariant test + documented `emit_external_call` allowlist | `src/backend/llvm/normalizer.rs` (tests) |
| W0.4 | registry ↔ `REGISTERED_INTRINSICS` ↔ syntax-reference test (positive floor) | `src/intrinsic_signatures.rs` (tests) |
| W0.5 | Probe arity synthesis from `declared_min_arity` | `scripts/intrinsic_probe.py` |
| W0.6 | BUGS.md entry: `Pow#` symbol/ABI/type mismatch + the invariant that now prevents it | `BUGS.md` |

**Tests:** `pow_emits_llvm_pow` (IR contains `@llvm.pow.f64`, never `@Pow`); the two invariant
tests; `python3 scripts/intrinsic_probe.py` reports no new panics/undefined symbols.
**Done when:** `Pow#(2.0, 10.0)` compiles, links and prints 1024; the invariant test fails if
either `Pow` arm is removed (prove it by temporary removal locally, then restore).

### W1 — Bit primitives (A1, A2) + the three implementations collapse

| Step | Change | Files |
|---|---|---|
| W1.1 | `RotateLeft#`/`RotateRight#` registry + arity + LLVM arm + declarations | `intrinsic_signatures.rs`, `intrinsics.rs`, `emit_toplevel.rs` |
| W1.2 | `ByteSwap#` (i16/i32/i64 bswap by resolved width, widen to register rep) | same |
| W1.3 | Interpreter reference implementations (`rotate_left`, `swap_bytes` on `Atom::Int`) | `src/interpreter/intrinsics.rs` |
| W1.4 | SPIR-V: **reject both** with a capability message (no GLSL equivalent; GPU kernels use shifts) — add to the documented reject list | `src/backend/spirv/normalizer.rs`, `src/backend/capabilities.rs` |
| W1.5 | Migrate stdlib: `bits.bv rotate_left/right` → one-liners; delete `xxhash` `rotl64`/`rotl32` bodies and `sha1` `rotl32` bodies in favour of the intrinsic (keep the 32-bit *masking* wrappers, they express width not rotation); replace `net/bytes.bv`/`socket.bv` word assembly with `ByteSwap#` where it is a pure swap | `lib/std/bits.bv`, `lib/std/ffi/xxhash.bv`, `lib/std/net/sha1.bv`, `lib/std/net/bytes.bv`, `lib/std/net/socket.bv` |
| W1.6 | Behavioural fixtures + goldens: `tests/tier1/intrinsic_rotate.bv` (n=0, n=63, n=64, n=7), `intrinsic_byteswap.bv` (16/32/64, both directions, round-trip) | `tests/tier1/` |
| W1.7 | SHA-1/xxhash known-vector regression (proves the migration is byte-identical) | `tests/tier1/` (+ golden digests) |

**Key assertion:** `rotate_left(x, 0) == x` — the case that is poison today. Verify in IR that
rotation is one `llvm.fshl` and byteswap is one `llvm.bswap`.
**Done when:** the n=0 fixture passes on x86_64 and aarch64; `sha1`/`xxhash` vectors unchanged.

### W2 — Integer arithmetic tier (A3, A4, A5)

| Step | Change | Files |
|---|---|---|
| W2.1 | `MulHigh#`/`UMulHigh#` (widen to `2*int_bits`) | registry/arm/declares/interpreter |
| W2.2 | `{Add,Sub,Mul}Overflow#` + `{Add,Sub,Mul}WouldOverflow#` (one `with.overflow`, two extracts) | same |
| W2.3 | `ToIntSat#`/`ToUIntSat#` (`fptosi.sat`/`fptoui.sat`) | same |
| W2.4 | Arity entries for all 10 W2 names (6 overflow + 2 mulh + 2 sat) | `declared_min_arity` |
| W2.5 | **DEFERRED (decided in GRIND).** The two hand-written guards (`lib/std/os/proc_stat.bv:49`, `lib/std/os/time.bv:24`) stay: they are *proven* by the body prover, and the prover has no model of `MulWouldOverflow#`, so rewriting them would trade a proven guard for an unmodelled intrinsic and risk the corpus verdict. The migration belongs to the proof-consumption ledger (Rule 25: a proof family needs a consumer); the intrinsic itself is exercised by `tests/tier1/intrinsic_overflow.bv` | — |
| W2.6 | SPIR-V: `MulHigh#` **rejected** with a capability message (SPIR-V has no widening multiply and no 64-bit int in this lane); overflow family **rejected** (no `with.overflow`; the GPU lane has 32-bit wrap only) — both recorded in the reject list | spirv normalizer/capabilities |
| W2.7 | Fixtures: `intrinsic_overflow.bv` (MAX+1, MIN-1, MAX*2, and the non-overflowing path), `intrinsic_mulhigh.bv` (pinned vectors incl. sign cases), `intrinsic_toint_sat.bv` (NaN, ±∞, >MAX, <MIN) | `tests/tier1/` |

**Design note to hold the line:** if a reviewer asks for `saturating_add` as an intrinsic, the
answer is §3.2 — implemented over `AddOverflow#` + select in stdlib.
**Done when:** the saturating/int-guard fixtures pass; no `call i64 @AddOverflow` appears in
IR; `mulhigh` matches a 128-bit reference table generated at test time.

### W3 — Float semantics tier (A6, A7, A8, A11)

| Step | Change | Files |
|---|---|---|
| W3.1 | `Copysign#` (binary float lane from W0.1) | intrinsics/declares/interpreter |
| W3.2 | `RoundEven#`/`Trunc#`/`Round#` — extend `is_float_unary` (one word each) | `intrinsics.rs:502` |
| W3.3 | `IsNaN#`/`IsInf#`/`IsFinite#` (`is.fpclass` + `zext i8`, `ReturnKind::Native("Bool")`) | intrinsics/declares/interpreter |
| W3.4 | `Log#`/`Log2#`/`Exp2#`/`Tanh#` unary; `Atan2#` binary — `llvm.log/log2/exp2` where an intrinsic exists, **float-ABI** libm calls for `tanh`/`atan2` (never `emit_external_call`) | intrinsics/declares/interpreter |
| W3.5 | Migrate: `tensor_util.round_even` → `RoundEven#`; `float_fmt` nan/inf branch → `IsNaN#`/`IsInf#` where it reads clearer; `tensor_util.pow_float` → keep (it is a *narrow, total* integer-power contract, deliberately not libm — document why it stays) | `lib/std/tensor_util.bv`, `lib/std/float_fmt.bv` |
| W3.6 | SPIR-V: accept `Log#`/`Log2#`/`Exp2#`/`Tanh#`/`Atan2#`/`Pow#`/`Round#`/`RoundEven#`/`Trunc#`/`IsNaN#`/`IsInf#` (all present in GLSL.std.450) via builder helpers + gate + accel list; synthesise `IsFinite#` as `not IsNaN and not IsInf`; **reject** `Copysign#` (no GLSL op) and `MulHigh#` (no widening multiply in SPIR-V) with capability messages | `spirv/builder.rs`, `spirv/lower.rs`, `spirv/normalizer.rs`, `hir/accel.rs` |
| W3.7 | Fixtures: `intrinsic_round.bv` (0.5/−0.5/2.5, ties-to-even table), `intrinsic_fpclass.bv` (NaN, ±inf, ±0, subnormal, normal), `intrinsic_log.bv` (ln/exp2 inverse pair within tolerance; `Tanh#` odd symmetry) | `tests/tier1/` |

**Done when:** the round table matches the IEEE tie rule exactly (that is the whole point),
and `.abv` probes for the accepted names build.

### W4 — Memory tier (A9, A10)

| Step | Change | Files |
|---|---|---|
| W4.1 | `emit_memmove` helper beside `emit_memcpy` | `src/backend/llvm/helpers.rs:3147` |
| W4.2 | `MemMove#` arm (mirror `emit_copy`) + declaration + arity | intrinsics/declares |
| W4.3 | `MemCmp#` arm: `declare i32 @memcmp(ptr,ptr,i64)`, `sext i32→i64`, wasm32 width handled | intrinsics/declares |
| W4.4 | Interpreter: `MemMove#` = slice copy; `MemCmp#` = lexicographic byte compare | interpreter |
| W4.5 | SPIR-V / webstack: both rejected with a capability message (no memory model for it in the kernel surface) | normalizers/capabilities |
| W4.6 | Fixtures: `intrinsic_memmove.bv` (forward-overlap shift right, backward-overlap shift left — the memcpy-UB cases), `intrinsic_memcmp.bv` (prefix, equal-length, differing first byte) | `tests/tier1/` |

**Done when:** the overlap fixtures pass (and would fail with `Copy#` — assert that in a
comment, not a test that depends on UB).

### W5 — Float values (inf / nan) and the sentinel migration

| Step | Change | Files |
|---|---|---|
| W5.1 | `lib/std/constants.bv`: `FLOAT_INF`, `FLOAT_NEG_INF`, `FLOAT_NAN`, `FLOAT64_*` through the Data lane (B12) | `lib/std/constants.bv` |
| W5.2 | Replace the 8 `-1e30` sentinels. **Resolved differently than planned, for a reason found in GRIND:** `lib/std/numeric.bv` keeps a LITERAL seed (`0.0 - 3.402823466e38`, i.e. -FLT_MAX) because the deferred-reduction detector identifies the softmax accumulator seed syntactically — a call or an import there makes the reduction invisible to it and breaks the PTX split/plan parity tests (5 of them, verified). The four GPU kernels take the same -FLT_MAX literal. `float_inf`/`float_neg_inf`/`float_nan` still ship in `std/constants.bv` for every other consumer | `lib/std/numeric.bv` (3 sites), `examples/gpu/*.abv` (4) |
| W5.3 | Document the Data lane as the canonical float-bits door (with the tested example) | `docs/reference/MASTER-SYNTAX-REFERENCE.md` |
| W5.4 | **Owner-gated (D5):** `inf`/`nan` float literals in the lexer. If declined, record the rejection in this plan and close | `src/lexer.rs:611` area |

**Done when:** softmax with all-equal scores produces a uniform distribution (the case the
sentinel corrupts) — a fixture with a score vector below −1e30.

### W6 — Per-lane sync as a first-class step

One table, filled per name, kept in `docs/architecture/backend-contracts.md`:

| Lane | Action per new name | Where |
|---|---|---|
| LLVM | implement (all 27) | `intrinsics.rs`, `emit_toplevel.rs`, `normalizer.rs:272` |
| Interpreter | implement (all 27) — the reference | `src/interpreter/intrinsics.rs:300-360` |
| SPIR-V `.abv` | implement (Log/Log2/Exp2/Tanh/Atan2/Pow/Round/RoundEven/Trunc/IsNaN/IsInf; IsFinite synthesised) or reject-with-message (Copysign, MulHigh, overflow family, memmove/memcmp) | `spirv/{builder,lower,normalizer}.rs` |
| PTX | inherits the `.abv` gate (no independent gate — known asymmetry, unchanged) | — |
| Webstack | reject-with-message for every new name that is not a JS-expressible op | `webstack/normalizer.rs:98` |
| Accel partition | extend the kernel-safe list for GPU-implemented names only | `hir/accel.rs:270-295` |
| Capabilities | declare each implemented op so out-of-surface programs get what/why/fix | `src/backend/capabilities.rs` |

**Done when:** `python3 scripts/intrinsic_probe.py` classifies every new name on both surfaces
with no "panic" and no "undefined symbol" bucket entries.

### W7 — Docs, inventory, and the census

| Step | Change | Files |
|---|---|---|
| W7.1 | Rewrite §3 of the syntax reference from the registry (133 → new count), grouped by the same families, with the semantics column from §6 | `docs/reference/MASTER-SYNTAX-REFERENCE.md:231-370` |
| W7.2 | SPEC §17: intrinsic semantics additions (rotate modulo width, sat conversion, overflow pairing, fpclass, memmove) + the D-SHIFT decision if taken | `spec/SPEC.md` |
| W7.3 | `docs/architecture/intrinsics.md`: keep the superseded banner, point at the new inventory | unchanged banner, updated pointer |
| W7.4 | `docs/architecture/backend-contracts.md`: the per-lane matrix from W6 | same |
| W7.5 | Update `docs/architecture/c-surface-inventory.md` only if the freestanding story changes (it does not — no new C symbol except `memcmp`) | optional |
| W7.6 | Feature census: tag the new fixtures `// spec: 17.x`; re-run `scripts/feature_census.py`, bump the baseline in the same commit | `scripts/feature_census.py`, fixtures |

### W8 — Evidence and closure

| Step | Check | Command |
|---|---|---|
| W8.1 | IR shape: each new intrinsic is one instruction (assert in unit tests, not by eye) | `cargo test --lib -- backend::tests` |
| W8.2 | Determinism (backend-touching commit ⇒ full mode) | `bash benchmarks/ll_determinism_check.sh` |
| W8.3 | Cross-target (wasm32/aarch64 width channel must stay at 0 debt) | `bash scripts/cross_target_ir.sh` + `tests/cross_target_baseline.rs` |
| W8.4 | Whole-suite | `bash scripts/gate.sh quick` then `bash scripts/gate.sh full` |
| W8.5 | Praetor on each changed dir | `praetor validate --warn --target src/backend/llvm` etc. |
| W8.6 | Optional micro-benchmark (only if the owner wants a timing gate): rotate/bswap before/after in a synthetic loop, per the harness | `benchmarks/build_and_bench.sh` |

**No benchmark baseline is required by Rule 12 for this plan**, because it makes no claim of
the form "X is faster than the current code" — the claim is "one instruction instead of N,
with defined edge semantics", which W8.1 verifies directly in IR. If W8.6 is added, Rule 12's
baseline table applies to it and only to it.

---

## 8. Verification plan

### 8.1 Per commit (from AGENTS.md, specialised)

```sh
cargo check -p briev-compiler --all-targets --message-format=short   # gate.sh quick does this
bash scripts/gate.sh quick
cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail
cargo build                      # no new warnings
praetor validate --warn --target <each changed src dir>
python3 scripts/intrinsic_probe.py            # new names on both surfaces
```

### 8.2 Before push (touches shared analysis: registry, typechecker arity, accel list)

```sh
bash scripts/gate.sh full
bash benchmarks/ll_determinism_check.sh       # full mode
bash scripts/cross_target_ir.sh
```

### 8.3 Behavioural fixture convention

`tests/tier1/<name>.bv` + `<name>.golden` (stdout pin), discovered automatically by
`tests/daily_use_smoke.rs:396-447`. Each fixture carries `// spec: 17.x` for the census.
Fixtures assert **behaviour** (tables of input → output), never IR text; IR assertions live
in `src/backend/llvm/tests.rs` next to the arm they test.

### 8.4 Negative tests (equally load-bearing)

- removing an arm must fail W0.3 (prove locally, then restore);
- a name in the registry but in no lane's set must fail W0.4;
- `Gate` rejections must produce the capability message, asserted in the normalizer tests.

### 8.5 What would falsify the plan

- If `fshl`/`bswap` are *not* selected on some target (check the emitted assembly for
  aarch64/wasm32), D-A1/D-A2's premise is wrong and the row is withdrawn.
- If `llvm.is.fpclass` is rejected by any CI clang, switch to the recorded `fcmp` fallback
  (D-A8) rather than raising the toolchain floor.
- If `MemCmp#` proves to be slower than an inlined byte loop at small lengths, D-A10 moves it
  to stdlib (the row is designed to be movable).

---

## 9. Risks and mitigations

| # | Risk | Mitigation |
|---|---|---|
| R1 | 27 new names × 6 surfaces = a wide blast radius; a missed surface is a "passing" gate that proves nothing | W6 is a required wave with a per-name table; W0.4's invariant test asserts set-equality, with a positive floor |
| R2 | `llvm.is.fpclass` needs LLVM ≥ 17; an older user toolchain gets an invalid module | B10 says CI is ≥18; D-A8 records the `fcmp` fallback; `ir-verify` workflow catches it |
| R3 | Tier-B asm ops (`ClMul`) are **not expressible** with the current `=&r` operand model (B16) | Recorded as BLOCKED in §3.3; do not promise it; a table schema extension is a separate plan |
| R4 | Six overflow names are surface bloat | The predicate/value split is the only allocation-free design (B7); the alternative tuple malloce per call. Owner can drop the predicates and accept a two-call site |
| R5 | `MemCmp#`/`MemMove#` shift correctness risk to libc | These are the *correctness* rows (overlap UB, scalar compare); libc is the reference implementation, not an optimisation |
| R6 | Stdlib migration changes hash outputs | W1.7 pins SHA-1/xxhash known vectors in goldens; any drift fails the fixture |
| R7 | wasm32 width regressions (width channel had a 22→0 campaign) | Every new arm derives width from `ctx.int_bits`/resolved LLVM type (Rule 26); W8.3 ratchets |
| R8 | Registry/const/docs drift returns | W0.4 makes drift a compile-and-test failure, not a review note |

**Rollback:** each wave is a commit; reverting a wave restores the prior surface with no data
migration. The only cross-wave dependency is W0 (foundations) ⇒ W1–W5. Stdlib migrations are
in the same commit as their enabling wave, so a revert never leaves `lib/std` calling a
nonexistent intrinsic.

---

## 10. Sequencing

```
W0 (foundations + Pow#)
 ├─ W1 bit      ─┐
 ├─ W2 integer  ─┤  independently mergeable
 ├─ W3 float    ─┤
 ├─ W4 memory   ─┘
 ├─ W5 values (needs nothing; softmax sentinel step independent)
 └─ W6 lane sync (needs W1–W4 for its table; can trail them by one commit)
     └─ W7 docs/inventory (after W6 so the table is final)
         └─ W8 evidence (last, needs everything)
```

Estimated shape: W0 is small and high-value (ship first, alone). W1 is the fastest visible
win (three implementations collapse, one real bug dies). W2 is the largest design surface
(six names) and the one most worth a reviewer pass before code. W3 is mostly one-word arms.
W4 is two helpers. W5 is a documentation-and-migration wave.

---

## 11. Decisions needed from the owner (defaults chosen so work can proceed)

| # | Question | Default if unanswered |
|---|---|---|
| D1 | Keep the six overflow names (value + predicate), or only the predicates, or only the values? | **Keep six.** The split is the only allocation-free design (B7). Drop the predicates only if you accept two-call sites |
| D2 | `MemCmp#` in the compiler or stdlib? | **Compiler** (declared libc `memcmp`); movable at any later point (§3.2) |
| D3 | `MulHigh#`/`UMulHigh#` naming — or `MulHighSigned#`/`MulHighUnsigned#`? | **`MulHigh#`/`UMulHigh#`** (the `smulh`/`umulh` precedent) |
| D4 | `ToIntSat#`/`ToUIntSat#` vs `SaturatingToInt#`? | **`ToIntSat#`** (sits beside `ToInt#`) |
| D5 | Add `inf`/`nan` float **literals** (lexer) or only stdlib constants? | **Constants only** in this plan; literals need a keyword decision |
| D6 | Define `<<`/`>>` counts (mask) or make them a contract precondition (D-SHIFT)? | **Contract precondition + documented poison**; rotate is fixed regardless |
| D7 | Do the GPU lane names (Log/Exp2/Tanh/Atan2/fpclass/RoundEven/MulHigh) land in this plan or the GPU lane's? | **This plan**, because the frontend decision + gate must agree in one commit; the GPU lane keeps its own kernel/tile work |
| D8 | Is `Tanh#`/`Atan2#` as libm calls acceptable beside `Sin`/`Cos`? | **Yes** (same route; SPIR-V gets the real instruction) |
| D9 | Reject `Assume#`/`Unreachable#` permanently, or leave the door open behind `axiom`? | **Permanently rejected**; `axiom`/contracts are the sanctioned surface |

---

## 12. Definition of done

1. All 27 names are registered, arity-declared, lowered on LLVM, implemented in the
   interpreter, and present in a documented state on every other lane.
2. `rotate_left(x, 0)` is `x` — verified on x86_64 and aarch64.
3. Byteswap, rotate and `mulhigh` each appear as **one** machine operation in the emitted code
   (asserted in tests, not by eye).
4. Overflow is detectable at the point of arithmetic (`*Overflow#` / `*WouldOverflow#`,
   pinned by `tests/tier1/intrinsic_overflow.bv`). The two hand-written guards still in
   `lib/std` are proven code awaiting a prover model of the predicate — a proof-consumption
   item, recorded in W2.5, not an unresolved defect.
5. Float→Int has a total conversion (`ToIntSat#`) and NaN/Inf have named predicates; no
   `-1e30` sentinel remains in `lib/std` or `examples/gpu`.
6. Overlapping memory move is defined (`MemMove#`).
7. `Pow#` emits `@llvm.pow`, never `@Pow`; the gate⇔arm invariant test fails if any admitted
   name loses its arm.
8. The registry, `REGISTERED_INTRINSICS`, and the syntax reference agree — enforced by a test
   with a positive floor.
9. `bash scripts/gate.sh full` green; determinism clean; cross-target baseline still 0;
   Praetor clean on changed directories; BUGS.md records the four defects and their fixes.
10. The rejected list (§3.4) is recorded in `spec/SPEC.md` or the reference so the next
    session does not re-litigate it.

---

## 12.5 GRIND status (2026-12-05)

Landed, one commit per wave:

| Wave | Commit | What |
|---|---|---|
| W0 | `7789fb316` | `Pow#` float-binary lane + the two tripwires (gate⇔arm, registry↔const) + arity ratchet + probe arity synthesis |
| — | `fb71ac917` | pre-existing regression found by the corpus gate: `json_parse` rejected integers outside i64 (issue #197) |
| W1 | `d4aa07f87` | `RotateLeft#`/`RotateRight#`/`ByteSwap#`; `bits.bv` rotate fixed (was poison at n=0, wrong for negative x) |
| W2 | `9a5c869b7` | `MulHigh#`/`UMulHigh#`, the overflow pair, `ToIntSat#`/`ToUIntSat#` |
| W3 | `4c7592801` | rounding trio, `Copysign#`, `IsNaN#`/`IsInf#`/`IsFinite#`, `Ln#`/`Log2#`/`Exp2#`/`Tanh#`/`Atan2#`; `round_even` migrated |
| W4 | `fac56e032` | `MemMove#`, `MemCmp#` |
| W5 | `2980e26e2` | IEEE special-value constants; eight `-1e30` sentinels replaced |
| W6 | `a3514f735` | per-lane disposition table + actionable diagnostics |
| W7 | this commit | SPEC §17.4, BUGS records, this status |

Bugs found and fixed *during* the waves (each caught by a fixture the plan
required, which is the argument for the fixtures):

1. `Pow#` emitted `call i64 @Pow(i64, i64)` — undefined symbol, integer ABI, Int
   result for a Float operation (W0).
2. The `is.fpclass` masks were off by one bit position: NaN counted as infinity
   and every **positive normal** counted as non-finite (W3).
3. The tier1 harness did not link `-lm`, so any libm-calling intrinsic linked
   under `brievc build` but not under the gate (W3).
4. `MemCmp#` was zero-extended instead of sign-extended, turning `-1` into
   `4294967295` and silently reporting the wrong ordering (W4).
5. `const X: Float = (bits as Data) as Float` folds as a value conversion
   (2^31 instead of +inf) — OPEN, recorded in BUGS.md, worked around with defns
   (W5).
6. The softmax accumulator seed must stay a **literal**: the deferred-reduction
   detector identifies it syntactically, so a call there breaks the PTX
   split/plan parity tests (5 of them) (W5).

Deliberately not done, with reasons:

- **GPU lowering** for the ten GLSL-expressible names: no device in the session,
  and unverified device codegen is the "probably fine" the contract forbids. The
  lane now emits a remedy-bearing diagnostic instead (W6, backend-contracts.md).
- **`as Int` → saturating**: changes existing programs' meaning; `ToIntSat#` is
  the total form today (BUGS.md, OPEN).
- **Guard migration in `lib/std`**: the two hand-written overflow guards are
  proven code and the prover has no model of `*WouldOverflow#` (W2.5).
- **32-bit rotates in `sha1`/`xxhash`**: masked word rotations, not 64-bit
  rotations; the intrinsic does not express them.
- **`ClMul#`/`Pdep#`/`Pext#`/`Crc32#`**: blocked/deferred as researched (§3.3).

---

### W8 evidence (2026-12-05)

| Check | Result |
|---|---|
| `bash scripts/gate.sh quick` | PASS (per wave, and after the final fixes) |
| `cargo nextest … lib -E 'test(~conformance_sweep)'` | PASS (590 s) |
| `bash scripts/gate.sh full` | 4775/4779 — 4 failures, **all triaged** |
| `benchmarks/ll_determinism_check.sh --quick` | ALL DETERMINISTIC |
| `scripts/cross_target_ir.sh` | PASS — 176 programs, 0 failed on every shipped triple (baselines 0, 0) |
| `praetor validate --warn --target src/backend/llvm` | no NEW diagnostics (the one it found — a 6-parameter helper — was removed rather than baselined) |
| tier1 corpus, the seven new fixtures | green on the harness (both lanes byte-identical) |

Full-gate triage, each **proven pre-existing** by building the baseline commit
`9e5fa96f2` in a separate worktree and reproducing there:

- `match_arm_binding_leak` emits invalid IR (its own fixture, added by that
  commit) — BUGS.md, with the diagnosis: the post-match `values <- extra`
  stores through the loaded value (`store i64 %v, ptr %loaded`) instead of the
  alloca the entry block already emitted. **The corpus test aborts at the first
  failure**, so with that fixture pair held out the whole corpus passes (1080 s)
  — it is the only red fixture, not the first of several.
- `rbv_router` fails with a wasm `env.free` LinkError — BUGS.md.
- `width_literal_ratchet`: `mod.rs` +8, `reclamation.rs` +25 over budget —
  BUGS.md. (This programme's files are at their new budgets.)
- `composite_float_accumulator_keeps_its_declared_type`: the one failure this
  programme *caused* — its `!ir.contains("fptosi")` matched my new
  `declare … @llvm.fptosi.sat…` line. Assertion narrowed to the conversion
  instruction.

---

## 13. Appendix — exact edit inventory

**Rust (compiler)**

```
src/intrinsic_signatures.rs      +27 arms; +27 declared_min_arity entries; +2 invariant tests
src/backend/llvm/intrinsics.rs   +3 float-binary list (Pow/Atan2/Copysign), +7 unary names,
                                 +27 arms
src/backend/llvm/emit_toplevel.rs + declarations: fshl/fshr, bswap(.i16/.i32/.i64),
                                   fptosi.sat/fptoui.sat, copysign, roundeven/trunc/round,
                                   is.fpclass(f32/f64), memmove, memcmp, pow/atan2,
                                   log/log2/exp2/tanh
src/backend/llvm/helpers.rs      + emit_memmove (beside emit_memcpy:3147)
src/backend/llvm/normalizer.rs   STANDARD_OPS += 27; + gate⇔arm test + allowlist
src/interpreter/intrinsics.rs    +27 reference implementations
src/backend/spirv/{builder,lower,normalizer}.rs  + GLSL helpers/arms/gate/rejects
src/backend/capabilities.rs      + surface declarations for implemented names
src/hir/accel.rs                 kernel-safe list += GPU-implemented names
src/backend/webstack/normalizer.rs  + rejects
src/typechecker/mod.rs           (only if D6/D-SHIFT adds a contract obligation)
```

**Stdlib**

```
lib/std/bits.bv        rotate_left/right → intrinsic one-liners; + leading_ones/trailing_ones/
                       bit_width/bit_floor/bit_ceil/parity/saturating_* (W1/W2 follow-ups)
lib/std/ffi/xxhash.bv  drop rotl64/rotl32 bodies (keep 32-bit masking wrappers)
lib/std/net/sha1.bv    drop rotl32 body
lib/std/net/bytes.bv   big-endian assembly → ByteSwap#
lib/std/net/socket.bv  same where pure swap
lib/std/tensor_util.bv round_even → RoundEven#
lib/std/float_fmt.bv   nan/inf branch → IsNaN#/IsInf#
lib/std/os/proc_stat.bv overflow guard → MulWouldOverflow#/AddWouldOverflow#
lib/std/os/time.bv      overflow guard → *WouldOverflow#
lib/std/constants.bv    + FLOAT_INF/FLOAT_NEG_INF/FLOAT_NAN (+64)
lib/std/numeric.bv      -1e30 → FLOAT_NEG_INF
```

**Fixtures / tests**

```
tests/tier1/intrinsic_rotate.bv(.golden)
tests/tier1/intrinsic_byteswap.bv(.golden)
tests/tier1/intrinsic_overflow.bv(.golden)
tests/tier1/intrinsic_mulhigh.bv(.golden)
tests/tier1/intrinsic_toint_sat.bv(.golden)
tests/tier1/intrinsic_round.bv(.golden)
tests/tier1/intrinsic_fpclass.bv(.golden)
tests/tier1/intrinsic_log.bv(.golden)
tests/tier1/intrinsic_memmove.bv(.golden)
tests/tier1/intrinsic_memcmp.bv(.golden)
tests/tier1/softmax_uniform_scores.bv(.golden)     # the sentinel bug
src/backend/llvm/tests.rs  + one instruction-shape test per family
scripts/intrinsic_probe.py + declared_min_arity synthesis
```

**Docs**

```
docs/reference/MASTER-SYNTAX-REFERENCE.md §3   full rewrite from the registry
spec/SPEC.md §17                                semantics table (from §6) + D-SHIFT
docs/architecture/backend-contracts.md          per-lane matrix
docs/architecture/c-surface-inventory.md        memcmp note (optional)
BUGS.md                                         4 entries (Pow#, rotate poison, fptosi, sentinels)
scripts/feature_census.py baseline              bump after the fixtures land
```
