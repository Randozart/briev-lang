> **SUPERSEDED (same day).** This note's verdicts hold, but it predates the deeper
> research and the smaller proposal. Read
> `2026-12-06-register-asm-research-and-proposal.md` instead: it establishes that the
> repo already has a full register model (`.bad`: portable names, pins, clobbers,
> allocator, register contracts), so the proposal is "one register model, two surfaces"
> rather than new language surface.

# Registers and typed asm — design note

**2026-12-06** · research/design note (no code changed). Follow-on question to the
C-intrinsic tier (`2026-12-05-c-intrinsic-tier-completion-plan.md`), whose one hard
blocker was exactly this area.

> "What if we also raise some ASM operations to intrinsics, and Register/Reg as a
> fundamental type — so you can enjoy Briev's safety while manipulating ASM operations
> and CPU registers?"

Two proposals, three verdicts. Short version: **asm ops → intrinsics: yes, with a bar;
a register *class*: yes, but derived, not declared as a type; `Reg` as a fundamental
*value* type: no** — it would be the one construct that cannot keep Briev's promises.

---

## 1. What the repo already has (the answer starts here)

| Piece | State | Where |
|---|---|---|
| `Asm#` two modes | abstract ops lowered per target from a data table, or a raw template | `src/backend/llvm/intrinsics.rs::emit_asm` |
| Abstract-op table | **2 rows** (`Prefetch`, `Rdtsc`), x86_64/aarch64/riscv64/wasm32 | `config/asm-lowering.dbvl` |
| Constraint string | fixed `=&r` + one `r` per operand + `~{memory}` — **integer classes only** | `emit_asm` |
| Operand model | positional `$1..$N`, one result `$0`, no direction, no clobbers, no named registers | `emit_asm`, table header |
| `.bad` dialect ISA | full model: `roles d1,u2,u3`, `clobbers r0,r1`, reg/imm forms, per-target templates | `config/bad-isa.dbvl` |
| `.bad` register file | per-target physical mapping + caller/callee/ro properties | `config/bad-registers.dbvl` |
| `reg` modifier | **canonical, and real on three lanes** — `MemHint::Reg` (CIRCT/FPGA), `MemSpace::Register` (accel/kernel plan), electronics | `src/backend/circt/mem_policy.rs:23`, `src/analysis/kernel_plan.rs:630`, `src/hir/electronics.rs:7043` |
| `reg` on the LLVM lane | **inert** — parsed and recorded, consumed by nothing in `src/backend/llvm/` | grep: no consumer |
| 128-bit values | exist and reach LLVM: `type Float4 : Bits { spec MaxBits: 128; op Add: FAddV4F32 }` | `lib/std/types/float.bv:18`; `src/backend/llvm/vector_phi.rs` |
| Machine entry | `bootstrap node` (reset vector), `node @ vector` (machine-vectored) | `docs/architecture/machine-entry.md` |
| MMIO | `VolatileLoad#`/`VolatileStore#`, `@addr` pins on `.cbv` | `docs/plans/2026-08-27-cbv-foreign-hardware-and-mmio.md` |

So the machine-level surface is not missing — it is **asymmetric**. The `.bad` dialect
knows registers, roles and clobbers; the LLVM inline-asm path knows none of it; and
`reg`, the one keyword that names the concept, does nothing on the lane that emits CPU
code.

**The blocker this note exists for** (from the C-intrinsic audit): `ClMul#` could not be
added because PCLMUL operates on XMM while `emit_asm` can only say `r`. That is not a
missing *type* — it is a missing **register-class fact** in the asm operand model.

### 1.1 Two experiments (evidence, not inference)

**(a) `reg` is inert on the LLVM lane.** Compiling

```briev
reg let g: Int = 7;
node entry [beginprogram][true] {
    reg let x: Int = 9;
    Print#((x + g) as String);
    endprogram Print#("");
};
```

for x86_64 succeeds **silently**: no diagnostic, no named constraint, no pin, no asm
block — the modifier is parsed, recorded, and dropped. The only `asm` in the module is
the syscall lane. So on the lane that emits CPU code, `reg` currently means nothing;
on `.circt` and the accel lanes it means something.

**(b) The backend already knows how to emit a full named-register contract.** The
syscall path emits

```
call i64 asm sideeffect "syscall",
  "={rax},{rax},{rdi},{rsi},{rdx},{r10},{r8},{r9},~{rcx},~{r11},~{memory}"
```

— named outputs, named inputs, explicit clobbers **and** a memory clobber
(`src/backend/llvm/mod.rs:2825`, duplicated at `src/backend/llvm/intrinsics.rs:3403`).
So L1 below is not a new capability: it is **generalising an emission that already
exists**, once, into a table-driven constraint builder instead of two hardcoded
x86_64-shaped strings.

---

## 2. Verdict: `Reg` as a fundamental *value* type — no

Four independent reasons, each fatal on its own.

**2.1 Types in Briev are protocol + metadata, and a register is neither.** A type tells
the casting graph how a *value* is represented (`spec Bits: 32`, `Cast.Int`, `op Add`).
A register is (a) a storage location and (b) an instruction-set class. Neither is a
representation, so a `Reg` type would have to smuggle a location into the type system —
the same category error as a `Stack` type or a `Heap` type. Rule 19 says derive from
`TypeUniverse` + `CastingGraph`; a `Reg` type declares instead.

**2.2 Registers have identity, mutation and lifetime; Briev values do not.** A register
is a mutable cell that aliases others (`al ⊂ eax ⊂ rax`, `xmm0` overlaps `ymm0`). SSA
values are immutable and single-definition. Any `Reg` *value* would therefore need
either (i) a mutation discipline the backend already gives you for free (LLVM's
allocator), or (ii) an aliasing model inside the type system — i.e. a second memory
model, which is precisely what the owned/borrow/arena work exists to avoid.

**2.3 It buys nothing that derivation cannot.** The class a value needs is *derivable*
from the value: a 128-bit float vector needs a 128-bit float register class; a 64-bit
integer needs a GPR64; a predicate needs a mask/flag class. `Float4` already carries
`spec MaxBits: 128` and `Alignment: 16`. Writing `Reg<XMM>` at the call site would be a
hand-supplied duplicate of a fact the compiler can compute — and per Rule 26 the
duplicate is where the lies start.

**2.4 It breaks the safety story it is supposed to create.** A `Reg` value has to be
storable in a struct, passable to a function, put in a list — and then the register must
be saved, restored, spilt, or kept live across a call, none of which the type can state.
The moment a `Reg` escapes the asm block, "the compiler guarantees the register is
correct" stops being true, silently.

**What to do instead — a *view*, not a type.** `reg` already means "this storage is the
register file" on three lanes. The minimal honest extension is to let a `reg` annotation
carry a **class** (`reg<gpr64>`, `reg<xmm>`) resolved as a *fact* through the casting
graph, exactly like `spec Bits:` — no new fundamental, no values, no identity. If a
class is only ever consumed by asm operand selection, it can even stay out of the type
system entirely and live in `config/registers.dbvl` (`.bad` already proves that model
works).

---

## 3. Verdict: raise asm ops to intrinsics — yes, with a bar

The C-intrinsic audit's criterion applies unchanged: an intrinsic is for what is
(a) one instruction, (b) type-generic, (c) needed without stdlib. For asm ops, replace
(c) with **(c') expressible in no data table** — because `config/asm-lowering.dbvl` is
the sanctioned extension mechanism (Rule 14), and every row moved into Rust is compiler
knowledge carried forever.

| Candidate | Verdict | Why |
|---|---|---|
| `ClMul#` (carry-less multiply) | **blocked on classes, then yes** | Needs an XMM operand and `<2 x i64>` (or `i128`) — the one thing the current operand model cannot say. `std/checksum.bv` (CRC/GF(2)) is the consumer |
| `Pdep#` / `Pext#` | **blocked on classes + feature gate** | GPR-expressible (`r`), but needs BMI2 to be guaranteed or a feature check; clang's path is `@llvm.x86.bmi.*` |
| `Crc32#` | **blocked on feature gate** | SSE4.2 CRC32 is GPR-expressible; the semantic is already software CRC in `std/checksum.bv` |
| `ReadRegister#` / `WriteRegister#` | **yes, and it is the natural partner of this question** | `llvm.read_register`/`write_register` over a *named* physical register: read `sp`, `tp` (thread pointer), `pstate`/`flags`, cycle counter. Typed by the register's width fact; reads are pure. This is how a `reg` concept becomes useful *without* a `Reg` value type — the value stays an ordinary `Int`/`Bit<N>` |
| `Prefetch#`, `Rdtsc#` | **already done** | table rows + `lib/std/asm.bv` wrappers — the precedent to follow |
| `Atomic*#`, `Fence#`, `Barrier#` | **already intrinsics** | because they carry memory-model semantics a table cannot |

Rule the ordering by *consumer*, not by novelty: `ClMul#` earns its place because
`std/checksum.bv` needs it; `ReadRegister#` earns it because `sp`/`tp`/`pstate` reads are
how a kernel bootstrap and a TLS runtime work, and `Asm#("raw", …)` cannot express a
read-only register without the author owning the clobber fallout.

---

## 4. The actual design (three layers, in dependency order)

### L1 — the asm operand contract (this is the real gap)

Today `Asm#` takes `("raw", template, ops…)` and the compiler assumes every operand is
an anonymous GPR input and every output early-clobbers. That is why `ClMul#` cannot
exist and why a raw template that reads a physical register is uncheckable.

The contract needs four facts per operand, declared at the call site (disclosed, Rule 3):

```
Asm#("ClMul", out(xmm), a(xmm), b(xmm))          // abstract op, table-lowered
Asm#("raw", "pclmulqdq $2, $1, $0", out(xmm), in(xmm), in(imm), clobber("xmm1"))
```

- **direction** `in`/`out`/`inout` → selects the LLVM constraint prefix (`r`, `=r`,
  `+r`, `=&r`); `inout` fixes the classic "output overwrites an input read later" bug
  that the current blanket `=&r` only papers over.
- **class** `gpr8/16/32/64`, `xmm`, `mask`, `flag`, `imm` → `r` vs `x` vs `k` vs a
  literal `i`/`n` constraint. The class is *derived* from the operand's resolved width
  and protocol where unambiguous (L2), and only written when the derivation is
  ambiguous — the same warn-the-default rule as the ambiguity keywords.
- **clobber** list → appended as `~{reg}`; absent for table ops (the table row owns it),
  mandatory for raw templates that name physical registers.
- `options` (`nomem`, `nostack`, `pure`, `alignstack`) → the honesty knobs: without
  `nomem` the compiler must assume the block reads/writes arbitrary memory, which is why
  `Asm#` is currently `observable: true` and pessimizes its surroundings.

This is a **data-model change**, not a new language: the table gains a register-class
column (`bad-isa.dbvl` already has the shape), `emit_asm` stops hardcoding
`=&r,r,…,~{memory}`, and `Asm#`'s operand syntax gains the four tags.

### L2 — classes are derived, not declared

A config table like `config/registers.dbvl` (`.bad`'s `bad-registers.dbvl` is the
template) maps class → per-target constraint letter + properties
(`caller`/`callee`/`ro`). Derivation rule: the operand's resolved LLVM type decides the
class when it has one (128-bit float vector → `xmm`-class on x86, `v`-class on aarch64,
`v` on riscv). The author writes a class only where the derivation is genuinely
ambiguous (a `Bit<64>` that must be a vector register).

### L3 — make `reg` real on the CPU lane, or remove it

`reg` is canonical and used by three lanes; on LLVM it is inert. Two honest exits:

- **Implement**: `reg let` lowers to a *named* constraint at its definition
  (`{rax}`-style binding) and the backend inserts save/restore when the register is
  callee-saved and crosses the function boundary; a conflict with a live value is a
  compile error, not a silent spill.
- **Retire on this lane**: reject `reg` in `.bv` with a diagnostic naming the lanes
  where it works (`.circt`, accel) and the asm contract for pinning. A canonical
  keyword that silently does nothing is worse than an absent one.

Either way, **`reg` must never be a speed keyword**: pinning a variable to a register to
"make it fast" is Rule 2's forbidden pattern — the allocator is better at it than the
author, and the table's own comment already says the constraints give the compiler
freedom to allocate.

---

## 5. What Briev can honestly promise here

| Claim | Provable? | Mechanism |
|---|---|---|
| The asm block satisfies its pre/post contract | **yes** | ordinary contracts; the prover treats `Asm#` as an opaque call with declared effects (today: `observable`) |
| The register class matches the operand | **yes** | derivation from the resolved type + casting graph; a mismatch is a compile error |
| An output does not overwrite an input read later | **yes** | `inout`/early-clobber from the direction tags, instead of today's blanket `=&r` |
| The clobber list is *complete* | **no — declared trust** | the compiler cannot see inside a template; this is an `axiom`-class obligation and belongs in the verification ledger, not in a comment |
| Register liveness/aliasing safety | **no — and should not be attempted** | that is the allocator's job; a type system that re-does it is the second memory model §2.2 rejects |
| The surrounding Briev code stays in contracts across the asm | **yes** | unchanged: `Asm#` is a call; memory effects are opt-in via `options(nomem)` |

The rule that follows: **the asm block is the only place with no proofs, and it must be
visible as such.** `Asm#` being `observable` and `#`-tagged is already the disclosure;
the clobber declaration is the missing part, and it is the one thing that lets the
compiler keep its promise *around* the block.

---

## 6. Anti-patterns to design out

1. **`Reg` as a storable value** — escapes the block, the guarantee evaporates (§2.4).
2. **`reg` as a performance hint** — Rule 2; the allocator wins, and a keyword-beaten
   default is a compiler bug.
3. **Pinned callee-saved registers without save/restore** — silent ABI corruption that
   only the caller's caller sees; must be a compile error or an emitted push/pop.
4. **Clobber lists copied from a blog post** — the failure is invisible until a
   neighbour value vanishes; a missing clobber should be treated as a *soundness*
   defect in review, not a style nit.
5. **A per-target asm intrinsic in Rust** — if the operation is portable at the
   semantic level (carry-less multiply, CRC, bit-compress), the *table* gets the
   templates and the intrinsic gets one lowering; if it is not portable, it is a raw
   template with a clobber list, not an intrinsic with a target name in it (Rule 15/23).

---

## 7. Prior art worth stealing from

- **Rust `core::arch::asm!`** — named/allocation operands (`in("rax") v`, `inout(reg)`
  bindings), `clobber_abi("C")`, `options(nomem, nostack, pure, preserves_flags)`.
  The options list is the honesty knob Briev's `Asm#` lacks; `clobber_abi` is the
  better alternative to hand-listing caller-saved registers.
- **GCC local register variables** (`register asm("rbx") T x`) — the cautionary tale:
  the binding is not a guarantee, and the docs say so in bold. L3's "named constraint +
  diagnostics" is the version that keeps the guarantee.
- **LLVM `llvm.read_register` / `llvm.write_register`** — the typed way to touch a
  physical register; the natural implementation of `ReadRegister#`.
- **Zig `asm`** — `->` result operands and explicit `callconv`, i.e. the machine ABI is
  part of the asm signature rather than ambient.
- **`.bad` in this very repo** — roles, clobbers, per-target tokens, and a register
  allocator that reads the table instead of knowing op names. L1/L2 are `.bad`'s model
  applied to the LLVM inline-asm path.

---

## 8. If the owner wants this planned (not started)

Ordered by dependency; each is independently shippable.

| Step | Content | Risk |
|---|---|---|
| R1 | `config/registers.dbvl` (class → constraint letter + property), derived class selection from the resolved type | low — data + one derivation |
| R2 | `Asm#` operand contract: direction / class / clobber / options; `emit_asm` builds constraints from it; table gains a class column | **medium** — parser syntax + every existing `Asm#` call site |
| R3 | `ClMul#` as the first consumer (XMM class + `<2 x i64>` lowering), retiring the "GLSL has it but no lowering" style of gap | low once R1/R2 land |
| R4 | `ReadRegister#`/`WriteRegister#` over named registers (sp/tp/pstate/cycle) | medium — needs a per-target register-name table |
| R5 | `reg` decision on the CPU lane: implement the pin with ABI diagnostics, or reject with a lane-naming error | low |

**The test that decides R5**: take `docs/plans/2026-08-25-circt-seq-firmem.md`'s
`reg let buf: Int[64]` and compile it for x86_64. If the modifier produces no
diagnostic and no pin, it is inert on that lane today — that is the defect to close
before adding anything on top of it.

---

## 9. Open questions for the owner

1. **Is `reg` a storage-class annotation (a fact consumed by lanes) or a user-facing
   pin?** The three current consumers treat it as a *fact* (mem hint / memory space);
   making it a pin changes its meaning on the lanes that already honour it.
2. **Class spelling**: `out(xmm)` tags at the asm call site, or a `Reg<Xmm>` *type tag*
   on the operand (`let v: Reg<Xmm> = …`)? The first keeps registers out of the type
   system; the second is more familiar but re-opens §2.
3. **Clobber trust**: accept declared clobbers as `axiom`-class (ledgered, visible), or
   require a proof obligation the author cannot discharge anyway?
4. **`Asm#` options** (`nomem`/`pure`): should the default stay maximally conservative
   (`observable: true`, memory clobber), with `pure`/`nomem` as the disclosed opt-in?
   (Recommended: yes — a wrong default here makes every asm block pessimize its
   surroundings.)
5. **Does `ReadRegister#` count as `observable`?** A cycle-counter read is; an `sp` read
   is not. The distinction decides whether existing callers of `Rdtsc` need contracts.
