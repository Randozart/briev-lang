# Briev — Master Syntax Reference

**Date:** 2026-09-08
**Authoritative sources:** `src/lexer.rs` (Token enum), `src/vocab.rs`
(`LanguageVocab::canonical()`), `src/intrinsic_signatures.rs`
(`get_intrinsic_signature`), `docs/architecture/hash-words.md`.
**This document is generated FROM CODE, not from the stale reference docs.**
If a feature is missing here but present in code, it is a bug in this document
(the `code → doc` completeness test in `src/vocab.rs` catches it).

**Companion indexes:** [BACKEND-SUPPORT-MATRIX.md](BACKEND-SUPPORT-MATRIX.md)
(which backend implements what) · [LEGACY-SURFACE-INDEX.md](LEGACY-SURFACE-INDEX.md)
(removed syntax still in the codebase).

---

## 1. Reserved keywords

Lexed as dedicated tokens (`src/lexer.rs:44-311`). Cannot be user identifiers.

### Declarations & type system

| Keyword | Meaning |
|---|---|
| `spec` | Physical-layout metadata (`spec Bits: 64;`) |
| `attr` | Non-physical consumer metadata (`attr key: value;`, `attr<owner> { … }`) |
| `export` | Visibility / re-export |
| `defn` | Function definition |
| `let` | Local variable / state field binding |
| `const` | Compile-time constant |
| `txn` | Transaction (reactive state mutation) |
| `node` | Reactive node |
| `op` | Operation declaration |
| `type` | Type alias / fundamental extension |
| `trait` | Protocol trait |
| `impl` | Implementation block |
| `cell` | Cell declaration |
| `obj` | Object (collection/instance) declaration |
| `struct` | Struct declaration |
| `enum` | Enum declaration |
| `render` | Rendered Briev declaration |
| `union` | Untagged overlay (fields share storage at offset 0) |
| `coll` | Collection strategy keyword (compiler-owned Length semantics) |
| `meld` | Staged/removed structural-equivalence declaration (lexed, parser rejects) |
| `reg` | Register-file array-lowering pin |
| `extern` | Foreign HDL module import |

### Reactive / program structure

| Keyword | Meaning |
|---|---|
| `async` | Explicit simultaneous-firing acknowledgement |
| `await` | Await a spawned task |
| `spawn` | Spawn a task |
| `trg` | Trigger declaration |
| `within` | Watchdog deadline prefix |
| `term` | Transaction/node termination (result) |
| `endprogram` | Program completion |
| `beginprogram` | Program entry |
| `rollback` | Abort transaction |
| `defer` | Cleanup block (runs on term/rollback/endprogram) |
| `mutex` | Serial section |
| `barrier` | Group barrier block |
| `sync` | Group synchronization modifier (`sync<group>`) — bare `sync { }` block deprecated (§13, use `mutex { }`) |
| `bootstrap` | Authored program machine entry: `bootstrap node name [<handoff-post>] { … }` — pre-reactor; compiler owns the sp/.bss scaffold (§13.2) |

#### `endprogram` and the process exit status

`endprogram <expr>;` lowers to `exit_prog(<expr>)`: **the operand IS the exit
status**, truncated to 8 bits by the OS exactly as `exit(3)` is.
Measured on the current backend (2026-11-21):

| Source | Printed | Exit status |
|---|---|---|
| `endprogram 7;` | — | 7 |
| `endprogram 301;` | — | 45 (301 & 0xFF) |
| `endprogram 0 - 3;` | — | 253 (255 − 2) |
| `endprogram;` | — | 0 |
| `endprogram Print#(9);` | `9` | **0** |
| `endprogram Print#(123456);` | `123456` | **0** |

**The trap.** `endprogram Print#(x);` is not "print x and exit with x".
`Print#` is a void-returning output intrinsic, so the operand carries no
status and the process exits **0** — the printing works, the failure signal
does not. A service that reports a failed startup this way tells its
supervisor it succeeded. Printing and setting a status are two different
statements:

```briev
when listener.fd < 0 {
    endprogram 1;      // non-zero: the supervisor sees a failed start
};
```

Pinned by `tests/endprogram_status.rs`, which asserts both halves — a
regression that made the `Print#` form inherit a non-zero status would break
callers that exit after printing, and one that made an operand non-fatal
would break every supervisor.

### Storage / layout / concurrency qualifiers

| Keyword | Meaning |
|---|---|
| `seq` | Ordering/sequential modifier; sequential-consistency atomic default; `seq let` pins array layout; `seq foreach` pins iteration order |
| `approx` | Numeric ambiguity modifier (node/txn, or `approx foreach` per fold): result may differ within FP rounding; licenses float fold reassociation |
| `exact` | Numeric ambiguity modifier (node/txn, or `exact foreach` per fold): asserts precise sequential evaluation; suppresses float fold reassociation; contradicts `approx` at the same level |
| `pack` | Bit-contiguous zero-padding struct modifier |
| `trap` | Hardware abort (never-type) |
| `halt` | Bare-metal stop (never-type) |
| `atomic` | Per-field atomicity modifier |
| `relaxed` | Atomic ordering: relaxed |
| `acquire` | Atomic ordering: acquire |
| `release` | Atomic ordering: release |
| `bartered` | Atomic ordering: acq_rel |
| `vol` | Volatile memory modifier |
| `mem` | Memory-macro array-lowering pin |
| `out` | Observability / liveness-root modifier |
| `accel` | GPU-deferral modifier |
| `checkfree` | Defn-only proof obligation: every subscript in the body must be statically in-bounds, proven from dominating guards (§15.4b) |

### Import / FFI

| Keyword | Meaning |
|---|---|
| `import` | Module import |
| `from` | Import / FFI source provenance |
| `as` | Rename / cast keyword |
| `frgn` | Foreign function binding |

### Control flow

| Keyword | Meaning |
|---|---|
| `match` | Pattern match |
| `foreach` | Iteration — paren form `foreach (x in list)` deprecated (§13); integer-bound shorthand `foreach i in n` desugars to `0..n` at elaboration (SPEC §11.4) |
| `parallel` | Standalone iteration licence (`parallel item in list { ... }`): proven independent maps get LLVM loop/access-group metadata; float folds get reassociation |
| `break` | Exit nearest foreach |
| `hold` | Static obligation law (`hold G { facts }`); `obj`/`type` bodies and top level; `hold G { … } through Type;` for a conditional mechanism |
| `test` | Top-level test block: `test domain { … };` (typecheck-only; reference interpreter runs it) |
| `expect` | Test assertion inside a test block: `expect <bool>;` |
| `when` | Runtime guarded block |
| `defer` | Cleanup registered for the enclosing transaction/process scope: block form `defer { … };`, runs LIFO on `term`, `rollback`, fallthrough and the `endprogram` boundary |

### Index types (Goose-borrowed, no new keyword)

`u32 in xs` (also spelled `UInt in xs`) types an index VALUE bound to the
collection `xs`: construction only from `xs.Count#()` or a same-typed
value; a subscript through it is statically in-bounds (§15.4a). `in` is
the existing `foreach` binding word, reused in type position — no new
lexical token.

### Literals & units

| Keyword | Meaning |
|---|---|
| `true` / `false` | Boolean literals |
| `cyc` | Cycle duration unit |
| `ms` | Millisecond duration unit |

### Cell-file keywords

| Keyword | Meaning |
|---|---|
| `input` | Cell parameter port (`.sbv`) |
| `output` | Cell output port (`.sbv`) |

### Compile-time metaprogramming

| Keyword | Meaning |
|---|---|
| `quote` | Quote block |
| `$` | Compile-time stage prefix |
| `$!` | Compile-time forced stage prefix |

### Reserved

| Keyword | Meaning |
|---|---|
| `pvt` | Reserved (unavailable to user identifiers) |
| `sed` | Reserved (unavailable to user identifiers) |

### Internal hash tokens (lexed, not user keywords)

`#Lh` (left operand of `<-`), `#Rh` (right operand of `<-`), `#T`
(generic collection type param), `#Self` (reserved self-reference).

---

## 2. Soft / contextual keywords

Lexed as ordinary identifiers; given meaning in specific parse positions
(`src/parser/`). Legal user identifiers elsewhere.

| Keyword | Recognized in |
|---|---|
| `section` | Placement prefix (`section(".name")`) |
| `optional` | Before `frgn` (`optional frgn`) |
| `proto` | Protocol declaration |
| `asm` | Assembly declaration (`asm<target>`) |
| `isr` | ISR handler declaration |
| `init` | Runtime-seeded invariant / init declaration |
| `state` | Storage assertion — `state let x` proves x belongs to proof-surface state (2026-10-17 storage-class plan) |
| `plain` | Storage assertion — `plain let x` proves x lowers to non-state storage (2026-10-17 storage-class plan) |
| `$defn` | Compile-time definition |
| `$txn` | Compile-time transaction |
| `$let` | Compile-time variable |
| `$const` | Compile-time constant |
| `free` | Lifetime hint (destroy) |
| `keep` | Lifetime hint (preserve) |
| `variadic` | FFI variadic parameter marker |
| `target` | FFI target clause (`target "c"`) |
| `yield` | Cooperative cancellation |
| `check` | Liveness check |
| `in` | `foreach x in list` binding |
| `dyn` | Trait-object type prefix |
| `box` | Spawn storage class (per-instance heap) |
| `spill` | Spawn storage class (growable buffer) |
| `ns` / `s` / `min` | Duration units after a numeric bound |

### Recognized then rejected (clear error, use modern form)

`fallback` (removed FFI clause), `return` (Briev has no return — use `term`),
`if` / `else` (use `match` / `when`).

### Vocab-only classifications (not parsed)

`program`, `borrow`, `consume`, `owned`, `shared`, `borrowed` — declared in
`vocab.rs` for highlighting/manifest only; no parser recognition.

---

## 3. Intrinsics

Registry: `src/intrinsic_signatures.rs` (115 arms). Call form: `Name#(...)`.
Tagged `[legacy]` = registered/unreachable or emitter-only; see notes.

### Compile-time control

| Intrinsic | Meaning |
|---|---|
| `Error#` | Compile-time failure; message is the diagnostic |

### Arithmetic (shape-inferred, one per operator)

`Add#` `Sub#` `Mul#` `Div#` `Rem#` `Neg#` `Abs#`

### Checked arithmetic, widening multiply, saturating conversion

`MulHigh#` `UMulHigh#` `AddOverflow#` `SubOverflow#` `MulOverflow#`
`AddWouldOverflow#` `SubWouldOverflow#` `MulWouldOverflow#`
`ToIntSat#` `ToUIntSat#`

`MulHigh#(a, b)` / `UMulHigh#(a, b)` return the **high half** of the full-width
product (signed / unsigned interpretation of the same bits). Briev has no
`i128`, so without this the high half is unreachable — not merely slow.

Overflow is two names per operation, because `Int` arithmetic **wraps** (it is
not undefined behaviour, so nothing traps) and a tuple return would allocate:
`AddOverflow#(a, b)` is the wrapped result; `AddWouldOverflow#(a, b)` is the
flag. Both lower from the same `llvm.s*.with.overflow` call, so a paired use
costs one add and one flag.

`ToIntSat#(f)` / `ToUIntSat#(f)` are the **total** float→int conversions
(`llvm.fptosi.sat` / `llvm.fptoui.sat`): truncate toward zero in range, clamp at
the bounds, and NaN → 0. Plain `fptosi` is poison for NaN and for out-of-range
values, so this is the conversion to reach for when the value is not already
proven in range.

### Comparison (→ Bool)

`Eq#` `Neq#` `Lt#` `Gt#` `Le#` `Ge#`

### Bitwise

`BitAnd#` `BitOr#` `BitXor#` `Shl#` `Shr#` (arithmetic) `BitNot#`

### Bit manipulation

`BitReverse#` `Popcount#` `LeadingZeros#` `TrailingZeros#` `RotateLeft#` `RotateRight#`
`ByteSwap#`

`RotateLeft#(x, n)` / `RotateRight#(x, n)` lower to `llvm.fshl`/`llvm.fshr`: the
count is defined **modulo the operand's width**, so `n == 0`, `n == width`, and a
negative `n` are all total (the `(x << n) | (x >> (W - n))` idiom is poison at
`n == 0` and wrong for negative `x`, because `>>` is arithmetic).

`ByteSwap#(x)` reverses the operand's own byte order at its own width (16/32/64)
— `llvm.bswap`. There is deliberately no `ToBigEndian#`: endianness is a target
fact, not an operation, and naming it would smuggle a policy into a value.

### Logical

`Not#` (unary, no short-circuit)

### Pointer

`Deref#` `Index#` `Ptr#` (int→ptr) `PtrAdd#` `PtrSub#` `PtrDiff#` `PtrEq#`
`PtrLt#`

### Collection capacity (compiler-owned hidden `cap` slot)

`Capacity#` `Resize#` `EnsureCap#` `TrimCap#`

### Float math (→ native Float)

`Sqrt#` `Sin#` `Cos#` `Fabs#` `Ceil#` `Floor#` `Exp#`
`Pow#` `Fma#` `Max#` `Min#`

`Pow#` lowers to `llvm.pow` (it used to reach the external-call fallthrough and
emit `@Pow` with an integer ABI — see BUGS.md 2026-12-05).

### Float semantics: rounding, classification, sign

`RoundEven#` `Round#` `Trunc#` `Copysign#` `IsNaN#` `IsInf#` `IsFinite#`

`RoundEven#` is half-to-EVEN (`llvm.roundeven`, the IEEE default, C
`rint`/`nearbyint`); `Round#` is half-AWAY-FROM-ZERO (`llvm.round`, C `round`);
`Trunc#` is toward zero and does **not** convert to `Int`. `Copysign#(mag, sign)`
lowers to `llvm.copysign`. The three predicates are one `llvm.is.fpclass` each
(`0x003` any NaN, `0x204` ±inf, `0x1F8` finite — the mask is a bit per IEEE
class, bit *i* = `1 << i`).

### Logarithms and hyperbolics

`Ln#` `Log2#` `Exp2#` `Tanh#` `Atan2#`

`Ln#` (natural log, `llvm.log`) / `Log2#` / `Exp2#` lower to their LLVM
intrinsics; `Ln#` is spelled `Ln` because `Log#` is the tamer VM host-service
id and one name must not mean two things across lanes. `Tanh#`/`Atan2#` have no
LLVM intrinsic: they are float-ABI libm calls (`@tanhf`/`@atan2f` for `Float`),
so a program using them links libm — which `brievc build` does, and the tier1
harness now matches.

### Printing / IO

`Print#` — dispatch by argument category (`#String`/`#Char`/`#Bool`/`#Float`/else int)

### Memory

`Malloc#` `Alloc#` `Free#` `Load#` `Store#` `VolatileLoad#` `VolatileStore#`
`Copy#` (memcpy) `Fill#` (memset) `MemMove#` (memmove) `MemCmp#` (memcmp)

`Copy#` is `llvm.memcpy` — copying **overlapping** ranges through it is
undefined. `MemMove#(dst, src, len)` is the defined operation for shifting
inside one buffer (`llvm.memmove`), which zero-copy slices make a normal shape,
not an edge case. `MemCmp#(a, b, len)` is C's tri-state (`<0` / `0` / `>0`) by
**unsigned** byte comparison; it is a declared libc `memcmp` (there is no
`llvm.memcmp`) and its result is sign-extended.

Address operands of the raw memory tier (`Load#`, `Store#`, `Copy#`, `Fill#`,
`MemMove#`, `MemCmp#`) must be integer addresses or typed pointers. Arrays and
`Slice<T>` values are not implicit addresses: use `&arr[0]` for `Ptr<T>` or
`(&arr).data` for the slice base pointer. For example, write
`Copy#(&aw[0], 0, 1024)`, not `Copy#(aw, 0, 1024)`.

### String & conversion

`Concat#` `[fall-to-external]` `CharCount#` `StringData#` `Length#`
`ToInt#` `[legacy: fall-to-external]` `ToFloat#` `[legacy: fall-to-external]`
`ToString#` `[legacy: fall-to-external]`

### Collections

Legacy: `Get#` `[legacy]` `Insert#` `[legacy]` — use `At#` / `InsertAt#` instead
Generative op-member forms (dispatch to declared `op` members):
`Count#` `At#` `Slice#` `InsertAt#` `ExtractFrom#` `CopyFrom#`

### Generative op identities (callable as `X#`, no registry signature)

`Iter#` `Step#` `IsEnd#` `Current#` `Append#` `Prepend#` `And#` `Or#`

### GPU / SIMT (SPIR-V target; fall to external call on LLVM)

`GetGlobalId#` `GetGlobalSize#` `GetLocalId#` `WorkgroupSize#` `GetGroupId#`
`GetNumGroups#` `Dims#` `SubgroupFAdd#` `SubgroupFMax#` `SubgroupFMin#` `ShuffleDown#` `ShuffleXor#` `SubgroupBallot#` `SubgroupBroadcast#` `Barrier#`

### Process & environment

`Spawn#` `SpawnWithOutput#` `SetEnv#` `GetCwd#` `ChDir#` — `Environ#`
(the C `environ` base pointer, an `Int`), `Argc#` (process argv count, an
`Int`), `Args#` (the C `argv` base pointer, an `Int` — walkers in
`std/cli.bv`)

### Compile-time address

`AddressOf#` — resolve named device via `config/address-map.dbvl`

### Callbacks

`CallPtr#` — variadic host function-pointer call

### Host cancellation

`CancelRequested#` `ClearCancel#`

### Raw OS

`SysCall#` (variadic, inline syscall asm or `@briev_syscall`)
`SysConf#` (POSIX sysconf)

### Atomics (trailing order word: `relaxed`/`acquire`/`release`/`bartered`/`seq`)

`AtomicLoad#` `AtomicStore#` `AtomicCas#` `AtomicXchg#` `AtomicAdd#`
`AtomicSub#` `AtomicOr#` `AtomicAnd#` `AtomicXor#` `AtomicLoadN#`
`AtomicStoreN#`

Element-addressed (the kernel family — target is an Int array
variable; v1 Int-only, plan `2026-10-01-atomic-element-rmw.md`):
`AtomicAddAt#` `AtomicSubAt#` `AtomicXchgAt#` — `(buf, i, v)`, return the old value
`AtomicCasAt#` — `(buf, i, cmp, v)`, swap iff equal, always returns the old value

### Portable SIMD (memory-to-memory element-wise)

`SimdAdd#` `SimdSub#` `SimdMul#` `SimdFma#`

### Fence

`Fence#`

### Dynamic linker

`DlOpen#` `DlSym#` `DlClose#`

### String / env / sys query

`StrSplit#` `EnvGet#` `SysQuery#` `TimeNow#`

### External I/O

`HttpFetch#` `ShellCmd#`

### Debugging

`Backtrace#`

### Seeded test tape (§8.11, 2026-12-26)

`Pick#` `Span#` — test-block-only draws from `tape`: `tape.Pick#(n)` in
`0..n`, `tape.Span#(lo, hi)` in `lo..=hi`; reference interpreter only.

### Emitter-only / internal (not in the user-callable registry)

| Intrinsic | Status |
|---|---|
| `Cast#` | `[legacy]` compiler-internal cast pipeline; `(Type)expr` lowers to `Expr::Cast`, not a call |
| `GetEnv#` | `[legacy]` removed; use `get_env!` |
| `GetEnvInt#` | `[legacy]` removed; use `get_env_int!` |
| `ClockMonotonicNs#` | `CLOCK_MONOTONIC` nanoseconds as one `Int` (`sec*1e9+nsec`, domain `[0, i64::MAX]`); syscall number routed per triple via the compiler's table (x86_64 228, asm-generic/aarch64 113) |
| `TaskCall#` | async segment dispatch: threads the machine's state into a segment fn (Family H machine) |
| `Asm#` | two-mode asm: abstract ops lowered per target via config/asm-lowering.dbvl, or raw templates (Family F; raw forbidden in strict profiles) |
| `ReadPhysReg#` | read a named physical register (`ReadPhysReg#("rax")`) — resolved through the `.bad` register table; reads are always legal |
| `WritePhysReg#` | write a named physical register (`WritePhysReg#("rbx", v)`) — read-only registers and `sp` are rejected |
| `Len#` | `[legacy]` alias; use `Length#` |
| `Now#` | `[internal]` monotonic clock, emitted by watchdog machinery; use `TimeNow#` |

---

## 4. Operators

### Arithmetic

`+` `-` `*` `/` `%`

### Comparison

`==` `!=` `<` `>` `<=` `>=`

### Logical

`||` `&&` `!` (prefix)

### Bitwise

`|` `^` `&` `<<` `>>` `~` (prefix bit-not)

### Assignment & compound

`=` `+=` `-=` `*=` `/=`

### Consumptive (destroy RHS)

`~=` `~+` `~-` `~*` `~/`

### Arrows

| Symbol | Meaning |
|---|---|
| `<-` | Insert/extract dispatch (by op binding on each side) |
| `~<-` | Destructive arrow (consume) |
| `->` | Lambda / result flow |
| `=>` | Match arm / named-slice / associative literal |

### Unary

`&` (address-of) `*` (deref) `!` (not) `~` (bit-not)

### Cast

`as` — `expr as Type`; `(Type)expr` — C-style cast (→ `Expr::Cast`)

### Ranges & bounds

`..` `..=` `[a:b:c]` slicing `[i]` indexing `Int[8]` containment

### Other

`?` — existence check after identifier

---

## 5. Delimiters

| Delimiter | Load |
|---|---|
| `<>` | Compile-time type-level specialization (generics `Stack<T>`, variants `#String<UTF8>`, targets `asm<chip>`, groups `sync<group>`) |
| `()` | Application & binding (calls `f(a)`, params `defn f(x)`, construction `Person(...)`, op bindings `op Add: func(#Lh,#Rh)`) |
| `[]` | Containment/bound (`Int[8]`, contracts `[pre]`) |
| `{}` | Grouping/definition |

---

## 6. Directives / storage keywords

All ordinary lowercase keywords (no `#`), prefix-position, intent-bearing.

`seq` `parallel` `approx` `exact` `vol` `pack` `async` `sync<group>` `atomic` `union` `trap` `halt`

Supporting markers: `box` `spill` (spawn storage), `mem` `reg` (array-lowering
pins), `coll` (collection), `out` (liveness root), `accel` (GPU deferral),
`checkfree` (defn subscript-bounds obligation, §15.4b),
`section(".name")` (placement), `free` / `keep` (lifetime hints).

---

## 7. Hashwords

### Op-binding markers (lexed as tokens)

`#Lh` `#Rh` `#T` `#Self` (reserved)

### Stream symbols (compiler-known, lex as identifiers)

`#StdIn` `#StdOut` `#StdErr`

### Protocol variants (parameterized fundamentals)

`#String<UTF8>` `#String<ASCII>` `#String<C_String>`
`#Float<IEEE754>` `#Float<Half>` `#Float<Double>` `#Float<BFloat>` `#Float<FP128>`
`#Float<X86_FP80>` `#Float<C_Double>`

### FFI / backend directives

`#Link<name>` (emit `-l<name>`) `#System` (bare protocol hashword)

### Rule

Fundamental types appear **bare** in op signatures (`op Add(Int)`, not
`op Add(#Int)`): `Data` `Bit<N>` `Int` `UInt` `Float` `String` `Bool` `Char`
`Blob` `Ptr` `Void`. No `#`-prefixed word is ever a user identifier.

---

## 8. Macros (compile-time expansion, `name!(...)`)

Rust plugin macros (`src/plugin/`):

| Macro | Plugin |
|---|---|
| `print!(...)` | print_plugin — single-value form `print!(value)` deprecated (§13) |
| `println!(...)` | print_plugin — single-value form deprecated (§13) |
| `get_env!(name)` | env_plugin |
| `get_env_int!(name)` | env_plugin |
| `get_env_or_default!(name, dflt)` | env_plugin (stdlib-backed) |
| `entry!(...)` | entry_plugin |
| `args!(...)` | entry_plugin |

---

## 9. Annotations / attributes

| Form | Meaning |
|---|---|
| `attr key: value;` | Non-physical consumer metadata (bare, plugin-claimed key) |
| `attr<owner> { key: value; … }` | Non-physical consumer metadata validated by an owner schema |
| `spec <PascalCase>: value;` | Physical-layout metadata (`Bits`, `MaxBits`, `Bytes`, `Align`, `Endian`) |
| `[pre][post]` | Contract pair on defn/txn/node |
| `[pre]]` | Pre-only contract |
| `[[post]` | Post-only contract |
| `[!/X]` / `[!/!X]` | Two-in-one invert contract |
| `?[cond]` / `![cond]` | Watchdog (optional / required liveliness) |
| `within N <unit>` | Watchdog deadline (`cyc`/`ns`/`ms`/`s`/`min`) |
| `[cond];` | Convergence gate |
| `[cond] stmt;` / `when cond { body };` | Guarded statement / block (runtime) |
| `hold cond { facts };` / `hold cond { … } through Type;` | Static law / conditional mechanism (electronics fact body) |
| `@ link sym` | Bind external runtime symbol (trg) |
| `op Parse(Decimal, pre:"0x")` / `suf:` / `reg:` | Literal discriminator attributes |

---

## 10. Reflection

| Form | Meaning |
|---|---|
| `a::Field` | Reflection — a representation property: a stored header slot or a type-derivable fact (never a computation; operations are the `#` family). One spelling for all of them (wave-9; `.^`/`.::` retired) |
| `a::Length` `a::Ptr` `a::Ready` | Stored/observed state reads (String byte header, handle address, event-port readiness) |
| `a::Size` `a::Bytes` `a::Type` `a::Element` `a::Alignment` | Type-derived facts, folded when the receiver's shape is known |

---

## 11. FFI / import / export

| Form | Meaning |
|---|---|
| `import "path.bv";` | Literal file import |
| `import <std/collections>;` | Registry lookup |
| `import { a, b: Renamed } from "module";` | Selective import + rename |
| `import alias: <path>;` | Module alias tag |
| `export defn foo ...;` | Re-export / visibility |
| `frgn sym(params) -> Ret from "src";` | Foreign binding (`from` required) |
| `frgn local: external from ...` | `:` binds a different link symbol |
| `variadic args: ForeignArgs` | Explicit variadic FFI parameter |
| `extern Name(ports) -> outs from "path";` | Foreign HDL module (`.sbv`) |

---

## 12. Removed / reserved surface

Full index deferred to a follow-up document. (`state` was removed in the
rstruct era and RE-ACTIVATED 2026-10-17 as the contextual storage
assertion — see the declarations table; it is no longer removed.) For
diagnostics only, the
vocab (`src/vocab.rs:240-269`) records these as **removed**: `sig`,
`rstruct`, `uni`, `is`, `like`, `prop`, `meld`, `syscall`, `escape`, `term!`,
`trg!`, `cell!`, `sync!`, `frgn!`, `syscall!`, `Ptr!`, `Ok`, `Err`, `Some`,
`None`, `some`, `none`, `cycles`, `seconds`, `minute`, `minutes`,
`nanoseconds`. Removed lexical forms include `:>`, `<:`, `|>`, `++`, `#pragma`,
`#!exit`, `#?`, `#[`, and legacy duration aliases. The `!>` metadata operator
is removed (2026-11-08): use `attr key: value;` / `attr<owner> { … }` for
consumer metadata and `spec <PascalCase>: value;` for physical layout.

---

## 13. Deprecated (still works, do not use)

These forms still parse and compile, but are explicitly marked legacy in code
or docs. Use the modern replacement. Deprecated ≠ removed: a removed form is
rejected with an error (§12); a deprecated form still works but may disappear
in a future release.

| Deprecated form | Modern replacement | Deprecation marker |
|---|---|---|
| `foreach (item in list)` paren form | `foreach item in list` | `parser/statements.rs:286` "tolerated legacy form" |
| `sync { }` block | `mutex { }` | `lexer.rs:190` "replaces the legacy sync {}" |
| `print!(value)` / `println!(value)` single-value | `print!("fmt {0}", args)` format form | `plugin/print_plugin.rs:16` "legacy single-value form" |
| `Get#` / `Insert#` intrinsics | `At#` / `InsertAt#` | `intrinsic_signatures.rs:167` "legacy Get#/Insert#" |
| `ToInt#` / `ToFloat#` / `ToString#` | casts (`as`) / stdlib | tagged `[legacy: fall-to-external]` |
| `maxbits <~ N;` grammar | `spec MaxBits: N;` | `import_resolver.rs:1376` "legacy" |

**Tolerated, not deprecated:** `node name()` empty parens (`node name` is
primary; the parens are legal and skipped).
