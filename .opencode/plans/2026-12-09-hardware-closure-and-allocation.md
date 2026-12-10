# Hardware-closure + allocation-disclosure plan

**2026-12-09.** Status: **plan — research done, not started.** Owner's question:
"Briev is more declarative than most systems languages, but does it have
everything needed to manipulate arbitrary hardware? And `Alloc#` is used a lot
in AI code — should that happen automatically, or be a keyword?"

This plan turns that anxiety into a bounded, doctrine-compliant checklist. The
research below is verified in source (file:line), not memory.

**2026-12-09 amendment.** Owner's follow-ups: (1) the `Alloc#`/`Malloc#`
naming distinction (dispatcher vs primitive), (2) a square-wave script as the
motivating example, (3) `wait` as a core keyword, and (4) the device construct
making `VolatileStore#(addr, …)` disappear. Corrections to the owner's example:
`when` exists (a one-shot guard, `Statement::Guarded`), `wait` does not exist,
`GetMs#` does not exist (the real one is `ClockMonotonicNs#`), `VolatileWrite#`
does not exist (the real one is `VolatileStore#`). The device construct (W1)
is the missing piece that makes `VolatileStore#(addr, …)` become
`uart.data = value` (derived). A `wait`-like timing gate is a genuinely new
construct (W6).

---

## 1. What already exists (do not rebuild)

| Surface | State | Evidence |
|---|---|---|
| **L1 primitive audit** | **DONE 2026-10-01.** PTX + SPIR-V surfaces enumerated, diffed vs the registry + `asm-lowering.dbvl`, 13-row gap ledger with fill classes. | `docs/architecture/primitive-coverage.md` |
| **Intrinsic registry** | 165 signature arms (`get_intrinsic_signature`) + `REGISTERED_INTRINSICS`. Memory family: `Malloc# Alloc# Free# Load# Store# VolatileLoad# VolatileStore# Copy# Fill# MemMove# MemCmp#`. | `src/intrinsic_signatures.rs:45`, `:647-666` |
| **MMIO mechanism** | `trg x @ 0xADDR` is an **MMIO input pin** (a readable `Int`; assignment is a compile error). Output is the separate channel: a separate output `let` field, or `VolatileStore#` over a computed pointer. `frgn name @ address` is invalid. | `spec/SPEC.md:3409-3423` (§13.1), `:4647` (§19.7) |
| **`vol` / observable anchor** | `vol` is the volatile/MMIO spelling; `Volatile*` is the observable form. | `spec/SPEC.md:4303` |
| **`free x;` / `keep x;`** | **Already implemented** as *statements* (not keywords): `free x;` = manual free (scheduler must not double-free); `keep x;` = the field escapes (scheduler must not free it). The garbage scheduler (`global_lifetime.rs`) proves a last use and schedules frees; when it can't, it falls back to "lives for the program." | `src/parser/statements.rs:200-533`, `src/analysis/global_lifetime.rs:221-230` |
| **memcheck** | **Already implemented** — `brievc memcheck` reports, per heap-backed state field, whether the garbage scheduler proved a last use and scheduled a free, or fell back to "lives for the program (unprovable — potential leak; **add `free`/`keep` or a refcount**)." It also reports the effect of every `free`/`keep` hint and flags redundant `keep`s. | `src/macros/memcheck.rs:1-7`, `:150-200` |
| **Redundant-`keep` warn** | **Already implemented.** A `keep x;` on a field the scheduler would not auto-free anyway is a warning (`redundant_keeps`). | `src/analysis/global_lifetime.rs:148-157` |
| **Allocation analysis** | `src/analysis/allocation.rs` already decides arena-vs-heap per defn (`arena_leaf_safe`, tick-arena propagation). Typed declarations already allocate via entry-block allocas. | `src/analysis/allocation.rs:39-54`, `src/backend/llvm/emit_toplevel.rs:381` |
| **New-architecture extension** | **Config-driven.** `config/syscall-table.toml` (per-ABI sections), `config/asm-lowering.dbvl` (per-family asm rows). Adding an arch = data, not Rust. | `config/syscall-table.toml`, `config/asm-lowering.dbvl` |

**Conclusion:** the doctrine and most of the mechanism exist. The owner's
anxiety is real but *narrower than it first appears*. `free`/`keep` already
exist (as statements), the garbage scheduler already figures ownership out by
itself, and memcheck is the consumer that makes them matter. What's missing
is **one direct error** (the taxonomy's error arm for unsound frees) and
**one language construct** (the named register file), not a new language.

---

## 2. The genuine gaps (revised)

### Gap A — MMIO register-file construct (L4)

`trg x @ 0xADDR` is an **input pin** (readable; assignment is a compile
error). Output is the separate channel: a separate output `let` field, or
`VolatileStore#` over a computed pointer. But there is **no first-class
"named register file."** Arbitrary hardware means naming fields against a
base address, each with a *declared* read/write semantic. Today you do
`VolatileStore#(base + 8, x, 8)` by hand (as `poll.bv` does with `Store#`).

This is the part that would bite first for *arbitrary* hardware. It is a
**language construct** (new declaration form), not an intrinsic. The
per-field read/write semantic (r/w, r/o, w/o) is *declared* (not guessed), so
it is disclosed, not recognition.

### Gap B — the unsound-free error arm (L4/L5)

`free x;` / `keep x;` exist, and the redundant-`keep` warn is implemented. What
is **not** implemented is the taxonomy's **error arm**: a direct "this free is
unsound" error. Currently, a free inside a non-foldable reactive node is
*silently dropped* (`global_lifetime.rs:39-41`), and the unsoundness is
detected *indirectly* by the drop + the `.s` strict profile escalating memcheck
lines to errors (`analysis/strict.rs:131-161`). The taxonomy says: **Error iff
the compiler cannot pick a behaviour consistent with the declared contracts**
(a use-after-free, a race, an observing reorder). That direct error is the
gap.

### Not a gap — "Alloc# in AI code"

`openvino.bv:94` (`Alloc# + Store# + Copy# + Store#(0,1)`) is **C-interop
glue** building a `String` from a foreign pointer — it does real work and
cannot be removed. The *pattern* to lift (`Alloc#(n)` + a `Store#` loop → a
typed declaration) is a **derivation pass**, not a keyword. The default
(typed declaration allocates) already exists; the garbage scheduler + arena
analysis already figure it out by itself. The lifting pass makes the C-shaped
form converge to it.

### Not a gap — `store @addr let/const` (rejected)

The owner asked whether to add `store @addr let/const`. **No** — it would
conflate the input/output channels (which are deliberately separate), use
`const` in a way the compiler can't verify (a register's r/w semantics are a
*hardware fact*, not a language fact), and is redundant with `trg @ addr` +
`VolatileStore#`. The honest version is the per-field r/w semantic in Gap A.

---

## 3. The bounded work items

### W1 — MMIO register-file construct (Gap A)

- **Syntax** (proposed): a `device` declaration naming a base address + named
  fields, each field with a *declared* read/write semantic (r/w, r/o, w/o) —
  the honest version of the owner's `let/const` idea, per-field:
  ```
  device spi @ 0x40010000 {
      ctrl: Int rw;      // offset 0, read/write
      status: Int ro;    // offset 8, read-only (input pin)
      data: Int wo;      // offset 16, write-only (output)
  };
  ```
  - Reads of an `ro`/`rw` field emit `VolatileLoad#` at the derived offset;
    writes of an `rw`/`wo` field emit `VolatileStore#`.
  - The base address is static (synthesis boundary, per
    `docs/plans/2026-08-27-cbv-foreign-hardware-and-mmio.md`); dynamic
    addresses stay `VolatileLoad#/Store#` over a computed `Ptr`.
  - This is **not** `store @addr let/const` (rejected, §2): the r/w semantic is
    *per-field and declared*, not a global `store` keyword.
- **Where**: parser (new declaration form) → AST (`DeviceDecl` with per-field
  access) → analysis (offset derivation from field order) → codegen (offset +
  volatile op, gated by the field's access) → interpreter (virtual-heap
  volatile round-trip, reusing the existing `Volatile*` arms).
- **Gate**: a `.ebv` fixture with a `device` block, device-gated (qemu or
  real HW), plus the existing MMIO test (`src/interpreter/intrinsics.rs:1398`).
- **Doctrine check**: disclosed (a declaration, not hidden), derived offsets
  (no recognition), declared per-field access (not guessed), no speed keyword.

### W2 — the unsound-free error arm (Gap B)

- **What exists**: `free x;` / `keep x;` statements, the garbage scheduler
  (`global_lifetime.rs`), the redundant-`keep` warn, and memcheck (the
  consumer).
- **What's missing**: the taxonomy's **error arm** — a *direct* "this free is
  unsound" error. Currently a free inside a non-foldable reactive node is
  silently dropped; the unsoundness is detected indirectly (drop + `.s`
  strict profile).
- **Semantics** (per `keyword-taxonomy.md:130`):
  - Default: free at scope end (the current behaviour).
  - **Warn** if a defensible default exists but intent may differ (the
    redundant-`keep` case — already implemented).
  - **Error** if a free would be unsound (use-after-free, a race, an
    observing reorder) — the program is under-specified. **This is the gap.**
- **Where**: `global_lifetime.rs` (the soundness check: is the free's emission
  point sound? a non-foldable node has no sound point) + diagnostics (a direct
  error naming the field and the reason). The `.s` strict profile already
  escalates memcheck lines; this makes the unsound case a *compile error* even
  without `.s`.
- **Relationship to `Alloc#`/`Free#`**: `free x;` / `keep x;` are the *disclosed*
  form; `Alloc#`/`Free#` remain the *escape*. `Alloc#` is **never** a speed
  lever (Rule 2 / observability razor).
- **Gate**: fixtures for (a) benign default → no diagnostic, (b) unsound free
  → direct error, (c) redundant `keep` → warn, (d) `free x;` / `keep x;` on a
  provably-safe field → no diagnostic. memcheck output must name the field and
  the reason.

### W3 — Allocation-lifting pass (the "automatic" answer)

- **Goal**: when a defn is `Alloc#(n)` + a `Store#` fill loop (or a typed
  declaration that the C-shaped form is hand-building), the pass rewrites it
  into a typed allocation + bulk fill. This is **derivation**, not
  recognition — it lifts a *pattern* into a typed form.
- **Where**: a new pass in `src/analysis/` (first-class, per Rule 10 — no
  inline in codegen), consuming the existing `allocation.rs` facts.
- **Gate**: a before/after IR diff showing the C-shaped form converges to the
  typed form; behavioural test (same output).
- **Retirement**: once the lifting pass handles the pattern, the hand-written
  `Alloc# + Store#` form in stdlib can be rewritten to the typed form (a
  stdlib change, not a compiler change).

### W4 — Interpreter section-name generalization (one line)

- `src/interpreter/intrinsics.rs:22` hardcodes `table.get("x86_64")`. For a
  genuinely new architecture the interpreter should read the section for the
  *target*, not a hardcoded host ABI. Make the section name config-driven
  (a small code change). **Low priority** — the interpreter is the
  x86_64 reference; it is not a cross-architecture check.

### W5 — Per-architecture extension checklist (the "TOML" answer)

- **Already config-driven**: `config/syscall-table.toml` (per-ABI sections) +
  `config/asm-lowering.dbvl` (per-family asm rows). Adding an architecture =
  data, not Rust.
- **What a new arch needs**:
  1. A `config/syscall-table.toml` section (each op `{ n, hdr }`; ops the arch
     lacks get no row → portable spelling).
  2. `config/asm-lowering.dbvl` rows for any `Asm#` ops the arch needs
     (the `Rdtsc` panic this week was a missing row).
  3. `scripts/cross_target_output.sh <triple>` — the parity gate takes the
     triple as an argument; `DECLARED_FAILURES` + `// cross-target: skip`
     handle per-target quirks.
  4. (W4) the interpreter section name, if the arch is not x86_64.
- **Gate**: `syscall_table_matches_installed_headers` already audits every row
  in every section (`n == __NR_<hdr>`); a new section is proven per commit.

### W6 — `wait` timing gate (the square-wave enabler)

- **What exists**: `when <cond> { … }` (a one-shot guard, `Statement::Guarded`;
  `src/parser/statements.rs:601`) — "if `<cond>` holds *now*, run `{…}`".
  `ClockMonotonicNs#` (`src/intrinsic_signatures.rs:965`) — monotonic
  nanoseconds. No `wait` token anywhere in the parser.
- **What's missing**: a **`wait <e>;`** timing gate — "block until `<e>` is
  true." This is the missing piece in the owner's square-wave example.
  `wait` is **not** `when` (a one-shot guard) — it's a *timing gate* that
  desugars to a reactive node whose precondition is `[e]`.
- **Syntax** (proposed): `wait <e>;` — a statement that blocks until `<e>`
  holds. Desugars to a node with precondition `[e]` and an empty body (the
  reactor's equilibrium handles the "wait").
- **Where**: parser (new statement form) → AST (`Wait(e)`) → analysis (the
  node's precondition) → codegen (a reactive node gated by `[e]`).
- **Doctrine check**: disclosed (an explicit statement), derived (a desugaring
  to a node), no recognition, no speed keyword (it's a *timing* gate, not a
  speed lever).
- **Gate**: a `.bv` fixture with `wait ClockMonotonicNs#() / 1_000_000;` (a
  1ms gate) that compiles to a reactive node gated by the timing expression.
  The square-wave example (corrected) compiles and runs.

---

## 3b. The square-wave example (corrected)

The owner's square-wave script, corrected to use only existing constructs + W1
+ W6:

```
device uart @ 0x40010000 {
    data: Int rw;    // offset 0
};
const baud = 9400;
let loop_amount = 0;
let loop_total = 10000;
beginprogram;
wait ClockMonotonicNs#() / (baud * 1_000_000);  // W6: 1ms gate
uart.data = 1;  // W1: derived VolatileStore#(0x40010000, 1, 8)
loop_amount += 1;
when loop_amount == loop_total { endprogram 0; }
```

The `VolatileStore#(addr, …)` call **disappears** — you write to the field, and
the compiler derives the volatile store from the field's declared r/w access.
This is the *disclosed* version of what ASM does by naming registers.

---

## 4. What is NOT in scope (do not build)

- **New intrinsics for "arbitrary hardware":** the L1 audit is done; the 13
  gap rows are tracked in `primitive-coverage.md` and fill per their class
  (I-arms, A-data rows, L2/L4/L5). This plan does **not** re-open the audit;
  it consumes its output.
- **A speed keyword:** Rule 2 / observability razor — `Alloc#`/`store`/`free`
  are never speed levers.
- **Renaming `Alloc#`:** No. `Alloc#` is the *dispatcher* (policy: which
  allocator to use); `Malloc#` is the *primitive* (allocate N bytes). The
  taxonomy already separates them; renaming would conflate them. `Alloc#(n)`
  is the C-shaped form that W3 lifts to a typed declaration; `Alloc#(n,
  <strategy>)` is the disclosed escape.
- **Recognition:** no algorithm-name matching. W3 lifts a *pattern* into a
  typed form (derivation), it does not name an algorithm.

---

## 5. Order and acceptance

1. **W5** (checklist) — trivial; document it, no code.
2. **W2** (unsound-free error arm) — the taxonomy is already decided;
   implement + gate.
3. **W1** (MMIO register-file) — the language construct; implement + device
   gate.
4. **W3** (allocation-lifting pass) — the derivation pass; IR A/B +
   behavioural test.
5. **W6** (`wait` timing gate) — the square-wave enabler; implement + gate.
6. **W4** (interpreter section name) — one line, last.

**Acceptance bar** (doctrine closure): after W1–W3 and W6, a program that
manipulates arbitrary hardware (a register file + a volatile read/write + a
timing gate) compiles to the correct per-target emission on x86_64, aarch64,
and riscv64, and the `free`/`keep` keyword discloses ownership where the
compiler cannot rank it. A new architecture is added by config (W5) with no
Rust change. The corrected square-wave example (§3b) compiles and runs.

---

## 6. Doctrine compliance (non-negotiables)

- **Derive the default** — the garbage scheduler + W3 lift the C-shaped form
  into the typed default; `free`/`keep` are the exception (disclosed at the
  site of ambiguity).
- **Disclosure** — W1 is a declaration (not hidden); W2 warns/errors per the
  taxonomy; `Alloc#`/`Free#` stay `#`-disclosed escapes.
- **No recognition** — W3 is a pattern-lifting pass (derivation), not an
  algorithm matcher.
- **No strategy keyword for speed** — `free`/`keep` are ambiguity (selection),
  never speed.
- **Closure** — every hardware capability reachable; a gap is a bug, tracked
  in `primitive-coverage.md`, not a limit.

---

## 7. Open questions (to resolve before W1/W2)

1. **W1 syntax**: `device name @ addr { fields }` vs a `register` type with
   `@addr` metadata? Decide the spelling (it must fit the delimiter-semantic
   loads: `<>` = type-level, `()` = application, `[]` = containment, `{}` =
   definition).
2. **W1 per-field access**: how to spell the r/w semantic? `ctrl: Int rw;`
   vs `ctrl: rw Int;` vs a separate `register ctrl @ offset` per field? The
   access must be *declared*, not guessed.
3. **W1 offset derivation**: field order = offset order (derived), or explicit
   `@offset` per field (declared)? The doctrine prefers derived; explicit is
   the disclosed escape.
4. **W2 soundness check**: what proof makes a free "sound"? The existing
   `global_lifetime.rs` foldability + escape facts are the basis — confirm
   they cover the unsound-free case (use-after-free, escape through a call,
   a free in a non-foldable node). The direct error must name the field and
   the reason.
5. **W3 pattern shape**: which exact C-shaped forms to lift (bare `Alloc#` +
   `Store#` loop; `Alloc#` + `Copy#`)? Start with the `openvino.bv` string
   pattern as the test case.
6. **W6 `wait` semantics**: is `wait <e>;` a *blocking* gate (the reactor
   blocks until `<e>` holds) or a *reactive* gate (a node that fires when
   `<e>` holds)? The doctrine prefers reactive (the reactor's equilibrium
   handles the "wait"); the blocking form is the disclosed escape. Decide the
   semantics before implementing.
7. **W6 `wait` vs `when`**: `when <cond> { … }` is a one-shot guard ("if
   `<cond>` holds *now*, run `{…}`"); `wait <e>;` is a timing gate ("block
   until `<e>` holds"). Confirm the distinction is clear in the SPEC and the
   diagnostics.
