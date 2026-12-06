# C-intrinsic gap audit — what Briev is missing from the C/LLVM primitive surface

**2026-12-05** · research note (Markdown only — no code, config, or gate was changed)

**Question.** "I'm shaping up nicely, but am I missing C intrinsics I really ought to have?"

**Short answer.** You are not missing the *OS* tier — you are ahead of C there. You are
missing most of the **ALU/memory tier**: the small, irreducible set of hardware operations
that C exposes as compiler builtins (`__builtin_*`), that C23 has now standardised as
`<stdbit.h>` + `<stdckdint.h>`, and that LLVM already has first-class intrinsics for.
Eleven of them are worth adding; about a dozen more are correctly *not* intrinsics and
belong in `lib/std` or `config/asm-lowering.dbvl`; and the audit turned up four
pre-existing defects (one live: `Pow#` emits an undefined symbol).

---

## 1. What "C intrinsics" means, and the doctrine filter

Three different things get called "C intrinsics". They have different answers here:

| Sense | Examples | Where it belongs in Briev |
|---|---|---|
| **Compiler builtins** (`__builtin_*`) | `__builtin_bswap64`, `__builtin_add_overflow`, `__builtin_clz`, `__builtin_assume_aligned`, `__builtin_trap` | **`Name#` intrinsic** when the operation is irreducible (a single LLVM instruction); stdlib otherwise |
| **Standardised bit/numeric macros** (C23 `<stdbit.h>`, `<stdckdint.h>`, C11 `<stdatomic.h>`) | `stdc_rotate_left`, `ckd_add`, `atomic_fetch_add` | Same split — the ones that map 1:1 to an LLVM intrinsic are intrinsics; the derived ones (`stdc_bit_ceil`, `stdc_count_zeros`) are stdlib |
| **libc / libm functions** | `memcpy`, `memcmp`, `strlen`, `pow`, `log`, `tanh`, `qsort` | **`lib/std`** — never the compiler. The `--no-stdlib` litmus decides: `rm -rf lib/std && brievc --no-stdlib` still type-checks `let x: Int = 5`, so `Int` is intrinsic; `log` would not, so `log` is stdlib |

Project doctrine that constrains the answer (from `AGENTS.md`):

- **Rule 2/14** — the default must be the fastest; stdlib is the extension mechanism.
- **Rule 15/19/23** — the compiler must carry no knowledge of specific types, names, or algorithms.
- **Rule 25** — a proof licenses the optimization; runtime checks are *elided by the compiler*, not by the author.
- **Observability/`--no-stdlib` razor** — an intrinsic is what must exist when there is no library at all.

Verdict labels used below: **INTRINSIC** (irreducible, belongs in `src/intrinsic_signatures.rs`),
**STDLIB** (expressible in Briev), **ASM-OP** (`config/asm-lowering.dbvl` behind `Asm#`),
**REJECT** (subsumed or actively harmful).

---

## 2. Ground truth: the current surface

Registry: `src/intrinsic_signatures.rs` (133 arms; `get_intrinsic_signature` at
`src/intrinsic_signatures.rs:45`, minimum-arity table at `src/intrinsic_signatures.rs:1319`).

| Family | Present today |
|---|---|
| Arithmetic / comparison / bitwise / bit-manipulation | `Add Sub Mul Div Rem Neg Abs Eq Neq Lt Gt Le Ge BitAnd BitOr BitXor BitNot Shl Shr BitReverse Popcount LeadingZeros TrailingZeros Not` |
| Float math | `Sqrt Sin Cos Exp Fabs Ceil Floor Fma Max Min` (+ `Pow`, see §4.1) |
| Memory | `Malloc Alloc Free Load Store VolatileLoad VolatileStore Copy` (memcpy) `Fill` (memset) |
| Pointer | `Deref Index Ptr PtrAdd PtrSub PtrDiff PtrEq PtrLt` |
| Collections | `Capacity Resize EnsureCap TrimCap Count At Slice Insert InsertAt ExtractFrom CopyFrom Length CharCount` |
| Atomics / sync | `AtomicLoad Store Cas Xchg Add Sub Or And Xor LoadN StoreN` + `*At` element-addressed variants + `Fence` |
| GPU / SIMT | `GetGlobalId GetGlobalSize GetLocalId GetGroupId GetNumGroups WorkgroupSize Dims Barrier SubgroupFAdd FMax FMin Ballot Broadcast ShuffleDown ShuffleXor` |
| Portable SIMD | `SimdAdd SimdSub SimdMul SimdFma` |
| OS / process / env | `SysCall SysConf SetEnv EnvGet Environ Argc Args GetCwd ChDir Spawn SpawnWithOutput ShellCmd HttpFetch DlOpen DlSym DlClose Asm AddressOf CallPtr TaskCall CancelRequested ClearCancel Backtrace ClockMonotonicNs TimeNow StrSplit SysQuery Print` |
| Control | `Error` (compile-time failure), `ToString ToInt ToFloat` |

Where the compiler intervenes: LLVM dispatch `src/backend/llvm/intrinsics.rs:25`; the admission
gate `STANDARD_OPS` at `src/backend/llvm/normalizer.rs:272`; the SPIR-V gate
`src/backend/spirv/normalizer.rs:76`; the webstack gate `src/backend/webstack/normalizer.rs:98`.

**Registry presence ≠ lane support.** The list above is the *registry*. Per-lane admission is
narrower, and the difference is the point of the gate: `GetLocalId#`, `GetGlobalSize#`,
`GetGlobalId#`, `Backtrace#` are registry names that the LLVM lane deliberately **rejects**
(their arms call symbols the CPU runtime does not define — see the 2026-10-05 audit and the
`delisted_names_are_gate_rejected` test at `src/backend/llvm/normalizer.rs:288`). GPU and SIMD
names are admitted on the `.abv`/SPIR-V lane instead. A gap row below is only a gap if the
lane you care about cannot reach it.

**The shape of the gap.** Compare against C: Briev is *ahead* on the OS tier (per-triple
`SysCall#` routing, `VolatileLoad#/Store#`, element-addressed atomics, GPU/SIMT, reactor
clocking) and *behind* on the ALU tier — the ~12 operations that every C compiler exposes
as a builtin and every modern language (Rust, Zig, Go, Swift) exposes at the primitive layer.

---

## 3. The gap matrix

### 3.1 Tier A — missing, irreducible, recommended

Ordered by (irreducibility × evidence of need). Nine of the ten map to one LLVM intrinsic
(codegen = a single instruction, "compiler knowledge" cost = one match arm); the two marked
*no intrinsic* are the rows where the argument is ABI/quality-of-codegen rather than a single
op — they are included because the language cannot reach the fast path otherwise.

| # | Proposed | C anchor | Briev today | Evidence | LLVM |
|---|---|---|---|---|---|
| A1 | `RotateLeft#` / `RotateRight#` | C23 `stdc_rotate_left`/`stdc_rotate_right` (funnel shift, count defined modulo width); Rust `u64::rotate_left`; Zig `@rotl`/`@rotr` | **Three** divergent hand-rolled implementations, one of which is *poison at n=0* (see §4.2) | `lib/std/bits.bv:51,55`; `lib/std/ffi/xxhash.bv:47,168`; `lib/std/net/sha1.bv:42` (the sha1 header at `:14-16` explains why it could not reuse `bits.bv`) | `llvm.fshl` / `llvm.fshr` |
| A2 | `ByteSwap#` | `__builtin_bswap16/32/64`; C23 `__STDC_ENDIAN_*`; Rust `swap_bytes`; Zig `@byteSwap`; Go `bits.ReverseBytes64` | No instruction; every big-endian word is 4–8 shift/mask/OR ops, and the reverse is 4–8 more | `lib/std/net/bytes.bv:69-73,311,343-344`; `lib/std/net/socket.bv:140,535`; `lib/std/net/sha1.bv:173`; `lib/std/net/websocket.bv:303`; `lib/std/ffi/xxhash.bv:56,60` | `llvm.bswap` |
| A3 | `MulHigh#` (and signed `MulHighS#`) | C `__int128` (`((__int128)a * b) >> 64`); `__builtin_mul_overflow_p`; Rust `widening_mul` (returns low+high); Zig `u128` mul; Swift `multipliedFullWidth` | **Inexpressible** — Briev has no i128 and no way to reach the high word of a 64×64 product | hashing quality in `lib/std/collections.bv:202-204` (`(key as Int) % cap` — no multiplicative mixing possible); no bigint/modular-crypto path at all | no single LLVM intrinsic: `mul i128` on zero-extended operands + `lshr 64` + `trunc` (the pattern LLVM selects `umulh`/`mulx`/`vpmuludq` from). This is why it *must* be an intrinsic — the language has no i128 to write the pattern in |
| A4 | `AddOverflow#` / `SubOverflow#` / `MulOverflow#` | C23 `ckd_add/ckd_sub/ckd_mul`; `__builtin_{add,sub,mul}_overflow`; Rust `checked_*`; Zig `@addWithOverflow` | Manual guard arithmetic, written by hand at every site, each one a chance to get the guard itself wrong | `lib/std/os/proc_stat.bv:49` (`value > (I64_MAX - digit) / 10`); `lib/std/os/time.bv:24` (`sec > (I64_MAX - nsec) / NSEC_PER_SEC`) | `llvm.{s,u}{add,sub,mul}.with.overflow` |
| A5 | `ToIntSat#` / `ToUIntSat#` (saturating float→int) | Rust `as` (saturating since 1.45); LLVM `fptosi.sat`; no C equivalent (C is UB) | Plain `fptosi` — **poison** on NaN or out-of-range, exactly the C trap | `src/backend/llvm/emit_expr.rs:8305-8322` (`fptosi` emitted with no range handling); `lib/std/tensor_util.bv:50` relies on `f as Int` being well-defined | `llvm.fptosi.sat` / `llvm.fptoui.sat` |
| A6 | `Copysign#` | `__builtin_copysign`; C99 `copysign`; Rust `f64::copysign` | No. `Fabs#` exists, so the *symmetric* half of sign manipulation has an intrinsic and the other half does not | `lib/std/float_fmt.bv:433-449` re-derives the sign bit by hand from `float_bits` for `-0`/`-inf` formatting | `llvm.copysign` |
| A7 | `RoundEven#` (+ `Trunc#`, `Round#`) | C99 `rint`/`nearbyint` (round-half-even under the default mode), `trunc`, `round`; Rust `round_ties_even`; Zig `@round` | `Ceil#`/`Floor#` only; round-half-even is a 12-line Briev function doing a float→int→modulo dance | `lib/std/tensor_util.bv:45-54` (`round_even`, with the comment explaining why `Floor#(v+0.5)` is wrong) | `llvm.roundeven`, `llvm.trunc`, `llvm.round` |
| A8 | `IsNaN#` / `IsInf#` / `IsFinite#` (or one `FpClass#`) | `__builtin_isnan/isinf/isfinite`; C99 macros; Rust `is_nan/is_infinite/is_finite` | Only by hand: `x != x` for NaN, exponent-field extraction for Inf | `lib/std/float_fmt.bv:441-449` (`when exp8 > 254 { … "inf" … "nan" }` — the bits are decoded by hand) | `llvm.is.fpclass` (one call answers all three) |
| A9 | `MemMove#` | `memmove`; `__builtin_memmove` | `Copy#` is `memcpy` only — overlapping copy is UB, and Briev's slice views (`data[a:b]`) make overlap reachable by design | `src/backend/llvm/intrinsics.rs:1878` (`emit_copy` → `llvm.memcpy`); no `MemMove` arm anywhere | `llvm.memmove` |
| A10 | `MemCmp#` | `memcmp`; `__builtin_memcmp` | No byte-range compare at all; every equality/ordering test is a scalar loop | asymmetry: you can zero memory (`Fill#`) and copy it (`Copy#`) but not compare it; `lib/std/net/*` compares by hand | *no LLVM intrinsic* — a declared libc `memcmp` call (TargetLibraryInfo recognises and expands it) or a vectorized loop. Marked Tier A-: the only row replaceable by a stdlib loop |
| A11 | `Log#` / `Log2#` / `Exp2#` / `Tanh#` / `Atan2#` | C99 `math.h`; Rust `f64::ln/log2/tanh`; GLSL.std.450 `Log/Exp2/Atan2/Tanh` | Absent (the unary lane stops at `Sqrt Sin Cos Exp Fabs Ceil Floor`) | `lib/std/numeric.bv` is the softmax/attention kernel and has **no `log`** anywhere, so cross-entropy cannot be written; `lib/std/tensor_util.bv:63-76` hand-rolls `pow_float` because `Pow#` is broken (A/§4.1) | `llvm.log.*`, `llvm.log2.*`, `llvm.exp2.*`; `tanh`/`atan2` have no LLVM intrinsic → libm symbols (same route `Sin`/`Cos` take when not lowered) — see §3.5 |

**Notes on the two that are borderline (A9/A10).** Both are *writable* in Briev over
`Ptr<Bit<8>>` + `Length#`; the argument for the intrinsic is that the scalar loop is exactly
what libc replaces with SSE/AVX/REP-CMOV, so a stdlib implementation would silently be the
slow path in the very programs (protocol parsers, hash tables, sort) that use it most.
If you want the smallest surface, land `MemMove#` first (correctness: overlap is UB today)
and write `memcmp` in stdlib over it.

**Notes on the float-literal problem (related to A8).** `inf`/NaN are *constructible* today
via the Data lane — `(0x7F800000 as Data) as Float` is a tested reinterpretation
(`tests/daily_use_smoke.rs:197-225`) — but undiscoverable, so eight sites invent a sentinel
instead: `lib/std/numeric.bv:55,79,125` and `examples/gpu/{attention_decode_2pass:25,
attention_decode_flash:28,flash2p_fixture_tmp:25,flash_fixture_tmp:28}.abv` all write
`let m_: Float = -1e30;`. A `-inf` is not a sentinel: if every score is below `-1e30` the
softmax loop starts with the wrong max. **Recommendation: accept `inf`/`nan` as float
literals in the lexer** (a language fix, not an intrinsic), and keep the bit-lane
construction as the escape hatch.

### 3.2 Tier B — missing, but *not* an intrinsic

| Capability | C/C23 anchor | Verdict | Why |
|---|---|---|---|
| `SatAdd#`/`SatSub#` (saturating) | LLVM `sadd.sat`/`uadd.sat`; Rust `saturating_*`; Zig `+|` | **STDLIB** over A4 | `AddOverflow#` + a select is 2 instructions and one source of truth. Revisit only if a DSP/audio benchmark shows the select surviving into the loop |
| `Ffs#`, `Parity#` | `__builtin_ffs`, `__builtin_parity` | **STDLIB** | Already there: `ffs` at `lib/std/bits.bv:40`; parity is `Popcount#(x) & 1` |
| `LeadingOnes#`, `TrailingOnes#`, `FirstLeadingOne#`, `BitWidth`, `BitFloor`, `BitCeil` | C23 `stdc_leading_ones`, `stdc_first_leading_one`, `stdc_bit_width`, `stdc_bit_floor`, `stdc_bit_ceil` | **STDLIB** | All are `ctlz`/`cttz` of `~x` plus arithmetic; `is_power_of_two` already exists at `lib/std/bits.bv:47` |
| `ClMul#` (carry-less multiply) | GCC 15 `__builtin_clmulg`; PCLMUL | **ASM-OP** | Target-specific; `config/asm-lowering.dbvl` + a portable bit-loop fallback in stdlib. `lib/std/checksum.bv` (CRC/IBAN/Luhn) is the consumer |
| `Pdep#`/`Pext#` (bit compress/expand) | GCC 15 `__builtin_bitcompressg`/`__builtin_bitexpandg`; BMI2 | **ASM-OP** | Same table; the portable fallback (binary decision diagram / mask loop) is the interesting part and belongs in stdlib |
| `Crc32#` | GCC CRC builtins (`crc32b`/`crc32h`/…), SSE4.2 `crc32` | **ASM-OP** + stdlib | The generic case is software CRC in `lib/std/checksum.bv`; the instruction is an optimization, not a semantic |
| `Prefetch#`, `Rdtsc#` | `__builtin_prefetch`; `rdtsc` | **Already done** | `config/asm-lowering.dbvl` rows + `lib/std/asm.bv` wrappers; correct precedent for the three rows above |
| `AtomicMin#`/`AtomicMax#`/`AtomicNand#` | C++20 `fetch_max`/`fetch_min`; not C11 | **STDLIB (CAS loop)** | Briev already exceeds C11 here (`*At` element-addressed variants, `LoadN/StoreN`). A CAS loop is the portable definition |
| SIMD `Load#/Store#` (masked), `Gather#`, `Scatter#`, `Select#`, `Splat#`, `Reduce#` | Intel/NEON intrinsics; Rust `core::simd` `masked_load`/`gather_or`/`reduce_sum`; Zig `@splat`/`@reduce`/`@shuffle` | **DEFER (lane)** | Contiguous vector work must be owned by the auto-vectorizer (Rule 2: no keyword/none-intrinsic should be needed to win). The irreducible part is *computed* indices (gather/scatter) and *masked* access at boundaries. See §7 Q4 |

### 3.3 Tier C — deliberately absent (and should stay absent)

| C builtin | Why not in Briev |
|---|---|
| `__builtin_assume`, `__builtin_unreachable` | An *unchecked* fact is the opposite of the language's thesis. The backend already emits `llvm.assume` from *proved* guards (13 `@llvm.assume` call sites under `src/backend/llvm/`, Rule 25). The author-facing equivalent is a contract clause or `axiom defn` (`spec/SPEC.md:2266-2269`) — visible in the verification ledger, not a silent hint |
| `__builtin_expect` / `expect_with_probability` | Branch weights are a cost-model/PGO concern, not semantics; the project already centralises cost decisions in `config/ir-lowering.toml` |
| `__builtin_trap` | `term` + `Error#` (compile-time) + `lib/std/os/debug.bv` (`halt`) cover it; a `Trap#` would be a second, weaker control path |
| `__builtin_alloca` / VLA | Fixed arrays are stack slots; dynamic buffers go through `Malloc#/Alloc#` and `lib/std/memory/arena.bv`; GPU scope members use `shared` |
| `__builtin_offsetof` | Reflection (`x::Bytes`, `x::Size`) + `AddressOf#` |
| `__builtin_constant_p`, `types_compatible_p`, `classify_type`, `object_size` | Metaprogramming/reflection already answers these at the type level (`$defn`, `::`) |
| `setjmp`/`longjmp`, `va_arg` | `Result`/`Option`/`term`/`defer` and the variadic-`frgn` surface |
| `__builtin_bit_cast` | Already present as the Data lane (`(f as Data) as Int`, `(0x… as Data) as Float`) |

### 3.4 Where Briev is already ahead of C

Worth keeping in perspective: the *reason* the C-tier gap is in the ALU is that you spent the
intrinsic budget on the OS/accelerator tier, where C has nothing.

`SysCall#` (per-triple number routing incl. the aarch64/riscv64 asm-generic table),
`VolatileLoad#/Store#` (MMIO as a first-class observable), `Atomic*#` with a trailing ordering
word **plus** element-addressed `AtomicAddAt/CasAt/…` (C11 has neither), GPU SIMT
(`GetGlobalId#`, `SubgroupFAdd#`, `Barrier#`), `ClockMonotonicNs#`, `CallPtr#`,
`CancelRequested#`, capacity intrinsics on the compiler-owned hidden slot,
`AddressOf#` (device from `config/address-map.dbvl`), `Error#` as a compile-time reachability bug.

### 3.5 The `Pow#`/`Log#` family: a structural decision, not a list

The float-unary lane is a single `matches!` list plus one `writeln!`
(`src/backend/llvm/intrinsics.rs:502-524`): `Sqrt Sin Cos Fabs Ceil Floor Exp`. Adding a name
there costs **one word** and gets `llvm.<name>.f32/f64` for free. Two consequences:

1. Completing the *common* libm set is nearly free — `Log`, `Log2`, `Exp2`, `Tanh`, `Atan2`.
   Recommended, because the SPIR-V lane wants exactly the same set (GLSL.std.450 has
   `Log`/`Exp2`/`Atan2`/`Tanh`), so one frontend decision serves both lanes.
2. **`Pow#` is in the gate but not in the lane.** `Pow` is admitted by
   `STANDARD_OPS` (`src/backend/llvm/normalizer.rs:272-276`) and is *not* in the unary list,
   so it falls through to `emit_external_call` (`src/backend/llvm/intrinsics.rs:4257`), which
   emits `call i64 @Pow(i64 …)`: an undefined symbol **and** an integer ABI for a float
   operation. See §4.1 — this is the one live defect found.

---

## 4. Defects found while auditing

### 4.1 `Pow#` is gate-admitted but has no lowering arm (live)

- `Pow` is in `STANDARD_OPS` (`src/backend/llvm/normalizer.rs:275`).
- There is no `"Pow"` arm in `src/backend/llvm/intrinsics.rs` (the unary list at `:502`
  omits it; the binary list at `:528` is `Max|Min` only).
- Fallthrough is `emit_external_call` (`:4257`), which emits `call i64 @Pow(i64, i64)` —
  an undefined symbol, with every argument formatted as `i64` and the result registered as
  `Type::int()`, while the registry declares `return_kind: ReturnKind::Inferred` (so a
  `Float` argument infers a `Float` result). Three independent mismatches
  (symbol, ABI, type) hiding behind one gate-membership check.
- The 2026-10-05 audit closed exactly this class (`Concat#`, `Backtrace#`, `GetGlobalSize#`)
  by *de-listing*; `Pow#` survived because membership in `STANDARD_OPS` was taken as proof of
  a lowering arm. The audit's own rule — **"gate membership ⇔ lowering arm + fixture"**
  (`docs/plans/2026-10-05-intrinsic-coverage-audit.md`, §3) — was not mechanically enforced
  for this name. Fix: add the arm (`llvm.pow.f32/f64`, i.e. move it into the binary-float
  lane) **and** add a regression test that walks the registry ∩ gate and asserts every name
  resolves to an arm (the probe script can already detect it: `scripts/intrinsic_probe.py`).

### 4.2 `rotate_left(x, 0)` is poison, and the stdlib rotate is undefined at the edge

`lib/std/bits.bv:51-57`:

```briev
defn rotate_left(x: Int, n: Int) -> Int {
    term (x << n) | (x >> (64 - n));
};
```

The backend lowers `Shr` to a raw `ashr` (`src/backend/llvm/intrinsics.rs:830`) with **no
count masking**, and LLVM defines a shift by ≥ bit-width as **poison**. So `n == 0` shifts by
64 and the result is undefined — the one edge case a rotate is *for*. (`xxhash` and `sha1`
avoid it by hand with preconditions `r > 0` / `n >= 0 && n < 32` — but `sha1` then still
rotates by 32 in a 64-bit word, which is why it carries its own 32-bit variant.)

Two separate fixes, both correct on their own:
1. `RotateLeft#`/`RotateRight#` → `llvm.fshl/fshr`, whose shift count is defined modulo the
   width — the edge case disappears by construction.
2. Decide and document shift-count semantics for `<<`/`>>` (mask to `bits-1`, or a contract
   obligation `0 <= n < bits`). Right now it is inherited LLVM poison, which is a C-style
   UB leak in a language whose contract is "no undefined behavior".

### 4.3 `fptosi` has no defined out-of-range behaviour

`src/backend/llvm/emit_expr.rs:8305-8322` emits `fptosi` for every float→`Int` conversion.
`fptosi` is poison for NaN and for values outside the integer range; `lib/std/tensor_util.bv:50`
(`let i: Int = f as Int;`) and the ONNX quantize path depend on it being total. `A5`
(`llvm.fptosi.sat`) is the one-instruction fix, with the truncating semantics preserved by
`llvm.fptosi.sat` minus the saturation (`llvm.trunc` on the float, or a range guard).

### 4.4 `-1e30` as negative infinity (8 sites)

`lib/std/numeric.bv:55,79,125` and four GPU kernels. Not a compiler bug — `(0x7F800000 as Data) as Float`
works — but proof that the sentinel is what an author reaches for when `-inf` is not spellable.
The softmax is wrong whenever every score is below `-1e30` (it silently uses `-1e30` as the
max, so `exp(0)` for a value that is not the true max).

---

## 5. Semantics that must be decided before writing the arms

These are the traps; each one is a one-line decision that is expensive to change later.

| Decision | The trap | Recommendation |
|---|---|---|
| `Max#`/`Min#` NaN rule | `llvm.maxnum` (returns the non-NaN operand) ≠ `llvm.minimum` (propagates NaN). The lane uses `maxnum` (`src/backend/llvm/intrinsics.rs:528-570`), which matches C `fmax` | Keep `maxnum` as `Max#`; if NaN-propagation is ever wanted it is a *new* name, not a flag — a flag would be a hidden mode |
| `ctlz`/`cttz` on zero | `llvm.ctlz(x, i1 is_zero_poison)`; `i1 false` returns the bit width (matches `stdc_leading_zeros(0) == width`, and C's *defined* choice, not `__builtin_clz(0)`'s UB) | Already correct (`:817-824`); record it in the reference table so nobody "optimises" the flag |
| `Abs#` on `INT_MIN` | `llvm.abs(x, i1 is_int_min_poison)`; the lane passes `false`, so `Abs#(INT_MIN) == INT_MIN`. C's `abs` is UB here | Keep `false` (total function) and document the wrap |
| Overflow arithmetic result | `llvm.*.with.overflow` returns `{iN, i1}` — a **tuple**, and Briev has no i1. Wrapping the pair into `Result`/`Option` costs an allocation; an out-parameter costs a stack slot and the by-value style | Prefer the value pair: `let (r, ovf): (Int, Bool) = AddOverflow#(a, b);` — `i1` widens to the `Bool` slot the language already boxes, and the fast path stays allocation-free. If tuple-shaped intrinsic returns are too invasive, the fallback is two intrinsics (`AddOverflow#` → `Int`, `AddWouldOverflow#` → `Bool`, the `_p` form GCC also ships) |
| Byte order vocabulary | `ByteSwap#` must be width-typed, not endian-typed: `ByteSwap#` swaps the value's own width (16/32/64 per the operand type), like `__builtin_bswap`. Do **not** invent `ToBigEndian#` — that is a policy name and it would need a target fact | `ByteSwap#` = `llvm.bswap` at operand width |
| `MemCmp#` return | C returns `<0/0/>0` by unsigned byte comparison; a Briev `Int` ordering is the same value | Return `Int` (C tri-state), **not** `Bool` — the `-1/0/1` is what makes it sortable/composable |
| Shift-count semantics | See §4.2 | Mask to `bits-1` at codegen **or** make it a precondition; do not leave poison |

---

## 6. What adding one intrinsic actually costs (the checklist)

From the 2026-10-05 audit (which found the arity-panic and undefined-symbol classes), adding
one name is **not one match arm**. The full surface:

1. `src/intrinsic_signatures.rs` — `Signature` arm (+ `declared_min_arity` entry; without it
   the typechecker performs no arity check and the emitter indexes `args[i]` blindly —
   the "34-name panic class" of 2026-10-05).
2. `src/backend/llvm/intrinsics.rs` — lowering arm **and** the intrinsic declaration in
   `src/backend/llvm/emit_toplevel.rs` (e.g. `declare i64 @llvm.abs.i64(i64, i1) #1`).
3. `src/backend/llvm/normalizer.rs` — `STANDARD_OPS` membership (gate ⇔ arm).
4. `src/interpreter/intrinsics.rs` — reference implementation (the interpreter *is* the
   reference, Rule 5). Its default is `RuntimeError::UnsupportedIntrinsic` (`:518`), which is
   a diagnostic, not a pass.
5. Per-lane decision: `src/backend/spirv/normalizer.rs:76` (implement, or reject with a
   capability message), `src/backend/webstack/normalizer.rs:98`, PTX (shares the `.abv` gate;
   it has no independent gate — known asymmetry).
6. `src/backend/capabilities.rs` — declare the operation *before* emitting, so an
   out-of-surface program is rejected with what/why/fix rather than an undefined symbol.
7. Tests: a lowering test, a behavioural test through the interpreter **and** the LLVM lane,
   and the matrix probe `python3 scripts/intrinsic_probe.py` (one probe per registry name ×
   `.bv`/`.abv`) — the only mechanical check that the whole chain accepted the shape.
8. Docs in the same commit: `docs/reference/MASTER-SYNTAX-REFERENCE.md` §3 (the live
   inventory — `docs/architecture/intrinsics.md` is explicitly superseded and stale),
   `spec/SPEC.md` if semantics are defined, and the C-surface note if it changes the
   freestanding story.

That cost model is the argument for **eleven** additions and not forty: each one is a permanent
piece of compiler knowledge (Rule 2/15/23), so the bar is "one hardware instruction, no
type-specific reasoning, needed with zero stdlib".

---

## 7. Open questions for the owner

1. **`RotateLeft#` vs shift masking.** Do you want the intrinsic *and* a defined
   shift-count rule (§4.2), or only the intrinsic (leaving `n=0` to the rotate's modulo
   semantics and `<<`/`>>` as poison)? The second is defensible only if shift counts become
   contract obligations.
2. **Overflow arity.** `AddOverflow#` returning a tuple `(Int, Bool)` is allocation-free but
   adds a tuple-shaped intrinsic (the audit already found tuple/`let` shape gaps). Is a
   packed `(Int, Bool)` acceptable, or should the flag ride a mutable out-parameter?
3. **`MemCmp#` in the compiler or libc?** It is the one Tier-A row that is genuinely
   replaceable; if you prefer the smaller surface, stdlib over `Ptr<Bit<8>>` is fine and I
   will write it there.
4. **SIMD lane.** Do masked load / gather / splat belong in this pass, or is that the
   `docs/plans/2026-09-20-gpu-dialect-beyond-cuda.md` lane's decision? My read: contiguous
   vector work is the auto-vectorizer's job (Rule 2) — only *computed-index* access is
   irreducible, and that is a frontend decision (index analysis), not an intrinsic list.
5. **`Log#`/`Tanh#`**: land them in the float-unary lane (one word each, shared with SPIR-V),
   or keep them in `lib/std/math.bv` as `frgn` to libm? The unary lane already exists, so
   consistency argues for the lane; the `--no-stdlib` razor argues neither is required.
6. **Where does `ByteSwap#` live for `String`/`Blob`?** Value-level swap only (recommended),
   or also an in-place buffer swap? The latter is a collection op, not an ALU op.

---

## 8. Sources

**Repo (evidence cited inline above).**

- `src/intrinsic_signatures.rs:45,1319` — registry + minimum arity.
- `src/backend/llvm/intrinsics.rs:25,502,528,817-830,1878,4257` — dispatch, float lanes,
  ctlz/cttz poison flags, shift emission, `memcpy`, external-call fallthrough.
- `src/backend/llvm/normalizer.rs:272` — `STANDARD_OPS`.
- `src/backend/llvm/emit_expr.rs:8305-8322` — `fptosi`.
- `lib/std/bits.bv:40,45,51-57`; `lib/std/ffi/xxhash.bv:47,56,60,168`;
  `lib/std/net/sha1.bv:14-16,42`; `lib/std/net/bytes.bv:69-73,311,343-344`;
  `lib/std/net/socket.bv:140,535`; `lib/std/tensor_util.bv:45-54`;
  `lib/std/float_fmt.bv:25-28,441-449`; `lib/std/numeric.bv:55,79,125`;
  `lib/std/os/proc_stat.bv:49`; `lib/std/os/time.bv:24`; `lib/std/os/rand.bv:28-36`;
  `lib/std/cast_lanes.bv:283`; `lib/std/collections.bv:202-204`.
- `tests/daily_use_smoke.rs:197-225` — Data↔Float reinterpretation gate.
- `docs/plans/2026-10-05-intrinsic-coverage-audit.md` — the audit that established the
  gate⇔arm rule, the arity-panic class, and `scripts/intrinsic_probe.py`.
- `docs/architecture/c-surface-inventory.md` — the freestanding/`--no-stdlib` split that makes
  "intrinsic vs stdlib" a decidable question.

**Web (authoritative).**

- C23 `<stdbit.h>` (14 functions incl. `stdc_rotate_left`/`stdc_rotate_right`, `__STDC_ENDIAN_*`):
  https://en.cppreference.com/w/c/header/stdbit.html
- C23 `<stdckdint.h>` (`ckd_add`/`ckd_sub`/`ckd_mul`, bool-returning, infinite-precision
  semantics then range check): https://en.cppreference.com/w/c/header/stdckdint.html
- GCC integer-overflow builtins (`__builtin_{add,sub,mul}_overflow`, `_p` variants,
  `__builtin_addc`/`subc` carry chains for multi-precision):
  https://gcc.gnu.org/onlinedocs/gcc/Integer-Overflow-Builtins.html
- GCC "Other Builtins" (`__builtin_clmulg`, `__builtin_bitcompressg`/`bitexpandg`,
  `speculation_safe_value`, `expect`/`expect_with_probability`, `trap`, `unreachable`,
  `assoc_barrier`, `assume_aligned`, `LINE`/`FILE`/`FUNCTION`, `prefetch`, `classify_type`):
  https://gcc.gnu.org/onlinedocs/gcc/Other-Builtins.html
- LLVM Language Reference (intrinsics cited by name): `llvm.fshl`/`fshr`, `llvm.bswap`,
  `llvm.{s,u}{add,sub,mul}.with.overflow`, `llvm.{s,u}{add,sub}.sat`, `llvm.fptosi.sat`/
  `fptoui.sat`, `llvm.copysign`, `llvm.minnum` vs `llvm.minimum` vs `llvm.maximum`,
  `llvm.is.fpclass`, `llvm.ctlz`/`cttz` poison flag, `llvm.memmove`, `llvm.assume`.
  Note for the implementer: there is **no** `llvm.umulh`/`smulh` and **no** `llvm.memcmp`
  intrinsic — the widening multiply is `mul i128` + shift, and `memcmp` is a libc call that
  TargetLibraryInfo expands:
  https://llvm.org/docs/LangRef.html
- Rust primitive integer/float API (`rotate_left`, `swap_bytes`, `checked_*`, `saturating_*`,
  `carrying_add`, `widening_mul`, `copysign`, `round_ties_even`) — the reference for
  "intrinsic-backed but named at the primitive layer":
  https://doc.rust-lang.org/std/primitive.u64.html
- Zig builtin functions (`@rotl`, `@byteSwap`, `@mulWithOverflow`, `@addWithOverflow`,
  `@clz`/`@ctz`/`@popCount`, `@splat`, `@select`, `@reduce`, `@bitCast`, `@bitSizeOf`):
  https://ziglang.org/documentation/master/#Builtin-Functions
- Go `math/bits` (`Add64`/`Sub64`/`Mul64`/`Div64`/`Rem64`, `RotateLeft`, `Reverse`,
  `LeadingZeros`, `OnesCount`, `Len`) — the "stdlib exposes it, compiler keeps it cheap" model:
  https://pkg.go.dev/math/bits
- Swift `FixedWidthInteger` (`multipliedFullWidth`, `dividingFullWidth`,
  `addingReportingOverflow`, `byteSwapped`, `nonzeroBitCount`, `leadingZeroBitCount`) and
  `FloatingPoint` (`sign`, `nextUp`, `ulp`): https://developer.apple.com/documentation/swift/fixedwidthinteger
