# Briev Language Specification

**Version:** Draft 2026-12-30
**Status:** Normative target specification; implementation conformance is staged
**Authority:** This document is the language contract. Architecture documents explain implementation. Tutorials teach only this syntax.

## 1. Scope and conformance

Briev is a contract-first language for layout-independent values, reactive state machines, target-specialized execution, and adaptable foreign boundaries.

A conforming implementation must:

1. Preserve the semantic behavior defined here across every supported target.
2. Implement a normative construct identically to the reference interpreter or reject it with a compile-time target-capability error.
3. Never substitute placeholder values, silently weaken contracts, or select behavior from user-visible type names.
4. Resolve semantic operations in the frontend and leave only equivalent physical realization to backends.
5. Treat every normative example as a conformance fixture.

A section marked **Staged** is normative design that may not yet be implemented. Until implemented, the compiler must reject it explicitly.

The [semantic transparency reference](../docs/architecture/semantic-transparency.md) gives worked examples, implementation gaps and design lineage. Staged requirements below supersede conflicting older design advice. They do not certify implementation support.

## 2. Core model

### 2.1 Types have no canonical layout

A Briev type denotes semantic behavior, logical fields, invariants, metadata, and operation bindings. It does not own one physical representation.

Two values of the same type may have different storage and layout, even in
one function. The compiler may change a value's representation during its
lifetime or eliminate its storage entirely if it preserves observable behavior
and honors all explicit constraints. For example, it may compute a field's
printed value without ever constructing the enclosing record.

Use typed reads, assignments, field access, and collection operations to
work with Briev values. A read observes the current value and an assignment
updates it. The compiler may use memory, registers, or another representation
that preserves observable behavior and explicit constraints.

Use typed reads and assignments for Briev values; a one-argument `Load#` over
a typed `Ptr<T>` reads a `T`. Use `Load#`/`Store#` with a raw byte address and
width for operations that need a foreign buffer layout. For ordinary
memory, the compiler may forward a stored value to a later read or remove
an overwritten store when proven address, width, overlap and alias facts
allow it. Preserve runtime width checks and the separate guarantees of
volatile and atomic accesses.

For raw data, use frame accessors (§17) to inspect the properties the value
exposes. Asking for `::StorageClass` does not force storage into existence.
When correctness requires a particular layout, pin the required properties
explicitly (§8.2). Each strategy keyword constrains only what it specifies.
For example, `seq struct` preserves field order and containment but leaves
padding to the target unless separately constrained.

Physical representation is selected from:

- operations performed on values;
- target constraints;
- declared metadata;
- protocol membership and cast paths;
- ownership and effect requirements;
- observed access, slicing, and traversal patterns;
- explicit boundary descriptors.

The frontend decides meaning. LLVM, SPIR-V, CIRCT, Webstack, and future backends may choose different equivalent layouts and instruction strategies.

Every runtime value selected for a concrete target must be materializable by that target. Failure to resolve a representation is a compile-time error; there is no generic integer fallback.

> **2026-12-23 (Float width defaults).** `Float` is IEEE 754 binary32 and is
> the default width of a floating value and an unsuffixed float literal.
> `Float32` and `F32` are aliases for it. `Double` is IEEE 754 binary64;
> `Float64` and `F64` are aliases for it. `Half` is IEEE 754 binary16;
> `Float16` is its alias. These are widths of the one Float protocol, not
> separate numeric domains. A direct float literal in a declared float
> context (binding, parameter, return, cast, assignment, element) is encoded
> once at that declared width. A compound expression keeps the widths of its
> operands; float arithmetic promotes to the wider operand. The compiler may
> choose an equivalent internal representation, but must preserve this width
> semantics at every observation.

> **2026-08-13 (Deferred Layout).** When a type must pin its physical
> representation — a C-exposed record, a register file, a packed bitfield —
> the author declares that layout explicitly with the **`spec`** keyword
> (`spec Bits: 12;`, `spec Bytes: 4;`, `spec Alignment: 2;`, `spec Endian: Big;`,
> §8.2/§8.9) or the layout directives of §8.2. This is **deferred layout**: the
> type's abstract semantics never assume a representation, and the physical
> rendering is a declared, backend-compatible choice layered on top. See the
> corresponding plan (`docs/plans/2026-08-13-layout-keywords.md`).

Iteration, length, and indexed access are likewise selected from a type's
operation surface, never from a compiler-known collection layout. The
compiler holds no collection representation: a sequence's elements are read
through the operations the type itself declares (see §11.4). The compiler
also holds no collection or element type names as semantic keys — a type is
iterable because it provides the iteration operations, not because of its
name or an explicit conformance marker.

> **2026-08-15 (`coll`).** The **`coll`** keyword (on `obj`/`struct`
> declarations, §8.10) is the **native strategy keyword for declaring
> collections**, not a trait or conformance marker: it declares that the type
> has **compiler-owned Length semantics** (length and capacity live in hidden
> slots the compiler maintains, never declared fields) and instructs the
> compiler to **scaffold the operation surface** (`op Count`, `op At`,
> `op Init`/`op InsertAt`/`op ExtractFrom`, and the default `op Grow`/
> `op Shrink` strategies). The rule above still holds: the scaffolded
> operations ARE the operation surface — `coll` does not grant iterability by
> name, it *synthesizes* the operations a structural probe then resolves.
> `coll obj MyQueue<T>` is treated identically to any other `coll` type; no
> collection name is a semantic key. A `coll` collection is as fast as the
> compiler can make it — the scaffolded ops fold to hand-written-equivalent
> code. See `docs/plans/2026-08-15-coll-length-semantics.md`.

> **2026-08-12 (Iterable protocol):** `String`, `List<T>`, `Stack<T>`, and a
> user-declared collection are all ordinary types whose iteration resolves
> structurally (§11.4). No collection or string is a compiler special case.

> **2026-08-15 (Fundamentals).** The fundamental types are compiler-native
> primordials, not stdlib redeclarations: `Data`, `Bit<N>`, `Int`, `UInt`,
> `Float`, `Bool`, `Char`, `String`, `Blob`, `Ptr`, `Void`. They need no
> stdlib entry and carry no overloadable ops (`op` is for user types).
> **`Data` is the universal reflective floor** — every value can be observed
> and reflected as its raw storage (the treat-as-bits view); "parent" is a
> reflective category, never an inheritance edge in the casting graph.
> **`Bit<N>` is the unified bit type** at any declared
> width (`Bit` bare = flexible, resolved later); every type is composed of
> bits, and `Bit<N>` names a run of bits directly — there is no separate
> `Bits` type. **`Blob`** is the `[len][bytes]` byte buffer (a `Data` member
> like `String`, but with no encoding interpretation). See
> `docs/plans/2026-08-15-fundamentals-as-types.md`.

### 2.2 Semantic values and materialization

The reference interpreter operates on generic semantic values:

- semantic type identity;
- optimized primitive atoms;
- bits;
- products;
- sums;
- references;
- closures;
- void.

Stdlib concepts such as lists, maps, options, and results are not hardcoded interpreter value variants. Materialization lowers semantic values to target representations.

A concrete materialization also selects a **destination form** for that value: SSA scalar/aggregate, caller-owned result slot, scalar-replaced local fields, packed memory, stable loop/recursive carrier, zero-copy view, or canonical boxed storage. Destination selection is a target/proof decision, not an author-language decision. The compiler derives ownership, escape, alias, and lifetime facts; unknown ownership uses the safe boxed/copy fallback. No destination form is part of the abstract semantic identity of a Briev value, and this selection introduces no source syntax.

### 2.3 Frontend/backend boundary

The frontend resolves each syntactic operation to semantic behavior, contracts, effects, and access shape. Backends may choose any equivalent physical realization but must not redispatch by source type name or redefine operation meaning.

Examples:

- LLVM may scalarize, vectorize, reorder, or choose strided storage.
- CIRCT may realize the same operation as registers, memories, or parallel paths.
- SPIR-V may select target-appropriate storage classes and vector operations.
- LLVM may select destination ownership forms—SSA, caller destination, scalar-replaced object, packed memory, stable carrier, zero-copy view, or boxed fallback—only from proven ownership, escape, alias, and lifetime facts. Unknown ownership remains boxed/copied. These are internal materialization choices, not source syntax or semantic type identity.

### 2.4 Keyword categories, ambiguity resolution, and the admission process

The compiler reads the whole program — the reactive node DAG, the contracts, the proofs, the iteration structure — and derives the execution. **Every determinate choice is the compiler's to make, and the compiler's default must be the fastest code for the declared semantics.** A keyword is legitimate only where something is genuinely not determinate. Three categories of compiler-known names exist; they must not be conflated.

**Strategy keywords** — `seq`, `vol`, `pack`, `async`, `sync<…>`, `atomic`, `union`, `trap`. They express intended behaviour that plain efficient codegen would otherwise choose differently: a *constraint*, never a selection. A strategy keyword may never produce faster code than the default for the same semantics — requiring a keyword to win is a failing default, and a keyword that is faster only because the default was deficient is a bug, not a feature.

**Ambiguity keywords** — declared at the site of confusion, when a strategy must be chosen whose effectiveness is uncertain and up to intent (canonical class: memory ownership — `store` vs `free`). They say "this is what I meant" where the compiler has no determinate basis to rank the strategies. Because no ranking exists, no fastest default leaks; any speed difference is a consequence of the author's declared intent.

The **numeric ambiguity pair** `approx` / `exact` (node/txn prefix modifiers, and per-fold statement modifiers `approx foreach` / `exact foreach`) is the second canonical class. Floating-point addition and multiplication are not associative: reassociating a reduction changes its rounding versus source-order evaluation. The default is therefore **precise**: float operations evaluate in source order, and a fold is not reassociated. `approx` declares that the node's numeric result may deviate within floating-point rounding — the fold may be reassociated (a parallel reduction lane). `exact` asserts that the precise sequential result is required: the node's floats are neither reassociated nor contracted, and the parallel fold lane is suppressed. The two contradict and cannot appear together. `exact` is an assertion, not a requirement — the default is already precise. A per-fold declaration overrides the node-level pair for that fold; precedence is `seq` > `exact foreach` > `approx foreach` > node `exact` > node `approx` > precise default (same-level `approx`+`exact` is a contradiction error, at either level). Both are disclosed in diagnostics; neither is a speed keyword, and neither weakens a contract. A float fold is licensed without either keyword only when the compiler *proves* reassociation exact (e.g. bounding facts keep every partial sum representable). *Staged:* the category and its resolution machinery are normative; individual ambiguity keywords are admitted through the process below.

**Integer division requires a nonzero proof (2026-12-23); float division by zero is IEEE-754 (2026-12-13).** The two numeric domains carry different guarantees, because their quotients are different objects:

- **Integer** `/` and `%` have no defined quotient or remainder when the divisor is zero. The default is a compile-time proof obligation: the compiler must prove the divisor nonzero on every path where the operation executes.
  - **Discharged** by a nonzero literal, a dominating guard (`when divisor != 0`), a contract (`[divisor != 0]`), a bounded range, or another checked fact. Lowering may then emit integer division/remainder directly, with no runtime guard.
  - **Unproven** dynamic divisors are compile-time errors. The diagnostic names the divisor and asks the author to guard it, state the contract, or select an explicit strategy.
  - A **literal zero** divisor is always a compile-time error.
  - **Explicit fallback** is opt-in: an explicit `trap` path or a documented total-result intrinsic requests intentional abort or a total result. Bare `/` and `%` never silently choose a fallback value.
  For example, `when divisor == 0 { trap; };` discharges the obligation for the following division; a `when divisor != 0 { ... }` block discharges it inside the block.
- **Float** division by zero yields IEEE-754's defined results: `±infinity` for a nonzero dividend and `NaN` for `0.0 / 0.0`. It is not an error and there is no runtime check. The check is not merely a few instructions: a compare, branch and trap block between every division is a branch target inside the loop body, which keeps the loop from being vectorised at all. Measured on `nbody_newton`: with the check, 118 scalar and 1 vector division in 1464 instructions; without it, 22 scalar and 25 vector (four-lane) divisions in 669.

A program that requires a finite result says so: `IsFinite#` / `IsNaN#` test the value, and a contract asserting finiteness is a fact the compiler may consume when optimising. A float result that becomes `NaN` is a value to be checked where the author cares, never a trap inside every division.

**The `seq` contract (2026-11-08).** `seq` asserts that the **declared order is part of the observable semantics**:

- On a **declaration** (`seq struct`, `seq let` array): the layout follows declaration order — struct fields in written order; an array laid out sequentially (element `i` at offset `i · sizeof(elem)`), with the compiler's layout optimizations (16-byte array alignment, vec4/pair retyping) disabled for it. Layout pinning is an assertion the compiler checks and honors; it exists because layout is observable across FFI/raw-storage boundaries.
- On a **loop** (`seq foreach`): iteration 0's observable effects happen before iteration 1's; the compiler must not reorder, overlap, or parallelize iterations in any way that changes that order (FFI/I/O call order, overlapping writes, ordered accumulation, `break` semantics).

Suppressing vectorization/parallelization is a **consequence**, never the purpose: if the compiler can prove the loop's order unobservable, a `seq` declaration is redundant and is diagnosed when that proof is available. `seq` is a strategy keyword like the others — it may never make code faster, and requiring it to win is a failing default. It is distinct from the numeric ambiguity pair (§2.4): `exact` constrains the numeric *result*, `approx` permits rounding, `seq` constrains the *order of effects* (it also pins float accumulation order, so a `seq` float fold is not reassociated).

**Intrinsics and fundamentals** — `Sqrt#`, `Mmap#`, `SubgroupFAdd#`, … and the fundamental types of §2.1. They name hardware machinery, not behaviour or ambiguity. Author-facing access to one is legitimate only for a *required hardware semantics* or as a *retirement-gated derivation gap* — never as a speed lever.

**The observability razor.** A keyword is legitimate if and only if removing it changes observable behaviour. Speed is never the argument — at most a consequence. A keyword whose removal preserves all observable behaviour is a performance hint in disguise: fix the default, never keyword it. A new keyword solely to recover an optimization already justified by contracts is redundant. A checked assertion may restate a derived property to constrain future implementations (§2.5).

**The ambiguity resolution rule.** The compiler never resolves an ambiguity silently.

- *Benign* (a defensible default exists): the compiler picks the default and **warns**, disclosing the pick and the keyword that would override it.
- *Material* (no defensible default, or the wrong pick is unsound — a race, a use-after-free, an observing reorder): the compiler **errors**, demanding the decision.

Severity is soundness, not taste. The concurrency classification of §12 is the material arm made law: an unclassified eligible pair is a compile error.

**The admission process (the freeze policy).** Every author-surface keyword is permanent cost; the frozen surface is the **minimal closure set** — removals after a freeze are expensive, additions are cheap. A new keyword or shape modifier is admitted only with all of:

1. a **filed derivation gap** — a coverage-ledger entry naming the derivation that fails without it;
2. a **taxonomy category** from the three above — never pure speed;
3. a **disclosure marker** (§4.3) where the behaviour is compiler-known.

Below any keyword sits the escape ladder: shape-level modifiers where the surface declares them; body-level arithmetic through the same proofs; instruction-level `Asm#` with `asm-lowering.dbvl` data rows; module-level `###` configuration. **One rulebook for every surface** — a web keyword is admitted by the same process as a GPU one.

> **2026-10-04 (D31 freeze, GPU surface).** The derivation owns bank-conflict-free layout, vectorization, and unrolling: `fragment`, `swizzle`, `unroll`, and `vector` are **dropped** from the author surface (the shape-modifier vocabulary is now `tile`, `stage`); `irr`, `persistent node`, and `split<N>` are **deferred** until a filed need. The full keep/drop/defer record and the admission decisions: `docs/architecture/gpu-syntax-decision-record.md` (D31). The reasoning record behind the three categories and the razor: `docs/architecture/keyword-taxonomy.md`.

### 2.5 Semantic transparency and declarations of intent

Infer properties established by bindings, operations, contracts and observable behavior. A programmer may state a derivable property to constrain an interface or protect it against future changes. Verify it wherever its implementation is visible. Repeating an established fact grants no extra optimization rights. Expose relevant semantic facts, physical decisions and their evidence through descriptors, diagnostics or explanations.

When intent determines otherwise ambiguous observable behavior, require the applicable declaration. For equivalent representations select an efficient correct realization automatically. In particular, a safe copy can resolve a representation choice (§2.1) but cannot decide whether a foreign callee takes ownership. Preserve every pinned property. Inspecting the result must never silently introduce a pin.

**Staged evidence requirements.** Preserve declaration identities, value versions, path conditions, origins and trust dependencies. Distinguish a declared obligation, a proven fact, an explicitly assumed premise, a refutation and an unknown. A conditional fact is usable only under its established condition. Preserve assumption dependencies even after deriving consequences. A recursive chain of promises cannot prove itself. Recheck facts after writes, alias changes, control-flow joins, suspension and lowering. A loop entry fact must hold on carried paths before it can justify an optimization on every iteration.

### 2.6 Policy annotations (staged)

A policy directs compilation. A preference ranks legal alternatives, a
requirement adds an acceptance condition, a reporting request selects
evidence and an explicit interface request selects a checked external
boundary. The [design and examples](../docs/architecture/policy-annotations.md)
illustrate the distinction. The full surface remains staged. The native subset is described in §4.5. Example names are user vocabulary and carry no built-in meaning.

A policy must preserve observable Briev behavior, contracts, ownership,
termination, arithmetic, required diagnostics, reactor classification,
strategy constraints and representation freedom (§2.1). It cannot settle
an ambiguity requiring programmer intent. It cannot grant an assumption,
suppress a proof, relax a mandatory check or select an implementation
mechanism. This prohibition includes forced vectorization, inlining,
unrolling, target dispatch, storage placement and implicit strategy
keywords, even through aliases, combinations and providers.

Preferences may rank size, throughput, latency, reproducibility or runtime
variability. A preference for predictability grants no guarantee of timing,
execution order, address stability or layout. A policy-free program must
retain the efficient default under its existing constraints. A policy
cannot be required to recover a generally superior implementation.

A requirement such as a resource upper bound must declare its quantity,
unit, measurement scope, target assumptions and required evidence. Include
reachable work, generated helpers and concurrent lifetimes where the scope
requires them. Distinguish logical effects from physical allocation after
lowering. Insufficient evidence, refutation or exhausted search cannot
satisfy a mandatory requirement. A proof budget controls effort. The
request itself confers no fact on a caller. Actual evidence remains
subject to §2.5. Recheck affected obligations after specialization and
lowering. A later physical obligation must be discharged before the build
can be reported successful.

A report must not create storage, pin layout or change execution. An
explicit external interface request may select an authorized provider
to generate a compatible entry point, wrapper or header. Check target
support, visibility, symbol identity, calling convention, representability,
ownership and failure behavior. Reject incompatible boundaries. An
interface default over exports cannot silently expose private declarations,
rewrite an existing ABI or impose a type-wide internal layout. An imported
module cannot grant provider privileges. See §§4.5, 7.7, 18.1 and 22.9.

## 3. Source files and target profiles

### 3.1 Base variants

| Extension | Role | Canonical target path |
|---|---|---|
| `.bv` | General Briev — hosted **and** freestanding (triple-driven) | LLVM/native; optional configured offload |
| `.ebv` | Electronics Briev (PCB design, closed-world strict) | Electronics |
| `.abv` | Accelerator Briev | Direct SPIR-V through `rspirv` |
| `.sbv` | Silicon Briev | CIRCT |
| `.rbv` | Rendered Briev | Webstack |
| `.dbv` | Structured Data Briev | Data parser |
| `.dbvl` | Line-oriented Data Briev | Streaming data parser |

`.dbvs`, `.cbv`, `.srbv`, `.sebv`, `.c.bv`, and other compact or legacy variants are not part of the language.

> **2026-09-09 (family realignment).** Embedded Briev is folded into `.bv`:
> the runtime is Briev-native everywhere (§3.4), so freestanding is a target
> configuration, not a source variant. Electronics Briev (`.ebv`) is the
> closed-world strict PCB variant (§3.5). Silicon Briev (`.sbv`) reclaims the
> formerly forbidden `.sbv` extension; Circuit Briev (`.cbv`) is retired.

### 3.2 Dotted profiles

Profiles precede the base extension as separate dotted segments.

```text
main.s.bv
ui.s.rbv
kernel.f.bv
```

#### `.s` — strict verification

`.s` changes acceptance criteria, not runtime semantics or grammar. Strict verification rejects unresolved proof obligations, representation fallbacks, unclassified concurrency, and unresolved lifetime warnings.

Explicitly trusted FFI or protocol axioms are permitted only when:

- trust is visible;
- boundary contracts are complete;
- ownership and effects are declared;
- all mechanically checkable obligations are proven;
- the trust boundary appears in the verification report.

#### Declared authority (`axiom`) — enforcement dial

Every `axiom`-declared site is counted. The strict report renders the full authority ledger regardless of configuration. Outside strict profiles the enforcement dial (`config/axioms.dbv`, `policy`) selects acceptance behavior:

- `allow` — accepted; one info line per site in the warnings stream.
- `warn` — accepted; a prominent warning naming every site rides alongside.
- `deny` — any axiom site is a hard error: prove it or remove the shortcut.

The compiler learns nothing hardcoded about individual axioms. (2026-09-22:
the `lemma_properties` vocabulary is removed with the op-lemma feature — see
§8.8; the axiom facility itself stays.)

#### `.f` — formatted source

`.f` is a strict indentation dialect of the same language.

- Indentation delimits declaration and statement blocks.
- Statement-block braces are forbidden.
- Semicolon terminators are forbidden.
- Literal delimiters retain their normal meanings.
- The layout frontend is token-aware and preserves original source spans.
- `.f` produces the same AST as canonical brace syntax.

For example, the complete formatted script `hello.f.bv` may consist of
`println!("Hello World")` on one line. The equivalent `hello.bv` statement
is `println!("Hello World");`. The `.f` modifier changes layout syntax.
Both forms use the native target's plugin selection and the same script
entry rules (§11).

#### `.b` — bare profile (legacy, optional)

`.b` was historically the marker for bare-metal (embedded) compilation. Since
2026-09-22 it is **optional**: a `bootstrap node` or `bootstrap bad` entry on
a freestanding (non-linux) target triple implies embedded mode automatically
(see §20, machine-entry). `.b` remains an explicit way to request the
embedded codegen profile (static bump heap, no argv capture, bare-metal
`_start`) for a program that is freestanding but has no authored `bootstrap`
entry.

### 3.3 Target capability profiles

Target restrictions are declared in configuration and validated once in the frontend. A backend does not independently invent a source-language subset.

Target-specific sibling modules may coexist. Extensionless imports select the variant configured for the active target. Every sibling variant must satisfy the same exported interface and trait contracts.

### 3.4 Briev-native runtime

The default runtime is Briev-native: the compiler and standard library do not
depend on a C runtime (no `briev_rt.c`, no libc) to build or run any program.
System interaction reaches the OS through:

- the `SysCall#` intrinsic, which emits platform inline asm (`syscall` on
  x86_64, `svc #0` on aarch64);
- compiler-captured process state (`argv`, `environ`); and
- Briev-native standard library wrappers over those primitives.

Foreign C interop remains a **user-facing** feature, never a compiler
dependency. The staged `env system: System;` and `frgn ... from system`
select a registered system linkage provider (§7.6, §19.2). Explicit paths,
`#Link<name>` and GLUE bridges retain their own meanings.

Consequently there is one runtime for every target. Freestanding (bare-metal)
compilation is selected by a freestanding target triple — the same triple
families that gate `halt;` — or a target profile override, not by a source
variant. Hosted and freestanding builds differ only in allocator growth (the
hosted arena may grow via `brk`/`mmap`; the freestanding arena is fixed) and
available platform surface. The language surface is identical.

The runtime model is governed by **expressiveness closure**: the compiler's
chosen optimum must never be more powerful than the language. The
compiler-internal allocator keeps only a bootstrap fallback (what `--no-std`
requires); the allocation *strategy* is owned by the standard library
(`alloc-strategies` config resolves strategy names, and the strategy
functions are ordinary Briev definitions). Likewise, machine-level escape
hatches are ordinary intrinsics: `Asm#` lowers either a named abstract
instruction through per-target config tables or a raw asm template, so no
hardware technique permanently requires a compiler change. Anything the
compiler can do, Briev code can build.

### 3.5 Electronics Briev

Electronics Briev (`.ebv`) applies the Briev philosophy — topology, contracts,
nodal reasoning, compile-time proving — to printed circuit boards. You type
(roughly) the same Briev code as any family; the compiler turns those
declarations into their final shape based on how the intentions map onto the
electronics backend (§3.1 doctrine). Forms are syntax: an `obj`, a `struct`,
and a `cell` all exist in `.ebv` as declaration shapes with no domain
semantics — the electronics-ness lives in the fundamentals, the property
clauses, and the backend mapping.

**The bases are electrical.** There is no `Float` here and no numeric tower:
the fundamentals are physical quantities — `Volt`, `Amp`, `Ohm`, `Farad`,
`Henry`, `Hertz`, `Watt`, `Kelvin` — declared as PARENTLESS types in
`std/electronics.bv` and injected by the prelude. Under the fundamentals
doctrine (§4.3) a parentless declared type self-roots as its own category,
so `Volt` stands exactly where `Float` stands in the software family: no
IEEE semantics, no inheritance, no baggage. Quantities are provenance
values — proven at compile time, never executed.

**Properties, not annotations.** Pins and reference designators are
first-class clauses with identical grammar on every declaration form; the
voltage/power envelope is a type-level `spec` key with an explicit unit:

```briev
type Led {
    pin a;
    pin k;
    reference "D";              // mandatory whenever pins exist (parse-enforced)
    spec Tolerance: 3.6V;       // max volts — a rated decision
};
```

`pin a;` auto-numbers (highest-so-far + 1); `pin p1 = 1;` states the
datasheet number (≥ 1, unique per type). Pins are type-level topology,
never instance-construction fields. `spec Tolerance: any;` DECLARED
unrated — a pin with no envelope at all is an undeclared decision and
violates any net driving it. (`tolerance …;`/`rating …;` clauses are
retired; the parser names the replacement spelling.)

**Pin electrical classes (2026-09-21).** A pin may ascribe a class
fundamental — `pin vbus: Power;` — on either side of the pin number
(`pin p2 = 3: Nc;`). Classes are PARENTLESS TYPES in
`std/electronics.bv` (`Power`, `Ground`, `In`, `Out`, `Io`, `IoOd`,
`Nc`) carrying their facts as `spec` properties: `spec KicadType: "…"`
is the KiCad electrical pin type the backend emits, and
`spec NoConnect: true` marks the intentionally-unconnected class
(exempt from the dangling-pin error). The parser accepts any type name;
analysis resolves the ascription against the declared types and consumes
the properties generically — the compiler knows no class names, and a
new class is a stdlib declaration, not a compiler release.

**Pin arrays (2026-09-21).** `pin gpio[8]: Io;` declares eight pins
named `gpio[0]`…`gpio[7]`, numbered consecutively — the high-water rule
continues past the array, and an explicit number seeds the first
element. Contracts address an element as `inst.gpio[3].voltage`; every
element is an ordinary pin to the netlist, the serialization, and the
emitter (arrays are declaration sugar, expanded by the parser).

**Instance arrays (2026-09-23).** `let r[3]: Resistor = Resistor { value: "10k" };`
declares three instances named `r[0]`…`r[2]`; multi-dimensional forms
(`let m[i:2][j:3]: T = …`) expand row-major with the last index varying
fastest, and an index binder (`[i:2]`) is accepted and discarded —
population decisions belong to generator programs, not declarations.
An array of total length 1 expands to the bare name (`let x[1]` → `x`),
mirroring the pin-array single-element rule; a zero extent is a parse
error; the initializer must be a component literal. Expansion happens
in the parser — netlist, contracts, and the emitter see named ordinary
instances (`r[0]`), never an array type.

**Wildcard element access (2026-09-28).** `[*]` selects *every* element of
an array in an expression — an instance array (`t[*].a.voltage` ranges all
elements of `t`) or a pin array on a concrete instance
(`u2.gpio[*].voltage` ranges every element pin). It is the compact form of
the element-by-element spelling and is resolved by the same eager
expansion (the netlist stays array-blind). `[*]` means *all*; a bounded
range `[lo..hi]` still means *a bound* — the two are distinct selectors.

 **Quantities are bare (2026-09-23).** Spec values that are physics carry
 the unit grammar as notation, never a quoted string: `spec Decouple:
 100n;`, `spec MinCurrent: 2mA;` — scaling prefixes `p n u m k M G`
 (case-sensitive), ASCII base units `V A R F H Hz W K m`, the E-series
 fraction `4k7`, and dimension-checked resolution against the key
 (`spec Decouple: 3.3V` is an error — a Farad key takes a capacitance).
 `Length` (`m`/`mm`/`cm`) is the coordinate dimension. Full-word aliases
 are also quantities — `Volt`, `Amp`, `Ohm`, `Farad`, `Henry`, `Hertz`,
 `Watt`, `Kelvin`, `Metre`/`Meter` — combined with the same prefixes
 (`4.7kOhm`, `20mAmp`). Compact and full-word ASCII forms are equally
 valid (`330R` and `330Ohm`; `20mA` and `20mAmp`). Non-ASCII symbols such
 as `Ω` are not part of the language surface.

 **Component physics parameters (2026-09-24).** A component type declares
 the datasheet channel separately from its BOM label:
 `spec Resistance: R;` (or `Ohm;`) is a dimensioned parameter declaration;
 a type-level `spec Resistance: 4.7kR;` is a default value. An instance
 supplies or overrides it with `let r1: Resistor = Resistor { value:
 "4k7"; spec Resistance: 4.7kR; };`. The `Resistance` key requires an
 explicit ASCII ohm unit — `Ω` and a bare number are errors. Component
 bodies may declare additional PascalCase law parameters in the same way
 (`spec ForwardVoltage: Volt;`, `spec DynamicResistance: R;`); elsewhere
 unknown specs remain errors. `value` is opaque annotation: it is carried
 to the emitted BOM/schematic and is never parsed — a value-only instance
 derives no physics (2026-09-24, plan `2026-09-24-retire-legacy-value-physics`).

 **Component laws (2026-09-24).** A pin-bearing component type states its
 behavior as type-body `when` laws over `.voltage`, `.current`, and its
 spec parameters. Pin current is positive into the pin. The compiler owns
 the fundamental substrate: dimensional algebra (`Ohm == Volt / Amp`),
 quantity normalization, law elaboration, guard enumeration, KCL, and
 deterministic DC solving. A component owns its own constitutive
 equations. Linear DC laws are solved against contract voltage
 boundaries. Guarded linear branches enumerate deterministically; zero
 valid states is an error. Multiple valid states are retained only when
 every guarded-law component in the ambiguous group declares
 `spec Bistable: true;`; otherwise the ambiguity is an error. Every
 contract is checked in every retained state — a bound must never be
 certified by one state while another violates it. The stdlib resistor,
 wire, diode, and LED types are ordinary declarations of this mechanism —
 the compiler knows no component catalog names.

 **Named component modes (2026-09-24).** A component may declare mutually
 exclusive operating states directly — `mode closed { … } mode open { … }`.
 Mode bodies use ordinary component-law equations. Each declared mode is an
 explicit state candidate; `spec Bistable` is not required because there is
 no solver-selected ambiguity. A node precondition selects modes with
 Boolean member sugar — `sw1.closed` or `!sw1.closed`. Node postconditions
 are proved only in states satisfying that node's precondition; tolerance,
 power-rating, and budget checks still apply in every state. An unknown
 mode or a node whose mode predicate matches no solved state is a hard
 error.

 **Law participation states (2026-09-24).** A law-bearing component marked
 `unpop` is solved twice: present, with its laws participating; and absent,
 with its laws and KCL contributions removed and its pins open. Tolerances,
 current bounds, power ratings, and budgets are checked in both states.
 The absent state is not a substitute for the present state.

 **The fab section (2026-09-23).** A `.ebv` may attach a physical-layout
 section — `fab { board 40mm x 20mm; place u1 @ (20mm, 10mm) rot 90; }`
 — declaring the board outline and pinned part positions; everything
 unplaced flows to a deterministic auto-placer. The compiler proves
 containment (off-board = hard error) and clearance (warning) from the
 outline, the footprints (`config/footprints.dbvl`), and the positions,
 and emits a `.kicad_pcb` alongside the schematic. Placement is the only
 author control; routing is compiler machinery (a follow-on).

 **The decoupling convention (2026-09-21; auto-bridging 2026-09-25).** A
 component type stating `spec Decouple: 100n;` requires, per instance, a
 part whose type declares `spec Decoupler: true;` bridging each supply
 pin (`spec Supply: true;` — on the `Power` fundamental) to a return pin
 (`spec Return: true;` — on `Ground`). The rail roles and the decoupler
 property live on stdlib declarations; the checker consumes the property
 interface generically. Return-class pins of populated instances union
 into the board's single return net, and an un-bridged supply net takes
 the next free two-pin decoupler automatically (its return side joins
 the return net, its supply side the supply pin's net — the symmetric
 pick is immaterial). A part with any other connectable-pin count is
 never auto-wired. An un-bridged instance with no free decoupler is a
 hard compile error — the backend refuses any board whose decoupling
 convention is violated.

**Envelope specs (2026-09-25).** The datasheet channel carries
absolute-maximum ratings as unconditional envelopes — checked in every
reachable state, violation = hard error, proof line otherwise:
`spec Tolerance: 3.6V;` (max volts, per pin), `spec Rating: 0.25W;`
(max dissipation, per part), `spec MaxCurrent: 20mA;` (max current, per
pin). Asymmetric parts qualify per pin — `spec Tolerance: in: 24V,
vdd: 3.6V;` — and instance literals override the type default for that
instance (derating): `let d1: Led = Led { ...; spec MaxCurrent: 15mA; };`.
Resolution: instance > type pin row > type uniform. Minimum
requirements are NOT envelopes — they are state-dependent, so they live
in a node's postcondition (`[d1.a.current > 0]`), proven only in the
states the node's guard admits. A stated current bound the solver
cannot attempt is a hard error — bounds are proven or refused, never
vacuous.

**Supply-rail membership (2026-09-25).** A supply pin not on any net
joins a rail through the membership ladder: a `stdnet<>` expectation
filters candidates to rails driven at the row's `spec NetVoltage`; pin
tolerance refutes the rest; a unique survivor is inferred silently. The
two strategy keywords ride the instance declaration (order-free
modifiers, `sync<g>` shape):

```briev
stdnet<VBUS> let j1: UsbMicro = UsbMicro { ... };              // sole supply pin
stdnet<in: VBUS, vout: V3V3> let u1: Ldo = Ldo { ... };        // per-pin
net<div_mid> let x: Divider = Divider { ... };                 // board-local, opaque
```

The registry is ordinary declarations — a type with `spec NetVoltage`
(+ optional `spec KicadLabel`, the emitter spelling). stdlib seeds
`VBUS`, `V5V`, `V3V3`, `V12V`; a board adds house nets by declaring
more, no compiler change. `net<name>` is the board-local form: opaque
to the compiler, bound to a rail only through a physics-forced pin, then
propagated to ambiguous pins with exactly one bound-named candidate.
Names never span two rails; return-class and non-supply pins take no
name; residual ambiguity is a compile error enumerating the candidates.
**Expectations constrain, they never drive** — a rail is born from a
boundary drive or a component law, never from its name.

**Source-pin budgets (2026-09-21).** `budget u1.out <= 250mA;` caps the
derived current draw across the named pin's net. The roll-up is the KCL
boundary sum over the proven part graph — the same derivations that
prove postcondition currents, summed direction-agnostically at the net.
A net with no derived draw passes vacuously (nothing provable flows).
An exceeded budget is a hard compile error.

**Node-body intents (2026-09-21, first slice).** Inside a `node`, two
body fact forms participate in the netlist: `a = b;` where both sides
resolve to pins is a wiring fact, and `inst = true;` is a drive intent —
the instance participates and its wiring must complete. Completion is
deliberately narrow: exactly one open pin on the instance plus exactly
one unconnected drive-capable pin (`spec CanDrive`, declared on the
`Out`/`Io`/`IoOd` fundamentals) wires them with a recorded proof; zero
candidates, several candidates (each named), or several open pins are
hard compile errors — the compiler never chooses silently. Every
intent-established connection carries its provenance (which node, which
intent) in the verification output.

**Conditional wiring through mechanisms (2026-09-21).** `hold cond { …
} through <Name>;` — a single pin voltage-comparison condition plus a
declared switching part synthesizes a conditional connection: the
condition's net drives the part's `Control`-class pin, and its
`Path`-class pins bridge the wired pins. `Control` and `Path` are class
fundamentals in `std/electronics.bv`; any declared type with exactly one
`Control` pin and at least two `Path` pins is a mechanism. `through <Name>`
narrows by type (or instance); no `through` and several qualifying mechanisms
is a hard error naming the candidates. The bridge is recorded as a
conditional edge (closed when the control net's region holds) with full
provenance; the schematic shows the switch as ordinary copper. Copper
cannot be conditional: a non-mechanizable signal-level condition (e.g. a
compound one) is a hard error, never a silent always-connected wire.
A bridge whose pins are already unconditionally connected (same
union-find root before synthesis) is redundant — the switch can never
open them. The compiler emits a hard error naming the unconditional
wiring that defeats the mechanism.

**Mechanism conditions are exact (2026-09-22).** The condition must be a
single pin voltage comparison in the precise shape
`<pin>.voltage == <voltage literal>` (e.g. `u1.gpio0.voltage == 3.3V`).
The pin side must be a `.voltage` access and the non-pin side a voltage
literal. Anything else that resembles a mechanism condition — a bare pin
against a literal (`u1.gpio0 == 3.3V`), a non-literal operand
(`u1.gpio0.voltage == banana`), or a level-name (`u1.gpio0 = high`) —
is a hard error naming the expected shape. The `.voltage` access is what
makes a condition a *voltage* claim; level-name sugar (`x = high`, `spec
DefaultLevel`) is deferred — see the hardware-dialect-gaps ledger.

**Nets are named by what they are (2026-09-22).** There is no net-naming
syntax — the compiler derives labels from physics. A net touching a
`Return`-class pin is `GND`; a net with a derived drive voltage is
`V{volts}`; everything else is a structural `N#`. Values come from the
`let` literal (never a store statement). `bind`/`store`/`net <name>:`
were retracted on review: they asserted facts the compiler already
derives — see the hardware-dialect-gaps ledger.

**`open` — author-expressed disconnection (2026-09-22, D16 p3b).** Inside
a node body, `open a.pin, b.pin;` declares that the two pins must NOT be
connected: they would interact if connected, but the wire is open; analyse
them as separate nets. This is a negative constraint the netlist (the
transitive closure of positive wiring facts) can never infer. If any
wiring fact or mechanism bridge would tie them, the compiler emits a hard
error naming both the `open` fact and the connecting fact — the
complement of the mechanism redundancy gate. `open` is a contextual
keyword in node-body position; it shadows same-named functions there
(rename such an `open()` action, e.g. to `release()`).

**Unpopulated parts and intentional shorts (2026-09-22, plan
2026-09-22-electronics-participation-and-when-law).** A declared instance
is populated by default (it lands on the board and in the BOM). Two
top-level facts express participation choices:

- `unpop <inst>;` — the part is absent from the BOM (`in_bom no`), but the
  design is verified in BOTH configurations: present (the part conducts as
  its type declares) and absent (its pins are open, exempt from the
  dangling-pin error). This is a *hypothesis*: the only reason to declare
  absence is to pin the claim that the board holds either way. The compiler
  enumerates the 2ⁿ state space up to a bound (default ≤ 4 unpop parts);
  beyond it, the compile refuses with "split or document" rather than
  silently checking a subset. `unpop` cannot exempt a part the design
  requires (e.g. a `spec Decouple` obligation): the absent state fails.
  A jumper is an unpop'd `Wire` — `type Wire { pin a; pin b; reference
  "W"; };` in `std/electronics.bv` — whose present state shorts `a<->b`.
- `shortcircuit unpop <inst>: <Type>;` — the author acknowledges that
  populating this part shorts its net: the shorted-supply error for that
  part's present state is suppressed and recorded as proven-and-acknowledged.
  `shortcircuit` on a populated part emits a warning with a suggest-`unpop`
  hint. (A future `sacrificial` + melting-point declaration will suppress
  that warning for a part proven to fail first — deferred, thermal model
  pending, see the hardware-dialect-gaps ledger.)

**The static `hold` law (2026-09-22; renamed from `when` 2026-11-09).**
`hold G { F₁; …; Fₙ }` declares `G ⟹ F₁ ∧ … ∧ Fₙ`, and the compiler must
make it so. One keyword, one load: `hold` states that facts hold by
obligation; `when` remains the runtime guard (execute the body when the
condition holds).

- Inside a `defn` / `node` / `txn` body, `when` is guarded/reactive
  behavior — unchanged. A `hold` fact body is legal on the electronics
  surface (a conditional netlist fact / mechanism region); the software
  pipeline rejects it, because laws live at top level or in `obj`/`type`
  bodies.
- At top level, or in an `obj`/`type` body, `hold` is a **static forced
  fact**: the compiler propagates the consequence (derives it downstream —
  into the netlist's voltage/current/power proofs for electronics, into
  proof obligations for software) and verifies consistency — anything that
  contradicts an in-force fact under a satisfiable guard is a compile error.
  Electronics laws propagate and verify facts without adding physical parts.
  The software assignment form also declares the logical update that
  establishes the fact (§9.4.2).
  Top-level facts are program-global; obj/type facts are scoped to the
  declaration and inherited per instance.

```briev
// electronics — a conditional drive (type-body law)
type Regulator { pin vin: Power; pin vout: Power; pin gnd: Ground;
    hold vin.voltage >= 5V { vout.voltage = 3.3V; } }
// software — a conditional member fact (obj-body law)
obj Sensor { hold temperature > 100 { thermal_alarm = true; } }
// top-level — a free-standing forced fact
hold usb_attached { j1.vbus.voltage = 5.0V; }
// lifecycle — termination under a condition
let n: Int = 0;
hold n == 1 { endprogram; }
```

**ERC: contention and wired-AND (2026-09-22, D6/D12).** A net with TWO
drive-capable pins is contention — a short — UNLESS every drive-capable
member declares `spec WiredAnd: true` (open-drain wired-AND: released =
high-Z, so multiple `IoOd` pins may share a net; `Io`/`Out` may not). An
acknowledged `shortcircuit unpop …` net is exempt. Property-driven: the
compiler reads `spec WiredAnd`, never a class name.

**Mechanisms may be relays (2026-09-22).** A bridge mechanism has one
Control pin (a gate/FET) OR TWO (a relay coil — one element across both
coil pins). `hold cond { … } through Type;` synthesizes: the condition net
drives every control pin; the Path pins bridge the wired pins. A relay is
just a type with two `Control` + two `Path` pins. (`through` — the
mechanism-strategy keyword; it replaced `thru` on 2026-11-09. `via` is the
PCB layer-hole term and is reserved for that meaning.)

**Whole-bus equality (2026-09-22).** A range-indexed pin equality in a
precondition expands element-wise: `u2.gpio[0..=3].voltage ==
u3.data[0..=3].voltage` unions each element pair. Half-open `[0..3]` is
three elements; inclusive `[0..=3]` is four. A length mismatch or an
empty/reversed range is a hard error — the buses must agree element-wise.

**Wildcard wiring (2026-09-28).** A `[*]` pin access in a precondition
equality expands to every element, with two rules:
- `scalar == wildcard` is a **broadcast** — the scalar pin joins *every*
  expanded element on one net. `j1.p1.voltage == t[*].a.voltage` puts the
  connector pin and all 512 `t` `a`-pins on a single node. This is the
  rail-to-bank form.
- `wildcard == wildcard` is **element-wise** (paired by flattened index,
  like the range form); the two sides must have the same element count.
- `[*]` spans an instance array (`t[*].a.voltage`, any dimensionality) or
  a pin array (`u2.gpio[*].voltage`). Expansion order is declaration
  (row-major) order — the E1 rule.

**Contracts are the wiring and the physics.** There is no connection
operator. Preconditions state topology — a `==` between two pin accesses
puts both pins on the same electrical node; the netlist is the transitive
closure (union-find). A `==` against a literal drives the net at that
level; disagreeing drives on one net are a shorted supply. Nets have no
author names — the emitter labels them from physics (a `Return`-class net
is `GND`, a driven supply net `V{volts}`, else `N#`). Postconditions
state physics — and the compiler PROVES them: through a two-pin part with
a numeric value, I = V / R is derived at compile time and the derived
current is checked against the stated bound.

Physics literals carry ASCII unit suffixes: `3.3V` (volts), `20mA`
(→ 0.02 A), `330R` (ohms), plus `A`, `F`, `H`, `Hz`, `W`, `K`. Full-word
aliases (`3.3Volt`, `20mAmp`, `330Ohm`) are equally valid. A suffixed
literal is the value; the suffix selects the conversion (`mA` divides by
1000). Bare numerics stay valid everywhere a suffixed form is.

```briev
txn powered
    [j1.p1.voltage == r1.a.voltage
     && r1.b.voltage == d1.a.voltage
     && d1.k.voltage == j1.p2.voltage
     && j1.p1.voltage == 3.3V
     && j1.p2.voltage == 0V]
    [d1.a.current > 0.0 && d1.a.current <= 20mA];
```

A semicolon ends a bodyless board contract. On the electronics surface a
bodyless `txn` is a proof-only declaration: it names the circuit and asks
the solver to discharge its postcondition without introducing an executable
body or an unfired-callable warning. Read the first bracket as three
connections and two supply voltages. The second bracket asks the solver to
check the LED current. The component laws in
[the complete LED example](../examples/electronics/led_blinker.ebv)
model a 1.8 V forward drop and 10 Ω dynamic resistance. The powered
current is (3.3 − 1.8) / (330 + 10) A ≈ 4.4 mA. Lowering the upper
bound to 1 mA makes the build fail.

**Power ratings.** `spec Rating: 0.25W;` declares the watts a part may
dissipate (`spec Rating: any;` declares it unrated on purpose). Every
valued two-pin part with both endpoints voltage-classed has a PROVEN
dissipation P = V × I: above the rating is a violation; a
proven-dissipating part with no rating spec is an undeclared decision;
within the rating records a proof fact.
A part with an unclassed endpoint has no proven drop — nothing is forced.
A component-law part with a complete operating point is power-proven from
`P = Σ pin_voltage × pin_current`; a missing pin quantity proves no total
dissipation and forces nothing.
Precedence: conjoined obligations use `==` (single `=` binds loosest, §4).
A dangling pin — declared but on no net — is a compile error naming the
pin. Compilation emits a KiCad 7 schematic; the backend refuses any board
that is incomplete or electrically violated.

**Hierarchical sheet emission (2026-09-28).** A board of at most
`BANK_SIZE` (64) components emits a single sheet. A larger board emits a
master sheet plus one self-contained child per bank: each child carries its
own symbol library, instances, and sheet table, and a net touching more than
one bank is emitted as a `global_label` at each in-bank pin (rail nets
included — `V3.3`/`GND` are ordinary nets). The master references every
child and places no instances. Emission is deterministic (sorted iteration,
fixed geometry, UUID-v5), so two builds of the same source are
byte-identical. The single-sheet output for a small board is byte-identical
to the pre-hierarchy emitter (regression guard).

> **2026-09-21 (intent synthesis — PLANNED, non-normative).** The `.ebv`
> surface is being extended toward intent-based synthesis: the author
> declares behaviors and invariants over `volatile` component pins
> (`node name [guard] { drive-maps }`), and the compiler infers both the
> wiring (net membership) and the physics. Planned constructs — `spec`
> datasheet-fact clauses on component types, pin arrays, population facts
> (`populated = false`), `chain`/`into` sequencing sugar, and
> ambiguity-lifting modifiers — are inventoried with full semantics in
> `docs/plans/2026-09-21-intent-synthesis-node-semantics.md`. Grammar is
> unfrozen pending implementation; this section documents the current
> surface only. (Pin electrical classes left this list 2026-09-21: they
> are implemented — see above. `chain`/`into` left this list 2026-09-22:
> implemented in the core — see §11.4.2.)

### 3.6 The stretch-graded surface register

One language, surface vocabulary allowed. Three things are shared and **never fork**:

1. the grammar *forms* — `node`/`txn [pre][post]`, `{}` = grouping, `<>` = compile-time specialization, `[]` = bound, `let`/`const`, contracts (§5, §10);
2. the semantic core — the reactor, contracts and proofs, derivation-not-recognition (§2);
3. the rules governing new names — the three-category taxonomy and the admission process (§2.4).

Surface-owned vocabulary may mean nothing elsewhere (`.abv` `scope<…>`/`shared`/`Tensor<…>`; `.rbv` `render`). The register grades every execution surface by its relation to the core:

| Surface | Relation to the core | Tier | Core concepts it redefines |
|---|---|---|---|
| `.bv` | the core itself — hosted and freestanding | — | none |
| `.abv` | projection: same reactor and contracts; the backend lowers to GPU kernels | A | none |
| `.rbv` | core + presentation layer through the declared `.rbv`→`.bv` edge | A | none |
| `.ebv` | **execution-model stretch** | B | **entry** (machine entry = authored reset; `node @ vector` = machine-vectored), **time** (reactor time becomes hardware time), **state** (MMIO `@addr`, register shims, wake sets) |
| `.sbv` | **backend-is-synthesis stretch** | B | **backend** (lowering = hardware; timing/placement semantics have no `.bv` analogue) |

`.dbv`/`.dbvl` are data formats, not execution surfaces, and carry no stretch.

**Checkability rules** (the conformance test for "one language"):

1. every name is locatable to its surface — the file surface or a disclosure marker (`#` for intrinsics);
2. surface names never alter core semantics: stripping the surface-specific parts of any program leaves valid `.bv` (the declared `.rbv`→`.bv` edge already guarantees this for `.rbv`);
3. new names go through the one admission process of §2.4;
4. this SPEC is organized core → projections, and the conformance sweep typechecks every active surface under one grammar (§23).

**Tier B admissibility.** Tier B surface semantics are admissible only as *required semantics from the hardware's own model* — MMIO touching the register *is* the program; machine-vectored entry *is* the machine's reset reality. Same rulebook, different license class: never speed, never convenience. A Tier B surface requires its own decision record before any freeze claim touches it.

> **2026-10-05 (Phase 0.5 register).** Source of the invariant and grading: the three-surfaces umbrella plan (`docs/plans/2026-10-04-three-surfaces-functional.md`, "The language invariant"). `.ebv` execution-model semantics: §3.5, §12, `docs/architecture/machine-entry.md`. `.sbv` synthesis: §3.1 and `docs/architecture/backend-contracts.md`.

## 4. Lexical conventions

### 4.1 Keywords and identifiers

Keywords are lowercase and case-sensitive. Wrong spelling or casing of compiler-known vocabulary is an error with a suggested correction.

Compiler-known hashwords, intrinsics, and syntactic operation identities also require exact spelling. Every compiler-known keyword belongs to exactly one of the three categories of §2.4, and new vocabulary is admitted only through that process.

User-declared casing is advisory:

- `PascalCase`: types, traits, structs, enums, objs, cells, protocol variants, and operation identities;
- `snake_case`: functions, fields, nodes, variables, macros and user-defined policies (§4.5);
- `PascalCase#`: intrinsics.

Violations for user-defined names produce informational diagnostics or warnings, not errors.

**Reserved identifiers.** The following words cannot be user-declared names:
`accel`, `atomic`, `beginprogram`, `coll`, `halt`, `out`, `pack`, `pvt`,
`sed`, `seq`, `spawn`, `trap`, `union`, and `vol`. Using one where a name is
required reports the same reserved-keyword diagnostic: what the word means,
that it cannot name a declaration, and the rename fix. `sed` and `pvt` are
reserved for future file- and struct-private visibility contracts.

`spec` and `reg` are contextual keywords, not reserved identifiers. `spec`
introduces a physical-layout or component-metadata clause inside a declaration
body (`spec Bits: 32;`), while `reg` is a `let`-array lowering modifier
(`reg let values: Int[4]`). Both remain valid field, local, and parameter
names where the grammar unambiguously expects an identifier (`spec: Int;` is a
field, not metadata). The complete machine-readable keyword set and status
values are available through `brievc vocab`.

### 4.2 Comments

```briev
// line comment
/* block comment */
/// declaration documentation
//! module documentation
```

### 4.3 Sigils

| Form | Meaning |
|---|---|
| `#name`, `#name(...)` | Declaration policy, staged (§4.5). |
| `#!name`, `#!name(...)` | Root or module policy default, staged (§§4.5, 7.7). |
| `#Link<name>` | explicit linker dependency. Environment namespaces use `env` (§7.6). `#Web` stays retired and §19.2 records the transition from `#System`. |
| `Intrinsic#` | Compiler-known operations use PascalCase followed by `#` and a call, for example `ClockMonotonicNs#()`. They need no source declaration or environment registration. |
| `$name` | compile-time-only declaration/binding |
| `name!(...)` | explicit compile-time expansion |
| `$(Stage)` | staged compile-time execution |
| `value::Field`, `::Field` | frame or descriptor access (§17), including staged semantic and physical properties. Omission selects the enclosing callable. |

Identifier sigils using `#` are limited to recognized prefix hashwords, the terminal intrinsic suffix and the staged policy positions in §4.5. Embedded forms such as `foo#bar` are invalid.

> **2026-09-11 (fundamentals doctrine):** the category hashwords
> (`#Float`, `#Int`, `#String`, …) are RETIRED. The fundamental name is
> both the base type and the protocol: write `Float` as a type, parent,
> protocol category, and op parameter; write `Float<Posit>` for a
> protocol variant. A `#Float`-style spelling in a type position is a
> compile error naming the fix.

Prefix `!value` is Boolean negation. Postfix callable `!` is compile-time expansion. Runtime keyword-bang forms do not exist.

### 4.4 Removed lexical forms

The following are not Briev syntax:

- `rstruct`, `uni`, `like`, `is`, `prop`, `sig`, `state`, `meld`, `syscall`;
- `term!`, `trg!`, `cell!`, `sync!`, `frgn!`, `frgn?`, `frgn?!`, `syscall!`;
- `Ptr!`, `<:`, `:>`, `|>`, `++`;
- legacy pragma/attribute forms `#[`, `#![`, `#pragma`, `#!pragma`, `#?` and bare `#!` (the staged `#!name` form requires a policy identifier);
- `Ok`, `Err`, `Some`, and `None` as reserved tokens;
- adjacent tagged literals such as `sql"..."`;
- `@`-quoted raw literals;
- import aliases using `as`;
- explicit `[true][true]` contracts.

The standalone `.bad` script dialect defines its own scalar pipeline
operator `|>` in §20.1. This exception does not change core Briev.

### 4.5 Policy annotation syntax (staged)

**Implemented subset.** The [native frontend](../docs/architecture/policy-annotations.md#try-a-verification-policy)
accepts zero-argument DBV contract policies on top-level `defn`, `txn`
and `node` declarations, including exports. A local policy on a top-level `cell` or `obj`
covers its definitions and transactions, including nodes and object
operator bodies. The declaration must have a callable member. For example,
`#strict obj Gauge { defn read() -> Int { term 1; }; };` checks the
member when the registry defines `strict`. Sibling declarations retain
their own policies. Header defaults propagate
through resolved source imports to callable bodies. Only mandatory
`verification.contract_gate = deny` is supported. It strengthens the
existing call-precondition and explicit check gate. The general grammar
below also describes planned capabilities.

```text
header-policy      ::= "#!" policy-name arguments?
declaration-policy ::= "#" policy-name arguments?
arguments          ::= "(" (argument ("," argument)*)? ")"
argument           ::= compile-time-expression | registered-category
policy-name        ::= identifier
```

The sigil and name are contiguous. Policy identifiers are case-sensitive.
The advisory style is `snake_case`. A spelling such as `camelCase` is legal.
Existing hashwords, reserved markers, the removed pragma spellings and
intrinsic names retain their meanings. No policy can redefine them.
A registered category is a symbolic argument only where the parameter
schema requests one. Other arguments follow ordinary compile-time
expression and constant rules (§18.1).

Header policies precede ordinary imports and declarations in a compilation
unit. Local policies precede the declaration they govern, including any
modifiers. Neither annotation takes a terminating semicolon. Multiple
annotations can be stacked. A local annotation applies to exactly the next
declaration. It cannot float across a scope boundary. A header may refer
to a policy resolved from the unit's declarations or imports where this
introduces no dependency cycle.

```briev
#!predictable
#!compact

#throughput
#proof_budget(1024 * 4)
defn decode(x: Int) -> Int {
    x * 2
}
```

All declaration kinds admit the prefix, including imports, types, members,
bindings, constants, fields, functions, nodes and compile-time declarations.
Check each policy against the actual declaration kind, target and applicable
consumer. Defaults govern eligible descendants. A binding annotation covers
the declared binding, including an array binding. An enclosing declaration
can supply defaults to its members. Expressions and ordinary statements
do not acquire a general annotation position. Reject misplaced, dangling,
unknown, ambiguous, unsupported and inapplicable annotations. An unknown
name cannot be ignored.

## 5. Delimiters and arrows

### 5.1 Delimiter load

- `<>`: compile-time specialization, protocol variants, target specialization, and synchronization groups.
- `()`: application, binding, parameters, and construction.
- `[]`: containment, bounds, indexing, contracts, guards, and slicing.
- `{}`: grouping and definitions.

Generic application uses `<...>` only. Square-bracket generic aliases are invalid.

### 5.2 Arrow load

- `->`: result/output flow and directional declarations.
- `<-`: transfer/insertion/extraction behavior.
- `~<-`: destructive transfer/extraction.
- `=>`: match-arm and associative-literal mapping.

`<:` and `:>` do not exist.

### 5.3 Body termination

`}` and `};` are equivalent terminators. Every body in the language — a
statement body (`when`, `hold`, `foreach`, `sync`, `defer`, `mutex`, a bare
block) and an item body (`defn`, `txn`, `node`, `type`, `init`, `test`,
`stage`, `mode`, `hold` law, `render`, `fab` …) — closes with `}`. The `;`
that may follow it is a **redundant but accepted separator**: it parses to
nothing, and no analysis or codegen path may distinguish the two spellings.

```briev
defn twice(n: Int) -> Int [n >= 0][term >= 0] { term n + n; }
defn twice(n: Int) -> Int [n >= 0][term >= 0] { term n + n; };
when ready { flush(); }
when ready { flush(); };
```

Both forms above are the same program. The reason `}` alone is sufficient: a
closing brace cannot be continued by anything that belongs to the construct,
so there is no parse to disambiguate. The rule is symmetric — a construct
must never accept one spelling and reject the other, and no warning attaches
to either.

The `;` remains **required** where a `}` is not the terminator: an
expression statement (`x = 1;`), a `let`/`const`/`init` value form
(`let x: Int = 1;`), a declaration with no body (`trg a @ b;`), and an
`expect` statement. Those constructs have no brace to delimit them, so the
separator is their only ending.

Match arms carry their own rule (§11.3): an arm ends with `,` or `;`, and the
final arm may omit both.

## 6. Grammar overview

The grammar below is normative at the structural level. Expression precedence is defined in §15.

```ebnf
program          ::= item*

item             ::= import_decl
                   | env_decl
                   | export_import_decl
                   | export_decl
                   | const_decl
                   | let_decl
                   | init_decl
                   | type_decl
                   | trait_decl
                   | proto_decl
                   | struct_decl
                   | enum_decl
                   | impl_decl
                   | obj_decl
                   | cell_decl
                   | defn_decl
                   | txn_decl
                   | node_decl
                   | frgn_decl
                   | asm_decl
                   | trigger_decl
                   | render_decl
                   | test_decl
                   | compile_time_item

identifier       ::= user_identifier
path             ::= string_literal | "<" path_component ("/" path_component)* ">"
```

## 7. Modules and imports

### 7.1 Path model

```briev
import "./local/path.bv";
import <std/collections>;
```

- Quoted paths are exact or project-relative.
- Angle-bracket paths resolve through ordered roots declared by compiler/target configuration.
- Package registries are configured roots, not a separate source-language import category.
- Resolution is deterministic and records the resolved path.

Extension search (2026-09-26, interop Wave 1 C2):

- An extension-less specifier searches `.bv` then `.ebv` — a module is found as an electronics module when no `.bv` sibling exists. `.abv`, `.sbv`, and `.rbv` are NOT implicit candidates.
- An explicit known code extension (`.bv`, `.ebv`, `.rbv`, `.abv`, `.sbv`) searches ONLY that extension.
- The not-found diagnostic names exactly the extensions it searched, and says what to do (house style: what/why/fix).
- Data dialects (`.dbv`, `.dbvl`) and asset files (`.css`, `.svg`) are not code imports; the diagnostic detects a data file and gives the explicit-data-import fix.

### 7.2 Aliases and selective imports

`as` is reserved for semantic conversion. Import aliases use local-to-source `:` binding.

```briev
import collections: <std/collections>;
import { LocalName: ExportedName, OtherName } from "./module.bv";
```

Explicitly selected import names are the importer's public surface. Conflicting
public imports are errors and must be resolved with a selective rename or an
identical definition. A selective alias changes only the imported binding: it
never renames, retypes, or shadows a same-origin declaration that was not
aliased, and two different originals bound to one local name are a conflict.
Import order never changes meaning.

A module's unrequested dependency closure is private to that module. When a
selected function or transaction calls a helper that was not selected by the
importer, the helper receives a module-local identity rather than occupying
the importer's public namespace. Identically named private helpers from two
modules therefore coexist; each caller reaches its own helper, and two
callers that pull the same origin declaration share that declaration. Local
bindings and type parameters shadow a module-level name and are never rewritten.

There is no overloading in the public namespace: one declaration per imported
name, across modules as well as within one. Two public definitions of the same
name with different signatures in one scope is a conflict, resolvable the same
way as above.

Glob imports are invalid.

A root `.rbv` page can select a graphics entry from a relative literal
`.abv` path using the same selective import syntax. See §9.9.6 for its
WebGL2 host projection.

An import alias names an instance-shaped module's projected interface.
Access through it uses ordinary member syntax. Instance-shaped modules
require an alias. There is no separate qualified-access operator.

```briev
import gpu: "./kernel.abv";
```

A native `.bv` caller invokes the accelerated reactor as
`gpu.run(&input, &output)`, supplying its eligible buffers in declaration
order. The method takes typed addresses of concrete one-dimensional
arrays. The element representation and count must match the module's
interface. Signed 64-bit and 32-bit floating-point elements project to
`Int` and `Float32`; unsigned 8-bit elements (`UInt8` or `Bit<8>`) project
to the stdlib `Byte` alias; signed 8-bit elements project to `Int8`. A
byte-typed accelerator import makes the `Byte` alias available to the host.
The exact element count and byte length are preserved with no implicit
padding. A buffer used
in both directions appears once. Accelerator state and nodes stay within
the imported reactor.

The call returns `0` on success and an integer status on failure. Each
call starts with fresh reactor state and publishes output arrays only
after successful completion. Distinct output buffers must be disjoint.
Values passed into the reactor must satisfy its source contracts. This
interface currently supports one accelerated module per x86-64 Linux
executable and a buffer-backed schedule with known writes.

For a resident chain, `gpu.prepare()` returns a positive session token or
a negative failure status. The preparing thread owns the session until
`gpu.close(session)`. Only one session may be active. For each eligible
input, `gpu.upload_<name>(session, &array)` copies the declared array from
the caller. `gpu.execute(session)` starts the scheduler from its initial
scalars and preserves device arrays across executions. A successful
execution makes each output available through
`gpu.read_<name>(session, &array)`. Uploading an input requires another
execution before reading. Upload, execute, read and close return zero on
success. A failed read leaves the caller's array unchanged.

### 7.3 Visibility and re-export

Ordinary imports are private to the importing module.

```briev
export import { PublicName } from "./internal.bv";
```

`export import` is the only re-export form. `export txn` is the explicit module
controller annotation; see §21.3 for the per-private-state controller
uniqueness rule.

### 7.4 Import graph

Diamond dependencies are valid. Genuine import cycles are compile-time errors. Shared declarations must move to an acyclic interface module.

### 7.5 Per-module dialect semantics (2026-09-26, interop Wave 1 C3)

An imported module runs its own dialect's Parsed-stage prelude, not the root file's:

- A module of dialect K is resolved with K's prelude (`config/targets.dbvl` row), so an `.ebv` module gets the electronics prelude (its `Import$("std/electronics.bv")` anchor resolves) and a `.bv` module gets the native prelude. The root file's prelude choice does not apply to imported modules.
- A `.rbv` module contributes only its Briev remainder to the importing program; its markup, style, and view stay with the view pipeline (the `.rbv` → `.bv` declared edge, §21 / interop plan).
- A module's profile flags (strict/bare/formatted) are read from the module's own path for provenance; per-module profile enforcement is per-feature, not a global gate.
- Stdlib (`std/…`) specifiers skip the module prelude — stdlib files are the prelude's CONTENT, not its consumer; running the prelude on them would self-cycle.

Provenance: every item in the resolved program carries its module of origin (the root's items have none). The origin is used for the cross-module collision gate (§7.2) and is recorded for reproducibility.

### 7.6 Environment namespaces (staged)

`env` imports an explicitly registered compilation environment namespace. Its left operand binds a local identifier. Its right operand names the registration in §22.8. The keyword discloses compiler-mediated resolution at the binding site. The local spelling carries no special meaning.

```ebnf
env_decl          ::= "env" identifier ":" identifier ";"
provider_bindings ::= "{" provider_binding ("," provider_binding)* "}"
provider_binding  ::= identifier ":" identifier
```

```briev
env clock: Clock;
env os: System;

let started = clock.now();
frgn getpid() -> Int from os;
```

These fragments assume suitable providers on the selected target. A member such as `clock.now()` is an ordinary operation of the selected interface. `env timer: Clock;` gives the same requirement a different local name. Neither the alias nor the namespace name triggers a built-in operation. The compiler implements resolution and capability checks. A project may register a new interface and ordinary Briev provider without compiler source changes.

`env` is contextual in declaration position. Preserve existing ordinary identifiers and `import <env>;`. Reading process environment variables, importing a fixed module, binding foreign symbols and invoking an intrinsic remain distinct operations. No `intrinsic obj` or `intrinsic defn` declaration is introduced. `::System` is not an implicit namespace import. Compiler-supplied capabilities must have explicit registration and provenance (§22.8). No function named `main` has a privileged role.

Ordinary imports, environment bindings and foreign declarations serve different purposes. The intrinsic needs none of them.

```briev
import math: "./math.bv";
env timer: Clock;
env platform: System;
frgn getpid() -> Int from platform;
```

For example, a clock provider may implement its operation using `ClockMonotonicNs#()`. The intrinsic remains available under its existing target rules regardless of the name of the selected provider.

#### 7.6.1 Composition and substitution

A module import may append a provider binding block before its semicolon. Without a block, resolve the imported instance's declared requirements through its environment. With a block, each left name identifies an exposed `env` binding of that instance and each right name resolves in the importing context. For a module declaring `env clock: Clock;` the following imports select different providers.

```briev
import simulated: "./simulated-clock.bv";
import application: "./application.bv" { clock: simulated };
```

Multiple dependencies can be supplied together. This alternative assumes matching declarations and visible providers.

```briev
import application: "./application.bv" {
    clock: simulatedClock,
    filesystem: memoryFilesystem,
    network: recordedNetwork
};
```

Bindings belong to the imported instance. Allow two instances of the same source with different environments. Propagate the resolved environment through the dependency graph by declared namespace identity. A private helper or ordinary import with the same spelling is never a substitution point. Each explicit binding applies to its dependency in that composition, never globally. Reject duplicate or unknown bindings, unresolved requirements and ambiguous resolution. Import order must not select a winner.

#### 7.6.2 Interface and evidence

Resolve the registered interface before applying substitutions. Check exports, types, calling conventions, preconditions, postconditions, ownership, retention and effects. A provider may require no stronger precondition and must uphold every promised guarantee. Check representation and target requirements wherever applicable. A replacement cannot redefine the contract against which it is checked. An external implementation's trusted declarations remain visible in the evidence (§2.5).

Derive the actual provider's transitive effects and preserve the identities of the registration, interface, provider, target and instance in semantic analysis. A statically resolved provider may specialize without runtime lookup. Selection alone licenses no change to observable calls, cancellation, ordering or storage. Include registry inputs, selection policy, provider dependencies and failed lookups in reuse decisions (§23.6). Revalidate affected contracts, `check` statements, `$hold` laws and lowered artifacts after changes.

```briev
env clock: Clock;
check !clock.now::Blocks;
$hold realtime {
    check !clock.now::Allocates;
    check !clock.now::Blocks;
}
```

An unavailable or unregistered namespace is an error at the declaration. Name the namespace, target and missing registration, and explain how to supply a matching record. For ambiguity identify the competing records. For a rejected substitution identify the binding, required interface and failing obligation. Never guess a provider from a filename or silently switch to a different interface.

### 7.7 Policy inheritance (staged)

The build selects the compilation root. No callable name has this role.
Root `#!` defaults extend through the resolved import closure. A dependency's
`#!` defaults govern its own module instance and outgoing imports. They
cannot change the importer or a sibling. Follow resolved instances and
lexical containment independently of dynamic calls, import order, aliases
and re-exports. Each declaration in a module instance has one effective
policy. Separate environment instances retain their own identities (§7.6).

Resolve per category and setting. Language and target invariants and
mandatory build restrictions bind every level. For adjustable preferences,
start with project defaults, then invocation preferences, root defaults,
module defaults, enclosing declarations and local declarations. More local
preferences normally take precedence. Coalesce identical assignments,
retaining their origins. Combine compatible settings. Conflicting choices
of equal precedence require explicit resolution. Mandatory requirements
always accumulate by conjunction. A contradiction is an error.

A registered resolution rule may prefer the importing default, defer to
the imported default or require an explicit choice on disagreement.
Apply it only to the named category. An import-local resolution instruction
takes precedence over the importing header's rule. If only one side
supplies a value, preserve it. Such a rule controls the module default
at that edge. It does not erase unrelated settings or prevent a nested
declaration refining an adjustable preference.

```briev
#!compact

#defer_to_flag(optimization)
import "./graphics.bv";

#override_flag(optimization)
import "./storage.bv";
```

With those illustrative registrations, a `#!throughput` default in
graphics wins its conflict. The importing compact default wins at the
storage edge. Both modules retain additional proof requirements. The
names and category are registry entries (§22.9).

For a shared dependency collect all incoming decisions before selecting
defaults. A common local decision may settle a difference only where
every relevant edge permits it. Otherwise report unresolved conflicts
with both paths and a concrete resolution. Never select by traversal order
or silently duplicate module state. Reject conflicting instructions on
one edge. Optimization across a boundary must preserve all applicable
requirements and external interfaces regardless of specialization.

## 8. Declarations

### 8.1 `let`, `const`, and `init`

```briev
let counter: Int = 0;
const MaxRetries: Int = 3;
init BufSize: Int = get_env_int!("BUFSIZE");
plain let stdout_buf: Int = 0;   // library plumbing — not machine state
state let emissions: Int = 0;    // asserted machine state (checked)
```

Top-level `let` declares reactive program state. Local `let` declares a local binding.

**Storage classes (2026-10-17).** A top-level `let` belongs to one of two
storage classes, decided by the compiler and disclosed via an `info:` line:

- **state** — machine state. The variable lives in the machine's state
  struct; contracts, watchdogs, result expressions, and view bindings may
  reference it; the transition graph, liveness, and dead-field elimination
  govern it.
- **plain** — an ordinary variable. Same name, type, initializer, and
  read/write behavior, but the machine does not reason about it: no
  contract may reference it, it is not part of the transition graph, and
  defns that touch only plain lets do not carry machine state.

**Inference.** A bare top-level `let` is **state** when the proof surface
(contracts, watchdog conditions and on-fire arguments, out-pragmas, result
expressions, view bindings) references it, and **plain** otherwise. Node and defn *bodies* never affect the
classification — reading or writing a plain let from a body compiles to
ordinary access to its storage.

**Checked assertions.** `state let` and `plain let` assert a category;
the compiler checks the assertion against inference and rejects a
contradicted declaration as an error, quoting the contradicting
reference:

- `plain let x` referenced by any contract → *"declared `plain`, but …
  references it — a contract makes a variable machine state. Remove the
  reference or declare it `state`."*
- `state let x` referenced by nothing in the proof surface → *"declared
  `state`, but no contract, watchdog, exit condition, or result
  expression references it — the machine never reasons about it.
  Contract over it or declare it `plain`."*

`state` and `plain` are contextual modifiers (they are only modifiers
when they directly precede a top-level `let`; a variable named `state`
or `plain` is unaffected). Both classes have identical semantics for
reads, writes, and initialization; they differ only in machine
membership and backing storage. Library plumbing (buffers, fill
pointers, RNG state — anything no contract references) is the canonical
`plain` use.

`const` declares an immutable top-level value. A string literal can supply
the type when the annotation is omitted, as in `const Greeting = "hello";`.
This also applies when a compile-time binding resolves to a string literal.
`$const` is a separate compile-time-only binding erased before runtime.

`init` declares a **runtime-seeded invariant**: a top-level value set exactly
once, before `beginprogram` or any other transition fires, and provably
immutable for the remainder of the run. It is not compile-time-folded like
`const` — the value is loaded from the environment or target at runtime — but
after that single seeding the compiler treats it as a proof-stable constant:
reassignment of an `init` name anywhere is a compile error.

`init` may declare an expected value set (see "Bounded value sets" below). An
`init` with a declared, provable value set is the preferred substrate for
capacity, bounded loops, and lifetime proofs.

Protocol-supplied defaults may initialize omitted logical fields. Unknown fields, duplicate fields, unresolved defaults, and mismatched constructor arity are errors. There is no generic zero-fill fallback.

**Bounded value sets.** An `init` may declare that its value is *one of* a set
of options, written between `:` and the type so it cannot be confused with an
array dimension:

```briev
init BufferSize: [64 | lo..hi] Int = ...;   // exactly 64, or in [lo,hi]
init BitLayout:  [16 | 32 | 64] Int = ...;  // one of three; target resolves
```

- `[lo..hi]` is a range of expected values; `[a | b | c]` is a discrete union
  of options (values and ranges may mix).
- The set declares the bound over all expected values, giving the compiler a
  finite proof domain (for capacity: the max of the set; for layout: a choice
  the target resolves, falling back to the minimum).
- A bounded `init` at a generic site is a finite proof domain (e.g. a
  size parameter is adapted per-target without unbounded instantiation).
- An unbounded `init` is permitted where the surrounding contract proves
  satisfactory resolution, but is weaker proof: the compiler must fall back to
  a runtime check.

**Proof-vs-decision hierarchy (core philosophy).** Briev compiles through
proof and leaves decisions to the programmer where no single option is best:

1. **Prove**: a provably-best strategy is the default; the compiler is silent.
2. **Guardrail with request for disambiguation**: when selection is genuinely
   ambiguous, the compiler emits a warning and requires the programmer to name
   a strategy explicitly (`init` with a value set, or a storage-strategy
   classification).
3. **Error when provably reckless and/or underdetermined or overdetermined**:
   a chosen strategy that provably conflicts with its use (use-after-free,
   capacity below proven need, an underdetermined or overdefined bound) is a
   compile error. The compiler never ships a provably wrong program.

This underpins concurrency classification (`async`/`sync<group>`), lifetime
management, capacity proofs, and layout selection alike.

**Strategy keywords.** Author-specified behavioral strategy is expressed
in keywords. Compilation policies (§2.6) may rank legal implementations or
request evidence. They cannot supply strategy semantics.
Collectively these are **strategy keywords** — what pragmas are in other
languages, but transparent: ordinary words in the program, not hidden
directives, so they carry little to no knowledge tax. They are the inverse of
pragmas in one more sense: you never need one to get correct, efficient code —
the compiler proves the default and *reminds you* when a decision genuinely
needs your input (it warns and asks for a keyword). Rules:

- Strategy is **keyword-shaped**, never an invisible flag.
- Keywords are **transparent** — ordinary syntax, disclosed, well-documented.
- **Zero knowledge tax**: omitting a strategy keyword is the common case;
  derivation is proven, not annotated.
- They **never make code faster**: the default is the efficient path, and a
  keyword-beaten default is a compiler bug (`seq`, `vol`, `async`, `box`,
  `spill`, `storage` all follow this).
- **Disclosed compiler ownership** (`coll`, §8.10): the keyword reveals that
  the compiler owns a property (Length semantics) it would otherwise derive
  structurally — never a speed win, always disclosed.- One shape, `category<mechanism>`: the *category* keyword is
  program-independent (`borrow`, `storage`, `delivery`); the *mechanism* rides
  inside `<>` and is either a compiler-known intrinsic class or a config row
  (`borrowed<source>`, `sync<group>`, `#Link<name>`, `String<UTF8>`,
  `asm<chip>`). Mechanisms resolve through shared config registries; categories
  are keywords — "config learns, compiler teaches." See §14.1 for the ownership
  category and `docs/plans/2026-08-09-init-kind-invariant.md` for the full axis
  table.

**Placement keywords (2026-09-06).** `section(".name")` is a placement
declaration — where the function's or constant's bytes live in the output
image — never a speed hint:

```briev
section(".init") defn startup() -> Int { ... };
section(".rodata") const TABLE: Int = 5;
```

**Modifier order is free (2026-09-22).** Modifier/strategy keywords compose
in any order before a structural identifier: `<keywords>* <identifier>
<name>`. `vol out let x` and `out vol let x` are the same declaration;
`seq accel node`, `accel seq node`, and `sync<g> async node` all parse.
The identifier always sits after the keywords — a modifier never follows
it (`node async` is a node *named* `async`, not a postfix modifier). Two
exceptions:

- `bootstrap` is a fixed compound: `bootstrap node name` only.
- Duplicate modifiers are an error (`seq seq node` does not compile).

Restrictions: `async`/`sync<group>`/`accel` apply to a node or txn;
`vol`/`mem`/`reg` apply to `let` only; `out` applies to a defn, node,
txn, or let; `seq`/`pack`/`coll` before a struct/obj are layout flags the
struct parser owns (`pack seq struct`, `seq pack struct`); `seq let`
pins an array's layout (§2.4 `seq` contract); `seq foreach` pins the
iteration order (statement-level modifier). The numeric
ambiguity pair `approx`/`exact` applies to a node or txn; naming both on
one declaration is a contradiction error.

- Applies to `defn` and `const`. State fields live in `%State` (one
  allocation) and have no per-field linker section — a `section` prefix on
  anything else is a parse error.
- **Proof obligations (compile time):** a sectioned `defn` runs where the
  default heap may not exist yet (boot code in `.init`, RAM-copied handlers
  before relocation) — it and everything it REACHES must not allocate
  (`Malloc#`/`Alloc#`/`Realloc#`/`Spawn#` are banned; the proof is transitive
  over the program's call graph, and the error names the reachable path,
  e.g. `startup -> mid -> helper -> Malloc#`).
- The compiler emits the placement as an LLVM section attribute on the
  function/global; the section name is arbitrary and target-linker-owned.

**Storage-strategy markers.** Where the compiler cannot select a single best
storage strategy, the programmer classifies explicitly:

```briev
box    // heap-per-instance storage, not a pooled column; an explicit choice,
       //   not a hidden special case
spill  // a value may grow beyond its static pool column into a growable buffer
mem    // (hardware targets) pin a state array to the memory-macro lowering:
       //   accepts port limits; element postconditions are unavailable
reg    // (hardware targets) pin a state array to per-element registers:
       //   combinational access, full element obligations
```

- `reg` requires a target with a memory-space model. On a target without
  one (the native LLVM lane allocates registers itself and exposes no pin
  surface) it is a compile error naming the escapes, never a silently
  ignored promise: a `.bad` unit's `pin`/`declarations`, or the `Asm#`
  operand contract for a value that must ride a specific register.

- These markers carry the same rule as `seq`/`vol`/`async`: they must never
  make code faster than the default — the default is always the efficient
  path, and a marker-beaten default is a compiler bug.
- They exist only to *reveal* a choice the backend would otherwise hide or
  guess, at the points where the compiler genuinely cannot decide a single
  best-fitting, fastest, most-efficient strategy.
- Their absence is the normal case: derived storage is proven, not annotated.
- **Loud defaults**: when a hardware target lowers an unannotated state
  array by policy (e.g. depth ≥ threshold → memory macro), the compiler
  prints ONE aggregated note naming every such array with its reason and
  the pin that silences it. Explicitly pinned arrays never appear in the
  note. Silent storage decisions do not exist.

**Memory-decision audit.** `brievc memcheck` reports every memory decision
point — lifetime, capacity, storage class, dependent versus static columns —
with the strategy chosen, its location, and the proof obligation that
justified it. Silent decisions are auditable; a decision that fell back
(ambiguous → warning tier) is reported as such.

### 8.2 `struct`

A `struct` declares a named data relationship. It does not own methods, operations, identity, or lifecycle.

```briev
struct Point<T> {
    x: T;
    y: T;
};
```

A plain struct is layout-adaptive: a backend may reorder, split, scalarize, or eliminate fields when semantics permit.

```briev
type Length32: Int {
    spec Bits: 32;
};
```

`seq struct` preserves field order and containment. Target protocol/ABI configuration still determines widths, alignment, and padding unless more explicit boundary constraints apply.

> **2026-08-13 (`pack struct`).** `pack struct` is bit-contiguous: fields are
> packed with zero padding in declaration order, so the storage volume is
> `ceil(Σ field widths / 8)` bytes. A packed field must be a scalar bit-width
> (`Bit<N>`, `0 < N ≤ 64`); array (vector) fields are rejected. `pack` and
> `seq` are order-independent prefix flags (`pack seq struct`, `seq pack
> struct`).
>
> ```briev
> pack struct Header {
>     spec Endian: Big;
>     dst: Bit<48>;
>     src: Bit<48>;
>     ethertype: Bit<16>;
> };
> ```
>
> Whole-byte packed fields (width % 8 == 0) lay out exactly like a
> byte-granular struct and use LLVM's native packed aggregate (`<{ ... }>`).
> Sub-byte fields (e.g. `Bit<12>`) occupy a bit-aligned slice of the byte
> image and are accessed with load-shift-mask / load-modify-store; a sub-byte
> packed struct materializes as a byte array. A zero-width `Bit<0>` field is
> padding: it occupies no storage and reads as 0.
>
> Bit order is endian-coupled: default/`Target` is native (the bit at
> position `p` is bit `p % 8` of byte `p / 8`, LSB-first), `Big` is MSB-first
> within each byte with big-endian multi-byte fields. For a sub-byte field at
> stream position `p` (`within = p % 8`, `cov = ceil((within + width)/8)`),
> Big-endian reads shift the covered region by `cov*8 − within − width`.
> Packed alignment defaults to 1 (no inter-element padding); `spec Alignment`
> overrides.
>
> **2026-08-13 (cast width).** `x as Bit<N>` is a width assertion: the value
> truncates to exactly `N` bits (a `Bit<4>` can never hold 16). The reference
> interpreter and the LLVM backend agree on this; packed stores also mask to
> the field width defensively.
>
> **2026-08-13 (field modifiers).** A field may be declared `atomic`
> (`atomic count: Int;`) in a struct or obj/type body. It is a concurrency
> declaration, never a speed path: plain fields stay on the default
> (non-atomic) path. The LLVM backend emits `load atomic`/`store atomic` for
> atomic fields, and lowers `obj.f = obj.f + c` /
> `obj.f = obj.f - c` to `atomicrmw add/sub` (read-modify-write). The
> reference interpreter is single-threaded check mode, so atomic fields behave
> as plain fields there — atomicity is a target concern (the explicit
> `AtomicLoad#`/`AtomicStore#`/`AtomicAdd#` intrinsics remain for address-based
> access).
>
> > **2026-09-06 (atomic ordering).** An atomic field takes an ORDERING — a
> > strategy keyword before `atomic`, or none for the default:
> >
> > ```briev
> > relaxed atomic count: Int;    // memory_order_relaxed — no ordering
> > acquire atomic ready: Bool;   // memory_order_acquire — read barrier
> > release atomic done: Bool;    // memory_order_release — write barrier
> > bartered atomic refs: Int;    // memory_order_acq_rel — RMW exchange
> > seq atomic strict: Int;       // memory_order_seq_cst — explicit default
> > atomic plain: Int;            // identical to seq atomic
> > ```
> >
> > The ordering word is context-sensitive — it is valid only before
> > `atomic`. `seq` is the existing strategy keyword reused: sequential
> > consistency IS sequentialism, so no new word exists for the total-order
> > case. `bartered` names the acquire+release exchange — each side of an
> > RMW both gives visibility (release) and takes it (acquire); a barter
> > between threads. Field accesses and RMW lowering inherit the declared
> > ordering. The default (`seq_cst`) is unchanged from the pre-ordering
> > behavior — every existing atomic field compiles identically.
>
> > **2026-09-06 (ordering-parameterized atomic intrinsics).** The
> > address-based atomic intrinsics take an optional trailing ORDERING
> > argument from the same vocabulary — the words appear bare (no quotes,
> > no hashword):
> >
> > ```briev
> > AtomicLoad#(p, relaxed);                 // default seq_cst when absent
> > AtomicStore#(p, v, release);
> > AtomicAdd#(p, v, bartered);
> > AtomicXchg#(p, v, release);             // publish v and return the old value
> > AtomicCas#(p, old, new, bartered, relaxed);  // success, failure orderings
> > AtomicSub#(p, v);  AtomicOr#(p, v);  AtomicAnd#(p, v);  AtomicXor#(p, v);
> > AtomicLoadN#(p, 4, acquire);    // width-parameterized: 1/2/4/8 bytes
> > AtomicStoreN#(p, v, 1, relaxed);
> > Fence#(acquire);                // default seq_cst when absent
> > ```
> >
> > Ordering arguments are consumed as ordering markers — they are not
> > values and name nothing at runtime. Check mode ignores ordering
> > (single-threaded); the words surface as unknown identifiers anywhere
> > except an atomic intrinsic's ordering positions.
> >
> > **2026-12-17 (#276): target lowering and width rules.** The ordering word
> > is a target-independent request; each backend emits the strongest form
> > that target actually provides. Native LLVM uses its native memory orders.
> > PTX has no `.sc` atomic modifier, so `seq` uses NVPTX's sequential
> > pattern — `fence.sc.sys` followed by an acquire/sys-scope atomic — while
> > explicit `relaxed`/`acquire`/`release`/`bartered` map directly at GPU
> > scope. Vulkan/SPIR-V has no sequentially-consistent atomic or fence;
> > `seq` maps to Device-scope `AcquireRelease | UniformMemory` plus
> > `OpMemoryBarrier`, the strongest ordering Vulkan exposes. That is a
> > target bound, not a claim of cross-device C++ `seq_cst` equivalence.
> > `AtomicLoadN#(ptr, bytes[, order])` and
> > `AtomicStoreN#(ptr, value, bytes[, order])` require a literal `bytes`
> > value of 1, 2, 4 or 8; an unsupported or dynamic width is a compile-time
> > diagnostic, never a silent 8-byte access. A read-only atomic accepts
> > `relaxed`, `acquire` or `seq`; a write-only atomic accepts `relaxed`,
> > `release` or `seq`. An invalid read/write ordering or a CAS failure order
> > that releases is rejected before code generation.
>
> **2026-08-13 (`union`).** `union Name { field: Type, … };` is an untagged
> overlay: all fields share storage at offset 0; size is the largest aligned
> field storage and alignment the maximum field alignment. Sub-byte `Bit<N>`
> fields (N % 8 != 0) and zero-width padding are rejected — a bit-sliced
> overlay is ambiguous (deferred). The LLVM backend materializes a union as a
> byte array of its storage size with per-field loads/stores at offset 0
> (the C header exporter already renders all layouts as opaque byte arrays, so
> a union crosses the GLUE boundary identically). `union` is exclusive of
> `seq`/`pack`. The reference interpreter models structs as layout-free named
> products, so a union's fields behave as independent values there — the
> byte-overlay reinterpretation is a target concern.

Behavior for a struct is attached through an inherent `impl` in the defining module.

### 8.3 `enum`

An enum is a closed nominal sum. Its physical tag and payload layout are derived.

```briev
enum Result<T, E> {
    Ok(T),
    Err(E),
};
```

Enum behavior is attached through `impl`. Variant names are ordinary identifiers, not compiler keywords.

#### Variant construction

Variants are constructed by calling the variant name as a function:

```briev
term Ok(a / b);
term Err("division by zero");
```

Zero-payload variants (declared without parens) have Void payload and construct with zero arguments:

```briev
Null()
```

Multi-payload variants accept positional arguments stored as a Tuple payload. User-defined fns shadow variants — if a `defn` shares a name with a variant, the function wins. The typechecker binds the enum's type parameters positionally from payload arguments (`Ok(5)` under `Result<T,E>` binds T=Int); remaining params unify against the contextual expected type.

#### Qualified variant paths

A variant may always be constructed or matched through its qualified path. The
qualified form is the **dot form** — `::` is never a path (the parser rejects it
in pattern position, naming the dot form). `::` does carry one meaning in Briev:
the frame accessor of §17, which is an expression and never a name path. Briev's
names are flat, so `loader::read_u8` remains invalid:

```briev
let r: Result<Int, String> = Result.Ok(a / b);

term match r {
    Result.Ok(v) => v,
    Result.Err(msg) => 0 - 1,
};
```

Bare construction is ambiguous when two enums declare the same variant name (`Ok` under both `Http` and `Db`): *declaring* it is legal, but a bare call `Ok(5)` fails compilation naming every declaring enum and the qualification fix. The qualified form always resolves. Patterns accept either form and normalize on the variant's last segment. The qualified form works everywhere the enum is visible — declaring module and importer alike.

### 8.4 Structural sums

```briev
Int | String
```

`A | B` is an anonymous structural sum type. It is matched with typed bindings:

```briev
match value {
    number: Int => use_int(number),
    text: String => use_string(text),
};
```

### 8.5 `type`

A type declares semantic identity, logical fields, invariants, metadata/layout hints, functions, and operation bindings.

```briev
type UserId: Int, Comparable<UserId>, Int {
    value: Int;
    [value >= 0]
```

> **2026-08-15 (Fundamentals).** The fundamental types (`Data`, `Bit<N>`,
> `Int`, `UInt`, `Float`, `Bool`, `Char`, `String`, `Blob`, `Ptr`, `Void`)
> are compiler-native primordials — they need **no** `type` declaration and
> carry no overloadable `op` (they are not overloaded; `op` is for user
> types). `Data` is the universal reflective floor — every value can be
> observed as its raw storage; it is not a supertype. `Bit<N>` is the unified
> bit type; `Blob` is the `[len][bytes]` byte buffer.
> See `docs/plans/2026-08-15-fundamentals-as-types.md`.

The relationship list after `:` may contain:

- at most one parent type;
- explicit trait assertions;
- explicit protocol membership.

#### Refinement parent

`type Child: Parent` is refinement-only inheritance.

- There is one parent maximum.
- The child strengthens semantic invariants.
- No layout, object state, lifecycle, or node graph is inherited.
- Child-to-parent conversion is safe erasure.
- Parent-to-child conversion requires proof or checked conversion.
- Overrides may not strengthen preconditions or weaken postconditions.

> **2026-09-02 (fundamental-parent membership):** when the parent (or any
> ancestor in the chain) is a fundamental (`Float`, `Int`, `String`, …),
> the child DERIVES that category's membership — protocol op bindings,
> cast paths, literal admission, and width semantics all follow from the
> declaration; no protocol-category restatement and no per-width arithmetic
> declarations are needed. `type Float16 : Float { spec MaxBits: 16; };`
> is a complete float-typed declaration: its arithmetic lowers
> shape-driven (`fadd half`) from `(Float, 16)`. A literal is admitted
> only when it round-trips through the declared width exactly — the
> precision contract narrows explicitly, never silently. An unsuffixed
> float literal otherwise defaults to binary32; a declared wider float
> context encodes that literal once at the wider width.

### 8.6 `trait`

A trait declares reusable behavioral requirements and defaults. It has no target-specific storage meaning.

```briev
trait Sized {
    Size: Int;
};

trait Comparable<T> {
    defn compare(left: Self, right: T) -> Int;

    op Equal(T): equal(#Lh, #Rh);
};
```

Traits may require:

- logical fields;
- function signatures;
- operation signatures;
- contracts;
- effects.

Traits may provide default functions and default operation bindings. Defaults do not establish conformance by themselves.

Conformance is inferred structurally when concrete behavior proves refinement of the trait's signatures, preconditions, postconditions, invariants, and effects. Explicit assertion documents intent and requests direct diagnostics.

Conflicting defaults require an explicit local resolution.

Runtime trait dispatch is explicit:

```briev
let value: dyn Printable = source;
```

Static trait-constrained generics are monomorphized by default.

Trait node templates never activate through inferred conformance. A type or object must import them explicitly.

#### 8.6.1 Dispatch is a derived shape, not a fixed mechanism

A `dyn <Trait>` value declares a **capability** — "this value carries a concrete
that implements `<Trait>`" — not a **representation**. It is a protocol with a
dispatch requirement, in the same sense that `String` is a protocol with an
encoding requirement. The compiler owns the representation; the user owns the
observable input→output contract; strategy keywords are the only lever between
them.

Consequently, **the compiler does not emit a vtable for a `dyn` value by
default.** A vtable (a per-trait table of function pointers, loaded and
indirect-called at runtime) is the *most expensive* way to dispatch, and the
compiler emits it only when a cheaper provable form is impossible. The
dispatch **form is chosen per use-site by a cost model**, in ascending order of
expense:

1. **Inline** (cheapest). When the concrete type is provable at the use-site —
   the `dyn` value's concrete is known from the coercion that created it and the
   value has not since been aliased to a different concrete — the compiler
   **inlines the impl directly** and erases the `dyn` at that site. No tag, no
   payload move, no table. This is the default. `let g: dyn Greeter = Dog{..};
   g.greet(3)` lowers to the body of `Dog.greet` with `g`'s payload as the
   Self argument.
2. **Switch.** When a small *closed* set of concretes can reach a use-site
   (e.g. a function that may return `Dog` or `Cat`, and the caller dispatches),
   the compiler emits a **tag switch** (jump table or if-chain) over the known
   set. The tag rides in the value (a derived shape — see below); the switch is
   compile-time-known. No table indirection.
3. **Vtable** (fallback). When the concrete set is open, or the value crosses a
   FFI/GLUE boundary whose other side requires a native vtable, the compiler
   emits the **per-trait vtable**: the value carries a tag (an index into the
   trait's conformance set) and a payload pointer, and the dispatch loads
   `table[tag][slot]` and indirect-calls. This is the last resort.
4. **Omit.** When a `dyn` value is never method-dispatched — stored but never
   called, or its method is an observable identity — the compiler **omits the
   payload** (and may eliminate the value entirely, per § the observability-as-
   liveness rule). A `dyn` that needs no data movement carries none.

The form is a **frontend decision**, computed once (the value's reachable
concrete set at each use-site) and read by the backend — the same
frontend-driven-dispatch pillar that chooses loop shapes and GPU tiles. The
backend consumes the decision; it does not make it.

**The value's shape is derived, not fixed.** A `dyn` value is *tag + payload*,
where:

- the **tag** (the concrete's index in the trait's conformance set) is present
  **only** when the dispatch form is Switch or Vtable (i.e. when the concrete is
  not provable inline). An inline-dispatched `dyn` carries no tag.
- the **payload** is the concrete value, in whatever shape that concrete already
  uses (a heap object, a pool row, a boxed primitive). The payload is present
  **only** when the value is live (dispatched or otherwise observably consumed).

The compiler therefore never hardcodes a `dyn` representation. Its LLVM type is
resolved through the casting graph from `(protocol, metadata)`, exactly as every
other type is; the tag/payload decomposition is a property of the dispatch
form the cost model chose, not a constant.

**Strategy keywords opt out of the default.** As with all of the language's
dataflow, the default is the most efficient provable form; a strategy keyword
(`seq`, `vol`, `atomic`, …) on a `dyn` value or its call **demands the
predictable form** (e.g. the vtable/indirect dispatch) and pays its cost. A
keyword is for correctness and intent, never for speed — here it means "I need
the indirect dispatch shape" (e.g. to preserve a stable call address across a
boundary), not "make it faster."

**Boundaries adapt.** When a `dyn` value crosses an FFI/GLUE edge, the shape on
each side is whatever that edge's ABI requires (a native vtable for C, an
inlined identity for an LTO bridge, a clear diagnostic for a GPU kernel that has
no heap). The transform is emitted by the boundary-marshal machinery, the same
way any protocol value adapts at a boundary — the `dyn` does not carry a fixed
shape into the edge.

**Collection elements coerce at the literal.** A `Collection<dyn Trait>`
annotation coerces each element of a list literal at the construction site, the
same as a scalar `dyn Trait` annotation coerces its initializer. Each element's
concrete type name is resolved from its *syntax* — the element must be a
constructor (the struct literal names its type) or another `dyn` binding (the
binding's provenance carries the concrete name). A list literal initializer
under a `Collection<dyn Trait>` annotation that is not a literal is refused
with a fix hint: the elements' provenance is unknowable after the fact, so
coercion happens only at the literal. This is the reference (interpreter)
behavior; the backend must reproduce it.

> **Doctrine (2026-10-09, dispatch derivation):** a `dyn <Trait>` is a
> capability, not a representation. The compiler derives its dispatch form
> (inline → switch → vtable → omit) and its value shape (tag only when needed,
> payload only when live) per use-site, from the value's provable concrete
> set. The vtable is a fallback, never the default. Data that does not need to
> flow does not; the observable contract is the only thing that must hold.

### 8.7 `proto`

A protocol is a compiler-visible semantic category and cast-coherence domain. Protocols do not prescribe one layout.

```briev
proto UTF8: String {
    attr utf8: encoding;
};
```

Protocol variants exist only when they change semantic interpretation or validity. Width, alignment, storage class, and target layout belong to frozen descriptors rather than protocol variants.

Every route within one protocol coherence domain must be proven functionally equivalent. The compiler may choose among equivalent routes by target cost.

#### Cast expressions

A cast evaluates its operand once. Each written cast contributes one
step with the same proof obligations in every spelling. For a path with
several steps, prefer the postfix spelling so the types appear in
evaluation order.

| Form | One step | Through `Int` to `Float` |
| --- | --- | --- |
| Postfix | `value.(Float)` | `value.(Int).(Float)` |
| Infix | `value as Float` | `value as Int as Float` |
| Prefix | `(Float) value` | `(Float) (Int) value` |

Postfix and infix chains apply from left to right. Nested prefix casts
apply from the inside out. If `value` is a `Float` holding `3.75`, all
three two-step expressions produce `3.0`. A direct cast to `Float`
preserves `3.75`. The compiler must preserve the effect of the intermediate
conversion even when the initial and final types agree.

Postfix and prefix casts take a single known type name in parentheses.
Use `as` for compound targets such as `ptr as Ptr<Int>`. A postfix step
requires a receiver (§9.4.1). Neither `(Float).(Int) value` nor
`(Int.Float) value` spells a cast path.

Each written step permits the following route through the casting graph.

1. any proven-equivalent path within the source protocol;
2. at most one explicitly declared cross-protocol edge;
3. any proven-equivalent path within the destination protocol.

Crossing multiple semantic protocol categories requires multiple written casts.

```briev
let bits = text as Bit;                 // representation: raw bytes
let number = text as String as Int;     // converts: the text is parsed
```

Which of the two a cast is can be read off the lowering: `text as Bit` emits no
call (a representation), while `... as Int` from a `String` inserts
`str_to_int` — it **parses the text**, and `Int as String` inserts `int_to_str`
to **format** it (§15.6). A route that is a conversion is a real operation with
a declared edge, not a reinterpretation of bits.

Missing proof evidence is an error unless the edge is declared as a trusted axiom. Axioms are declared, not assumed: the `axiom` contextual keyword prefixes the edge declaration, and the trust enters the verification ledger.

```briev
proto Posit32: Float {
    axiom CastTo(Float<IEEE754>)   = Posit32_to_IEEE754(#Lh);
    axiom CastFrom(Float<IEEE754>) = IEEE754_to_Posit32(#Lh);
};
```

An axiomatic edge must still name an existing binding (the `as` remains callable); what is taken on authority is the equivalence proof, not the route's existence. A round-trip obligation is discharged when either direction is axiomatic; the discharge is recorded as "axiom-discharged" in verification output. `axiom` is a contextual keyword: recognized only directly before `CastTo(`, `CastFrom(`, `defn`, `txn`, `node`, and `op`; in every other position it is an ordinary identifier.

### 8.8 `impl`

`impl` attaches inherent behavior to data-only nominal declarations and imported foreign shapes.

```briev
impl Point<Float> {
    op Add(Point<Float>): add_points(#Lh, #Rh);
};
```

The `axiom` prefix before an `op` binding marks the binding itself as
authoritative — taken on authority instead of derived — and enters the ledger
like every other declared trust site.

> **Lemma property lists are removed (2026-09-22).** SPEC previously allowed
> `op Add: func(#Lh, #Rh) [commutative];`. No parser accepted the grammar, no
> pass consumed the granted rights. A user op's handler has a Briev body —
> commutativity can be *proven* rather than trusted; the axiom facility stays
> for the FFI-boundary cases where no body exists to discharge.
>
> **Numeric reassociation (2026-11-08, emission 2026-12-13).** The float-fold
> reassociation right is declared at the site by the `approx` ambiguity keyword
> (§2.4); `exact` asserts precise source-order evaluation. The older
> `associative` / `fp_math` metadata keys are retired from language use: numeric
> intent is the `approx`/`exact` keyword pair, never metadata (see
> `docs/architecture/optimization-hints.md`). LLVM instruction flags carry
> the licence. The native executable link preserves the startup floating-point
> environment so subnormal values remain available to precise operations.
>
> **Emission (2026-12-13).** The decline above is now implemented rather than
> implied: a callable declaring `approx` emits its float arithmetic with the
> `reassoc`/`contract` instruction flags, and every other body (including an
> `exact` or `seq` one) emits bare operations. Before this, `approx` reached
> only the GPU planner, so a declared CPU licence had no consumer and no
> program could express it — measured: **779** flagged float operations under
> `approx node` versus **0** without, on `nbody_newton`. The licence is a
> statement of intent, not a speed guarantee: where the loop is not
> arithmetic-bound it is measurably neutral-to-slower, and the emitter does not
> trade precision without the author asking.

Inherent implementations may appear only in the target declaration's module. Explicit trait implementations obey ownership coherence: either the trait or target must be locally owned.

`type`, `obj`, and `cell` keep their cohesive behavior in their own declarations; `impl` does not arbitrarily split those definitions.

### 8.8.1 `trap`

`trap;` is a hardware abort. It is a never-type: the control flow past it is
dead, so it needs no value and unifies with any expected type. It is valid as
a statement, as a guarded (`when`) body, and as a `match`-arm body.

```briev
defn parse(tag: Int) -> Int {
    when tag > 4095 {
        trap;            // protocol violation — abort the process
    };
    term tag;
};
```

> **2026-08-13 (layout-keywords plan Phase 4).** The LLVM backend emits
> `call void @llvm.trap()` followed by `unreachable` (marking subsequent
> statements dead). The reference interpreter raises an abort diagnostic
> (`RuntimeError::Trap`), and the reactor stops on it — matching the process
> abort at runtime.

### 8.8.2 `halt`

`halt;` is the bare-metal stop — the program stops here; no further code
runs. It is a statement and trap's deliberate sibling: `trap` aborts because
something is wrong, `halt` stops because the work is done. Like `trap`, it
is a never-type: the control flow past it is dead.

- ARM/RISC-V target triples: a `wfi` (wait-for-interrupt) spin loop — the
  loop makes the halt survive spurious wakeups (a bare `wfi` returns on the
  next interrupt). On ARM Cortex-M this is the canonical sleep-forever.
- Any other triple (x86_64 host included): the `trap` abort — loud and
  portable; `wfi` would not assemble.
- The reference interpreter raises `RuntimeError::Halt` — check mode reports
  the stop, and the reactor does not fire further transactions.

```briev
isr<arm_cortex_m> handler @ 1: main_tick() [true][done == true] {
    done = true;
    halt;        // work finished — wait forever for the next interrupt
};
```

### 8.9 Metadata — `attr`

`attr` is the surface for **non-physical consumer metadata** (backend, plugin,
analysis, tooling). Physical representation belongs to `spec` (§8.2); behaviour
belongs to contracts and operators. `attr` never changes observable program
meaning, never encodes representation/ABI, and never weakens or discharges a
contract.

```briev
attr jira_ticket: OPS-1234;            // bare: a plugin/consumer claims the key
attr<llvm> { overflow: wrapping; tbaa: "FloatNode"; };   // owner block
attr<llvm> tbaa: "FloatNode";          // owned single line
```

**Owner.** The optional `<owner>` names the schema that claims the keys. It is
a validation hint, not stored downstream: keys are globally unique, so an
unowned key still resolves to its consumer. Unknown owner names are accepted
(plugin domains); a known owner validates its keys. `attr<accel>` does not
exist — the offload policy is a compiler mode (§9.7).

**Claiming.** Every key names a consumer. A bare attr (`attr key: value;`)
whose key is not registered in the metadata vocabulary warns once: no backend
consults it. Fix by attaching the claiming owner (`attr<owner> key: …;`) or
removing the key. Owned attrs are claimed by construction and never warn.

`attr` is legal at module, type, defn, node, and txn level (and on statements
inside a body). It never replaces `spec`, which stays type-body-only. Metadata
keys and values are lowercase; values use the declaration-metadata grammar
(identifier, integer, boolean, string, or list).

At module top level, `attr` binds metadata to the module as a whole; it never
attaches to the following declaration. Multiple top-level `attr` bindings merge
into one module metadata map (last binding wins per key), and are available to
any backend or plugin that consults the metadata vocabulary.

> **2026-11-08 — `!>` removed (hard break).** The old `!>` operator mixed
> physical layout, consumer metadata, and policy, hiding which consumer owned a
> key. It is a compile error now: write `attr key: value;` /
> `attr<owner> { … }` for consumer metadata, or `spec <PascalCase>: value;` for
> physical layout.

### 8.10 `coll` — compiler-owned Length semantics

> **2026-08-15 (`coll`).** The **native strategy keyword for declaring
> collections** (prefix on `obj` and `struct` declarations, order-independent
> with `pack`/`seq`). A `coll` type is observable as raw storage through the
> `Data` reflective floor like every other type. Declaring a
> collection is convenient — the author writes the storage shape (the one
> sequence member) and the compiler owns
> the rest: **compiler-owned Length semantics** (length and capacity are
> hidden compiler-managed slots, never declared fields) and a **scaffolded
> operation surface** (§11.4/§15.2) — `op Count`, `op At`,
> `op Init`/`op InsertAt`/`op ExtractFrom`, literal construction, `foreach`,
> `::Length`, `Count#`, and the default `op Grow`/`op Shrink` growth
> strategies. Iterability is still resolved through the operation surface;
> `coll` synthesizes those operations. A `coll` collection is **as fast as
> the compiler can make it**: the scaffolded ops fold to the same code a
> hand-written collection emits (the default is always the efficient path —
> a `coll`-beaten default is a compiler bug). See
> `docs/plans/2026-08-15-coll-length-semantics.md`.

```briev
coll obj List<T> {
    inner: ListBuffer<T>;   // data: Ptr<T> — the sequence member; cap is compiler-owned
};

coll struct Fixed<T, N> {
    data: T[N];             // fixed T[N] only — length == capacity == N
};
```

The declared storage shape is also the type's **storage class**: a `Ptr<T>`
sequence is a growable heap block, a `T[N]` sequence is inline storage. That
derivation is the one type fact a compiler pass may read without asking (release
and liveness decisions depend on it), and it is what `::StorageClass` reports for
a materialised collection (§17.2).

> **2026-12-11 (ownership is derived, not enumerated).** Storage class and
> ownership are properties of the *declaration*, and they apply to **every**
> `coll`, not to the built-in `List`. A user-declared `coll obj Queue<T>` is a
> first-class owner the moment it is declared: the compiler inserts its release
> with no compiler change, because the release goes through the coll scaffold's
> single generic releaser (`coll_destroy`) over the standard handle — one block
> pointer plus compiler-owned `len`/`cap` — rather than through a per-type path.
> There is no per-coll destroy operation today; if one is ever introduced, the
> compiler must derive the releaser from the declaration and the ownership gate
> fails until it does. A value whose storage the derivation cannot place
> (`Unknown`) or that carries no heap block (`Inline`) is never released: a
> classifier gap is a conservative omission, never a wrong free, and the compiler
> records it rather than guessing. Refinement aliases (`type Ints: List<Int>`)
> are not yet resolved to their underlying declaration and are therefore not
> released — a recorded limitation, not a license to match names.

- **Length and capacity are compiler properties** — exposed only through
  `::Length` (stored length, §17.1), `Count#` (element count), and the
  capacity intrinsics `Capacity#`/`Resize#`/`EnsureCap#`/`TrimCap#` (§15.2).
  They are not declared fields; a `coll` type declaring a `len` or `cap`
  slot is an error.
- **`coll obj`** — the compiler appends hidden `cap` and `len` slots and
  scaffolds `op Count`, `op At`, `op Init`/`op InitEmpty`/`op InsertAt`/
  `op ExtractFrom`, plus the default `op Grow`/`op Shrink` growth strategies.
- **Grow-on-full is the default behavior (2026-08-15):** when an insertion
  would exceed capacity (`len == cap`), the compiler's default `op Grow`
  doubles the capacity before the element is stored — an insert past capacity
  is never an out-of-bounds write and never requires the author to call
  `Resize#`/`EnsureCap#` first. A type overrides the policy with its own
  `op Grow` handle-only binding (§15.2).
- **`coll struct`** — fixed `T[N]` only (this slice): length == capacity
  == N, no hidden slots, C ABI preserved. `::Length` and `Capacity#` both
  return N (a compile-time constant; §17.1). `Ptr<T>`-backed structs are a
  documented follow-up. **Literal construction (2026-08-16):** `let f: Fixed =
  [1,2,3,4]` stores the elements DIRECTLY into the inline `data: T[N]` array —
  the value's layout IS the struct (`%Fixed = type { [4 x i64] }`), with no
  `[len]` heap-seq header and no cap/len slots. The literal must not exceed N
  (an over-length literal is a compile error); an empty `[]` constructs a
  zero-filled N-array. Iteration, `op Count` (= N), `op At` (= `data[i]`),
  and field reads all observe the same inline layout. A **generic**
  `coll struct Fixed<T, N>` application (`Fixed<Int, 4>`) resolves the const
  dimension to a concrete `Int[4]` at monomorphization — the same inline
  construction, bound, and op surface apply.
- **Storage is the compiler's choice** (2026-08-15): the compiler picks the
  most effective representation for each coll from its shape and use — heap
  block (growable `Ptr<T>`), inline array (fixed `T[N]`), or pooled columns
  (fixed `T[N]` named instance). A `coll` is a promise the compiler
  optimizes, not a fixed layout. **`seq coll` adds one hard constraint: the
  elements sit in a single contiguous memory block** — for a `Ptr<T>` coll
  the data buffer IS one block (a hard guarantee of what the shape already
  gives); for a fixed `T[N]` coll `seq` forbids the columnar/pooled layout
  (inline array only).
- **`op Grow`/`op Shrink` are overridable strategy bindings** (handle-only,
  `op Grow: grow(#Lh)`); a binding replaces the compiler's default doubling
  policy. This is the same binding machinery as `op InsertAt`/`op ExtractFrom`
  (§15.3) — a custom Grow/Shrink may rehash-and-expand (e.g. a hash map)
  without the compiler knowing anything about hashing.
- **No `::Capacity` reflection** — capacity is operational (the Grow/Shrink
  control knob), so it is an intrinsic (`Capacity#`), never a reflection
  target (§17 boundary rule).

### 8.11 `test` blocks (2026-11-10)

```briev
test arithmetic {
    expect add(1, 2) == 3;
    expect gcd(84, 36) == 12;
};

test collections {
    let xs: List<Int> = [3, 1, 2];
    bubble(xs);
    expect xs[0] == 1 && xs[2] == 3;
};
```

```ebnf
test_decl   ::= "test" identifier "{" statement* "}" ";"
expect_stmt ::= "expect" expression ";"
```

- `test` is a top-level declaration. `domain` is a bare identifier — a
  declaration label, not a value; one domain per block. `brievc test` groups
  and filters by exact domain (`--domain <name>`; `--list-tests`).
- Bodies are ordinary statements (`let`, `when`, `foreach`, `match`, calls)
  plus `expect`. They may reference top-level declarations, imports, and the
  prelude. `expect` requires a `Bool` expression; a false value fails the test
  and the diagnostic reports the domain, source line, rendered expression, and
  evaluated value.
- **Reactive constructs are not permitted inside a test** (`node`, `txn`,
  `endprogram`, `reside`, `term`, `tail`); the diagnostic names the fix.
- **Isolation.** Each test runs with a fresh interpreter and fresh `init`
  seeding; program globals/imports are shared read-only. Failures never leak
  state into the next test. Order is source order.
- **No emission.** Test blocks are typechecked but excluded from analyses,
  HIR lowering, liveness, and codegen; compiling a program with a test block
  emits exactly the same IR as compiling it without one.
- `:=` is unchanged (compile-time derivation/reference implementation,
  §18); expectations never overload it.

The reference interpreter is the v1 engine (`brievc test`); backend
differential execution and effect expectations (`expect_trap`, `expect_exit`,
`expect_stdout`) are follow-ups. Existing `brievc test` behavior — compiling
and running the file as a program, `.golden`/comment directives — is retained.

> **2026-12-26 (blood-adoption P4: seeded property tests).** A test block may
declare the one parameter it accepts — the seed:
>
> ```briev
> test parity (seed: Int) {
>     let n: Int = tape.Pick#(1000);
>     expect add(n, 0) == n;
> };
> ```
>
> A seeded block binds `tape`: the deterministic draw source for that block.
> Its two operations are intrinsics: `tape.Pick#(n)` returns a value in
> `0..n` and `tape.Span#(lo, hi)` returns a value in `lo..=hi` (bounds
> validated; `n <= 0` or `lo > hi` is a diagnostic). The stream is SplitMix64
> seeded from `--seed N` (default `0`) mixed with the block's `domain#n`
> label, so every block gets its own stream and the same seed draws the same
> values on every machine. The parameter list accepts only `(seed: Int)` —
> any other name or type is a parse error naming the fix. `tape` is bound
> only inside seeded blocks; other programs cannot name it (the typechecker
> does not bind it elsewhere).
>
> On a failed seeded block the engine **shrinks**: each draw is walked down
> (lower extreme first, then binary search) and a smaller value is kept only
> when the block still fails on the SAME `expect` expression, within a
> bounded re-run budget. The shrunk failure prints a **replay token**
> (`b1v_` + lowercase hex of a versioned JSON record: label, seed, the exact
> failed expectation text, and the draw list with each bound and value).
> `brievc test FILE --replay TOKEN` re-runs exactly that recorded tape and
> PASSES only when the same expectation fails again: a token that now passes,
> fails at a different expectation, names a block the file no longer
> declares, or draws more values than it records is a failure with the fix
> named (re-record it, or delete the entry if the test was environment-
> dependent — never add a sleep). `brievc test FILE --regress FILE` runs
> every token in a regression file (`#` comments and blank lines skipped)
> and fails if any no longer reproduces. A kept token is a regression entry.
> Unseeded blocks keep the §8.11 semantics unchanged.

## 9. Functions, transactions, nodes, objects, and cells

### 9.1 Functions

```briev
defn add(left: Int, right: Int) -> Int [true][term == left + right] {
    term left + right;
};
```

`term expression;` completes the current callable or convergence step. Briev has no `return` keyword.

**The term rule (2026-10-16, term-semantics plan).** `term` has three shapes, and one gate:

- `term expression;` — a VALUE term. In a defn it returns unconditionally. In a txn/node convergence body it is **P-gated**: when the item's precondition P still holds at the term, the firing stops (the txn commits, the node stops firing); when P no longer holds, control CONTINUES past the term into the rest of the body. A value term inside `when`/`match` targets the nearest enclosing item.
- `term;` — the BARE term. P-gated by the same rule: P met ⇒ stop (returning void / stopping the firing); P unmet ⇒ continue into the rest of the body. With no enclosing contract it is an unconditional stop.
- A final bare expression (no `;`) — the **tail** — is a defn body's implicit value, an UNconditional return: `defn double(x: Int) { x * 2 }`. A final `match` is the tail too (the json-shaped body). Tails are defn-only: txn/node convergence bodies spell `term` explicitly, and `when` bodies are execution blocks (a missing `;` there stays a syntax error). A VALUE tail in a `-> Void` body is a type error; a Void tail is fine.

**Arrowless output inference (2026-10-16).** When a `defn` or `txn` omits
`-> T`, its first value site (`term expression;` or a value tail) determines
the result type. Every reachable return must agree with that type. A body
with no value site has result type `Void`, and nodes are always void.
A `defn` contract is optional in either case (§10.1).

```briev
defn double(x: Int) {
    x * 2
}

defn double_with_term(x: Int) {
    term x * 2;
}

defn complete(ready: Bool) {
    when ready {
        term;
    }
}
```

Both doubling functions infer `Int`. The tail has no semicolon, while
`term x * 2;` returns the value explicitly. `complete` infers `Void`.
When `ready` is true, the bare `term;` exits the function without a
value. Otherwise, reaching the closing brace completes it with no value.

A body-less internal signature uses `defn` with its contracts/effects and is staged until an implementation is supplied. There is no `sig` declaration.

**2026-08-14 (generic `defn f<T>`):** a definition may declare type
parameters — `defn first<T>(xs: List<T>) -> T`. At each call site the
compiler infers the type params from the arguments (`first(items)` where
`items: List<Int>` binds `T = Int`) and substitutes them into the parameter
and return types. Codegen is **type-erased**: the body is emitted once, and
a `T`-typed value is a boxed i64 (matching the boxed ABI); there is no
per-instantiation code duplication. A nullary generic (`new_stack<T>()`)
binds its type param from the enclosing binding's annotation when the
arguments do not constrain it. An argument that cannot unify with the
generic parameter shape is a type error.

**2026-10-13 (typed variadic `defn`/`txn`).** A runtime `defn` or `txn`
may declare a final TYPED rest parameter:

```briev
defn sum(...xs: Int[<=8]) -> Int [true][term >= 0] {
    term fold the rest elements;
};
// sum(1, 2, 3) and sum(7) are both valid; sum() is not (min defaults 0 —
// adjust with [>=1] when an empty call is a mistake).
```

The rest is a STATIC-arity specialization: each distinct call-site arity
instantiates one monomorphized copy of the callable before typecheck.
There is no allocation and no per-call cost — the emitted body is a
fixed-arity function taking the rest elements as ordinary parameters.

In the body and contracts, the rest name is the compile-time list of the
received elements: `xs[0]`, `xs[1]`, …, `xs.Count#()` — all static per
instantiation. Element access uses the ordinary index/length operations.

Rules:
- `...` must be the FINAL parameter and carries the ELEMENT TYPE — a value
  type (`Int`, `Float`, `String`, …), not `Expr`. A `...name: Expr` rest
  remains the §18.2 compile-time composite channel; the two are
  distinguished by the element type.
- Bound suffix (delimiter contract, §5.1 — `[]` is containment/bound):
  `[<=N]` maximum count, `[>=M]` minimum count, `[>=M, <=N]` both. No
  suffix → default cap 16 with a warning; the hard ceiling is 64 (beyond
  it the diagnostic directs to a `List<T>` parameter).
- Call-site count below the minimum or above the bound is a compile error
  naming the callable, the declared bound, and the received count.
- Runtime-determined arity is a `List<T>` parameter — that is the tool for
  dynamic counts. There is no runtime splice (`f(a, ...list)`); a rest
  binds only statically-counted trailing arguments.
- Instantiations are internal (like generic instantiation): the original
  declaration remains the author's source for diagnostics; errors inside a
  specialized body carry provenance back to the call site. Each
  instantiation is emitted as an ordinary fixed-arity callable named
  `name__arity` in generated IR (e.g. `sum__3` for `sum(1, 2, 3)`); the
  author's source name is unchanged.
- `txn` takes the same rest rule; reactor analysis runs per
  specialization. First retired surface (2026-10-14): the `syscall0..6`
  wrapper families collapsed into one variadic
  `syscall(nr, ...args: Int[<=6])` (std/posix/syscall.bv) — the body
  dispatches on `args.Count#()`, folded to the live arm per instantiation.


### 9.2 Callable types and closures

Callable types use signature shape directly:

```briev
let transform: (Int) -> Int = value => value + 1;
```

Named functions and transactions may be used as values when their effect and ownership requirements fit the expected callable type.

Closures capture lexical bindings. Captures participate in ownership, lifetime, and effect checking.

### 9.3 Transactions

```briev
txn increment()[counter < Max][counter >= 0] {
    counter = counter + 1;
    term;
};
```

Prior-state `@value` references (for postconditions such as
`counter == @counter + 1`) are **staged**: the `@` raw-literal prefix is
removed, and prior-state expression syntax is not yet implemented. Until then,
transactions must express their postconditions without prior-state reads.

A transaction is atomic with respect to its declared state transition. `rollback;` or `rollback reason;` aborts and reverts the current transaction/reactive firing.

A txn body's `term` follows the term rule (§9.1, 2026-10-16): P met ⇒ the txn commits and the firing stops; P unmet ⇒ control continues into the rest of the body. A txn's output (if any) may be declared with `-> T` or inferred from its first value term.

```briev
when invalid_input {
    rollback InvalidInput;
};
```

`rollback` is invalid outside rollback-capable transaction/reactive contexts.

A `txn` may declare a final typed rest parameter with the same rule as
`defn` (§9.1, 2026-10-13); the reactor analyzes each specialization as an
ordinary transaction.

### 9.4 Nodes

A node is a reactive transition that may fire when its precondition is satisfied.

```briev
node update [pending][!pending] {
    pending = false;
    term;
};
```

The keyword is `node`; `rct` is not source syntax.

A node's precondition declares **eligibility**; its postcondition declares
**completion**. The compiler derives the causal wiring between nodes from
the contracts (who enables whom) and refuses any reactive cycle whose
nodes declare no completion — a cycle that cannot be shown to quiesce
carries no liveness obligation and does not compile. `--explain-causality`
prints the derived wiring ("what fires into what") for inspection.

A node body's `term` follows the term rule (§9.1, 2026-10-16): P met ⇒
the node stops firing; P unmet ⇒ control continues into the rest of the
body. Nodes are always void — no output, no tails.

#### 9.4.1 Chains (`chain` / `into`, 2026-09-22)

A chain is a top-level sequencing block that desugars at parse time to
ordinary nodes (one per step). It is core-language sugar — identical in
`.bv` (software) and `.ebv` (hardware) programs.

```briev
chain power_up [dc_present] {
    u_buck5.en = high;          // action → node power_up_1
    into u_buck5.pgood;         // sign-off → ANDed into all later guards
    u_buck3.en = high;          // action → node power_up_2
    into u_buck3.pgood;
    u_core.en = high;           // final step → node power_up_3
};
```

Desugar rule:

- Every maximal run of actions between `into` markers is one step.
- Step `N` becomes `node <chain>_N [base ∧ s₁ ∧ … ∧ s_{N-1}] { body }`,
  post `[true]` (the body does the work). The base guard is optional
  (omitted → `[true]`).
- `into <cond>;` is the sign-off: `<cond>` is ANDed into every LATER
  step's precondition. It is a *condition* — a real boolean (a pin
  comparison in `.ebv`, a state expression in `.bv`) — never an invented
  pseudo-fact.
- A chain must contain at least one action, and must not end in a
  sign-off (a trailing `into ...;` gates a later step that does not
  exist — a parse error).

`await` is unrelated: it consumes a `Task<R>` handle (§12.2). `keep` is
unrelated: it transfers ownership. `chain`/`into` are new keywords; a
bare `trg` name as a chain sign-off is not a form — write `into <trg>;`.

#### 9.4.2 Static `hold` laws

A `hold G { F₁; …; Fₙ };` declaration expresses `G ⟹ F₁ ∧ … ∧ Fₙ`.
At file scope or in an `obj` or `type` body, the compiler propagates those
facts and verifies their consistency for satisfiable guards.

```briev
obj Sensor { hold temperature > 100 { thermal_alarm = true; }; };
hold usb_attached { j1.vbus.voltage = 5.0V; };
type Regulator { pin in: Power; pin out: Power; pin gnd: Ground;
    hold in.voltage >= 5V { out.voltage = 3.3V; }; };
```

Electronics law facts are conditional drives: a drive forcing the same net
to a different voltage under a jointly-satisfiable guard is a shorted
supply. Top-level facts are program-global. Declarations inside an object
or type apply to each instance.

**Software assignment laws.** A body assignment supplies both the update
and the equality it must maintain. For example:

```briev
let doorOpen: Bool = false;
let indicator: Bool = false;

hold doorOpen == true {
    indicator = true;
}
```

If the guard holds at initialization or becomes true during a transition,
the compiler establishes the equality before the new state can be observed.
It may omit the update when the equality already holds. While the guard
holds, a write that contradicts the equality on a reachable path is a
compile error. A path on which the guard cannot hold may write a different
value. In particular, a transition that closes the door and turns the
indicator off together is valid when observers see the resulting state as
one transition. After the guard becomes false the law places no constraint
on the indicator. If separate observers can see intermediate writes, the
compiler must preserve the law at those boundaries or diagnose the conflict.

Two laws requiring different values conflict only where both guards can
hold in the same state. The compiler applies this rule to each law, including
when a write agrees with one law and conflicts with another. An unresolved
proof should identify the guard, the write, and the missing fact.

*Implementation status.* The compiler establishes file-scope software
assignments to private Boolean globals with literal initializers and a
constant guard or a guard that tests one such global. Locals in flat scripts
are outside this subset. It checks sequential writes
and uses the current values at each guarded path. Parallel observers,
aliased storage, and chained or instance-local assignment laws require
additional analysis. See the [HIR activation plan](../docs/plans/2026-12-15-110926-software-hold-hir-activation.md).
Equality-form facts retain their meaning.

#### 9.4.3 Lifecycle laws (2026-10-15)

A top-level `hold` law whose single arm is a lifecycle command states the
program's **termination policy** instead of a fact:

- `hold G { endprogram; };` — the law `G ⟹ ended`. The compiler lowers it
  to a reactive monitor (a `__briev_lifecycle_N` txn: the reactor
  evaluates `G` every tick and ends the process when it holds — the same
  cost class as any reactive txn watching `G`).
- `hold G { reside; };` — open-ended residency intent. Compile-time only:
  residency is already the equilibrium behavior; the law suppresses the
  no-terminator warning while `G` is satisfiable.

A lifecycle law carries exactly one lifecycle arm and no facts. Fact laws
are separate declarations. The compiler may warn when it finds no explicit
process terminator (`endprogram`, `halt`, `trap`) and no reside law. A closed
hosted reactor still exits at quiescence under §11.5, even without one of
those terminators. Declared residency and external event waits follow their
runtime and target rules.

### 9.5 Objects

An object owns identity, lifecycle, logical state, ports, and reactive behavior in its parent reactor.

```briev
obj Enemy(damage: Event<Damage>) -> died: Event<EnemyId> {
    health: Int;

    node apply_damage()[damage.Ready][health >= 0] {
        health = health - damage.amount;
        term;
    };
};
```

Objects use traits and composition rather than parent inheritance.

#### Port semantics

Input ports expose two operations:

- **`port::Ready`** → Bool — runtime reflection on the port's internal state flag. True when a pending event is observable.
- **`port.field`** → payload member projection. Falls through to the payload type's declared fields (`damage.amount` where damage is `Event<Damage>`).

Output ports fire via ArrowAssign: `died <- value;` sets the shared slot's Ready flag and stores the payload. Wired consumers observe the same slot (shared storage — identity, not copy). Delivery order is deterministic — scheduler order, no implicit concurrency.

**Firing wakes blocked tasks (§12.2).** A task reading a payload member off
an unready port does not error — it suspends (`Waiting`) and registers as a
waiter on that slot. Firing drains the waiter list, re-marking each blocked
task schedulable. Wake is level-triggered: slot values are stable once
written, so re-entry converges. Reads outside any task keep the strict
error — top-level code gates on `::Ready`.

The native backend executes this contract identically: a wire is an `i64`
slot handle into the runtime event table; obj spawning allocates the
instance's output-port slots in its own pool row and binds input ports
positional to caller-supplied wires (a wire IS an integer). An `Event<T>`
parameter fed a plain value wraps it — a fresh slot allocated and fired
immediately, so the callee observes an already-ready event. Ports-only objs
(no members) participate as pools whose columns are exactly their ports.

Cells enforce sealing: external references to cell internals fail at compile time; only declared ports are externally visible.

### 9.6 Cells

A cell is a sealed state machine with an independent convergence membrane.

```briev
cell Timer(period: Duration) -> tick: Event {
    // owned state and internal nodes
};
```

- Communication occurs only through declared ports.
- Internal state is not externally visible.
- Cells and objects share input `(...)` and named output `->` syntax.
- Multiple outputs form a complete named product on every target.

Cells instantiate and dispatch like objects: `spawn CellName(args)` wires
input ports to shared event handles, creates fresh unready output slots,
and defaults internal state; `instance.txn(...)` calls the cell's own
members. Firing a cell's output port wakes tasks blocked reading it
(§12.2) — a cell is an ordinary participant in the reference scheduler.
`trg name @ source;` inside a cell parses into its internal trigger list;
trigger scheduling semantics are staged (typed ports are their
replacement).

### 9.7 Acceleration (`accel`)

`accel` is a keyword that may prefix a `node` or `txn` declaration.
It marks a native counted loop as a *parallel map over work-items*: the work
is expressed as an ordinary loop over a real counter, and the compiler may
coalesce the loop into one GPU dispatch of N work-items.

**Design A — the counter is a real state field, never virtual.** The program
declares and initializes the work-item counter explicitly (`let i: Int = 0;`),
bounds it with a counted-loop contract, and advances it in the body. No
compiler-synthesized variables: everything the loop does is visible in source.

```briev
let i: Int = 0;                       // work-item counter, explicit init
accel node force [i < nbodies][i == nbodies] {
    dv[i] = force_on(i);              // per-work-item compute
    i = i + 1;                        // native counted-loop advance
    term;
};
```

- The precondition `[i < N]` is the loop bound and the firing gate; the
  postcondition `[i == N]` is the goal ("loop until true"). Both reference the
  real counter — valid runtime checks, never an undefined variable.
- The compiler **proves** the counted loop is a parallel map: `i` is the
  counter (incremented in the body), and every store site to a state array is
  non-aliasing with every other store to that array across distinct work-items.
  The proof is joint over all store sites, resolves immutable body-local
  bindings, and may use precondition/path-guard facts to restrict the active
  work-item domain (for example, `(i & 31) == 0` makes `i >> 5` injective).
  Individually injective sites such as `y[i]` and `y[i + 1]` still collide
  across work-items and are rejected. Unsupported or mutable local indices are
  conservatively ineligible, with a diagnostic naming the original source
  index. Shared reads are permitted, and value types are flat. An admitted
  `when` guard is preserved in the emitted kernel: work-items for which the
  guard is false do not perform the store. An unproven body is silently kept
  on the CPU path with a remark.

**Dispatch.** On the GPU path, one dispatch of N work-items replaces the
N-firing loop: the runtime launches the kernel (the work-item id is the
counter value) and fast-forwards the counter to N so the loop's bound is met
after a single firing. On the CPU path, the loop runs natively — each firing
is one work-item. Cross-work-item data exchange is permitted only through
host-sequenced separate `accel` declarations, never within a single firing.

**Verification requirement.** In try modes, GPU deferral happens only when
the compiler verifies a speedup. The compiler must prove eligibility (bound,
write disjointness, flat value types, purity) and then either

- prove statically, for a compile-time-known N, that N exceeds the device
  crossover, or
- emit a runtime auto-tuning probe that measures both the CPU and the GPU path
  at program start, checks output equality within tolerance, and commits to
  the faster path.

If eligibility cannot be proven or the speedup is not verified, execution
uses the CPU path. An ineligible or unverified `accel` body is never an error
by itself, but a **keyword-marked** body that stays on the CPU path always
emits a default compile-time remark (one line naming the body and the reason —
proof failure or unverified speedup). The compiler's verbose diagnostics add
the full per-analysis detail; the one-line remark is not opt-outable.

**Force mode.** Under `--accel force` or `--accel try-all-force`, an
`accel`-keyword-marked body must offload: eligibility must be provable or the
compiler rejects the program, the speedup gate is skipped (the developer
asserts GPU wins), and a missing GPU at runtime is a runtime error — never a
silent CPU fallback.

**Policy selection.** The offload policy is a **compiler mode** (`--accel`,
2026-11-08), never source metadata:

- `--accel keyword-only` (default for `.bv`) — only bodies carrying the
  `accel` keyword are candidates, in try mode;
- `--accel try-all` — every eligible body in the module is a candidate,
  verified;
- `--accel force` — `accel`-keyword bodies must offload (see Force mode);
- `--accel try-all-force` — every body is tried and keyword bodies are
  forced.

`.abv` files default to `try-all` (the extension IS the GPU intent); an
explicit `--accel` always wins. There is no `off` value; `keyword-only` is the
default. Verbose diagnostics emit a remark for every analyzed body; the
one-line remark for a keyword-marked CPU fallback is always emitted. The
keyword and the mode feed the same verification pipeline.


### 9.8 GPU kernel synthesis tiers (2026-09-01)

When an `accel` body is proven eligible, the SPIR-V backend selects the
most efficient kernel form from the proven shape — never by keyword, never
by user request. Three tiers exist, plus a planned fourth; each tier's
recognition conditions are exact, and any body not matching a tier lowers
to the plain work-item kernel (always correct).

**Tier 0 — work-item (flat).** One invocation per work-item, local size
256. The counter binds to `GlobalInvocationId`. Every eligible body lands
here at minimum.

**Tier 1 — cooperative row.** A `foreach k in 0..K` whose body is a float
mul-add into a local accumulator, the counter used BARE as the row index
(`y[i] = ...`, `a[i*K + k]` — no `i / N`, no `i % N` anywhere in the
kernel statements), and `K` a literal multiple of 32. The workgroup IS
the row's team: local size 32, lane-strided accumulation
(`lane + t*32`, or `lane*4 + t*128` when vec4-eligible), one
`OpGroupNonUniformFAdd` reduce, one store per row. Requires the
`spirv_row_cooperative` lowering knob (on by default).

**Tier 2 — tiled GEMM.** The counter DECOMPOSED (`m = i / N`,
`n = i % N`) over a canonical dot-product body
`acc = acc + a[m*K + k] * b[k*N + n]`, with `M`, `N`, `K` literals all
divisible by 64. Synthesized: one workgroup per 64×64 output tile
(local size 16×16), A/B k-panels staged through Workgroup shared memory
(two barriers per panel), 4×4 register tiles per invocation, loop-carried
accumulator phis. Falls back to Tier 0 for any non-matching body.

**Tier 3 — cooperative matrix (tensor).** LANDED 2026-09-02 (plan
`2026-09-01-m2-tensor-cores`); smem staging default + f16acc sub-tier
2026-09-04. Operand types choose the hardware path: `Bit`-rooted
**Float16** array fields qualify the GEMM for
`VK_KHR_cooperative_matrix` tensor-core lowering (f16 operands,
16×16×16 fragments). Float32 fields keep the Tier 2 exact kernel — the
3060-class hardware exposes no f32×f32 tensor shape, so tensor
precision is a TYPE-LEVEL decision the author makes, never a silent
compiler trade. Gate: the device extension must be present at runtime;
absent devices take the Tier 2 kernel. Two disclosed sub-forms:
- **smem staging** (default, `spirv_coopmat_smem: 1`): scalar fills
  stage A/B k-panels through Workgroup arrays; cooperative-matrix
  loads read from the staging arrays; 2-stage double-buffer pipeline,
  one barrier pair per panel. 0 = direct SSBO fragment loads (the
  pre-staging form; validated +23% slower at 8192³, parity at 4096³ —
  ledger 2026-09-04b).
- **f16 accumulate** (`spirv_coopmat_f16acc`, gate ≤1e-2 vs the
  f32-acc tier, which stays the correctness reference): the mma
  accumulates in f16 — the Ampere double-pump class. The staged
  pipeline's dispatch geometry follows the SAME dispatch predicate as
  Tier 2 (`(M*N / (16*R*64)) * 32`, R = `spirv_coopmat_tile_rows`,
  default 4 — sweep-confirmed optimal, ledger 2026-09-04b).

**Tier 4 — native backend tier (planned).** Per-vendor native codegen
as a projection of the SAME frontend plans: a Briev-owned PTX emitter
(`mma.sync`/`ldmatrix`/`cp.async`) for NVIDIA tensor-class workloads,
selected by device probe, with the portable Tier 0–3 path remaining
the base tier and the fallback. Motivation is measured, not assumed:
the portable ceiling through vendor SPIR-V lowering is a structural
variable (the f16acc-vs-f32acc delta bounds it); the coopmat ceiling
microkernel measures it per driver era and the number gates this
tier's mandate. Doctrine and tier architecture:
`docs/architecture/abv-gpu-doctrine.md`; campaign:
`docs/plans/2026-09-04-beyond-coopmat.md`.

**Vec4 eligibility gate.** A field participates in wide loads only when
its element is 32-bit float-shaped, its count is a multiple of 4, its
projection offset is 16-byte aligned, AND the load index is provably
4-divisible after substitution (`expr_provably_mod4_zero`: products prove
via either factor, sums via both, division/modulo reject). Unproven
fields load scalar — never speculatively.

**Projection layout rule.** Device projections are name-sorted, packed,
EXCEPT vec4-eligible arrays aligned up to 16B
(`FnLowerer::projection_offsets` — the single definition; kernel member
offsets, runner literals, and the runtime's declared `proj_offset` all
derive from it). Host layouts stay packed; the runtime copies per field.

**Dispatch geometry contract.** The kernel's work mapping and the
launcher's grid derive from ONE predicate per tier
(`is_cooperative_shape`, the tiled plan match) — kernel emission and
runner dispatch can never disagree. Grids are X-flattened (this driver's
Y dispatch dimension is inert); tile coordinates decode from
`gl_WorkGroupID.x`.

**Launch modes.** Per-call synchronous launches pay a fence-wake tax
(~33µs measured on this class of device) on top of ~7µs submission; loop
deployments use batched submission (K identical dispatches, one fence).
Batched launches require launch-invariant host scalar state — the
cooperative counter reset satisfies this by construction.

### 9.9 Graphics evaluation and rasterisation (Staged)

**Staged.** This section specifies graphics in Accelerated Briev. The current
compiler implements native compute and a restricted graphics plan with
inspection and GLSL ES 3.00 shader generation for WebGL2. A host must still
compile, link and submit each draw. This section supersedes
proposals requiring stage declarations on shader functions or nodes.

#### 9.9.1 Evaluation and binding

A draw binds a value-producing `defn` to typed inputs, a primitive topology and
output attachments. The binding establishes which values are shared by the draw,
which vary per instance or vertex, and which outputs are required per fragment
or sample. The same value type may appear at several frequencies. Identifier
spelling, storage layout and the presence of a vector or matrix type cannot
establish an evaluation frequency.

Ordinary function, contract and effect rules apply. Pure helpers may be used
at every legal frequency. A helper with no binding remains constrained by its
operations until use. A draw must resolve every required input, output and
resource unambiguously. Resource updates and draw submission retain the
transaction and reactive scheduling semantics of §§9.3–9.4. Shader evaluation
does not implicitly fire a node or commit host state.

#### 9.9.2 The raster boundary

The standard graphics operation `raster(clip, payload)` relates vertex values
to values at covered locations of the primitive assembled by the draw.
`clip` supplies one homogeneous four-component floating-point position per
vertex. The payload supplies the values to transfer. The result has the
payload's logical structure with interpolation requests resolved. A call
describes a collective operation. Evaluating it as an identity on one vertex
is invalid.

The following staged fixture binds both inputs per vertex and the result to
a four-component colour attachment.

```briev
import { Vector } from "std/types/tensor.bv";
import { raster } from "std/graphics.bv";

defn paint(clip: Vector<Float32, 4>, tint: Vector<Float32, 4>) {
    term raster(clip, tint);
};
```

A single draw must establish one coherent clip position and raster boundary.
Multiple results may share that boundary. Incompatible boundaries, uncovered
paths to required outputs and uses outside a compatible graphics context are
errors. A fragment-only result cannot feed its own vertex inputs. An ordinary
shared draw value can be used on both sides without interpolation.

The standard graphics library exposes the compiler primitive through an
ordinary import. Resolve it by declaration identity, including through
aliases. An unrelated function named `raster` remains ordinary. The names
`paint`, `clip`, `tint` and the local spelling of the imported operation
carry no privileges. No stage keyword, `attr` entry or physical `spec`
property is required to select the execution stage.

#### 9.9.3 Interpolation and interfaces

Apply the following rules to each live payload leaf, recursively through
records. The compiler must derive matching producers and consumers.

| Value or request | Required meaning |
|---|---|
| Floating scalar or vector | Perspective-correct interpolation at the default centre location |
| Integer scalar or vector | Flat selection of a single vertex value |
| `perspective(v)` | Perspective-correct interpolation of floating components |
| `linear(v)` | Screen-space affine interpolation of floating components |
| `flat(v)` | The draw's designated provoking vertex supplies the value |
| `centroid(v)` | Evaluate a compatible interpolant at a location within the pixel and covered primitive |

The default provoking vertex is the first vertex in the primitive's logical
order. A backend with a different convention must preserve the selected
value or diagnose the unsupported requirement. Centroid changes sampling
location, independently of the interpolation formula. It does not
request the geometric centre of the primitive. Reject contradictory
requests, centroid on a flat value, fractional interpolation of an integer,
and unsupported leaf types. Require a defined transfer for opaque resources
or a separate binding. A vertex position used for clipping is not itself an
implicit payload field.

Interpolation requests are semantic operations at the crossing. They must
survive helper expansion and field projection. Neither a change in colour
space nor normalisation is implicit. For example, interpolating normalised
vectors and normalising an interpolated vector generally give different
results. The compiler must preserve which computation the author requested.

#### 9.9.4 Inference, equivalence and failure

Infer legal execution domains from the draw bindings, data and control
dependencies, operation capabilities and raster crossings. Preserve the
distinction between the frequency at which a value varies and the domains
in which its computation is legal. Check called functions transitively,
including derivative requirements, control-flow uniformity and effects.
Compute dispatch (§9.7) cannot silently become a draw.

Pure graphics helpers admit ordinary returning `when` blocks and scalar
`match` expressions. A true guard executes its block through `term`. A false
guard continues with the remaining statements. Each such block and the
enclosing body require a final result. Independent guards retain their
ordinary semantics. A match evaluates its subject once and selects the
first matching arm whose guard succeeds. Only the selected result is
evaluated. Check all paths statically, require Boolean conditions and a
single common result shape, and keep local bindings inside their arm.
The predicate contributes to the result's variation even for constant arms.
A helper called inside a conditional region inherits its control dependencies.
Execution in an arm requires a stage legal for both its inputs and its
enclosing predicates. A uniform predicate cannot restore uniform execution
inside potentially varying control. After the join, execution resumes under
the enclosing control. Consumers determine which legal stages are needed.

The initial subset accepts unguarded scalar literals, bindings and wildcards,
with optional guards on bindings and wildcards. Require an unconditional
last binding or wildcard, or two complementary unguarded Boolean literals.
Joins carry one scalar, vector or matrix value. Rasterisation must remain
unconditional. WebGL 2 permits internal Boolean decisions and retains its
existing numeric input, transfer and colour restrictions. Loops, mutation,
recursion and effects remain outside this subset. `async` expresses scheduling
independence and supplies no branch condition.

The compiler may choose among proven equivalent implementations. Equivalence
includes numerical contracts, coverage, interpolation, resource observations,
ordering, evaluation count where observable and failures. Reassociation,
motion across rasterisation and duplication of effects require such proof.
A vertex-dependent value reaching a fragment consumer must pass through
a defined transfer. Never invent an implicit raster crossing.

If legal interpretations differ observably, identify the producer, consumer,
unresolved choice and the source changes that express each intended result.
If no legal placement exists, report the conflicting operations and the
unsatisfied capability. An unavailable target feature requires an equivalent
lowering or a capability error. Silent approximation is invalid.

See the [graphics architecture and conformance cases](../docs/architecture/graphics-pipeline.md).

#### 9.9.5 Typed host interfaces and checked submission (Staged)

A typed host and its target artifacts shall describe the same resolved
draw. Identity includes the entry, dependencies, input paths, element
types, rates, matrix layout, topology, target capabilities and ABI version.
Reject stale or mismatched bundles. Reconcile active inputs with device
reflection at link time. A host field names a shader input independently
of its device location.

Every active input must have a successful binding on every path reaching
a draw. A vertex or instance stream must cover the requested count at its
rate. Reject statically established violations. Elide a check only when
the proof covers all reaching paths and remains valid at use. Retain
runtime checks for dynamic sizes, foreign handles, ownership, context
health and device outcomes. Relinking, release and context loss invalidate
dependent binding facts. Restoration requires fresh resources and bindings.

An explicit uniform group belongs to one linked program. Before upload,
validate the group and capture independent values at each stage. Invalid
preparation cannot submit a prefix. A failed upload invalidates the entire
group's bindings, including writes the device may have accepted. Retry
the complete snapshot or discard and supply fresh bindings. Discard cannot
restore invalidated bindings. A successful upload acknowledges every member
together. It makes no claim about later clear, draw or presentation.

A checked frame orders upload, optional clear and draw. Stop at the first
failed phase and preserve its diagnostic. A caller relying on frame success
must wait for that acknowledgement before retiring pending work. Device
effects survive later failure and transaction rollback. Success reports
checked submission only. It does not imply GPU completion.

This section stages the typed contract without admitting new import or
binding syntax. The [WebGL2 library](../docs/architecture/graphics-pipeline.md#checked-uniform-groups)
offers explicit dynamic groups. Immediate operations retain their individual
Boolean results and log semantics.

#### 9.9.6 WebGL2 draw imports

A selective import such as `import { makePaint: paint } from "./paint.abv";`
in an RBV root binds the local name to a program constructor with one
`Int` context argument and an `Int` program result. The host supplies a
unique rate for each entry parameter. Multiple entries require rates
qualified by local name. Reject duplicate local names, repeated selection
of the same source entry, unknown entries and missing or ambiguous rates.

Resolve helper imports relative to each shader module. Compile the selected
draw and its descriptor together from source for the current host build.
The packaged program must work without the original source or sidecar files.
Creation retains the WebGL library's zero-on-failure and log semantics.
Input binding and device checks follow the [WebGL2 host contract](../docs/architecture/graphics-pipeline.md#import-a-draw-into-an-rbv-page).

## 10. Contracts, invariants, and watchdogs

### 10.1 Contracts

Callable and transition contracts use precondition/postcondition brackets:

```briev
defn square(x: Int) -> Int [x >= 0 && x <= 1000][term == x * x] {
    x * x
}
```

| Contract | Meaning |
|---|---|
| `[p][q]` | Precondition p and postcondition q |
| `[p]` or `[p]]` | Precondition p alone |
| `[[q]` | Postcondition q alone |
| `[!/x]` | Precondition `!x` and postcondition `x` |
| `[!/!x]` | Precondition `x` and postcondition `!x` |

**Staged consistency.** The one-sided forms apply in callable contract positions. No filler `[true]` is required. Parse delimiters in contract context, preserving nested expressions and subsequent watchdogs. An omitted side contributes logical truth while remaining distinguishable from written truth. A single bracket guarding a statement retains §10.2 semantics. Ordinary `defn` rejected the asymmetric spellings in the 2026-12-26 debug probe. Until support agrees, `[p]` and `[true][q]` express the corresponding conditions there.

```briev
defn identity(x: Int) -> Int [[term == x] { x }
defn positive(x: Int) -> Int [x > 0]] { x }
```

**Staged effect guarantees.** Both callable contracts and consumer `check` statements can require §17.2 descriptors. In `[[term == x && !::Blocks]` the equality covers successful returns and the blocking restriction covers every reachable execution, even a path that never returns. Static requirements apply independently of exit, including cleanup and failure. For `[[data.Count#() > 64 || !::Allocates]` establish physical allocation freedom for every admitted input of length at most 64. Track dependencies on the appropriate input version. An unknown effect cannot discharge a hard guarantee. An effect clause alone cannot establish progress.

Omitted clauses retain implicit provenance. The compiler must distinguish omission from an explicitly written tautology.

Explicit `[true][true]` is invalid everywhere: it asserts nothing (`true ⇒ true` is trivial), so it records no substantive obligation despite its explicit provenance.

The `axiom` contextual keyword may prefix a callable or transition declaration. Its effect is scoped to the contract: preconditions remain fully proven, while postconditions are taken on authority — discharged by declaration instead of proof. The postcondition stays visible and usable to every caller (range narrowing, bounds extraction consume it unchanged); what is skipped is only the author's own discharge obligation. The explicit-tautology rejection above applies unchanged under authority: `axiom defn f() [true][true];` is still invalid. Every authoritative contract enters the verification ledger.

```briev
axiom defn codec(x: Int) -> Int [x >= 0][result <= x * 2];
```

Contracts are **mandatory** (present and non-trivial) on `node`, `txn`, and `asm` declarations: the reactor uses the pre/post pair to prove and classify the transition. `defn` contracts are optional; `cell` declarations do not require a contract.

Type invariants must be proven across construction and every mutating transformation.

A required transition contract must have at least one substantive side. One-sided syntax does not waive convergence or target-specific obligations.

### 10.2 Inline guards and gates

```briev
[ready] process();
[converged];
```

- `[condition] statement;` guards one statement.
- `[condition];` is a convergence gate.
- `[condition] { ... }` is invalid; use `when` for blocks.

### 10.2.1 Liveness checks — `check`

```briev
check <expr>;
```

**Staged descriptor checks.** `check !decode::Allocates;` applies at the consumer, including a module-level compile-time check. `check !::Allocates;` inside a callable queries its whole implementation. Both require positive evidence regardless of migration policies for ordinary checks. A failed or unknown requirement is a compilation error. No runtime assertion is inserted.

A liveness check asserts that `<expr>` holds at this point in execution. The
solver returns one of three verdicts:

1. **Proven** — the constraint follows from known facts (contracts, guards,
   initializers, prior checks) and the check is eliminated: zero cost.
2. **Refuted** — the established facts contradict it. The diagnostic says so and
   asks for the check to be removed or the making code fixed.
3. **Unproven** — nothing decides it. The diagnostic names how to establish it (a
   `when` guard or an initializer) or points at the dynamic boundary idiom
   (`Result` / `when`) instead of an assertion.

**There is no runtime assertion to emit.** An unproven check is *never* lowered to
a runtime branch; the backend emits nothing for it, so an unproven check cannot be
"enforced later". What happens instead is staged by policy (2026-11-16):

| `policy:` in `config/contracts.dbvl` | Unproven `check` / unprovable call precondition |
|---|---|
| `deny` (this repository) | compile error |
| `warn` | warning, compilation continues |
| `allow` (absent file or row) | accepted silently — the migration stage |

The same three-stage policy governs the *call-site* rule: every call to a
contracted `defn` must prove the callee's precondition from the facts at that
point, or be reported with the argument-substituted goal.

**Guard shape decides what a caller can prove.** The facts a guard contributes
depend on how it is written, and this is the difference between a contract that
discharges and one that does not:

```briev
defn exp_of(exp8: Int) [exp8 >= 0 && exp8 <= 255][term >= -149 && term <= 104] -> Int {
    when exp8 > 254 {        // fall-through fact: exp8 <= 254  — a BOUND
        term 1 - 150;
    };
    when exp8 == 0 {
        term 1 - 150;
    };
    term exp8 - 150;
};
```

Written the other way, the identical first condition leaves only a disequality
(excerpt of the same function, first guard replaced):

```briev
    when exp8 == 0xFF {      // fall-through fact: exp8 != 255  — a DISEQUALITY
        term 1 - 150;
    };
```

For a byte field the two guards are the same condition, but only the range form
leaves the upper bound a callee's `[exp8 <= 254]` precondition needs. A
disequality narrows an interval only when a bound already sits exactly on that
constant, so it cannot supply a missing one. When a contract needs a bound, spell
the guard as a range.

After a successful check, the solver records `expr` as a known fact, strengthening downstream proofs and enabling further optimization.

`check` may appear in any function body (`defn`, `txn`, `node`). In a looping
context it is an assertion *about each pass* — proved once from the invariant and
the guard facts, not re-evaluated at run time. In a non-looping `defn` it
documents and verifies the programmer's assumption about the input domain.

### 10.3 Watchdogs

Watchdogs occupy a dedicated grammar slot after a contract.

```briev
txn poll()[ready][done] ?[progress] within 10ms -> on_timeout() {
    // body
};

txn critical()[ready][done] ![progress] within 100cyc {
    // body
};
```

- `?[condition]`: optional watchdog enforcement.
- `![condition]`: required watchdog enforcement.
- Canonical duration units are `cyc`, `ns`, `ms`, `s`, and `min`.

The watchdog `?`/`!` forms are contextual and do not conflict with expression propagation or compile-time expansion.

### 10.4 Loop invariants

A `foreach` may state an invariant in brackets between its binder and `in`:

```briev
defn count(n: Int) [n >= 0 && n <= 1000][term >= 0] -> Int {
    let acc: Int = 0;
    foreach i [acc == i && i <= n] in 0..n {
        acc = acc + 1;
    };
    term acc;
};
```

The bracket is optional; without it the loop is unchanged. It sits before `in`
because the iterable is parsed as an expression and a postfix `[` is the index
operator, so `0..n [I]` would read as indexing the range.

The invariant is an **inductive hypothesis**, not an assertion: it is assumed at
the loop head and must be shown to survive one pass. Verification is the
while-rule, three loop-free obligations:

| Obligation | Assumed | Required |
|---|---|---|
| entry — `<fn>_init` | the precondition and the prefix statements that reach the loop | `I` |
| preservation — `<fn>_preserve` | `I` and `i` in range against the snapshotted endpoints | `I` after the body and `i + 1` |
| exit — `<fn>_exit` | `I` and `i` past the snapshotted end | the postcondition |

All three must hold; a partial set proves nothing about the function. Each
failing obligation is reported under its own name, so the author sees which one
broke rather than a single undifferentiated failure.

A reachable `term` before the loop (`<fn>_return_prefix`) or inside its body
(`<fn>_return_loop`) is a normal return and must satisfy the callable's
postcondition under the facts available at that point; returning paths are
removed from `_init` and `_preserve`. A decomposed proof is a conjunction: when
any obligation is not proven, its siblings are not reported as proven.

The loop's lower and end endpoints are snapshotted after the prefix runs, so a
body that mutates a variable used in the range does not move the loop bound.
`_preserve` and `_exit` do not re-assume the entry precondition: the loop may
have written a variable the precondition talks about, so facts that must
survive an iteration belong in the invariant. A `_return_loop` VC that fails
only under an abstract invariant state is not a concrete counterexample by
itself: the verifier reports a hard violation only when bounded symbolic
replay from the executed prefix reaches a failing return, and otherwise leaves
the obligation unresolved.

**Bound safety is the author's obligation.** `Int` wraps at 64 bits, so an
invariant must bound the values it reasons about individually *and* survive the
growth step. `acc >= 0` alone is not preserved — it can wrap. `acc <= K` is not
preserved by `acc = acc + i` when `i` is unbounded. `acc == i && i <= n` with `n`
bounded does both.

This is distinct from §10.2's statement guards (`[cond] stmt;`) and convergence
gates (`[cond];`), which assert on every pass. The loop invariant is the
hypothesis that makes the loop's obligations provable at all.

When no invariant is written, the prover **infers** one. Candidate conjuncts
are drawn from the code itself — `v == i`, `v >= 0`, `v >= lo`, `v <= hi` for each
variable the loop writes and for the loop variable — and a candidate is kept only
if the precondition establishes it at entry *and* one pass preserves it. The
survivors are conjoined.

Candidates are filtered one at a time, so a conjunct that is inductive only
alongside another is dropped: the usual Houdini trade, which keeps the procedure
linear in the candidate count. An inferred invariant is then proved exactly as a
written one — entry, preservation and exit are all still discharged, so nothing is
assumed. A loop whose contract cannot be proved stays unproven even when a
conjunct is inferred.

### 10.5 Loop invariants on `node` and `txn`

A `node` or `txn` states its loop invariant as a **third** contract bracket:

```briev
txn tick(x: Int, done: Int) [x >= 0 && x < 1000][done == 1][x >= 0] {
    x = x + 1;
    done = 1;
};
```

The slot is unambiguous: after a contract the parser expects a terminator, and
the watchdog forms start with `?` or `!`, so a third `[` can only be the
invariant.

There is no index range here. The body runs **until the postcondition holds**, so
a pass is guarded by the *negation* of the postcondition and two obligations are
proved:

| Obligation | Assumed | Required |
|---|---|---|
| entry — `<fn>_init` | the precondition | `I` |
| preservation — `<fn>_preserve` | the precondition, `I`, and `¬post` | `I` after one pass |

A `term` in a `txn`/`node` body ends the current pass, not the callable: the
loop repeats until the postcondition holds, so pass-end states remain invariant
obligations. A source convergence gate (`[cond];`) can retry from the gate
without checking the postcondition, so loop obligations do not claim a proof for
a gated transaction; a concrete violation is still reported and the remaining
case is skipped with that limitation.

There is deliberately **no progress obligation**. Showing that the body actually
drives `post` towards truth needs a *variant* — a measure that strictly decreases
and is bounded below — which the language does not yet express. The invariant
therefore gives partial correctness of every pass; termination of a convergent
body remains unproved. This is the same gap as the `beginprogram` rule above,
where "provably reachable" is checked as a shape on the source rather than proved.

### 10.6 Loop variants

A `node` or `txn` may state a **variant** after its contract: a measure that
explains why the loop makes progress.

```briev
txn converge(x: Int, done: Int) [x >= 0 && x <= 100][done == 1][x >= 0] variant [100 - x] {
    x = x + 1;
    done = 1;
};
```

`variant` is an ordinary identifier followed by one bracketed expression. No new
token is introduced, and no existing program can reach the position: after a
contract the parser expects the body or a terminator.

Two obligations, both loop-free:

| Obligation | Assumed | Required |
|---|---|---|
| bounded — `<fn>_variant_bound` | `pre ∧ I ∧ ¬post` | `0 <= V` |
| decreases — `<fn>_variant_step` | `pre ∧ I ∧ ¬post`, with `V` snapshotted at entry | `V` after one pass `<` the snapshot |

The snapshot is how "strictly decreases" is stated: the entry value of `V` is
recorded under a name in the antecedent, and the postcondition — evaluated in the
**final** state — compares against that name. Without it a postcondition could
only compare final values to each other, which cannot express progress.

With §10.5's entry and preservation obligations, a variant makes a convergent
loop's **termination** provable rather than merely its partial correctness. That
is precisely what the `beginprogram` rule asks for when it requires the goal to be
"provably reachable" — until now, a shape check on the source rather than a proof.

A non-decreasing measure is reported, not ignored: `variant [x]` on a loop that
increments `x` has its **bound** obligation proved and its **step** obligation left
unproven, so the author sees exactly which half is wrong.

A `foreach` needs no variant — its trip count is bounded by the range — and a
variant without an invariant is not accepted: the decreasing obligation is stated
under `I ∧ ¬post`.

### 10.7 What is verified today

Contract checking is **partial, and honest about it**. The prover reasons over a
pure-integer subset; a body outside that subset is reported as *skipped* — never
assumed, and never silently passed.

**Candidates.** A declaration is examined when it carries an explicit,
non-trivial contract and is a `defn`, a `txn` or a `node` (including `export` and
`sync` wrappers).

**Not candidates — not even examined.** `$defn` / `$txn` compile-time
declarations, `defn`s that are *members* of a type, and `cell` declarations. The
verifier's entry point is the top-level declaration, so these never reach it.

**Supported inside a candidate body.** Integer arithmetic and comparisons, `let`,
`when` guards, `check` / `gate` facts, calls to callees that carry a value summary
or an explicit postcondition (§10.7.2), and `foreach` over a range — with an invariant (§10.4) or one inferred —
plus the invariant and variant clauses of §10.5 and §10.6.

Since 2026-11-16 the model also decides three interval families and one
intrinsic, all of which are exact rather than heuristic:

| Fact | Rule | Why it is sound |
|---|---|---|
| mask range | `x & M ∈ [0, M]` for literal `M >= 0` | the AND cannot set a bit above the mask |
| masked-plus-offset | `(x & M) + n ∈ [n, M+n]` for `n >= 0` | interval translation |
| literal-shift bounds | `1 << 24` folds to an exact word | pure-literal folding; out-of-range shifts do **not** fold, and an integer zero divisor is rejected by the proof obligation |
| explicit-width raw `Load#(addr, w)` | `∈ [0, 2^(8w)-1]` for literal `w` in `1..=3` | the backend emits `load i{8w}` then zero-extends (`emit_load`) |

`Load#` stops at 3 bytes on purpose: at `w = 4` the load equals the word width
on wasm32, so zero-extension is the identity and the value may read negative —
claiming `[0, 2^32-1]` there would be a false proof. Two textually identical
loads are also kept distinct, so `a - b` never folds to zero across a possible
store.

**Call sites use the callee's contract, not its body.** Proving a caller's
obligation may assume the callee's *declared* postcondition (parameters
substituted by the arguments, `term` by the call expression itself). Only that
one conjunct is taken — no transitive expansion, no result-free postcondition,
no literal-`false` postcondition, no self-recursion.

**Skipped, with a named reason.** Field access, indexing, buffers, floats,
*conversion* casts (§15.6), `match`, unsummarised intrinsics, and — since handles
are admitted (§10.7.2) — claims *about* a handle's content, cross-handle length
algebra, and handle-returning contracts that speak about the value. The reason
names the construct and the declaration:

```
info: --verify-bodies skipped: float_to_str: type Custom("Float") is outside the signed 64-bit word model
```

Skips are advisory. They mean *nothing was proved here*, which is different from
both "proved" and "refuted", and the report keeps those three apart.

**Why a name moves without the total moving.** Admission gates are ordered, and a
skip names only the *first* gate that fired. Legitimately widening one gate
re-attributes its bodies to whatever gate they were really blocked on — modelling
`Load#` ranges moved 236 skips from "no value summary" to type-gate reasons
without changing the proven total. So a bucket's size is not its fix's payoff, and
census numbers must be read per reason, not in aggregate.

**Consequence.** Compile-time metaprogramming and type members are never
candidates (measured: `lib/std/numeric.bv` holds 6 `$defn` and 0 plain `defn`),
but the library is no longer "not paid for": on `brievc 0.2.0` the full `lib/std`
corpus (92 files) reports **2216 proven obligations**, **101 unproven**,
**13 308 skipped** and **0 violated**.

**Read that as work done, not as surface — and the difference is two orders of
magnitude.** Those totals count one entry per declaration **per compilation unit**
(§10.7.1), and the prelude injects `std/iterator.bv` into every native unit. The
same corpus at 0.3.0, with each entry attributed to the file or to an import:

| | proven | unproven | skipped |
|---|---|---|---|
| entries (declaration × unit) | 2 216 | 101 | 13 308 |
| **own** (declared in the corpus file) | **40** | **6** | **404** |

So **97% of the reported skip surface is imported code re-examined per unit**, and
99% of the proven entries are the same. The library's own verified surface is 40
proven obligations and 404 declarations outside the model — a target one can
actually plan against, and the reason a skip count must never be quoted without
its origin split.

The six own unproven entries are the whole gap, named:

| declaration | file | blocker |
|---|---|---|
| `ip_v4` | `std/net/socket.bv` | needs disjoint-bit OR reasoning |
| `sha1_padded_len` | `std/net/sha1.bv` | needs modular arithmetic |
| `is_alpha_loop`, `is_numeric_loop` | `std/string.bv` | postcondition `i == s::Length` — counter-versus-length |
| `pf_exp` | `std/cast_lanes.bv` | a path returns a call to the recursive `pf_exp_digits`, whose declared post bounds only its first component; stating the domain in the precondition was tried and does not close it |
| `read32le` | `std/ffi/xxhash.bv` | **newly visible**: before attribution it was one of 101 indistinguishable entries |

The remaining 95 `unproven` entries are `pf_exp` again, once per unit, because
`cast_lanes.bv` is prelude-baked.

### 10.7.2 What 0.2.0 decides that §10.7 did not (2026-11-17)

Six families below were admitted for the `0.2.0` release. Each is *exact* — a
statement about the program the compiler emits, not a heuristic — and each names
what it refuses as carefully as what it decides.

**Opaque handles.** `String` and `Data` are word-sized handles with **no value
semantics**: passable, reinterpretable, never ordered, never compared for content.
Admitting them cannot produce a proof about text, which is why it is safe at all.

A **representation** cast is identity on that word and is erased before the walk;
a **conversion** is never modelled. The pair decides, not the direction (§15.6):

| Pair | Kind | Modelled as |
|---|---|---|
| `String ↔ Data`, `Data ↔ Int` | representation | identity on the word |
| `String → Int`, `Int → String` | conversion (parses / formats) | never |

**Length atoms.** For a String, `s::Length` counts stored bytes and
`CharCount#(s)` counts Unicode scalar values. For example, `"é"` encoded
as UTF-8 has two bytes and one scalar value. For exact immutable UTF-8 values the body verifier can
evaluate both measures on successful return through checked concatenation
and contiguous slices at scalar boundaries. It can compare exact contents
(including embedded zeros) and read an in-bounds byte from the data region.
Unknown effects or possible writes through aliases prevent reuse of these
facts. This bounded reasoning imposes no program size limit.

For symbolic handles the body verifier assigns
a distinct non-negative integer atom to each measure of each handle. The atom is keyed on the base's *symbolic value*, not
its text, so `s::Length` in two places is one quantity, `a::Length` and
`b::Length` stay distinct, and a rebinding yields a new atom instead of carrying
the old length across. For an otherwise unknown measure, only **lower bounds at or below zero** are decidable from
it: `term::Length >= 0` proves; `== 1`, an upper bound, or a comparison against
another handle's length is content/length-algebra reasoning and stays out.

**String data region.** `StringData#(s)` returns the `String`'s byte region as a
`Ptr<Bit<8>>` — the address of the first byte after the length prefix, which is a
compiler-owned layout fact. It is a **projection**, not an escape hatch: a program
that wants a `String`'s bytes reads them through this rather than casting the
handle to `Data`, adding the header offset, and loading. A projection keeps the
layout knowledge in one place; the arithmetic spread it across every caller.
The result is pointer-typed, so it flows into `Load#`, `Copy#`, or a `Ptr<T>`
parameter without a cast round trip.

**Per-field results.** A tuple result is proved component-wise: each element is
bound as `term.N`, and a bare `term` names the **first** component (the same
convention the call gate uses). A field that contradicts the body still refutes —
the split must not let a wrong component hide behind a true one. A tuple *value*
is never treated as one word.

**Relational values** are self-identical atoms keyed by operator and both symbolic
operands, so a Bool body that *is* its own postcondition (`term == (CharCount#(s) == 0)`)
decides structurally — while two different comparisons stay distinct.

**Bit composition.** `a | b >= 0` when both operands are non-negative (the sign bit
is clear in each, so the OR cannot set it), and `(x & m) << k >= 0` only when the
shifted maximum stays below the sign bit — a *checked* shift, because wrapping
shift can otherwise push a positive value negative.

**Checked recursion.** For a direct tail-recursive definition, the body
verifier can prove a result-only predicate by checking every guarded base
return and the recursive entry condition. One signed 64-bit argument must
move strictly in a fixed direction without wrapping, with the others
unchanged. The report records both partial correctness and termination
under `induction` when these checks succeed. An unresolved cycle supplies
neither guarantee. A concrete early return can still refute a contract
independently of later calls.

**Contracted calls carry their declarations.** A contracted call can
supply an opaque atom carrying declared facts. The report tracks their
dependence on the callee proof. A directly recursive definition with a
nontrivial entry requirement currently supplies no such fact to other
callers. The following restrictions apply to modular substitution.

1. **declared** postconditions only — never a body;
2. only posts that **bound the result against a literal** are substituted (a value
   relation such as `term == a + 1` would replace a call with an atom that says
   nothing about the value, converting a skip into an unproven verdict);
3. one atom per **call site** — two identical calls are two evaluations, and
   sharing an atom would let `a - b` fold to zero across a possible store;
4. **no self-recursion**, and a post folding to literal `false` is dropped;
5. facts may mention only the call's **arguments** and its own atom, so a callee's
   contract cannot smuggle in one of the caller's locals.

Example — the shape this unlocks, in the stdlib today:

```briev
defn byte_raw(s: String, i: Int) [true][term >= 0] -> Int {
    term Load#((s as Data) as Int + 8 + i, 1);
};

defn first_byte(s: String) [true][term >= 0] -> Int {
    term byte_raw(s, 0);
};
```

`byte_raw` reads memory, so it can never earn a value summary; `first_byte` still
proves, because `byte_raw`'s declared post supplies `term >= 0` and the `Load#`
width range (§10.7) supplies the rest.

### 10.7.1 Running it, and reading the verdict (2026-11-16)

```bash
brievc build file.bv --verify-bodies                    # human-readable findings
brievc build file.bv --verify-report out.json           # machine-readable report
brievc build file.bv --verify-report out.json --no-link # same report, no link step
```

The report is one JSON object with four arrays of `{ "name": …, "reason": … }`:

| Array | Meaning | May fail a gate? |
|---|---|---|
| `proven` | the body entails its postcondition | — (this is the success bucket) |
| `unproven` | the prover could not decide; `reason` names the first blocking path and the goal | **no** — advisory |
| `skipped` | the declaration or body is outside the modelled subset; `reason` names the construct | no — advisory |
| `violated` | a concrete counterexample exists | **yes** — this is a real failure, and `--verify-report` exits non-zero for it |

`proven`, `unproven` and `skipped` are three distinct verdicts and must never be
conflated: a skip means *nothing was proved here*, which is neither a proof nor a
refutation. `--no-link` produces a byte-identical report to a normal build (the
link step is downstream of verification) and exists so corpus-wide verification
does not pay to link hundreds of programs.

#### One entry per declaration per compilation unit (2026-11-17)

Each array has one entry per declaration **per compilation unit**, and a unit is
the whole imported program, not just the file named on the command line. The
prelude injects `std/iterator.bv` and twelve other modules into every native unit,
so their declarations are re-examined for every file compiled. Summing an array
across a corpus therefore counts each prelude declaration once per file — 25
generic declarations from `std/iterator.bv` become ~2000 entries over 92 files.

That number answers "how much verification work did the corpus do", not "how much
unmodelled surface does the library contain". Since 0.3.0 every entry also carries
`"origin"` and the document carries a `summary`:

```json
{ "name": "iter_map_loop", "reason": "generic or variadic declaration …", "origin": "imported" }
```

| Key | Meaning |
|---|---|
| `origin: "own"` | declared by the file being compiled (or synthesized for it by a comptime/macro stage) |
| `origin: "imported"` | declared by an imported module, prelude included |
| `summary.<array>.own` / `.imported` / `.total` | the same split as counts; `own + imported == total == len(array)` |

`own` wins when a name appears on both sides, because a legal program cannot have
a genuine cross-file clash — the import-conflict rule rejects it. The case that
actually occurs is a file re-loaded as its own module (the prelude imports
`std/cast_lanes.bv`, which imports `std/float_fmt.bv`, so compiling
`float_fmt.bv` sees itself again), and there the reported declaration is the
file's own.

The labels are metadata: they are computed after every verdict is decided, so they
cannot move a declaration between buckets. Quoting `summary.*.own` is what
describes program surface; the raw totals describe work done.

When attribution is unavailable — a report written by a pre-0.3.0 `brievc`, or a
caller that passes no table — the document keeps the original four-key shape,
byte-identical, so consumers written against it keep working.

Corpus measurement has its own runners — `scripts/verify_bodies_corpus.sh`
(per-file text tally) and `scripts/verify-bodies-census.sh` (JSON artifact), both
of which now report raw and own figures side by side, and
`scripts/verify_report_counts.py` (one report → both tallies). Both count a
*failed build* separately from a proof outcome; a build error is not a
verification result.

### 10.8 How convergence is established — three mechanisms

Briev can establish that a loop stops in three different ways. They are a ladder,
not alternatives.

| Mechanism | When | What it establishes | Its limit |
|---|---|---|---|
| Watchdog `?[progress] within 10ms -> on_timeout()` (§10.3) | runtime | if the loop stalls, a handler runs | the loop can still stall; costs a timer and a handler |
| Shape recognition (`analysis::loop_shape`) | compile time | "a counter compared to a bound, advanced each pass" | a pattern, not an argument; anything else is `Unprovable` |
| `variant [V]` (§10.6) | compile time | `0 <= V`, and `V` strictly decreases — an arithmetic proof | needs a measure, and it must live in the integer subset (§10.7) |

**The shape classifier is what the compiler uses today**, and it is a recognition
rather than a proof:

```rust
pub enum Convergence {
    /// counter >= bound is the convergence proof.
    CounterGeBound { counter: String, bound: Bound },
    /// Not provable — a conservative reactor loop must be emitted.
    Unprovable,
}
```

**The watchdog is a runtime guarantee.** Its static analysis validates only the
wiring — `UnknownTrigger`, `NoHandler`, `NoConflict`, `HandlerDoesNotFalsify`,
`HandlerRestoresPrecondition` — and never asks whether the loop terminates.

**A variant moves the second rung onto the third.** The same counter loop, given
`variant [bound - counter]`, stops being *recognised* and starts being *proved*.
Two consequences follow, both consistent with the rest of the language:

- A proved variant makes a watchdog **redundant for that reason**, so the compiler
  can eventually diagnose it — the same move as diagnosing a redundant `seq` when
  the iteration order is provably unobservable.
- `Convergence::Unprovable` is **declared but never constructed**. Measured: a
  repo-wide grep finds one occurrence of that name — the variant's own declaration
  at `analysis/loop_shape.rs:62` — so nothing in the compiler produces it, and the
  "conservative reactor loop" its doc comment promises is an intention, not
  behaviour. A proven variant therefore buys correctness today; the performance
  consequence follows only once the classifier is wired to emit it.

That is the third dead analysis in this area (`check_convergence_safety` had no
caller either, and now does; `check_dangling_ptrs` remains test-only). The pattern
is worth naming: a declared-but-unwired analysis reads as a guarantee in the source
and delivers nothing, which is exactly the failure this section is about.

The watchdog keeps its place wherever no measure can be given: dynamic bounds,
buffer work, or anything else outside the integer subset covered by §10.7.

### 10.9 Declared non-termination: `unbounded`

A `node` or reactive `txn` may declare that it carries **no termination
obligation**:

```briev
unbounded node server [ready][done] {
    ...
};

unbounded until [shutdown] node server [ready][done] {
    ...
};
```

`unbounded` is a **waiver, not an assertion**. The loop may end; what is waived is
the requirement to show *that* it does — not the possibility. The `[true]`
postcondition keeps its existing meaning and is unchanged by this clause.

It is a **contextual identifier** in the modifier prefix, where `async` already
sits, so it introduces no new token and remains legal as an identifier elsewhere.

**What it waives.** The convergence-safety report: a reactive transaction that
never advances its own precondition is reported, *unless* it declares `unbounded`.
That is the point of the waiver — such a loop is either an accident or a design,
and the declaration is how the author says which. Accidents keep being reported;
intent is exempt.

**What it rejects.** `variant` may not appear alongside `unbounded`. One supplies
the proof that the loop stops; the other declares that the proof is not required.
Both at once is a contradiction, refused at parse time.

**What it charges: interruptibility.**

> for every back-edge in the declaration's control-flow graph, either a `yield` is
> reachable before it, or the loop is provably bounded.

This is **reachability, never execution** — nothing is inserted at runtime, so the
obligation costs nothing to satisfy. A guarded `yield` whose guard is false is free,
and a body with no inner loop satisfies the "provably bounded" disjunct trivially:
the reactor already interrupts between ticks, so such a body is not asked to write
a token `yield`.

Structural interruptibility says a `yield` is *reachable*; it does not say one
arrives *quickly*. Bounding latency stays a runtime property, which is what the
**required** watchdog is for (§10.3): `![progress] within 10ms -> on_stall()`.

`until [C]` names the condition under which the loop stops, making the exit
checkable — the exit path owes `C ∧ I ⟹ post` — which turns the loop into a
`while !C` with the termination obligation removed. Without it the loop exits only
externally or via `halt`, and the postcondition is checked on every `term` path as
usual.

**Status (2026-11-14).** Parsing, storage, the `variant` rejection, the
convergence-safety exemption and the interruptibility check are **enforced**. The
convergence report and the interruptibility report are **advisory** while the
existing population is migrated. One intention remains unrealised: an `unbounded`
declaration is not yet reported distinctly from `Unprovable`.

## 11. Control flow

### 11.1 No `if`/`else`

Briev has no `if` or `else`. Conditional branching uses exhaustive `match` or a first-match `when` condition table. One-sided guarded execution uses `when` or inline guards.

### 11.2 `when`

The one-sided guard runs its body when the condition is true:

```briev
when ready {
    process();
};
```

A `when` block has no implicit complementary branch.

**Lexical scope and continuing paths.** Each guarded block has its own
lexical bindings. A local declaration that shadows an enclosing binding
does not change the enclosing binding's type, ownership or value. This
applies on every exit. An assignment resolved to the enclosing binding
before the shadow takes effect still updates that binding. A branch-local
declaration is unavailable after the block.

For example, the following function must yield 17 for false and 42 for true.

```briev
defn selected(flag: Bool) -> Int {
    let value = 17;
    when flag {
        value = 42;
        let value = false;
    }
    value
}
```

After a guard, rely only on facts entailed by the paths that reach the
use. Account for the skipped path when possible. A resource consumed on
one path cannot be used later without establishing availability on the
path of the use. Leaving scope does not undo a write or consumption of
an outer binding. This is the required behavior even where checker or
native conformance remains incomplete.

A no-subject condition table selects the first true predicate:

```briev
when {
    blockedSymbolic == 1 => { notice = "Clear to leave the sample."; },
    editing && cmd == 46 => { edit(); },
    _ => {},
}
```

- `when {` begins a condition table; it is distinct from the existing
  `when { block_expression } { body }` guarded form.
- Conditions are Bool expressions evaluated top-to-bottom with short-circuit
  control flow. The first true arm runs and no earlier condition is
  re-evaluated. Arms after it do not run.
- Arms use `=>`, accept `,` or `;` separators like `match`, and each body is an
  expression or a `{ statement; ... }` block. Only `match` is an expression;
  use `match` when a value must be produced.
- The final arm must be an explicit unguarded `_ => ...` fallback. A missing
  `_`, an empty table, or an arm after `_` is a syntax error. Use `_ => {}` for
  an intentional no-op.
- Every condition must typecheck as `Bool`. Guards are predicates, not
  truthiness tests.
- A condition table performs no value-pattern matching. Use `match` for value
  dispatch; do not encode it as repeated equality tests in `when`.

The default native target in `config/targets.dbvl` selects `prelude-native`
through the ordinary compiler plugin mechanism. Its implementation in
`plugins/parsed/prelude-native.bv` runs at `$(Parsed @ highest)` and
inserts standard library imports, including `std/io.bv`, into the parsed
program at compile time before type checking. The `print` plugin handles
print macro expansion. The `script` plugin supplies the implicit entry
for flat scripts. These roles also apply to formatted native source
(`.f.bv`, §3).

In a flat native `.bv` script, file-scope macro statements such as
`println!("hello");`, plus `when`, `foreach` and `endprogram`,
run in order in a synthesized one-shot node. Leading `let` declarations
provide program state. After the first such statement, `let` binds a local
in the script body. A file with these executable statements uses the
implicit script entry. A function named `main` has the same semantics as
any other function. Call it from a file-scope script statement, an explicit
`beginprogram` node, or a CLI entry. `term` returns to the caller.
`endprogram` ends the process and can supply its exit status.

A flat script may mark the boundary explicitly with `beginprogram;`.
Put module declarations before the marker and executable statements
after it. A `let` after the marker is local to the script body, including
when it is the first statement. The marker appears at most once and must
precede any executable statements. In `.f.bv` source, write
`beginprogram` on its own line. Reactor nodes continue to use
`[beginprogram]` in the guard.

A literal format string in `print!` or `println!` evaluates its value
arguments exactly once from left to right before emitting outer text.
Sequential and positional placeholders render those captured values.
Repeated placeholders reuse a value. Output produced while evaluating an
argument appears before the outer text. If an argument ends the program,
the outer output never starts.

The native standard library buffers standard output. A newline can stay
in the buffer until it fills or the program completes. To make progress
visible while the process is still running, import `std/io/logging.bv`
and call `log_flush_stdout()` after the output you want to flush.

### 11.3 `match`

```briev
match value {
    Result.Ok(result) => use(result),
    Result.Err(error) when error.retryable => retry(error),
};
```

- Arms use `=>`.
- An arm ends with `,` or `;` — the two are interchangeable, and the final arm
  may omit the separator entirely (the closing `}` terminates it). The `match`
  itself is a statement body, so `}` and `};` both close it (§5.3).
  Mixed separators in one `match` are accepted; the canonical formatter
  normalizes to `,`.
- Guards use `when`, never `if`. A guard must typecheck as `Bool`.
- Closed sums and enums require exhaustive coverage.
- Open or unknown alternatives require `_ =>`. For range patterns,
  the compiler may establish complete coverage from the contracts and
  path facts that hold at the match site (§11.3.1).
- A guarded arm never closes exhaustiveness: only unguarded coverage counts.
- Unreachable arms are errors.
- All expression arms must have compatible result types.
- Patterns include enum variants (qualified `Result.Ok(result)` or bare
  `Ok(result)` — both normalize on the variant's last segment; `::` is not
  Briev syntax), tuple patterns
  matching member-wise against a tuple scrutinee (`(true, false) => …`),
  typed sum bindings (`number: Int => …`), literals (integer, string,
  Bool), half-open ranges (`a..b`), inclusive ranges (`a..=b`), and `_`.
  Alternatives within one arm use `|`; the first match wins.
- Use `match` for value dispatch, including guards, ranges and alternatives:

  ```briev
  match kind {
      0 | 2 => handle_even(kind),
      3..=5 => handle_small(kind),
      value when value > 10 => handle_large(value),
      _ => handle_other(),
  }
  ```

  Use the §11.2 `when { ... }` table when the decision is a set of arbitrary
  boolean predicates rather than a value pattern.

Arm bodies may use block expressions with statements and a tail value:

```briev
match res {
    Ok(val) => {
        let doubled = val * 2;
        doubled
    }
    Err(msg) => { Print#(msg); 0 - 1 }
};
```

A trailing expression without `;` is the block's implicit value.
Zero-payload variant patterns use `Variant()` (with parens) to distinguish
from variable binding patterns.

#### 11.3.1 Dynamic range patterns

Either endpoint of `lo..hi` or `lo..=hi` may be an expression evaluated
at runtime. The subject and both bounds must have compatible types for
ordered comparison. Literals and compile-time constants follow the same
rules as other expressions.

```briev
defn classify(value: Int, low: Int, high: Int) -> Int {
    match value {
        low..high => 1,
        high..=high => 2,
        _ => 0
    }
}
```

With `low = 2` and `high = 5`, the first arm selects 2, 3 and 4.
The second selects 5. All other values reach the fallback.

1. Evaluate the subject once and retain its value for the entire match.
2. Consider arms in source order. On reaching a range pattern, evaluate
   its lower bound once, then its upper bound once. Evaluate both before
   testing membership, even if the lower comparison alone would fail.
   Each occurrence of a bound is a separate evaluation.
3. For subject value `v` and evaluated bounds `l` and `h`, the half-open
   pattern matches exactly when `l <= v && v < h`. The inclusive pattern
   matches exactly when `l <= v && v <= h`. Descending ranges are empty.
   Equal bounds form an empty half-open range or a singleton inclusive
   range. An inclusive upper bound may be the largest representable value.
4. Evaluate an arm's `when` guard only after its pattern matches. A false
   guard continues with the next arm. The first matching arm whose guard
   succeeds, or which has no guard, wins. Evaluate only its body. Bounds
   and guards of later arms are never evaluated.

The enclosing context's effect rules apply to endpoint expressions.
The compiler must preserve observable effects and their order, including
termination during evaluation. It may fold bounds, eliminate comparisons
or change dispatch when it proves the same observable behavior. Proving
that an interval is empty does not by itself permit dropping its effects.

A match without a fallback must cover every possible subject value
under the facts established on entry. Only unguarded arms contribute
to this proof. For example, if the compiler establishes
`low <= value && value <= high` and the bounds remain stable, the two
unguarded ranges above cover every permitted value. If coverage cannot
be proved, require an unguarded fallback such as `_ => 0` or sufficient
contractual evidence. Partial overlap is legal and preserves arm order.

Within a `|` arm, try alternatives from left to right and stop at
the first match. A failed guard continues with the next arm. Parenthesize
a bitwise OR inside a bound to distinguish it from the next alternative.

**Implementation status (2027-01-01).** The interpreter and native LLVM
backend support numeric range expressions in scalar matches, including
alternatives. A range inside a tuple or enum payload currently requires
a separate match on the extracted value. The checker can prove coverage
for a leading sequence of unguarded integer ranges over literals and
stable `defn` parameters. Other cases may require an explicit fallback.
The separate verifier for scalar field postconditions accepts literals
and stable same-type scalar parameters with checked binding identities.
Calls and computed endpoints remain outside this projection.

#### `term` in callables and reactor bodies

In a `defn`, reaching `term expression;` returns a value and reaching
bare `term;` exits a Void body. A written postcondition must hold at the
return site, and the compiler checks it statically. A `defn` may omit
its contract.

In a `node` or `txn` convergence body, `term` is a checkpoint. The
convergence rules in §9 determine whether execution stops at that point
or continues.

Two obligations follow, and both are compile-time:

1. **Every path that returns to the caller produces the required value.**
   A value-returning defn uses a tail or `term <value>;`. Falling off
   the end of such a body is an error. A Void body may fall off its end
   or exit through bare `term;`. A path ending in `endprogram` or
   `trap` leaves the program.
2. **The value has the declared or inferred type.** A tail or value term must
   agree with the function's effective result type.

A final expression without `;` is a value tail. In a `defn`, a value
tail and `term expression;` both return their expression's value.

### 11.4 Iteration

`foreach` is the sole iteration keyword.

The iterable is evaluated in the enclosing scope. The item and declarations
in the body are local to the iteration. Leaving the body, including by
`break`, restores any declarations they shadowed. Assignments to enclosing
bindings remain visible. An empty iteration space introduces no binding
after the loop.

A read in an iteration observes all preceding writes in the specified
execution order. A fact from loop entry can justify a decision on every
iteration only if it survives all feasible paths to that decision,
including later visits. A zero-trip execution contributes the unmodified
entry state to the exit when feasible. Replacing repeated steps with a
counted execution must preserve guard evaluation effects, progress or
lack of progress, observable intermediate states and the final values
on every exit (§2.5).

```briev
foreach(item in items) {
    consume(item);
};
```

The parens are legacy and tolerated; the binding is the `in` keyword. The
canonical form is parenless — matching the `()`-means-application delimiter
rule and Rust/Python/C++ range-for:

```briev
foreach item in items {
    consume(item);
};
```

> **2026-11-20 (index semantics, wave-5 W5-5).** An indexed read/write
> `c[i]` outside `foreach` is bounds-UNCHECKED on native targets: the
> lowering is a `getelementptr inbounds` access (the same contract
> `PtrAdd#` carries), so an out-of-bounds index is undefined behavior.
> The reference engine raises a loud index error instead — treat the
> interpreter as the bounds oracle and prove index bounds with a
> `when` guard or a contract before a subscript when the bound is not
> static. Guard the bound (a `when` naming the index), or declare the defn
> `checkfree` (§15.4b) to make every subscript in it a proof obligation.
> Index types (§15.4a) carry a bound through a value — they supply the lower
> half of a proof, not the whole of one. `foreach` over a collection is always
> in-bounds by construction and is the preferred form wherever the index
> itself is not load-bearing.

There are no `for`, `while`, or `loop` keywords. Counted iteration uses iterable ranges or reactive/transactional structure.

Use `foreach i in 0..n` to visit the integers from zero up to, but excluding,
`n`. The integer-bound shorthand `foreach i in n` (implemented 2026-12-17) has
the same bounds and proof facts: a bare Int operand desugars at elaboration to
the half-open range `0..n`. A String, array, or collection operand is not
Int-typed and is iterated as before (the desugar fires only when the operand's
element type is Int). Use either form; they are equivalent.

**`parallel` iteration (2026-12-17).** `parallel` is a standalone iteration
keyword, sibling of `foreach`: `parallel item in items { ... }`. It asserts
that iteration order is not observable — an opt-in licence for the compiler
to reorder, overlap, vectorize, and parallelize the loop's iterations. It is
not a modifier on `foreach`; the `seq`/`approx`/`exact` modifiers therefore
cannot combine with it.

- **Memory-parallel licence.** The compiler verifies the loop's write surface
  before asking LLVM to treat iterations as independent. State-array writes
  must be provably disjoint over the loop domain (the same affine
  write-disjointness proof the GPU eligibility path uses), reads of a written
  array must use the same index expression, and calls must be read-only. When
  that proof succeeds, the LLVM backend emits `llvm.loop.parallel_accesses`
  with an access group on the loop's state/global memory and
  `llvm.loop.vectorize.enable = true`. When it does not, the backend emits
  only the safe vectorization licence and does not mark the memory
  independent.
- **Float-fold licence.** `parallel` implies `approx` for float arithmetic in
  its body: a float fold may be reassociated (`reassoc contract`) and its
  loop vectorized. A carried scalar accumulator is not a memory-parallel map,
  but it still receives this numeric licence. An integer fold is already
  exact in any order.
- **`seq` remains distinct.** `seq foreach` emits
  `llvm.loop.vectorize.enable = false` and never carries a parallel-access
  licence. A plain `foreach` keeps the precise, sequential default and emits
  no loop metadata.
- **Default unchanged.** A program with no `parallel` loops lowers
  bit-identically to before; the earlier `async foreach` proposal is
  superseded by this standalone keyword.

`foreach` is exhaustive by default. A `break;` inside a `foreach` body exits
the innermost enclosing `foreach` immediately — the honest form for
search-until-found probes. It is an **exit form of `foreach`**, not a
`for`/`while`/`loop` keyword. `break` is invalid outside a `foreach` (a
compile error).

```briev
foreach q in 0..cap {
    when keys[q] == target {
        slot = q;
        break;
    };
};
```

> **2026-08-17.** `break` was added for `HashMap` linear-probe termination;
> it complements the reactive/transactional exit that `node`/`txn`
> postcondition convergence provides, at the intra-body grain.

#### 11.4.1 Iteration is structural

A type is iterable if, and only if, it provides the iteration operations
below. Satisfaction is **structural** — there is no `Iterable` keyword, no
conformance marker, and no compiler-known collection type. A type that
provides the operations is iterable; one that does not is rejected with a
compile-time error, never a panic and never a silently skipped loop.

> **2026-08-15 (`coll`).** A `coll` declaration (§8.10) does not grant
> iterability by conformance — it instructs the compiler to *synthesize* the
> iteration operations (`op Count`/`op At`), after which the same structural
> probe resolves. A `coll` type is iterable because it provides the
> operations, exactly like a hand-written one.

Iteration operations are declared **op-as-member**: the operator name is the
member name (`op Count() -> Int { … }`), disclosed by the `op` keyword, and no
bare member name is resolved by the compiler.

The iteration contract has two tiers, selected per type:

- **Tier 2 — Random access sequence.** `op Count() -> Int` and
  `op At(i: Int) -> &T`. `foreach` lowers to a counted `0..Count` loop that
  reads each element through `op At` — eligible for vectorization. Used by
  `List<T>`, `Stack<T>`, inline vectors, and fixed-width `String`.
- **Tier 1 — General iterable.** `op Iter() -> Cursor` returns the first
  element's cursor (or the end sentinel); `op Step(cur) -> Cursor` advances to
  the next element (or the sentinel); `op IsEnd(cur) -> Bool` is true past the
  end; `op Current(cur) -> &T` reads the element at the cursor. `foreach`
  lowers to an external stack cursor loop:
  `let cur = c.iter(); while !is_end(cur) { item = current(cur); …; cur = step(cur); }`.
  Re-iterable, reentrant, zero heap. Used by `HashMap<K,V>`, `LinkedList<T>`,
  streams, and variable-width `String`.
  *(2026-08-12: the cursor + IsEnd + Current form supersedes the original
  `op Step(cur) -> Option<&T>` plan — Option/union returns do not codegen
  natively yet; the cursor form is equivalent and implementable.)*

`foreach` uses the best available tier (Tier 2 when both are present).

Iteration yields **references** (`&T`), not copies. The loop variable binds
the reference; the body reads through it, and an explicit copy is required to
materialize a value. This keeps iteration zero-cost for large or inline
elements.

Indexed read `c[i]` resolves `op At` (Tier 2). `foreach` lowering uses the
iteration operations internally; it never consults the reflection surface.
A collection's logical length is its element count, expressed by the
`Count#` intrinsic (which dispatches to the type's declared `op Count`); the
reflection target `::Length` (§17.1) is stored-length reflection and is not
the collection-length mechanism. **2026-08-14 (Universal Operation Language,
§6b):** every operation has three invocation surfaces — a symbol (`+`, `c[i]`,
`<-`, `foreach`), an intrinsic (`OpName#(a, b)`), and the UFCS method form
(`a.OpName#(b)`). `OpName#` is recognized for any disclosed operation
identity; `a.OpName#(b)` desugars to `OpName#(a, b)` when no literal member
exists (member wins, then UFCS). Symbols are sugar over the same dispatch.
Metadata that is compiler-known but non-operational is reflection. Transfer
`c <- x` / `x <- c` resolves the mutation operators (§15.3).

**2026-09-16 (universal chaining):** every `.`-suffixed call — method, `#`
intrinsic, `$` compile-time navigation, `!` plugin, `^`/`::` reflection —
obeys one rule: *the right-side operation applies to the left-side result.*
The suffix is a naming convention selecting the dispatch mechanism (member →
intrinsic → plugin → UFCS fallback); the receiver is preserved as the
operation's input. `a.Nav$(x)` and `Nav$(a, x)` are the same call; a chained
plugin `a.serialize!(x)` carries the receiver. Priority: member, then
operation/intrinsic (`#`), then plugin intercept (`!`), then UFCS fallback.

**Binding a chain value (§11.4.1):** an intermediate result becomes a real
local with `into`; the cast step continues the chain. There are no positional
back-references and no chain stack — later steps reference the binding by name.

```briev
data.parse() into input;      // real local: ty inferred from the call
input.validate() into valid;
input.emit(valid);

value.rawParse().(Int).clamp(0, 255);   // `.(Type)` is a cast step
```

- `expr into name;` desugars to `let name = expr;` — an ordinary binding with
  the usual scope, shadowing, and inference rules. It works on any expression,
  not only chains.
- `.(Type)` casts the previous result (§8.7) and the chain continues
  (`.f()` after the cast applies to the cast value).
- `it` in a dot-call argument list names where the receiver goes:
  `a.f(x, it)` is `f(x, a)`; `a.f(it, x)` is `a.f(x)` (receiver stays
  argument 0). At most one `it`; absent means argument 0. It is not valid on
  `$` navigation or `!` plugin calls (their receiver threading is explicit).
- `>>` and `<<` are bitwise shifts only. The former `.N>>` / `.name>>`
  back-references and the `expr >> name` capture are removed.

#### 11.4.2 `String` is `Iterable<Char>`

`String` is a fundamental (`Data`-refining) type — a `[len][bytes]` buffer
interpreted as UTF-8, with no declared fields (§16.2); its layout and
encoding are derived by the casting graph. It satisfies the iteration
contract structurally as a sequence of `Char` with encoding variants
(`String<UTF8>`, `String<UTF16>`, `String<ASCII>`), selecting tiers by
encoding. **2026-08-14 (current): a `String` operand iterates `Char` through
a protocol-keyed char-decode lane** — the loop bound is the stored byte
length (`::Length` header) and each iteration decodes one UTF8 codepoint
(`Char`); the compiler holds no String layout. `foreach c in str` binds `c`
as `Char` (SPEC §17.2 `String` → `Char`), never a raw byte.
Encoding-selective tiers are the future specialization:

- **Fixed-width encodings** (e.g. `ASCII`): Tier 2 — `op Count` = char count
  (equal to byte count), `op At(i)` is an O(1) byte load.
- **Variable-width encodings** (e.g. `UTF8`): Tier 1 for characters — the
  cursor ops (`op Iter`/`op Step`/`op IsEnd`/`op Current`) decode 1–4-byte
  `Char`s; Tier 2 is available on the byte view (`.Bytes`, a `Slice<U8>`/`Blob`
  over the underlying buffer). Character random access by index on a
  variable-width encoding is a compile error, never a silent O(N) surprise.

`::Length` on a `String` is the **stored byte count** (header read). The
**character count** is a computed property and is an intrinsic operation —
`CharCount#` — never a reflection target.

### 11.5 Local and process completion

- `term expression;`: complete the current callable/transition.
- `endprogram;`: complete the process boundary normally.
- `endprogram code;`: complete the process with an exit code.
- `defer { ... };`: register cleanup for the enclosing scope.

`endprogram` (formerly `exit program`, and before that the removed `term!`)
runs applicable `defer` cleanup and terminates the process. Unlike `term`,
which only ends the current transaction, `endprogram` exits the process even
when a node's precondition remains satisfiable. Abrupt termination is not
currently a source-language feature.

> **2026-11-20 (wave-6 W6-1, defer at `endprogram`).** Defers registered in
> a block run LIFO before the process boundary's value side effects and
> termination — the same flush point `term` uses for the transaction
> boundary. Pinned by `tests/tier1/defer_lifo.bv` (golden `body|a|b`).
> This is the cleanup spelling for handles whose last use the auto-free
> scheduler cannot prove (kernel-owned descriptors, opaque scratch
> buffers); the scheduler's proven-last-use auto-free (§14.3) covers the
> rest.

For the shapes of reactive programs that compile — the multi-node phase
chain, counter-goal convergence, the `async` + distinct-phase classification
— and the diagnostics each failure mode produces, see
`docs/guides/reactive-recipes.md`.

**The exit code is the expression's value.** `endprogram code;` evaluates
`code` — its side effects run (a print, an FFI call) — and the process exits
with the value the expression yields. A side-effect intrinsic like `Print#`
returns the neutral `0` — a side-effect-only call claims the success value,
not a payload (a `-> Void` callable's call site binds no result);
`endprogram Print#(x)` therefore prints `x` as the swan song and exits `0`. `endprogram greet(1)` exits with
`greet`'s return — a genuine value carries to the exit code. The same
consumption rule as `term`: the value flows to whatever consumes it (the
term postcondition, the process exit code), and a side-effect expression's
neutral value satisfies both without distortion.

There is no `main` declaration in Briev. The program entry is either an
explicit `beginprogram` node (§11.5.1) or, absent one, whichever reactive
node fires first: the reactor evaluates node preconditions and the first
satisfiable one fires. A program converges (and exits) when no node can fire.

Beneath the reactor sits the **machine entry** (`bootstrap node`, §13.2): an
authored pre-reactor sequence — set up the machine, seed the initial state —
whose handoff postcondition is proven from its typed stores. On native
targets the compiler emits the canned equivalent (set stack, zero `.bss`,
start the reactor) when no bootstrap is declared. The layering:

- `bootstrap node` — machine entry, pre-reactor (authored or canned);
- `beginprogram` node — first reactor dispatch (§11.5.1): sugar for a
  bootstrapping state variable, genuinely useful on native targets where the
  environment provides the initial state;
- ordinary nodes — reactor dispatch thereafter.

#### 11.5.1 Entry loops (`beginprogram`)

`beginprogram` is a keyword usable as a conjunct in a node's precondition:
`[beginprogram && <state>][<goal>]`. It is a pure marker — true exactly once
at program start — and takes no conditions itself. The node's other
precondition terms are ordinary state expressions over top-level bindings
seeded from the environment or compile time at startup:

```briev
let startingnumber: Int = get_env_int!("env_var");

node entry1 [beginprogram && startingnumber == 1][done] {
    done = 1;
    term;
};
```

A `beginprogram` node is an **entry loop**:

- It is entered exactly once at program start when its state conditions hold.
- The precondition is evaluated once at entry and **never re-checked** during
  the loop.
- The node itself is a loop: the body runs repeatedly until the postcondition
  (goal) is met.
- The goal must be **provably reachable**: a counter comparison whose body
  advances the counter toward the bound, or `[true]` (a single pass). A goal
  that cannot be proven reachable is a compile error.
- At most one `beginprogram` node may be eligible at program start: the
  compiler proves the entry conditions are mutually exclusive. Unprovable
  overlap is a compile error.

`beginprogram` is scoped to `node` declarations. It remains first-class
sugar: on native programs it is the idiomatic "runs first" marker. In
programs with an authored bootstrap (§13.2) the handoff state usually makes
the marker redundant — the bootstrap seeds state such that the next logical
node's precondition already holds — and it may be omitted.

### 11.6 Critical sections

```briev
mutex {
    update_shared_state();
};
```

- `mutex { ... }` is a critical section.
- The `barrier` statement is removed (2026-09-22): it was a no-op wrapper that
  emitted its body inline everywhere and its group name was never consulted.
  Real convergence is expressed by the `[condition];` gate (§10.2) and group
  classification by `sync<group>` (§12.1).
- `sync<group>` is reserved for node classification.

### 11.7 `wait` (2026-12-10)

```briev
wait ClockMonotonicNs#() / 1_000_000 > 0;
```

`wait <condition>;` is a **timing gate**: execution does not proceed past it
until the condition holds. It answers *when*, and it is deliberately distinct
from its two neighbours:

| form | meaning |
|---|---|
| `when c { body }` | a one-shot guard — runs `body` once if `c` holds, else skips it |
| `check c;` | a static assertion — proven at compile time, or rejected; no runtime meaning |
| `wait c;` | a temporal gate — the *next* statement is not reached until `c` holds |

`wait` is not a speed keyword and carries no performance intent; it states a
sequencing requirement the scheduler must honour.

**Current lowering.** The condition is evaluated at the point of execution —
its subexpressions stay ordered, so an observable read such as
`ClockMonotonicNs#()` is emitted and cannot be discarded — and the statement is
then a no-op. A true spin-until-true requires splitting the enclosing basic
block, which the backend does not yet do; the emitted code therefore does **not**
block. Programs that need a real time base bound should make the condition
observable and let the surrounding reactive structure re-fire (a node whose
guard is the timing condition), rather than relying on `wait` today.

A constant condition (`wait true;`) is accepted. It is useless as a gate but
valid; note that it also erases the observable, which is why the conformance
fixture uses a clock value.

## 12. Concurrency and task lifecycle

### 12.1 No implicit concurrency

If two reactive nodes may fire simultaneously and have no XOR read/write dependency, both must be classified:

- `async` on both, acknowledging simultaneous firing; or
- `sync<group>` on both, establishing a group barrier.

At the group barrier, members that fired wait for all other fired members
of that group. A node whose guard depends on those results can become
eligible when the scheduler next samples its guard after the join.
If publication needs results from particular members, its guard states
that condition, for example `[leftDone && rightDone]`. The native ordered
worker lowering for `sync<group>` is tracked in
[#273](https://github.com/Randozart/briev-lang/issues/273).

An unclassified eligible pair is a compile-time error.

### 12.1a Worker affinity — `on thread <N>` (2026-11-15)

A reactive node or txn may declare which reactor worker fires it:

```briev
async on thread 0 node worker_a [a < 3][a == 3] { a = a + 1; term; };
async on thread 1 node worker_b [b < 3][b == 3] { b = b + 1; term; };

on thread any node reporter [done][!done] { report(); term; };
```

- `on thread <N>` pins the declaration to worker `N`; `on thread any` states the
  default (the reactor's own choice) explicitly. No declaration is the default,
  and the default is a single efficient worker.
- The pin is an **ambiguity keyword**: affinity answers *where* a node fires,
  never *whether* two nodes may fire together — §12.1 keeps that authority, so a
  jointly satisfiable cross-worker pair still needs `async` or `sync<group>` on
  both.
- In native threaded dispatch, nodes without a fixed pin run on worker 0.
  The compiler checks all nodes assigned to different workers for races on
  shared state, including nodes assigned to worker 0 by default. In the
  independent dispatch path each worker evaluates its guard on live state.
  One worker's guard read can race with
  another worker's body write even if their bodies are mutually exclusive.
  To prove that two bodies cannot fire together, the compiler can use
  contradictory guard conjuncts whose inputs stay stable during dispatch.
  The diagnostic names the shared state and the fix.

  **Affine region proofs (2026-12-18, #275).** Accesses to a one-dimensional
  state array carry a proven region `(root, base, stride, extent)` when the
  index is affine in compile-time constants and the enclosing `foreach`
  bounds. A callee's typed pointer/slice parameters are substituted with the
  caller's named state root and affine offset, so one shared helper can write
  four disjoint regions of one array. Regions are pairwise compared as finite
  arithmetic progressions: disjoint ranges are allowed (subject to the normal
  `async`/`sync<group>` classification), while overlapping ranges, dynamic
  or non-affine indices, and unknown pointer roots remain rejected. Guard
  reads are compared by the same regions. A diagnostic for a proven overlap
  names both ranges and their intersection, for example
  `acc[0..8)` versus `acc[4..12)` with overlap `acc[4..8)`; an unproven range
  falls back to the conservative whole-root check and guidance.
- Hosted native CPU programs can use an ordered dispatch when the compiler
  can prove that the guards are read-only and can derive the necessary
  exclusions. The compiler samples eligibility from the same state before
  any worker starts its body. Workers use those decisions for the current
  tick. A body may rely on its precondition, so a coactive body still may
  not invalidate that precondition before or during its use.
- Workers are numbered from 0; the maximum is 63. `on`/`thread`/`any` are
  contextual identifiers, and the prefix form composes with the other modifiers
  (`async on thread 1 node`, `sync<g> on thread 2 node`). A pin on a `defn`/`let`
  is rejected — those have no firing site.
- Affinity is never a speed keyword: a pin that only wins because the default
  was deficient is a failing default, not a feature.

> **2026-11-16 (threaded lane landed).** Each declared worker runs on its own
> OS thread: the compiler emits one reactor tick per worker and the runtime
> starts a pool of them, balancing a release/done barrier pair per tick so a
> tick is ordered as a whole without per-tick fences. Stable, mutually exclusive guards,
> distinct state and at most one observable sink keep the result deterministic.
> Read-only host inputs (environment, argv, system queries) are reads, not
> observable sinks, so workers may sample them concurrently. Two workers that
> both allocate remain refused while the arena cursor is a single shared slot;
> per-worker arenas lift that restriction
> (`docs/plans/2026-11-16-per-worker-arena-and-resource-effects.md`). Full
> record: `docs/plans/2026-11-15-thread-assignment.md`.

### 12.2 `spawn` and `await`

```briev
let task = spawn compute(input);
let result = await task;
```

`async` is not a statement-level call modifier. Legacy `async call` and `async await` forms do not exist.

`spawn` creates a persistent task or component instance and returns a linear owned handle. Spawning a callable yields a value of type `Task<R>`, where R is the callable's declared result; `await` unwraps it.

- `await task` consumes a task handle and returns the callable's declared result.
- `free task` requests cancellation/stop and runs `defer` cleanup.
- `keep task` transfers the handle to the enclosing owner/boundary.
- Silently dropping or discarding a live handle is an error.

#### Execution model

Spawn **captures** the function and its evaluated arguments but does NOT execute the body. Bodies are split at cancellation points into segments. The first `await` triggers round-robin segment execution of all non-Done tasks until the target reaches Done.

Deterministic interleaving at yield boundaries: tasks execute one segment per scheduling pass, in spawn order. Single-threaded scheduler — no data races, no nondeterministic ordering.

**Only parameters carry across a segment boundary.** A `let` bound before
`yield;` is not visible in later segments — bind the values a segment needs
as parameters, or recompute them after the boundary. This is what makes
compiled and interpreted task semantics identical: every segment lowers to
a plain function of the task's arguments.

**Blocking port reads are suspension points.** A spawned task that reads a
payload member off an unready event port suspends at that read (status
`Waiting`); it consumes no further scheduling passes until some task fires
the awaited slot, which re-marks it schedulable (§9.5). Registration splits
task bodies so a blocking read heads its own segment — statements before
the read run exactly once, and the post-wake re-run starts AT the read.
A read inside a `foreach` body sits behind the whole loop statement: gate
loop reads with `::Ready` checks so gated re-entry converges instead of
repeating iterations.

If every remaining task is blocked, no producer will ever fire: `await`
returns the handle unchanged instead of hanging (cooperative scheduler —
no preemption, no deadlock detection; a blocked cycle is a program error).

The native backend keeps this model byte-for-byte in structure: each task
lowers to one function per segment taking an argv block (the parameters —
the only values that cross boundaries), and `await` drives the same
round-robin over a C task table. A blocked segment returns its blocked
aggregate; the cursor stays at the read; the post-wake re-run restarts it.
Event wiring lives in the same runtime table on both paths, so compiled
and interpreted programs interleave identically at every boundary.

`free task` before any await prevents execution entirely (the body never runs). After await has started execution, free sets a cancellation flag checked at each yield boundary. A freed task never resurrects: a later fire on its port skips it.

**Obj-instance spawn storage classes.** `spawn Obj(...)` allocates the
instance from the obj's static pool column (the default, provably
inexhaustible). The storage-strategy markers (§8.1) classify the spawn
explicitly where the pool decoder cannot choose a single best strategy:

```briev
let h = box   spawn Counter();   // heap-per-instance, not a pooled column
let h = spill spawn Counter();   // may grow beyond a static pool column
```

`box`/`spill` are contextual keywords — recognized only immediately before
`spawn`, and legal identifiers elsewhere. A non-pooled spawn consumes no pool
capacity and never triggers the unprovable-spawn error (the user opted out of
the pooled column explicitly).

A **cancellation point** is a `yield;` statement or a `term;` — the places
where stopping a task is safe by construction. `free task` is valid when
the spawned callable's body contains at least one cancellation point,
checked structurally through guards and blocks. Foreign calls are never
interruption points, so active FFI is never cancelled mid-call.

`yield;` marks a cooperative cancellation point inside a function body.
It completes no value and changes no control flow; in the reference
scheduler it executes as nothing and grows into the actual suspension
point of the concurrent scheduler. `yield` is a contextual keyword — legal
as an identifier elsewhere. It may appear in any function body; in a body
never spawned it draws an advisory warning.

### 12.3 Reference scheduling

The reference interpreter uses a deterministic semantic scheduler for normal execution. Verification mode explores all legal interleavings. Host-thread nondeterminism does not define language meaning.

### 12.4 Task containment and conditional cleanup (staged)

Track every captured lifetime and handle across branches, suspension, exit and cleanup. Proved containment may permit local storage. Ordinary blocks keep the linear handle rules. No automatic cancellation follows from a bare block.

```briev
let task = spawn calculate(values);
defer free task;
when ready {
    let result = await task;
    use(result);
}
```

`defer free` registers a conditional release obligation on that resource identity. A proven consumption discharges it on that path. On each other exit the outstanding release runs once in ordinary deferred order. Preserve the alternatives across joins and reject an unprovable transfer or a second ordinary consumption. Rebinding a name cannot retarget the obligation.

```briev
scope {
    let left = spawn workLeft();
    let right = spawn workRight();
    let result = await left;
    term result;
}
```

`scope` contains child tasks. On exit, including early return or failure, request cancellation of unfinished children and join outstanding children through cleanup before releasing their captures or completing the exit. A live child cannot escape this containment. Cancellation respects cooperative boundaries and cannot interrupt active foreign calls. Waiting for cleanup does not guarantee bounded latency. This operation neither classifies reactive firings nor adds a phase or publish primitive.

## 13. Triggers and external events

The reactive input keyword is `trg`.

```briev
trg input_ready @ device;
```

`@` binds a trigger to its source. Trigger source forms are target/profile validated. Typed event ports on `obj`/`cell` declarations are the staged replacement for a typed trigger surface.

### 13.1 Addressed triggers are MMIO input pins (2026-08-27)

A trigger with a numeric address (`trg sensor @ 0x1000;`) is an MMIO INPUT
pin whose VALUE is a readable `Int` in transaction and definition bodies on
every target:

- native (`ll`): the read lowers to a `volatile` load at the
  static address through the boxed-pointer ABI (`VolatileLoad#` shares the
  same convention for computed pointers);
- silicon (`sbv`): the pin becomes an `@top` input port; ports emit
  ADDRESS-SORTED so separately compiled partitions agree on bus layout.

Pins are driven by hardware — programs only observe them. Assignment to an
@-addressed trigger is a compile error (declare a separate output `let`
field, or use `VolatileStore#` over a computed pointer for output
registers). Dynamic (`@ *ptr`) and symbolic address forms have no static
pin: on `sbv` they are capability errors; on native surfaces they flow
through the existing pointer/deref paths.

#### 13.1.1 Output registers: `device` (2026-12-09)

An addressed trigger is an **input** pin. A block of **output** (or mixed)
registers is a `device`: a register file whose fields each declare their own
read/write capability.

```briev
device uart @ 0x40010000 {
    data: Int rw;    // offset 0
    status: Int ro;  // offset 8
    ctrl: Int wo;    // offset 16
};

uart.data = 42;          // volatile store at 0x40010000
let s: Int = uart.status; // volatile load  at 0x40010008
```

- The base address is a literal; offsets are **derived** from field order
  (8 bytes per `Int`), so the declaration is the layout — there is no separate
  offset table to keep in sync.
- Every field access is a **volatile** load or store: the location is the
  observable, so the optimiser may not fold, hoist or eliminate it (§10
  observability).
- The capability is enforced: writing a `ro` field or reading a `wo` field is
  a compile error, not a silent access.
- A device instance is also a type name, so a device can be passed where a
  register file is expected.

`device` discloses what `VolatileStore#(addr, …)` did implicitly: the field
name says *which* register, and the declaration says *whether* it may be
written. Reading a trigger pin and writing a device field are the two halves of
the MMIO surface.

On silicon (`sbv`) the mapping onto ports is staged; the native (`ll`) surface
emits the volatile accesses described here.

`trg!` does not exist. Local asynchronous suspension uses ports, nodes, spawned tasks, and `await`.

Event fairness assumptions belong to explicit event-port contracts. There is no global `#assume_event` pragma.

### 13.2 Machine-serviced event nodes (2026-09-14; the `isr` keyword, retired)

A node wired to a hardware vector is fired by the machine, not the reactor.
The `@` is Briev's hardware-association delimiter (§13.1 addresses; here the
interrupts namespace), resolving to a literal slot index or a board
`interrupts.dbvl` name:

```briev
node tim2_irq @ 0x1C [acked == false][acked == true] { ack_timer(); };
node timer_tick @ timer_irq [ticks >= 0] { ticks = ticks + 1; };  // board name
```

- **Mechanism inference**: the active target profile's `isr_mechanism`
  (folio.toml `[target.<name>]`) names the mechanism row
  (`config/isr-targets.dbvl`). The compiler never invents a layout — with no
  profile default the error names the profile key to set.
- **Wiring classes** — the board-file namespace of the `@` reference decides
  how the node is dispatched:
  - *interrupts namespace* (`interrupts.dbvl` names, literal slot numbers):
    machine-vectored — the machine preempts and enters the node through the
    mechanism's entry convention; the node is never reactor-dispatched and
    takes no `within` bound (its latency is the hardware's).
  - *addresses namespace* (`addresses.dbvl` names, address literals,
    `@ *ptr`): reactor-pass — the node stays in reactor dispatch, gated by
    the wiring (an inline trigger; the wiring is the eligibility, so `[pre]`
    may be omitted). Dynamic pointers are always this class.
    2026-09-14 (plan `2026-09-14-rv64-finish.md` Phase 4b): the `@ *<ptr>`
    form is SHIPPED — parses as a reactor-pass Transaction carrying the
    `address_wired` marker, and the equilibrium park spins (never `wfi`)
    while such a node exists (an external frontier changes without an
    interrupt). `addresses.dbvl` names and bare address literals remain
    pending (literal disambiguation against vector slots is unresolved).
- **Latency contracts**: a memory-mapped value changing does not notify the
  CPU, so reactor-pass nodes fire within one dispatch pass. A declared bound
  moves the equilibrium tradeoff into the open: `node n @ alert within 1 ms`
  (watchdog deadline syntax) makes the compiler meet the bound — spin, or
  park with a timer quantum no larger than it. The no-bound default is
  deterministic: re-evaluate every pass.
- **Frontier-driven equilibrium**: the frontend computes, per wake source,
  which preconditions that source can affect (typed writer sets × reader
  sets, conservative). Programs whose only frontiers are vectored park in
  `wfi` with no periodic evaluation and re-check only the trap's dependent
  set on wake; state-sequenced next steps are chained without re-checks
  (proven fallthrough); only an external frontier re-reads hardware, every
  pass by default. Omitted checks are proven unable to change.
- **Entry convention**: the mechanism row supplies the scaffold around the
  body. The default convention is the machine's own partial save; the
  `full_context` convention saves the full register file + sp to the
  compiler-owned `@__briev_trap_frame` (pinned, documented ABI —
  `docs/architecture/machine-entry.md`), runs the body on a kernel stack,
  restores, and returns with the mechanism's return instruction.
- **Table mechanisms** (link-time tables): the compiler derives the table
  from the declared handler set — gaps bind the mechanism's default handler
  (a spin loop), the table lands in the mechanism's linker section, and the
  SP slot (ARM convention) is reserved. The Thumb bit is a linker semantic.
- **Body obligations** are proven at compile time: no allocation, no
  spawn/threading/dynamic-linking, no floating point unless the mechanism's
  `fpu_context` row stacks FP context, bounded frame. The body shares the
  program state — an interrupt-servicing program's state is a global, and
  the reactor and every handler operate on the same instance.
- **Contracts are mandatory** — ordinary state obligations, solver-checked;
  delegation obligations live on the called transactions.
- Machine-fired nodes are excluded from reactor dispatch and the concurrency
  classification (§12.1), and are always live. One vector, one handler — a
  duplicate slot is a compile error.

### 13.3 Periodic temporal anchors (Staged)

A periodic temporal anchor names an origin on a monotonic clock and a
positive rational period. Release numbers begin at one. Release number
`k` is due at the origin plus `k` periods. Given elapsed time `e` and
period `p`, the total number due is `floor(e / p)`. A host with finite
clock resolution must never deliver a release before it is due. Retain
the rational period and original phase across delays rather than adding
a rounded period to each callback's actual delivery time.

A release provides each subscribed node one opportunity to fire. Each
node still evaluates its guard and follows its ordinary goal and
synchronization rules. A false guard skips that opportunity. It does
not queue a deferred firing. Sharing a source does not let one subscriber
consume another's release.

A scheduler must declare its missed-release policy. Under coalescing,
a poll with one or more outstanding releases delivers one opportunity
and reports the number of additional releases it skipped. Advance the
delivery cursor through all releases due at the poll. Timely delivery
is a separate guarantee and requires an explicit bound and a capable
target. A period by itself provides no latency or completion bound.

An explicit restart sets a fresh origin, discards pending releases and
waits one period. A manual invocation runs independently of the periodic
schedule. The thermal monitor uses restart on Play and coalescing after
host suspension.

A duration and a frequency can encode the same rational period after
conversion. A frame presentation event is distinct from a logical frame
rate. A cycle count refers to a particular clock domain, and baud counts
symbols rather than payload bits. Realization of those sources, phase
bindings, cross-domain transfer, completion deadlines and anchor syntax
remain open design work. See the [temporal anchor proposal](../docs/architecture/temporal-anchors.md)
for candidate syntax and hardware examples.

The first implementation provides release arithmetic over a supplied
elapsed-time value in `std/periodic.bv` on native signed 64-bit `Int`.
Its documented finite arithmetic range is part of the library interface.
Anchor declarations and timed subscriptions are staged language features.

> **2026-12-26 (blood-adoption P6, `std/simclock.bv`).** The coalescing
> monitor of this section lands as a deterministic *model helper* over a
> supplied virtual time: `simclock_new(period_num_ns, period_den)`,
> `simclock_advance(clock, by_ns)`, `simclock_poll(clock)` — a poll delivers
> one opportunity when `floor(elapsed / period)` exceeds the cursor,
> reports the additional releases skipped, and advances the cursor through
> every release due; `simclock_restart(clock)` resets the origin and discards
> pending releases while keeping cumulative counters. Nothing reads a host
> clock, so a poll sequence is byte-identical across runs. Virtual time is
> NOT a separate runtime mode today: the interpreter reactor reads a
> `reactor_speed` nothing sets from parsed programs, and the backends treat
> `is_async` only in linkage/strategy — there is no live scheduler to swap a
> clock into. Virtual tick counts are pinned as a seeded property test
> (`tests/fixtures/simclock_model.bv`).

## 14. Ownership, lifetimes, and effects

### 14.1 Universal ownership algebra

Boundary and callable ownership uses:

- `borrow`: caller retains ownership; callee cannot retain beyond the call;
- `consume`: ownership transfers to the callee;
- `owned`: caller receives ownership;
- `borrowed<source>`: returned lifetime is bounded by a named input;
- `shared`: ownership uses a declared retain/release policy.

```briev
env system: System;
frgn parse(
    borrow input: Ptr<Byte>,
    consume arena: Arena
) -> owned Node from system;

frgn view(borrow source: Buffer) -> borrowed<source> Slice from system;
```

**Staged.** Infer ownership in visible bodies. Explicit declarations on ordinary Briev callables bind the implementation and must be checked. A returned `borrowed<source>` view cannot outlive its source. Verify the relationship through intermediate calls and reject release before the last dependent use. Shared owner identity alone cannot prove lifetime validity or exclusivity. Record each opaque retention or transfer declaration as a trust dependency. Require explicit intent where a material transfer or retention decision cannot be derived.

Allocation and destruction policy is configured rather than hardcoded into the ownership keyword. Read/write permission belongs to effects.

These five words are **strategy keywords** (§8.1): `borrow`/`consume`/`owned`/
`shared` are the program-independent *category* — their meaning is intrinsic and
must compile even with `--no-stdlib` and no configuration; `borrowed<source>` is
the mechanism form, where `<>` carries the lifetime source input.

> **2026-12-17 — implementation status (#254).** The first slice is implemented
> for `frgn` parameters: `borrow` says the foreign callee does not retain the
> value, and `consume` says ownership transfers to the callee. Process-global
> initializers whose storage is a direct allocation are kept in the entry
> region when every reachable foreign boundary is proved `borrow`; `consume`
> excludes the storage from Briev reclamation. An unannotated object-pointer
> parameter reached by process-global initializer storage is a compile error at
> that call site, naming the parameter and both fixes. Non-direct initializers
> retain the conservative suspended boundary. `owned`, `shared` and
> `borrowed<source>` remain specified-only, and `config/alloc-strategies.dbvl`
> still holds allocation strategies rather than ownership categories. (The
> `consume` *word* used on `dest ~<- value` is the destructive-extract marker,
> §11.6 — a different thing that shares the name.) What each category permits at
> a boundary (retain-after-call, who frees, exclusivity obligation) resolves
> through the shared mechanism registry (`config/alloc-strategies.dbvl` and
> per-category rows), the same way allocation policy does for owned results and
> consumed inputs.

### 14.2 Pointer safety

- Pointer types are `Ptr`, `Ptr<T>`, and `Ptr<const T>`; `Slice<T>` is a
  length-bearing view (`{ ptr, i64 }`) over contiguous `T` elements. The
  fixed-length spelling `&T[N]` is sugar for the same representation with a
  compile-time-known element count. The element layout is derived through the
  type universe and casting graph, never assumed.
- `&value` requests addressability and returns a pointer or slice: a scalar
  place yields its typed pointer, `&arr[i]` yields `Ptr<T>` to that element, and
  `&arr` yields `Slice<T>` (with the known length when `arr` is fixed-length).
- `*pointer` dereferences; `p[i]` and `s[i]` read and write the element at
  index `i` with the same stride and ABI width as the underlying type.
- `Ptr<const T>` admits `*p` and `p[i]` reads but rejects writes; mutable
  pointers coerce to `Ptr<const T>`, never the reverse. `Slice<T>` is mutable by
  default subject to the same exclusive-provenance rule.
- Bounds are contract and guard proof obligations, not hidden runtime checks.
  A discharged guard or contract licenses an unchecked element access; an
  unprovable access remains an obligation at the boundary.
- Dangling pointers are hard errors in every profile: a pointer or slice to a
  local may not be returned or stored in state, and mutable aliases to the same
  storage must be provably disjoint.
- Pointer and slice mutation is an observable effect. When the root state
  object and affine offset are statically known, the write is attributed to that
  root for thread-gate, reclamation, and liveness analysis. An unrooted pointer
  write is not silently treated as disjoint: a concurrent program must pass a
  pointer/slice derived from named state, or keep the work serial.
- Mutable access requires proven exclusive provenance.
- Intentional shared mutation requires atomic/synchronization behavior or a cell boundary.

There is no `Ptr!` alias and no `::Address` acquisition form.

> **2026-12-18 — implementation status (#274).** `Ptr<T>`, `Ptr<const T>`,
> `Slice<T>`, fixed `&T[N]` parameters, `&arr`/`&arr[i]`, typed `p[i]`/`s[i]`
> reads and writes, `.data`/`.len` projections, and pointer/slice call
> boundaries are implemented in the parser, typechecker, interpreter, and LLVM
> backend. Whole-array arguments to existing `Ptr<T[N]>` buffer APIs retain
> their pointer ABI by decays at the call boundary after the fixed length is
> checked. Pointer-root effects propagate transitively through `defn` calls so
> the thread gate sees which state array a callee writes; unknown roots are
> rejected for concurrent workers.

> **2026-09-06 (pointer arithmetic).** Pointer arithmetic exists as
> compiler-known intrinsics, never as bare operators on `Ptr<T>`:
>
> | Intrinsic | Shape | Semantics |
> |-----------|-------|-----------|
> | `PtrAdd#(p, n)` | `(Ptr<T>, Int) -> Ptr<T>` | `p` advanced `n` ELEMENTS (`getelementptr inbounds`); out-of-bounds is undefined behavior, caught by LLVM's `inbounds` contract |
> | `PtrSub#(p, n)` | `(Ptr<T>, Int) -> Ptr<T>` | `p` moved back `n` elements |
> | `PtrDiff#(a, b)` | `(Ptr<T>, Ptr<T>) -> Int` | element distance between two pointers — both must derive from the SAME allocation (a cross-allocation diff is meaningless, and the caller owns the proof) |
> | `PtrEq#(a, b)` | `(Ptr<T>, Ptr<T>) -> Bool` | address equality |
> | `PtrLt#(a, b)` | `(Ptr<T>, Ptr<T>) -> Bool` | address ordering (unsigned) |
>
> Pointers cross the ABI as boxed handles, so `PtrAdd#`/`PtrSub#` return
> boxed handles like every other pointer value. There are no `ptr + int`
> operators — arithmetic on addresses is always an explicit, named
> operation (disclosed special treatment, Rule of the `#` marker).

### 14.3 `free` and `keep`

```briev
free value;
keep value;
```

- Proven last use may be scheduled automatically.
- `free` requests a release point and requires proof of no later or aliased use.
- `keep` transfers the value to boundary/owner lifetime.
- A safely managed unresolved lifetime may warn in normal profiles and is a hard error in `.s`. Missing ownership intent that could change safety or observable behavior is an error in every profile. Reclaim proven private storage at managed exit when its lifetime reaches shutdown.
- A boundary collector may service warned unresolved lifetimes in normal profiles.
- **A release that contradicts a derived escape is an error** (2026-12-10). If
  the analysis proves the value leaves its scope — it is returned, or stored
  into program state — then releasing it here hands the receiver a pointer into
  freed memory. The compiler rejects the program rather than performing the
  free. The same holds for the `Free#` intrinsic: the escape hatch is trusted
  only where it cannot contradict a derived fact.

  ```briev
  // rejected: the String IS the allocation being freed
  let owned: String = (buf as Data) as String;
  Free#(buf as Ptr<Bit<8>>);
  term owned;
  ```

  The same holds when the value is passed to a callee that **provably retains**
  it — a callee whose body stores the argument into program state, or hands it to
  another such callee. Ignorance is not proof: a call to an unknown or foreign
  callee never triggers this rule.

  The fix is to remove the free: the returned value owns that allocation, and
  the caller releases it if it is owned by contract.

  "Does this value own storage" is the declared fact
  (`Ownership`/`owns_heap_storage`), not the frozen `::StorageClass` (§17.2) —
  the two answer different questions and a compiler pass must read the former.

  The declared fact is derived from the type's declaration (§8.10), not from a
  list of known type names: every heap-stored `coll` and the compiler-named
  primordial `String` own storage, and the release kind follows the same
  derivation (`String` frees a header, a coll goes through the scaffold's
  generic releaser). A pass that needs to know *how* to release must read that
  derivation; a pass may never infer ownership from a type's spelling.

### 14.4 Unified effects

The frontend infers one effect set covering at least:

- reads and writes;
- allocation and release;
- spawn and await;
- FFI and I/O;
- blocking;
- purity;
- cancellation behavior.

Traits and contracts may constrain effects. Compile-time reflection exposes `::Effects`.

### 14.5 Transitive effects and logical regions (staged)

Include reachable direct and indirect calls, foreign operations, callbacks, task effects and cleanup. Track conditional effects and attribute accesses to the actual bound roots. Unknown effects remain unknown. Reads and writes denote sets of declaration identities or logical access regions, independent of the current values stored there. `update::Writes.Contains#(counter)` tests membership and `update::Writes.Subset#([counter, done])` constrains the permitted writes. Resolve members by identity even under shadowing.

`a.Disjoint#(b)` abbreviates `a::Region.Disjoint#(b::Region)`. `a.Overlaps#(b)` asks whether the intersection is nonempty and `a.Within#(b)` asks whether every access in a is contained in b. Account for bounds, empty regions, stride, element widths, provenance, aliases and overflow. A region never requires a physical address. `::Initialized` on a value covers the whole queried region on the relevant paths.

```briev
defn copy(src: Slice<Int>, dst: Slice<Int>)
    [src.Disjoint#(dst) && dst.Count#() >= src.Count#()] {
    foreach i in src.Count#() {
        dst[i] = src[i];
    }
}
```

Adjacent slices on the same root can satisfy this precondition. Overlapping nonempty slices cannot. Without a disjointness requirement, preserve all legal overlapping behavior. Establishing read/write and write/write independence does not replace §12 classification.

## 15. Expressions and operations

### 15.1 Operation dispatch

Syntax maps to operation identities, which types bind to functions.

```briev
type Number: Int {
    op Add(Number): add(#Lh, #Rh);
};
```

Compiler-known operand hashwords include:

- `#Lh`: left operand;
- `#Rh`: right operand;
- `term`: result placeholder in post-conditions (`[term == left + right]`);
- `#T`: type parameter;
- `#Self`: semantic self-reference.

The compiler knows operation identities but not stdlib collection type names.

For built-in Boolean equality, two operands compare equal exactly when
they have the same truth value. An argument, local, field or returned
value retains that meaning across call and target boundaries. If operands
have different physical representations, the implementation must reconcile
them before comparison (§2.1). This imposes no common storage width on
all Boolean values. User-defined comparisons retain their resolved
operation contracts.

### 15.2 Operator classes

Implementations may bind the following syntax families:

- arithmetic: `+`, `-`, `*`, `/`, `%`;
- comparison: `==`, `!=`, `<`, `<=`, `>`, `>=`;
- Boolean: `&&`, `||`, prefix `!`;
- bitwise: `&`, `|`, `^`, `~`, `<<`, `>>`;
- indexing/slicing: `[]`;
- transfer: `<-`, `~<-`;
- assignment/update forms such as `+=` where supported.

List<T> + List<T> concatenates (both operands must be `Applied("List", [T])` with matching element types); it resolves as an intrinsic binding (`list_concat`). Other collection types resolve through an ordinary operation binding.

Operations are declared **op-as-member**: the operator name is a member name
on the type (`op Count() -> Int { … }`, `op At(i: Int) -> &T { … }`), disclosed
by the `op` keyword. The compiler resolves the operator and inlines the
member body; it never resolves a bare user-facing member name as a semantic
key. The iteration operators are:

- `op Count() -> Int` — Tier-2 element count;
- `op At(i: Int) -> &T` — Tier-2 indexed read (a borrow, not a copy);
- `op Iter() -> Cursor` — Tier-1 iterator creation;
- `op Step(cur) -> Cursor` — Tier-1 cursor advance (returns the next cursor or
  the end sentinel);
- `op IsEnd(cur) -> Bool` — Tier-1 cursor exhaustion test;
- `op Current(cur) -> &T` — Tier-1 element at the cursor;
- `op InsertAt(v: T)`, `op ExtractFrom() -> T`, `op CopyFrom() -> T` —
  mutation and value-out (see §15.3);
- `op Init(v: T)` — type-directed construction (§16.3);
- `op Grow`, `op Shrink` — **capacity strategy bindings** (handle-only,
  `op Grow: grow(#Lh)`); a `coll` type may override the compiler's default
  growth policy with these. They are strategy entries like `InsertAt`, not
  member bodies. The default growth policy fires **automatically** when an
  insertion would exceed capacity — the capacity doubles before the store
  (grow-on-full, §8.10); an override's binding is called in its place. The
  capacity control intrinsics are `Capacity#(h)`, `Resize#(h, cap)`,
  `EnsureCap#(h, n)`, `TrimCap#(h)` (compiler-owned capacity; §8.10).

The indexing family distinguishes read from extract: bracket read `[]`
resolves `op At` (a borrow); the transfer arrow `<-` resolves the extraction
operators (a value out).

### 15.3 Transfer arrows

```briev
list <- value;
value <- list[index];
value ~<- list[index];
map[key] <- value;
```

The complete semantic shape of insertion/extraction is carried to the resolved operation binding. The compiler does not hardcode `List`, `Map`, `Entry`, stack, or queue behavior.

Insertion `c <- x` resolves the type's `op InsertAt`; extraction `x <- c`
resolves `op ExtractFrom` (destructive) or `op CopyFrom` (value out). Both are
op-as-member declarations (§15.2).

### 15.4 Portable SIMD (2026-09-06)

The portable SIMD family is element-wise arithmetic over POINTERS — forced
vectorization with a deterministic shape, for the cases where the
auto-vectorizer's profitability heuristics decline (notably: destination
may alias a source):

```briev
SimdAdd#(dst, a, b, count);        // dst[i] = a[i] + b[i]
SimdSub#(dst, a, b, count);        // dst[i] = a[i] - b[i]
SimdMul#(dst, a, b, count);        // dst[i] = a[i] * b[i]
SimdFma#(dst, a, b, c, count);     // dst[i] = a[i] * b[i] + c[i]
```

- Every pointer argument must be `Ptr<scalar>` (a type whose universe entry
  has no fields — int/float/bit shapes); element-wise arithmetic on a struct
  pointee is a compile error.
- The element shape derives from the DESTINATION pointee's storage: `Float`
  lowers as `<4 x float>` chunks, `Float64` as `<2 x double>`, fixed-width
  ints by byte width (`i64`/`i32`/`i16`/`i8` word shapes). The values are
  added AS STORED — a `Bit<12>` field in a 2-byte container adds as `i16`.
- Chunking is overlap-safe: within each chunk, all loads precede the store,
  so `dst` may fully alias `a`/`b`/`c`. The results are exactly the
  element-wise map.
- Constant counts lower to straight-line vector chunks plus an inline scalar
  tail; runtime counts lower to a counted chunk loop plus a scalar tail loop.
- Portability is structural: the chunk shapes are legal LLVM IR on every
  target — ISel lowers them to the best vector unit (AVX/SSE/NEON) or
  scalarizes where none exists. No target names appear in source.
  `SimdFma#` emits fused-pair arithmetic under fast-math; the backend
  contracts to hardware FMA where the target provides it.
- Check mode (the reference interpreter) evaluates word-wise element loops —
  single-threaded, no vector shape.

There is no `simd`/`nosimd` keyword and no explicit vector type: the default
already vectorizes every counted loop, `seq` is the sequentialism opt-out,
and these intrinsics are the forced-shape escape hatch.

### 15.4a Index types — `u32 in xs`

```briev
let xs: List<Int> = [7, 8, 9];
let i: u32 in xs = xs.Count#();     // construction: ONLY xs's own Count#
// `i` is the COUNT (0 ..= 3) — a bound, not an index. Reading the last
// element needs a guard, and that guard is what `checkfree` demands:
when i - 1 < xs.Count#() {
    let tail: Int = xs[i - 1];
};
```

`u32 in xs` binds an index VALUE to its collection, statically.

- **Construction.** The only legal initializers are that collection's own
  `Count#()` and another value already of the same type. `ys.Count#()` into
  `u32 in xs` is a type error; so is a plain `Int`. There is no conversion
  from `Int`. What you get back is the collection's COUNT, range
  `0 ..= count` — see the subscript note below.
- **Subscript — NOT a licence (2026-11-20 correction).** `Count#()` is the
  element COUNT; valid indices are `0 .. count-1`. A value constructed from
  `Count#()` is therefore a **bound** (`0 ..= count`), not an index, and a
  subscript through it is **not** provably in range — `xs[i]` with
  `i = xs.Count#()` reads one past the end. An index type is a bound you
  can reason with (loop limits, `when` guards, arithmetic), not a subscript
  licence. A `checkfree`-style obligation would need either a true index
  type with a total construction source, or a dominating guard proving
  `idx < coll.Count#()`; neither exists yet, so `xs[bound]` keeps the
  ordinary §11.4 semantics (unchecked `inbounds` natively, loud error in
  the reference engine).
- **Arithmetic degrades.** An index acts as its unsigned carrier in
  operators; the RESULT is the plain carrier type, not a new bounded
  index — `i - 1` is an `Int`, and subscripting with it is the ordinary
  (bounds-unchecked natively) form. A program that needs a bounded
  neighbour index constructs it from `Count#()` again.
- **Storage.** An index value is a machine-width integer at runtime; the
  `u32` in the spelling names the bound's domain, not the storage width.

This is the static counterpart to `check` (§10.2): `check` proves a
condition at a point, an index type carries a bound through a value.

### 15.4c Numeric range types — `Int in lo..hi`

```briev
let raw: Int = get_env_int!("K");
when raw >= 0 {
    when raw < 64 {
        let n: Int in 0..64 = raw;   // construction: the guards ARE the proof
        endprogram 1 << n;           // no width clamp at the shift
    };
};
```

`Int in lo..hi` (and `UInt in lo..hi`) refines its carrier with the fact
`lo <= x < hi`. The `..=` spelling is accepted and stored half-open.

- **The bound is a fact, never a representation.** The carrier stays `Int`:
  ABI width, operators, and emitted storage are unchanged, so a range type
  costs nothing at runtime and every representation site erases it.
- **Construction is a proof obligation.** The initializer must be a literal
  inside the bound (the literal is its own proof) or a runtime value under
  guards that establish **both** halves of it. The guard is written once,
  where the value is made — not at every use. Half a proof (the ceiling
  without the floor) is rejected, and the diagnostic names the guard form
  rather than suggesting a cast, which would erase the fact requested.
- **Reassignment keeps the obligation.** A range-typed binding's type
  describes every value it will ever hold, so `n = expr` needs the same proof
  the `let` needed — the guards in scope. `n = 100` on `Int in 0..64` is a
  compile error that names the obligation; the same assignment under
  `when k < 64` is accepted, because the proof is the guard, written once.
- **Arithmetic degrades.** An expression over a bounded value has the plain
  carrier type: the sum of two bounded values is not bounded. Re-establish
  the bound by constructing again.
- **The bound is spent, not re-checked.** A shift count of type `Int in 0..W`
  emits no width clamp (§17.4); a call that requires the bound is discharged
  by the fact, not by a runtime test.

### 15.4b `checkfree` — the subscript-bounds obligation

```briev
checkfree defn at(xs: List<Int>, i: Int) -> Int {
    when 0 <= i {                       // F2 — the lower half
        when i < xs.Count#() {          // F1 — the upper half
            term xs[i];
        };
    };
    term -1;
};
```

`checkfree` is a prefix modifier on a `defn` — a **promise that every
subscript in its body is statically in-bounds**, proven from the facts that
dominate the subscript. It is opt-in and intra-procedural (a call is not
walked into: the callee answers for its own subscripts). The barrier is the
same one the call-site contract gate uses (§10.1), so a guard that satisfies
a contract also satisfies `checkfree`.

A subscript `coll[idx]` is discharged when **both** halves hold:

- **F1 — upper bound.** The facts that dominate the subscript prove
  `idx < coll.Count#()`.
- **F2 — lower bound.** They prove `0 <= idx`, **or** `idx` is a value of
  `u32 in coll` for the same collection — its construction rule gives
  `0 ..= Count#()`, which supplies the lower half and only the lower half.

Both goals are posed to the same fact engine the call-site contract gate uses
(§10.1), so the obligation inherits every reasoning rule that engine has, and
a guard that satisfies a contract also satisfies `checkfree`. In particular
the engine reasons over **linear combinations**, not over spellings:

```briev
checkfree defn previous(xs: List<Int>, i: Int) -> Int {
    when i > 0 {                        // F2 — 0 <= i - 1 follows from i > 0
        when i <= xs.Count#() {         // F1 — i - 1 < Count#() follows
            term xs[i - 1];             // the neighbour read proves
        };
    };
    term 0 - 1;
};
```

Neither guard names `i - 1`; the bounds on `i` imply them. A guard that names
the index expression directly is the degenerate case of the same reasoning.

What the engine will **not** do is invent a bound it has not been given:

- An **inclusive** upper bound is not an exclusive one: `when i <= xs.Count#()`
  does not license `xs[i]`, because `i == Count#()` is one past the last
  element. `when i <= xs.Count#() - 1`, or `when i < xs.Count#()`, does.
- A guard on one collection says nothing about another: a fact about
  `ys.Count#()` cannot discharge `xs[i]`. Collection identity is part of the
  goal, not a detail of the spelling.
- `Count#(xs)` and `xs.Count#()` are distinct terms to the engine, so both
  spellings are tried for F1 — a guard written one way discharges a subscript
  written the other way.

`checkfree` is analysis-only: it changes no emitted code (`--llvm` output is
byte-identical with and without it), because a proof is not a runtime check.
Contract pre/post conditions keep their own obligation and fact set; the
body's guards do not dominate them.

### 15.5 Precedence

From highest to lowest:

1. application, indexing, field access, reflection;
2. prefix operators and postfix propagation/expansion;
3. multiplicative operators;
4. additive operators;
5. shifts;
6. comparisons;
7. equality;
8. bitwise operators;
9. Boolean `&&`, then `||`;
10. ranges;
11. transfers and assignment.

> **2026-10-05 (Wildcard element lift).** `[*]` selects *every* element of a
> fixed-size array in an expression — the general form of the electronics
> wildcard wiring of §3.5/§13, now on every surface. The meaning is the
> **explicit lift**: the statement replicates once per element in
> declaration (row-major) order with the wildcard index in scope, and every
> `X[*]` in the statement shares that one index (the element-wise rule;
> mixed extents are a hard error). `d = a[*] + b;` is exactly
> `d[i] = a[i] + b` for each `i`; a wildcard-free right side is the
> broadcast form (`wide[*] = n`). The lift is an AST-level desugar — one
> implementation before the typecheck, so the interpreter and every backend
> see only the plain per-element forms. Bounds: bases must be declared
> fixed-size arrays (`T[N]`, extent ≤ 1024); a wildcard outside an
> assignment to a declared array of the same extent is a compile error
> naming the fix. Contract-half wildcards are not lifted — the electronics
> netlist consumes them as wiring topology (§13). Implementation:
> `analysis::desugar::rewrite_wildcard_lift`; worked example:
> `examples/wildcard_lift.bv`.

### 15.6 Casts: reinterpretation versus conversion (2026-11-16)

Every `as` is exactly one of two things, and the distinction is normative
because the verifier treats them differently:

| Kind | What it does | Routes | Lowering |
|---|---|---|---|
| **Representation** | keeps the bits, changes the reading of them | through `Bits` | `ptrtoint` / `bitcast` / `zext` / `trunc` |
| **Conversion** | computes a *different* value | a declared `CastTo(…)` / `CastFrom(…)` op | the op's body |

**Representation casts are bit-preserving.** `Bits` is the bridge: the `Int`
protocol states "conversion goes through `CastTo(Bits)` / `CastFrom(Bits)`"
(§8.7), and the `String` protocol gives `CastTo(Bits)` / `CastFrom(Bits)` as
*raw bytes*. So `Int ↔ Bits ↔ String`/`Data` are reinterpretations of one
word, which is why the handle ABI ships a `String`/`Data` composite as `i64`.

For bit-exact float tests, import `f32_bits`, `f32_from_bits`, `f64_bits`,
and `f64_from_bits` from `std/bits.bv`. These value calls expose IEEE 754
encodings, including the sign of zero and NaN payload bits. The binary32
helpers use the low 32 bits of an `Int64` with zero extension on output. The
binary64 helpers use all 64 bits, so words with the high bit set have a
negative signed `Int64` spelling. Compare `f32_bits(a) == f32_bits(b)` when
the test requires identical binary32 encodings. Use `exact defn` to state
the precise arithmetic requirement at the callable boundary (§2.4).

The raw-bytes view is what the byte accessors use, and it is the *address*:

```briev
defn str_len_bytes(s: String) [true][term >= 0] -> Int {
    term Load#((s as Data) as Int, 8);      // handle → address, then read 8 bytes
};
defn byte_raw(s: String, i: Int) [true][term >= 0] -> Int {
    term Load#((s as Data) as Int + 8 + i, 1);   // pointer arithmetic on the address
};
```

**A cast never reads or writes memory.** An explicit access to a byte address
uses `Load#` / `Store#` (and `VolatileLoad#` / `VolatileStore#` for volatile
access). If `Data
as Int` loaded a byte, the `+ 8 + i` above would be meaningless and no
compiler could type it; a "load disguised as a cast" also has no defined
address or width. When a raw byte value is wanted, it is spelled as a load.

**Outcome (2026-11-17): both are proved, by exactly the two halves this section
predicted.** Admitting `String`/`Data` as opaque handles alone only moved them
from *"type String is outside the signed 64-bit word model"* to *"an unsupported
expression"* — the representation cast was still refused. With the cast erased as
identity (§10.7.2) **and** the `Load#` width range in the model (§10.7), their
`[term >= 0]` discharges. Neither half sufficed alone, as stated here before the
work was done.

The split this section draws is therefore load-bearing for the verifier, not just
for codegen: a **representation** is modelled as identity on the word, and a
**conversion** is never modelled at all. Modelling `s as Int` as identity would
"prove" claims about parsed text.

**Conversions are not representations, and the *pair* decides which is which.**
The compiler resolves each cast through the casting graph (§8.7),
regardless of spelling. In the following examples, representation changes
emit no call and text conversions call the parser or formatter.

| Cast | Emitted IR | Kind | Meaning |
|---|---|---|---|
| `s as Data` | `ptrtoint` / `inttoptr` | representation | the same buffer, typed |
| `d as Int` | `ptrtoint` | representation | the **address** |
| `(s as Data) as Int` | `ptrtoint`/`inttoptr`/`bitcast`, **no call** | representation | the address, exactly |
| `s as Int` | `ptrtoint` + `call @str_to_int` | **conversion** | parses the text |
| `n as String` | `call @int_to_str` | **conversion** | formats the number |

So the direct `String → Int` cast is not an error and not a reinterpretation: it
*parses*, exactly as `Int → String` *formats* (`1` becomes the text `"1"`, not the
byte `0x01`). Both are real operations with declared edges. The byte accessors
above deliberately route through `Data` to avoid them: `(s as Data) as Int` is
the address, which is why `+ 8 + i` is meaningful.

**Consequence for verification.** A representation cast is *identity on the
word*, so the body prover may model it as such. It must **not** model a
conversion, or any cast that changes width: claiming bit-identity for
`Float as Int` (or for a narrowing `Int as Byte`) would be a false proof. Those
bodies are reported as skipped with a reason, never assumed (§10.7).

## 16. Literals, ranges, and slicing

### 16.1 Numeric literals

Normative numeric forms are:

- decimal integers and floats;
- float exponent form, C-style maximal munch: `1.0e-8`, `1e5`, `65536e-16` —
  the exponent (`e`/`E`, optional `+`/`-`) binds to the literal, never the
  surrounding expression; `1e + 5` (spaced) remains arithmetic;
- hexadecimal `0x`;
- binary `0b`;
- octal `0o`;
- canonical duration suffixes.

Physical width is expressed through type annotation or cast, not `i32`, `u8`, or `f64` lexer tokens.

Custom parse-prefix/suffix bindings are not currently exposed. Unknown prefixes and suffixes are errors.

### 16.2 Strings and bytes

```briev
"escaped string"
#r"raw \ text"
#b"\x89PNG\r\n"
```

- `#r`: raw string; escapes are not interpreted.
- `#b`: byte literal; byte escapes are interpreted.
- Formatting/interpolation uses explicit compile-time expansion such as `format!(...)`.
- Lexer-level interpolated strings and adjacent tagged literals do not exist.

> **2026-11-20 (wave-5 W5-6, String/Data ABI).** A `String` or byte
> buffer cast through `Data` addresses a **frozen runtime layout**:
> `[i64 byte-length][bytes][NUL]` — an 8-byte little-endian length word,
> the payload, and one terminating zero byte. The payload begins at
> **offset 8** from the `Data` word. This layout is the cross-layer
> contract the interpreter's `Data` door, the LLVM backend's string
> construction, and the standard library's byte-level helpers
> (`fs_write`, `Copy#`-based copies, socket paths) all rely on; the
> standard library's `(s as Data) as Int + 8` payload addressing is
> this contract, not an implementation shortcut. Changing the layout
> requires migrating every consumer named here in the same commit.
> The terminating NUL is present in the allocation but is not counted
> by the length word (`::Length` reads the length word, byte count).

### 16.3 Ordered and associative literals

```briev
[1, 2, 3]
["one" => 1, "two" => 2]
```

Both are type-directed. Associative literals lower through expected-type construction/insertion behavior; they do not imply a compiler-known hash map.

An ordered literal lowers to the expected type's `op Init` (first element) and
`op InsertAt` (remaining elements):

```briev
let x: Stack<Int> = [1, 2, 3];
// lowers to: op Init(1); op InsertAt(2); op InsertAt(3);
```

> **2026-08-15 (`coll`).** For a `coll` type the `op Init`/`op InsertAt`
> ops are scaffolded (§8.10), so `let xs: List<Int> = [1,2,3]` constructs
> through the scaffolded ops — the compiler owns the produced layout. Every
> `[]` literal constructs a fresh value via `op InitEmpty` (pre-allocated
> capacity); there is no shared empty sentinel.

An associative literal lowers through the expected type's construction and
insertion bindings. A literal with no observable expected type
(`let x = [1, 2, 3]` with `x` unannotated) is a compile error — type
annotation required for an unconstrained collection literal.

There is no universal `null` or `nil`. Absence uses an ordinary sum variant such as `Option.None`. The `Blob` byte buffer is never null: it always carries its `[len]`, so an empty Blob is a valid empty value, not a null pointer. `Blob` is the safe universal byte-carrier — it holds raw bytes with no interpretation; it does not signify absence.

### 16.4 Ranges

- `start..end`: half-open range.
- `start..=end`: inclusive range.
- `...`: multidimensional slice ellipsis only.

### 16.5 Python-style slicing

```briev
tensor[start:stop:step, ..., time => 5, width => 0:10]
array[mask]
array[start:stop][mask]
```

- Slice coordinates use `start:stop:step`.
- Named dimensions use `name => selector`.
- Boolean masks use ordinary mask indexing.
- The legacy `range; condition` slice form is invalid.

### 16.6 Fixed containment and const dimensions

```briev
Int[8]
Matrix<T, Rows, Cols>
```

`T[N]` expresses fixed containment. Const generics and dependent bounds permit dimensions to be compile-time parameters. Bounds are proven during specialization.

A dimension may be a literal, a named `const` integer, or an arithmetic formula
over literals and in-scope `const` declarations (`Int[2 + 2]`, `Int[N * 2]`,
`Int[(N + 1) * 2]`). Literal, named, and formula extents have the same layout
and `::Length`. The frontend resolves the extent before type registration;
unknown names, runtime values, cycles, calls, and non-positive results are
compile-time errors. A formula whose identifiers are in-scope generic size
parameters is resolved when those parameters are substituted.

In a return type, an ungrouped bracket immediately after the head
(`-> Int[N * 2]`) is a contract bracket, not an array dimension. Write the
array return type in the grouped type syntax: `-> (Int[N * 2])`.

## 17. Frame accessors

### 17.1 Stored-slot access

```briev
value::Field
```

A stored-slot accessor reads a declared/materialized logical field of the value's representation. Missing properties are compile-time errors for the selected program/target. The closed inventory in this subsection concerns the existing frame surface only. Additional compile-time descriptors follow in §17.2. Existing accessors include `Length`, `Ptr`, `Size`, `Bytes`, `Alignment`, `Type`, `Element`, `Available`, `Ready`.

`value::Length` is a **stored-length frame accessor**: it reads a length that is an
intrinsic property of the value's representation and unreachable through the
declared member surface — the `Blob` byte header, the `String` byte header,
the `Vector` descriptor count, or a `coll` type's hidden length slot
(§8.10). It is valid only for those value kinds; on any other receiver (a
hand-written `List`, a `HashMap`, a custom collection) it is a compile-time
error, because that length is member-managed or computed, not intrinsic.
**Reflection never routes to an operation:** a length that must be computed
(for example a UTF8 character count) is an intrinsic — `CharCount#` — called
explicitly, not a reflection target (§17.3). Character-level String access
uses `char_at(s, i) -> Char` (stdlib), since raw indexing returns Int.

> **2026-08-15 (`coll`).** A `coll obj`'s `::Length` is its hidden length
> slot (O(1) header read); a `coll struct`'s is its fixed constant `N`
> (folded at compile time). The element count is the `Count#` intrinsic,
> never `::Length` — the two coincide when the stored unit is the element and
> diverge otherwise, exactly like String's stored bytes vs `CharCount#`.
>
> > **2026-08-16 (a hand-written collection obj).** A hand-written `obj`
> > (no `coll` keyword) is a collection VALUE when it declares the collection
> > op surface (`op Count`/`op InsertAt`/`op Init`/Tier-1 cursor ops) — the
> > compiler's dispatch keys on the ops, never the `coll` keyword or a type
> > name. A `HashMap<K,V>` (stdlib/collections.bv) is the reference example:
> > `let m: HashMap<K,V> = 0` constructs via `op Init`, `Count#` reads
> > `op Count`, `<-`/literals route through `op InsertAt`. `::Length` stays a
> > compile error on it (no compiler-owned length).

> > **2026-08-23 (`::Ready` on event ports).** An `Event<T>` port exposes
> > `::Ready` → Bool — runtime reflection on the port's internal state flag.
> > True when a pending event is observable. Payload members project through
> > plain field access (`damage.amount`), NOT through reflection — `::Ready`
> > reflects on the PORT; `.amount` reaches into the PAYLOAD.

> **2026-08-15 (boundary rule).** **Reflection (`::`) = stored/frozen facts
> that "observe and never compute"; intrinsics (`X#`) = operations.** A value
> with one notion that is operational is an intrinsic, not reflection.
> Capacity is that case: it is the Grow/Shrink control knob, so it is
> `Capacity#`/`Resize#`/`EnsureCap#`/`TrimCap#` — **no `::Capacity`
> reflection exists.**

> **2026-08-15 (the hierarchy).** `Data` is the universal reflective floor —
> every value can be observed and reflected as its raw storage (the
> treat-as-bits view); "parent" is a reflective category, never a supertype
> edge in the casting graph. `Bit<N>` is the unified bit
> type at any declared width (every type is composed of bits; `Bit<N>` names
> a run directly — there is no separate `Bits`). `Blob` is the
> `[len][bytes]` byte buffer, a `Data` member like `String` but with no
> encoding interpretation. Absence is `Option.None` (§16.3); Blob is never
> null — it always carries its length. See
> `docs/plans/2026-08-15-fundamentals-as-types.md`.
>
> > **2026-08-16 (`Bit<N>` ↔ `Bits` unification).** A bare `Bits` is the
> > FLEXIBLE bit type (`Type::Bits(0)`): it accepts a value of any `Bit<N>`,
> > and a declared `Bit<N>` pins an inferred flexible width. This is the
> > "unified bit type" fact — there is no separate `Bits` type, only the
> > width-0 flexible form. (A runtime cast FROM a flexible-width `Bits`
> > value to a specific width is a separate limitation: the value's runtime
> > width is not tracked.)

`value[i]` resolves the receiver type's `op At` (an indexed borrow, §15.2).

### 17.2 Compile-time descriptor access

```briev
value::Type
value::Ops
value::Bytes
value::Alignment
value::Effects
```

**Staged descriptor rules.** `value::Property` selects a value and `callable::Property` selects a callable. `::Property` selects the nearest enclosing callable frame including in its contracts. Ordinary blocks, branches and loops preserve that frame. A nested callable establishes its own. Reject an absent or unsuitable receiver. `_` has no special receiver role.

| Surface | Meaning |
|---|---|
| `::Effects` | Logical effects before representation selection, including `Allocation`, `Release`, `Reads`, `Writes`, `IO`, `Blocking`, `Spawn`, `Await` and `Retention` |
| `::Pure`, `::Reads`, `::Writes`, `::IO`, `::Spawns` | Derived purity, logical access sets and observable I/O or task creation |
| `::Allocates`, `::Releases`, `::Blocks` | Possible physical dynamic allocation, release or blocking in the selected implementation, including generated helpers |
| `::StackBytes`, `::HeapBytes` | Proven upper bounds on peak stack and dynamic heap storage required by the implementation, including dependent work within the guarantee |
| `value::Materialized` | Whether the selected realization has storage for the value |
| `value::Owner`, `::Ownership`, `::Borrowed`, `::Shared`, `::Lifetime`, `::Escapes` | Logical identity, policy, source relationships, lifetime and escape facts for the selected value |
| `value::Region`, `value::Initialized` | Logical access set and initialization coverage (§14.5) |
| `clock::Environment`, `clock::Interface`, `clock::Provider` | Registered namespace identity, effective required interface and selected implementation respectively. These compile-time descriptors follow aliases and distinguish substitutions without exposing runtime storage. |
| `kernel::DeviceEligible` | Established eligibility under the selected device capabilities and obligations |

`::Effects.Allocation` can hold when a logical allocation disappears and `::Allocates` is false. A generated heap temporary can produce the opposite pair. A fixed array alone establishes neither dynamic allocation nor its necessity. Unknown bounds cannot satisfy `check decode::StackBytes <= 4096;`. Establish bounds over applicable inputs, paths, nested calls and concurrent lifetimes. Never silently substitute zero for an unknown.

Resolve semantic descriptors after their dependencies are established. Collect physical constraints before selecting an implementation. Freeze the relevant representation decisions before inspecting physical descriptors and verify guarantees against final lowering for each affected target and specialization. Reflection cannot force materialization or invalidate the decisions it inspects. Reject circular justification and revalidate any evidence whose dependencies change.

**`StorageClass` (implemented 2026-12-10).** `value::StorageClass` reports what the
compiler made of this value — as a compile-time constant, never a load. Its arms
are `NotMaterialized`, `InlineFixed`, `HeapGrowable`, `Unknown` and `Static`,
with **append-only** numbers (`config/storage-class.toml`), because a program may
compare the value against a named constant.

- `NotMaterialized` is a real answer: Briev has no canonical layout, and a
  declared `coll` need not exist — the compiler may fold or inline it away. It is
  deliberately distinct from `Unknown` ("the compiler could not tell").
- `Static` means the storage exists at **compile time** — a string literal's
  read-only data, a global — and is therefore **not the program's to free**.
  `InlineFixed` has no separate allocation, and `NotMaterialized` has nothing to
  free. Together the arms answer the one question with consequences: *may I free
  this?*
- **The answer is per value at this point, not per syntactic origin.** A bare
  string literal reports `Static` — the compiler holds the read-only constant and
  has allocated nothing — while `let s: String = "x"; s::StorageClass` reports
  `HeapGrowable`, because the binding coerces the constant into an owned heap
  copy. Both are exact; they describe different values. (This is why an earlier
  revision that forced literals to report `Static` in both forms was wrong: it
  made the bound form lie about the allocation it owns.)
- Its **phase** differs from `Bytes`/`Alignment`: storage class is a **semantic**
  fact derived from declarations, available before layout freezing, which is why
  the release and liveness passes read it. `Bytes` and `Alignment` are layout
  facts and live at layout freeze.
- **Observation never influences materialisation.** Asking `::StorageClass` must
  not change what the compiler chose; a compiler pass therefore reads the
  declared fact (`Ownership`), never this frozen one.

Descriptor fields include, where applicable:

- `Type`, `Ops`, `Effects`;
- `Bytes`, `Bits`, `MaxBits`, `Alignment`, `Endian`, `StorageClass`, `AddressSpace`, `Addressable`;
- declaration metadata `Name`, `Params`, `Returns`, `Arity`, `Loc`, `FnSpan`, `Doc`, `Hash`, `Contracts`, `Module`, `IsPure`.


`value::Element` is the element type of an iterable receiver. **2026-08-14:
single-source proof form** — the element type IS the read op's return type
(`op At` Tier 2 / `op Current` Tier 1, §11.4) substituted with the concrete
generic args (`List<String>` → `String`, `HashMap<K,V>` → `V`), or the frozen
`String` → `Char` fundamental fact. There is no second derivation to drift
against; a non-iterable receiver is a compile error, never a silent `Int`.
The descriptor folds to the element type's category code at compile time.
Iteration capability is inspected via `value::Ops` (the type's operator
surface, §15.2).

Declaration/source metadata is compile-time-only unless explicitly materialized.

`Alignment` and `Endian` describe a selected materialization, not a universal property of an abstract type.

### 17.3 Transformations are not frame properties

`Absolute`, `BitReverse`, `Popcount`, `LeadingZeros`, and `TrailingZeros` are
**explicit intrinsics** — `Abs#`, `BitReverse#`, `Popcount#`, `LeadingZeros#`,
`TrailingZeros#` (SPEC §17.5 intrinsic inventory, dispatch to `llvm.abs`/`llvm.bitreverse`/
`llvm.ctpop`/`llvm.ctlz`/`llvm.cttz`) — not universal projection names and not
reflection targets. A computed truth is an intrinsic; reflection only observes
stored/frozen facts. **2026-08-14:** the reflection target `::Absolute` was
removed after a one-release deprecated alias — it is now an unknown-target
error directing to `Abs#`.

`Values` and `Elements` are ordinary logical fields when declared. `AsStack` and `AsQueue` are type-defined conversions.

> **2026-11-20 (wave-6 W6-3, `ClockMonotonicNs#`).** `ClockMonotonicNs#()`
> reads `CLOCK_MONOTONIC` nanoseconds as one `Int` (`sec * 1e9 + nsec`,
> domain `[0, i64::MAX]` — honest wrap at ~292 years of uptime). It is the
> fast unchecked monotonic read; `std/os/time.bv`'s `clock_ns_res` stays
> the checked path (errno, `nsec < 1e9`, overflow → `Result`). The
> intrinsic's syscall number routes through the compiler's per-triple
> table (x86_64 228, asm-generic/aarch64 113), so it is arch-correct by
> construction — the `rt_now_ns` lane's hardcoded 228 is legacy.
>
> `std/data_verify.bv` provides the verify-on-load counterpart for
> `Data` words: `data_check(word, max_bytes)` validates the §16.2 layout
> (length word non-negative, length within the caller's accepted bound,
> NUL terminator present) and returns `0`/`1`; `data_len(word)` reads a
> verified block's length. A hostile block claiming an absurd length is
> rejected without dereferencing the claim.

> **2026-12-26 (blood-adoption P5, `std/verify.bv`).** `std/verify.bv`
> provides bounded model checking for finite Int-encoded state machines:
> states `0..n_states-1`, actions `0..n_actions-1`, an `init` list, a
> `step(state, action) -> Option<Int>`, and a `check(state) -> Int`
> invariant (`0` holds, else a failure id). `verify_explore(n_states,
> n_actions, init, step, check, max_states)` walks reachability
> breadth-first and returns `VerifyVerdict` — the honest lattice: `Proved
> (states, edges, depth)` (every reachable state visited and every legal
> edge checked), `Bounded(states, edges, depth)` (`max_states` hit before
> the reachable set was covered — evidence, never a proof), `Violated
> (fail, steps)` (`steps` is the shortest action sequence from an init
> state; empty at a broken init), or `Unknown(reason)` (`0` empty `init`,
> `1` non-positive bound, `2` init out of range). It is driven from
> ordinary `test` blocks (`--domain` selects); nothing new is emitted.

### 17.4 Primitive arithmetic and memory intrinsics (2026-12-05)

The compiler owns a small set of operations that are one hardware instruction,
type-generic, and required with no standard library at all. They are registered
in `src/intrinsic_signatures.rs` and documented per lane in
`docs/architecture/backend-contracts.md`.

**Bit tier.** `RotateLeft#(x, n)` / `RotateRight#(x, n)` lower to
`llvm.fshl`/`llvm.fshr`; the count is defined **modulo the operand's width**, so
`n == 0`, `n == width` and a negative `n` are all total. `ByteSwap#(x)` reverses
the operand's own byte order at its own width (`llvm.bswap`) — it is not an
endianness policy, and there is deliberately no `ToBigEndian#`.

**Shift counting.** A count the compiler can read must be inside the operand
width, on **every** lane: on a 64-bit operand `x << 64` is a compile error. A
count typed `Int in 0..W` (§15.4c) emits no clamp anywhere, because its bound is
a discharged obligation.

For a count that is a runtime value, the native lane makes the shift **total**: a
count at or beyond the width yields `0` for `<<` and the sign fill for `>>`
(`-8 >> 64 == -1`), never the target's undefined wrap and never a reflexive
`x << 64 == x`. The device lanes mask the count in their own instruction set and
are **not yet** brought to this rule — their dynamic counts keep the device's
behaviour (mask or undefined, per the ISA) until their lowering carries the same
clamp. A program that needs the total semantics on a device lane must bound the
count with a range type, which removes the question.

**Direct integer literals.** An explicit integer width on the literal chooses the
domain before the value is stored. For example, `4294967296 as Int64`
denotes exactly 4294967296 even on a 32-bit target. Writing
`4294967296 as Int32` is an error. A leading minus participates in this
check, so `(-2147483648) as Int32` fits. A cast of a computed value does
not retroactively widen the computation. Bit-width assertions retain their
explicit truncation semantics.

**Arithmetic tier.** `MulHigh#(a, b)` / `UMulHigh#(a, b)` return the high half
of the full-width product (signed / unsigned reading of the same bits); the
language has no `i128`, so the high half is otherwise unreachable.
`AddOverflow#`/`SubOverflow#`/`MulOverflow#` return the **wrapped** result and
`AddWouldOverflow#`/`SubWouldOverflow#`/`MulWouldOverflow#` return the flag;
both forms read the same `llvm.s*.with.overflow` call. Integer arithmetic wraps
(it is not undefined behaviour), so the flag is the only way to detect it.
`ToIntSat#`/`ToUIntSat#` are the **total** float→int conversions
(`llvm.fptosi.sat`/`fptoui.sat`): truncate toward zero in range, clamp at the
bounds, NaN → 0. The plain `as Int` conversion remains `fptosi` and is poison
out of range; the saturating form is the one to use when the value is not
already proven in range.

**Float tier.** `RoundEven#` is half-to-even (the IEEE default),
`Round#` is half-away-from-zero, `Trunc#` is toward zero and does not convert to
`Int`. `Copysign#(magnitude, sign)` transfers the sign bit. `IsNaN#`, `IsInf#`,
`IsFinite#` are one `llvm.is.fpclass` each; the mask is a bit per IEEE class
(bit *i* = `1 << i`), so NaN = `0x003`, ±inf = `0x204`, finite = `0x1F8`.
`Ln#` (natural log — spelled `Ln` because `Log#` is the tamer VM host-service
id), `Log2#`, `Exp2#` lower to their LLVM intrinsics; `Tanh#`/`Atan2#` have no
LLVM intrinsic and are float-ABI libm calls.

**Memory tier.** `Copy#` is `llvm.memcpy`, so overlapping ranges through it are
undefined; `MemMove#(dst, src, len)` is the defined operation (`llvm.memmove`)
for shifting inside one buffer. `MemCmp#(a, b, len)` is C's tri-state
(`<0`/`0`/`>0`) by unsigned-byte comparison (a libc `memcmp` call).

The address operands of `Load#`, `Store#`, `Copy#`, `Fill#`, `MemMove#` and
`MemCmp#` are integer addresses or typed pointers (`Ptr<T>`/`Ptr<const T>`),
following the integer-address convention. A fixed array or `Slice<T>` is a
value whose storage is not canonical; it is not an implicit address. Take an
explicit address first: `&arr[0]` yields `Ptr<T>` and `(&arr).data` yields the
slice's base pointer. Thus `Copy#(aw, 0, 1024)` is rejected for `aw: Byte[1024]`;
write `Copy#(&aw[0], 0, 1024)` (or `Copy#((&aw).data, 0, 1024)`).

Import `std/memory/typed.bv` for `ld1`/`ld2`/`ld4`/`ld8` and
`st1`/`st2`/`st4`/`st8` when a raw buffer calls for repeated access at fixed
byte widths. These helpers take an explicit integer address and byte offset,
with native byte order and the target's `Int` width. They inherit the
extension and truncation rules of `Load#` and `Store#`. Use
`copy_block(dst, dst_off, src, src_off, len)` to copy a nonnegative byte count
between valid, disjoint ranges through `Copy#`.

**IEEE special values.** The grammar has no `inf`/`nan` literal. They are
values, not sentinels: `std/constants.bv` exposes `float_inf`,
`float_neg_inf`, `float_nan` (and the Float64 spellings) built through the Data
bitcast lane. A finite stand-in such as `-1e30` is not -infinity and silently
corrupts a running maximum.

**Physical registers.** `ReadPhysReg#("rax")` yields a register's current word;
`WritePhysReg#("rbx", value)` installs one and yields the value it wrote. Both
carry **one machine word**, so a vector register can be read or written only as a
word; a class-carrying value at this boundary needs the wide-class work, and until
then the general-register width is the contract. The intrinsics exist only on lanes
with a register model — a GPU lane has no architectural register a program may name
and the tamer VM has no register file, so both refuse the call with a remedy. Names are
the target's own spellings (or the portable `r0`/`sp`), resolved through the same
table `.bad` uses (`config/bad-registers.dbvl`) — a name that does not exist on the
target is a compile error, never a silent no-op. Reads are always legal; a write to
a read-only register (`pc`) is rejected. A write to `sp` is legal only inside a
`frame defn`, the modifier that promises the definition restores it: the body
captures the entry value (`let base: Int = ReadPhysReg#("sp")`), adjusts as it
needs, and its **last** stack-pointer write is that capture. The compiler checks
those three facts — capture present, restore written, restore is the capture —
so balance holds by construction; it does not check that intermediate offsets
are aligned, which is the target's business. Outside a `frame defn`, writing
`sp` is a compile error, because an unchecked stack-pointer write moves the
stack under the caller. Prefer `Asm#` and ordinary values; these intrinsics
exist for register-level work that has no other spelling.

**Raw-asm clobbers.** `Asm#`'s raw mode declares its result in a
compiler-assigned register and its operands in general registers, and always
clobbers memory. A template that also destroys a physical register must say so:

```briev
let lo: Int = Asm#("raw", "mul $1", "clobbers:rax,rdx", a);
```

Operands keep their own class: a floating-point operand is constrained to a
floating-point register (`x` on x86, `w` on aarch64) at its own width, and every
other operand takes the target's general-register letter. Two classes carry
letters today (`fp`, `gpr`); a vector operand uses the general letter and would
need a `vec128` class, which lands with the wide-class work. The RESULT is always
one machine word: a template that produces a wider value must write it where the
program can reach it rather than returning it. The class is derived
from the value's emitted type, and the letters are configuration
(`config/asm-operand-classes.dbvl`), so no backend switches on a target name.

The third literal is recognised by its `clobbers:` prefix, so it can never be
confused with a string operand; names are the target's own spellings, without
`%` or braces. A clobber is a **declare** surface: the compiler does not verify
the template, it only stops the allocator from keeping a live value in a
register the template destroys. Omitting a clobber the template really writes
is an authoring bug the compiler cannot catch.

### 17.5 Intrinsic inventory and lane availability (2026-12-06)

Intrinsic availability depends on the dialect, execution lane and operand types.
The ordinary signature registry is `src/intrinsic_signatures.rs`. The restricted
graphics frontend also checks primitives in `src/graphics/source.rs` and
`src/graphics/plan.rs` (§9.9). Recognition there does not establish support in
ordinary Briev.

**Cross-dialect mathematics (design direction, 2026-12-28).** Share mathematical
vocabulary where it has a useful interpretation. The dialect defines what an
operation means in its domain. The backend defines how it realises that meaning
and which numerical guarantees it supplies within the declared contract. Silicon
and Electronics Briev may assign distinct domain meanings. Identical spelling
alone never licenses substitution across domains. See the
[intrinsic compatibility ledger](../docs/architecture/intrinsic-compatibility.md)
for examples, proposed checks and limits on reuse.

`StringData#(s)` is the one projection in this inventory: it returns a `String`'s
byte region as a `Ptr<Bit<8>>`, which is a compiler-owned layout fact (the bytes
after the length prefix). A program that wants the bytes reads them through it
rather than casting the handle to `Data` and adding the offset; the projection
keeps the knowledge in one place, and a lane that cannot lower it must reject it
with a remedy (the interpreter refuses a host-bytes value, whose bytes have no
address to project). A lane that cannot lower one must reject the
call with a remedy naming the alternative — never silently accept it, and never emit a
call to a symbol nothing defines.

`Load#` has a type-directed one-argument form and a raw byte-load form.
`Load#(p)` where `p` has type `Ptr<T>` or `Ptr<const T>` reads one `T` and
returns `T`; its width and alignment are derived from `T`, as for
`VolatileLoad#`. `PtrAdd#` and `PtrSub#` preserve the pointer's pointee type,
so `Load#(PtrAdd#(p, n))` is typed when `p` is a typed pointer. A one-argument
call over a raw `Int` address (including `PtrAdd#` over raw-address
arithmetic) is a raw unsigned byte load returning `Int` and defaults to 8
bytes. Every explicit-width call `Load#(address, width)` uses that raw form,
reads an unsigned integer from 1 to 8 bytes, and returns it at the target's
`Int` width; the optional `Int` width may be computed at runtime. Unsupported
literal widths are compile errors. An unsupported runtime width fails before
accessing memory. Raw addresses may be unaligned. `Store#(address, value[,
width])` writes that many low bytes.

| Family | Intrinsics | Semantics |
|---|---|---|
| Operator identities (the `op` dispatch forms) | `Add#` `Sub#` `Mul#` `Div#` `Rem#` `Neg#` `Abs#` `Eq#` `Neq#` `Lt#` `Gt#` `Le#` `Ge#` `BitAnd#` `BitOr#` `BitXor#` `BitNot#` `Shl#` `Shr#` `Not#` | one per operator; lower through the operand's declared `op`, so the semantics are the type's |
| Bit manipulation | `BitReverse#` `Popcount#` `LeadingZeros#` `TrailingZeros#` `RotateLeft#` `RotateRight#` `ByteSwap#` | one instruction each; rotate counts are modulo the width, byteswap is width-of-operand (see §17.4) |
| Checked arithmetic, widening multiply, saturation | `MulHigh#` `UMulHigh#` `AddOverflow#` `SubOverflow#` `MulOverflow#` `AddWouldOverflow#` `SubWouldOverflow#` `MulWouldOverflow#` `ToIntSat#` `ToUIntSat#` | §17.4 states the semantics in full |
| Floating point | `Sqrt#` `Sin#` `Cos#` `Fabs#` `Ceil#` `Floor#` `Exp#` `Pow#` `Fma#` `Max#` `Min#` `RoundEven#` `Round#` `Trunc#` `Copysign#` `IsNaN#` `IsInf#` `IsFinite#` `Ln#` `Log2#` `Exp2#` `Tanh#` `Atan2#` | `Max#`/`Min#` are IEEE maxNum (NaN-ignoring); rounding modes per §17.4; `Tanh#`/`Atan2#` are libm calls |
| Memory | `Malloc#` `Alloc#` `Free#` `Load#` `Store#` `VolatileLoad#` `VolatileStore#` `Copy#` `Fill#` `MemMove#` `MemCmp#` | `Load`/`Store` are plain access, `Volatile*` is the observable MMIO form; `Copy` is memcpy, `MemMove` the defined overlapping form |
| Pointers | `Deref#` `Index#` `Ptr#` `PtrAdd#` `PtrSub#` `PtrDiff#` `PtrEq#` `PtrLt#` | typed pointer arithmetic and comparison; `Ptr#` is the int→ptr forge (an airlock, not a safe cast) |
| Collections and capacity | `Capacity#` `Resize#` `EnsureCap#` `TrimCap#` `Count#` `At#` `Slice#` `Insert#` `InsertAt#` `ExtractFrom#` `CopyFrom#` `Length#` `CharCount#` `StringData#` `Get#` | capacity intrinsics read/write the compiler-owned hidden slot; `Get#`/`Insert#`/`Length#` are `[legacy]` aliases of `At#`/`InsertAt#`/`Count#` |
| Atomics and fences | `AtomicLoad#` `AtomicStore#` `AtomicCas#` `AtomicXchg#` `AtomicAdd#` `AtomicSub#` `AtomicOr#` `AtomicAnd#` `AtomicXor#` `AtomicLoadN#` `AtomicStoreN#` `AtomicAddAt#` `AtomicSubAt#` `AtomicXchgAt#` `AtomicCasAt#` `Fence#` | a trailing ordering word (`relaxed`/`acquire`/`release`/`bartered`/`seq`) is part of the call; `*N#` takes a literal 1/2/4/8-byte width; `*At#` is element-addressed (buffer, index, value[, ordering]); element CAS takes `(buffer, index, expected, value[, success[, failure]])` |
| Portable SIMD | `SimdAdd#` `SimdSub#` `SimdMul#` `SimdFma#` | memory-to-memory element-wise ops over a length — not value operators |
| GPU / SIMT | `GetGlobalId#` `GetGlobalSize#` `GetLocalId#` `GetGroupId#` `GetNumGroups#` `WorkgroupSize#` `Dims#` `Barrier#` `SubgroupFAdd#` `SubgroupFMax#` `SubgroupFMin#` `SubgroupBallot#` `SubgroupBroadcast#` `ShuffleDown#` `ShuffleXor#` | lane-scoped geometry ids and subgroup collectives; `Barrier#` is a control barrier, not a memory fence |
| Host, OS, process, environment | `SysCall#` `SysConf#` `SetEnv#` `EnvGet#` `Environ#` `Argc#` `Args#` `GetCwd#` `ChDir#` `Spawn#` `SpawnWithOutput#` `ShellCmd#` `HttpFetch#` `DlOpen#` `DlSym#` `DlClose#` `StrSplit#` `SysQuery#` `TimeNow#` `ClockMonotonicNs#` `Print#` `Asm#` `AddressOf#` `CallPtr#` `TaskCall#` `CancelRequested#` `ClearCancel#` `Backtrace#` | the only family whose result is not a function of its arguments alone; every one is observable |
| Physical registers | `ReadPhysReg#` `WritePhysReg#` | named by the target's own spelling (`rax`, `x0`), resolved through the `.bad` register table; a read is always legal, a write to a read-only register is rejected; `sp` writes are refused until the stack-balance obligation exists (§17.4) |
| Conversion and control | `ToInt#` `ToFloat#` `ToString#` `Error#` | `Error#` never returns (a reachable compile-time failure); `As#`/`Cast#` are the cast pipeline, not callable intrinsics |
| Seeded test tape | `Pick#` `Span#` | test-block-only draws from `tape` (§8.11, 2026-12-26): `tape.Pick#(n)` in `0..n`, `tape.Span#(lo, hi)` in `lo..=hi`; reference interpreter only, no codegen lane |

**Atomics** carry a trailing ordering word as part of the call (`relaxed`, `acquire`,
`release`, `bartered`, `seq`); the ordering is a *semantic* argument, not a tuning knob.
Relaxed atomics still participate in the atomic location's modification order.
A relaxed `Fence#` establishes no synchronization.
`AtomicCas#` returns the value observed before the exchange, whether or
not the comparison succeeds. The default success order is `seq`. If the
failure order is omitted, it follows the success order except that
`release` gives `relaxed` on failure and `bartered` gives `acquire` on
failure. An explicit failure order must be a read order at most as strong
as that default.
`AtomicLoadN#`/`AtomicStoreN#` address a narrower word than the operand type
(1, 2, 4 or 8 bytes, literal in the call), and the `*At#` family
(`AtomicAddAt#`, `AtomicSubAt#`, `AtomicXchgAt#`, `AtomicCasAt#`) is
element-addressed: `(buffer, index, value[, ordering])`, returning the previous
value. The element CAS form is `(buffer, index, expected, value[, success[, failure]])`.
GPU targets lower a `seq` request to their strongest available ordering (PTX
uses the NVPTX fence/acquire pattern; Vulkan uses Device-scope
AcquireRelease|UniformMemory with `OpMemoryBarrier`); this is a per-target
bound, not a promise of C++ `seq_cst` across devices.

**Portable SIMD** intrinsics are memory-to-memory: `SimdAdd#(dst, a, b, count)` performs
element-wise arithmetic over `count` elements of the destination and source spans. They are
not value operators and produce no SSA value of their own.

**GPU / SIMT** geometry ids (`GetGlobalId#`, `GetLocalId#`, `GetGroupId#`, `Dims#`, …) are
lane-scoped and read the launch geometry, so their values differ per lane; `Barrier#` is a
control barrier over the workgroup, distinct from the memory-ordering `Fence#`.

**Operator identities** (`Add#`, `Eq#`, `At#`, `Slice#`, `InsertAt#`, `ExtractFrom#`,
`CopyFrom#`, `Count#`, …) dispatch to the receiver's **declared `op`**. Their semantics are
therefore the type's, not the compiler's: a type that declares `op Add` defines what `Add#`
means for it. This is what keeps the operator set extensible without the compiler learning
type names (§8).

**Host / OS** intrinsics are the only family whose result is not a function of the
arguments alone; all of them are observable, so they are never eliminated. `SysCall#`
carries the raw syscall number, routed per triple by the compiler's table.

**`[legacy]` names.** `Get#`, `Insert#` and `Length#` remain registered for source
compatibility but are aliases or emitter-only forms: `At#`/`InsertAt#`/`Count#` are the
current spellings, and `Cast#`/`Len#`/`GetEnv#`/`GetEnvInt#`/`Now#` are not user-callable
at all (see the syntax reference's emitter-only table).

**Lane availability.** A backend that cannot lower an intrinsic must reject it with a
remedy naming the alternative (the per-name table lives in
`src/backend/normalizer.rs::lane_hint`). The LLVM lane lowers the arithmetic, memory and
host families; the SPIR-V/PTX `.abv` lane lowers the GPU family plus ALU/SIMD subsets; the
webstack lane rejects the machine-level families outright. Rejection is a *capability*
diagnostic, never an undefined symbol.

---

## 18. Compile-time execution and macros

### 18.1 Compile-time-only bindings

```briev
$const Limit = 32;
$let current = 0;
$defn build(...) { ... };
```

`$` declarations exist only during compilation and are erased before runtime.

**Staged compile-time control and reflection.** `$when` selects a block at compile-time evaluation. `$foreach` iterates a compile-time collection, including typed `::Ops` descriptors, with deterministic binding identities and order. `$hold` maintains a compile-time invariant wherever its guard holds across applicable specializations and later lowering. Revalidate it when its premises change. It cannot certify itself or suppress observable effects. Ordinary `hold` retains §9 semantics.

```briev
$when embedded {
    check controller::StackBytes <= 512;
}

$hold realtime {
    $foreach operation in AudioEngine::Ops {
        check !operation::Allocates;
        check !operation::Blocks;
        check operation::StackBytes <= 4096;
    }
}
```

Track membership dependencies, including additions. Descriptors may feed compile-time bindings within §17.2 staging rules. Evaluation must be reproducible with declared inputs, isolated from undeclared environmental effects and subject to explicit work limits. Report exhaustion or nonconvergence with the limit, expression and evaluation chain. Failed evaluation supplies no proof or placeholder.

For example, the following staged law must be rechecked after target or provider specialization. §17.2 controls the point at which a physical fact may be read.

```briev
$hold accelerated {
    check kernel::DeviceEligible;
}
```

#### Source-defined policies (staged)

Programmers may define, parameterize, compose and explicitly share policy
values using Briev's compile-time facilities. The external DBV registry
provides setting descriptors, registered capabilities, named policies and
defaults (§22.9). A source definition computes typed policy data under
the same validation and authority limits. It cannot add a compiler
setting, register a privileged consumer or install a provider. The
[worked source definition](../docs/architecture/policy-annotations.md#5-policies-defined-in-briev)
illustrates a possible constructor API. Its helper names and result-type
spelling are provisional.

Use normal visibility and hygienic binding. Resolve a source policy's
helpers in its defining environment and evaluate each argument once in
the caller's compile-time environment. Validate arity, types, defaults,
ranges and declared inputs. Reject runtime dependencies, ambiguous names
and cycles, including cycles through registry entries or conditions that
depend on the implementation being selected. A policy cannot alter its
own evaluation limits, parsing, import search or authorization.

Use §18.3 milestones. Bind names once resolution permits it and evaluate a
setting before its first affected decision. A policy cannot retroactively
change a completed prerequisite. A physical measurement needed to check
a requirement may become available later. Record and enforce the pending
obligation at the appropriate milestone. No new milestone is introduced.

### 18.2 Expansion

```briev
format!("value: {}", value)
regex!(#r"[a-z]+")
```

`name!(...)` performs explicit compile-time expansion. Its arguments may follow macro-specific, noncanonical syntax because the compile-time expansion defines their parse contract.

Privileged macros declare capabilities at definition. Calls still use `name!(...)`; `$!name` does not exist.

**`execute_many!`** — repeated application with heterogeneous literal blocks
(2026-09-18, **retired 2026-09-22**): superseded by the variadic composite
form below — the composite reaches the same behavior in the language, so the
Rust-side macro is removed. The block shape is retained by the composite:

```briev
execute_many!(callee, block₁, block₂, …);
// block := "(" [expr ("," expr)*] ")"
```

**Variadic composites (2026-09-22).** A `$defn`/`$txn` may declare a final
TypeScript-style rest parameter (`...name: Expr`) that binds ALL trailing
call-site arguments as a compile-time list. It is the sanctioned compile-time
iteration channel: a `foreach` over the rest name unrolls at expansion, one
emission per element. A plain `Expr` parameter is a RUNTIME quantity and
never unrolls; only a rest parameter declares compile-time iteration.

```briev
$defn execute_many(...calls: Expr) {
    foreach c in calls { c; }
};
// execute_many!(f(a), f(b), f(c)) → f(a); f(b); f(c);
```

Rules:
- `...` must be the FINAL parameter.
- A composite rest declares `...name: Expr` — a compile-time list. A
  runtime `defn`/`txn` rest declares a VALUE type element
  (`...name: Int`, `...name: Int[<=N]`) and is handled by static-arity
  specialization instead (§9.1, 2026-10-13). The element type distinguishes
  the two; both remain the `...` syntax.
- Each call-site argument is emitted in order (sequential calls, order
  guaranteed).
- Zero trailing arguments is a mistake, not a no-op — the expansion errors
  naming the composite.
- The rest name is an exposed binder (hygiene, §18.7): the loop variable is
  body-local, not a caller capture.
- Composites expand BEFORE typecheck: typecheck, contracts, and both
  backends see the emitted calls as if hand-written.

**Value-returning composites (2026-09-22).** A composite declaring `-> Type`
may be invoked in EXPRESSION position (`let r = f!(x)`, `r = f!(x)`,
`g(f!(x))`, a match scrutinee or arm). The expansion produces an
`Expr::Block` whose value is the composite's return: the body's trailing
`term v` becomes the block's value statement, never a function return, so
the caller's node is not truncated. A value-position call of a composite
whose body yields no value is an error naming the composite. Statement
position (the body as a splice) remains the default for body-only
composites; the two are distinguished by whether the call site needs a
value.

```briev
$defn aligned_size(n: Expr) -> Int {
    term (n + 15) & ~15;
};
let r: Int = aligned_size!(4);   // r = 20 — computed at the call site
```

### 18.3 Stages

A stage names a guarantee about the current program. The portable vocabulary
is closed and case-sensitive. A stage block requests execution at that
milestone. A priority, when present, belongs inside the parentheses.

```briev
$(Parsed) { EmitInfo$("syntax available"); };
$(Typed @ normal) { EmitInfo$("types available"); };
$(Checked) { EmitInfo$("required checks passed"); };
```

| Milestone | What the implementation guarantees on entry |
|---|---|
| `$(Source)` | The authored input is available before language processing. A registered source transform may supply replacement input for parsing. |
| `$(Parsed)` | The grammatical structure of the input is available. Imports and names may still be unresolved. |
| `$(Resolved)` | Imports and declaration references are resolved to the extent independent of typing. Type-directed choices can remain pending. |
| `$(Typed)` | Types, applicable operations, conversions and required specializations are known for this revision. Semantic checks can still reject it. |
| `$(Checked)` | Required language checks have succeeded for this revision under the active target and policy. Each proof outcome retains its actual strength. |
| `$(Realized)` | The selected implementation has established how to execute or represent the program for this target. |
| `$(Produced)` | The requested output artifact exists in the form promised by the invocation. |

#### Ordering and availability

The order above is observable for a compilation unit. Each scheduled block
runs once at its milestone in a successful invocation that reaches it.
Within a milestone, lower numeric priorities run first. Priorities range
from 0 through 4294967295. The aliases `lowest`, `low`, `normal` (default),
`high` and `highest` denote 0, 250, 500, 750 and 1000. Equal priorities
follow registration order. Inline blocks in the same unit register in
source order. New callbacks may only be scheduled for future milestones.
A failed prerequisite prevents entry. An error in a block fails the
invocation and prevents later blocks from running. An artifact already
produced need not be rolled back.

No implementation must construct an AST, HIR, textual IR, object file or
executable to satisfy these guarantees. It may combine passes, establish
facts lazily or concurrently, reuse valid work and optimize at any time.
Those choices must preserve observable ordering, diagnostics and effects.
Rechecking an edit does not replay the block that made it. A cache hit must
preserve required effects or the implementation must execute the relevant
work again.

A source transform must be registered before reading the unit it affects.
An inline `$(Source)` discovered by parsing that unit is too late and must be
diagnosed. An invocation may stop at an earlier milestone. For example,
ordinary `check` ends at Checked. A VM may realize an execution plan without
producing a file. Producing a requested IR module does not require linking.
Blocks for later milestones do not force the invocation to continue.

#### Edits, evidence and capabilities

Source, Parsed, Resolved and Typed permit transformations subject to the
capabilities of the stage. Any edit invalidates dependent facts. Before
another consumer relies on a guarantee, the implementation must establish
it for the edited revision or reject the edit. Checked observers may inspect
established evidence and impose requirements. A transformation offered at
Checked must re-establish all affected obligations. After Checked, only
transformations preserving the checked program's observable semantics are
eligible. A target extension cannot silently bypass a language obligation.

Checked does not turn an optional, skipped or inconclusive proof into a
successful proof. Realized does not imply allocation. A value may occupy
registers, be represented differently at different uses, or have no storage
at all (§2.1). Reflection reports the properties exposed by its contract.
Asking a question must not force storage. Allocation, provenance, ownership,
proof results and costs are facts, not additional portable stages.

A metaprogram needing target or artifact services requests the corresponding
registered environment capability (§7.6). No specific provider, linker,
output format or machine is implicit. A required capability unavailable at
the requested milestone must produce a diagnostic naming the requirement
and a remedy. Do not silently substitute another milestone or fabricate a
value. Compiler instrumentation and snapshots may expose additional internal
boundaries without extending the portable vocabulary.

Ordinary declarative compile-time requirements need no stage annotation.
For stage-independent bindings and laws such as `$hold`, the implementation
uses their dependencies to determine the earliest point at which the
required information is available. A changed input invalidates affected
results and maintained laws. This rule does not permit reordering observable
stage effects. Cyclic or unavailable requirements must be diagnosed.

#### Implementation and migration

Only the seven milestones above may appear in a stage block. The former
`PreLex`, `Normalized`, `Verified`, `Allocated`, `Provenanced`, `Generated`,
`Optimized` and `Linked` spellings are errors. No automatic substitution
is valid. For example, a preprocessor may change the text between Source
and lexing. A protocol check alone cannot establish Checked.

In the native profile, `check` evaluates the path and content of a
persistent `FileWrite$(path, content, true)` under the active sandbox.
It discards the physical output without queuing a file or requiring write
access. Nested operations still require their own capabilities. Virtual
writes retain their normal permission checks. A build must have write
permission to stage persistent files for publication.

Register authored text transformations at Source. Move syntax and semantic
edits to Parsed, Resolved or Typed according to their prerequisites.
Typed is the final editable milestone in the native profile. Changes there
invalidate affected checks before the program advances. Inspect compiler
snapshots with diagnostic tooling. Run format-specific output processing
as a separate build step. Produced supplies no implicit file or mutable IR.

The initial native profile supports registered Source text plugins and
diagnostic observers at Checked, Realized and Produced. The latter accept
`EmitInfo$`, `EmitWarning$` and `EmitError$` with string literals. General
late reflection, validated late transformations, environment services and
automatic scheduling of the staged compile-time laws remain implementation
work. See the [plugin guide](../docs/architecture/features/plugins.md) and
[roadmap](../docs/ROADMAP.md) for coverage.

### 18.4 `$txn` — the convergent loop (2026-09-22)

`$txn name(params) [pre][post] -> Type { body }` declares a compile-time
CONVERGENT loop: the body runs repeatedly until `[post]` holds, at most a
compiler-bound iteration limit. The iteration count is UNKNOWN at the call
site — decided by the computation — the one compile-time loop `foreach`
cannot express (a `foreach` needs a finite list; there is no comptime
`while`).

Rules:
- `$txn` declares at TOP LEVEL only. There is no inline `$txn`
  declaration. Inline INVOCATION (`$txn name(args)` from a `$(Stage)`
  block) is the call path.
- `[pre]` false → the loop is skipped (converged trivially). `[post]`
  true after a pass → converged.
- `term v` in the body is an EARLY RETURN (like `$defn`): the loop's value
  is `v` immediately — the guarded-return shape (`{ when x >= 50 { x =
  100; term x; }; }`).
- A body without `term` converges to `Void` when `[post]` holds; the final
  state lives in the caller's `$let` scope.
- Exceeding the iteration bound without convergence is a compile error
  naming the limit.
- `$txn` may declare a `...` rest parameter (SPEC §18.2 rules apply); the
  trailing arguments bind as the compile-time list.

```briev
$txn scale(x: Int) [x < 16][x >= 16] {
    x = x * 2;
};
```

> **2026-12-26 (blood-adoption P2).** The iteration bound is the named
> constant `COMPTIME_TXN_MAX_ITER` (1000 body iterations) in
> `src/macros/eval.rs`, and the compile error it names states the remedy:
> make the postcondition reachable, drop the `'$'` for a runtime
> `defn`/`txn`, or raise the cap only for formulas known to need it. The
> comptime instruction budget is the `--macro-budget N` CLI option: `0`
> (the native CLI default) is unlimited, and an exhausted budget fails the
> build with `instruction budget exceeded (limit N)` naming the offending
> intrinsic. The browser kernel builds with `BROWSER_KERNEL_MACRO_BUDGET`
> (256) as a guardrail — it rejects user stage macros outright, so the
> value bounds a runaway, not headroom (measured 2026-12-26: the heaviest
> in-tree comptime fixture consumes fewer than 100 instructions).

### 18.5 Quotation

Quotation and interpolation operate on AST values during compile time. They must preserve hygiene unless an explicit compiler capability requests generated names.

### 18.6 Derivation

`:=` introduces compile-time derivation/synthesis examples or a reference implementation.

```briev
defn parity(x: Int) -> Bool
    := { 0 => false; 1 => true; }
    := parity_reference;
```

Generated behavior must satisfy the declared contracts and reference obligations. Derivation never weakens a contract.

### 18.7 `Error#` — compile-time failure (2026-08-17)

`Error#("message")` is a COMPILE-TIME failure, not a runtime value. Its
semantics follow reachability:

- **Reachable → the program does not compile.** The message is the
  diagnostic. A top-level `defn`/`txn` body that (statically) reaches an
  `Error#` is live code and fails immediately.
- **A MEMBER body's `Error#` is usage-gated.** Declaring a type whose op
  members contain `Error#` compiles — this is how a "sealed" collection (a
  `PiggyBank`) declares un-supported operations with a helpful message. The
  error PROMOTES (fails the compile) only when that member is actually
  invoked via a method call, a generative op (`Count#(x)`), an arrow
  extract (`x <- piggy` → the sealed `CopyFrom`), or the SYNTAX that
  consults a sealed op — indexing `piggy[0]` promotes `op At`, and
  `foreach x in piggy` promotes `op At`/`op Iter`. A member never called is
  provably unreachable — its `Error#` is dead code, eliminated.
- **Provably-dead branches** (constant-false conditions, statements after a
  `term`) do not record an error.
- Unprovable reachability resolves conservatively: if the compiler cannot
  prove the call is dead, it fails.

`Error#` returns nothing; a body ending in it typechecks as any return type
(`ReturnKind::Never`). It has no runtime meaning — the compile fails before
code generation.

The canonical use is a `PiggyBank` (stdlib/collections.bv): a WORM-like,
opaque, one-shot collection whose only in is `<-` (a declared `op InsertAt`)
and whose only out is `~<-` (a declared `op ExtractFrom`) that returns
everything and self-frees. Its other collection ops (`CopyFrom`, `At`, `Count`,
`Iter`) are declared as members whose bodies call `Error#` — so `piggy[0]`,
`foreach x in piggy`, `piggy.Count#()`, and `x <- piggy` each fail at compile
time with a message directing the user to smash the jar. This proves the
`#` intrinsic surface is op-driven: `Count#()` dispatches through the DECLARED
`op Count`, never implicitly reading a `count` field.

**2026-08-18 (Phase D):** the arrow's CONSUME flag selects the value-side op —
`dest <- src` (a non-destructive read) resolves `op CopyFrom`, while the
destructive `dest ~<- src` resolves `op ExtractFrom` (the other is the
fallback). Only a ZERO-PARAM member is a valid arrow target (the arrow
supplies no arguments — the coll scaffold's parameterized `get(i)` CopyFrom
can never read). A drain must therefore be the tilde form: `~<- queue`.

## 19. Foreign functions, export, and GLUE

Process/environment intrinsics: `Spawn#`, `SpawnWithOutput#`, `SetEnv#`,
`GetCwd#`, `ChDir#`, and `Barrier#` are compiler-known with **Briev-native
runtime** backing — they lower to `SysCall#` inline asm
(`fork`/`execve`/`getcwd`/`chdir`/`clock_gettime`) and compiler-captured
process state, never to a C runtime dependency (§3.4).

### 19.1 Foreign declaration

```briev
env system: System;
frgn local_name(
    borrow input: Ptr<Byte>,
    consume arena: Arena
) -> owned Node: external_symbol from system;
```

The declaration name is the local Briev name. `:` binds a different external symbol. `as` is not an alias operator.

A `frgn` signature declares the actual Briev-visible return type. Foreign calls are never implicitly wrapped in `Result`.

GLUE configuration explicitly maps errno, status codes, exceptions, or delivery failures into `Result` when required.

### 19.2 Provenance

Four provenance forms exist in the target grammar. The final form below uses an environment binding declared with `env system: System;`. That form and the related examples in §14 and §19 are staged.

```briev
from "path"
from <configured/path>
from #Link<name>
from system
```

- Quoted paths are exact/project-relative.
- Angle paths use ordered configured roots.
- `#Link<name>` declares a linker dependency.
- `from system` resolves the local `env` alias. Require a provider with foreign linkage capability for the selected ABI. An ordinary module or service cannot confer that capability by its name. For example, `env os: System;` allows `from os` under the same conditions.

**Migration (2026-12-26).** The current compiler accepts `frgn getpid() -> Int from #System;` and rejects `env os: System;`. The staged environment binding supersedes that hashword. It does not introduce another prefix namespace or revive `#Web`. Explicit host-module paths such as `from "glue/web/web.js"` remain available. A registered web provider, where supplied, uses normal §7.6 rules. `#Link<name>` and operation operand markers are unaffected.

Platform families such as POSIX are target configuration, not source hashwords.

### 19.3 Optional symbols

```briev
env system: System;
optional frgn feature(...) -> T from system;

when feature::Available {
    use(feature(...));
};
```

There is no `frgn?` or declaration-level `fallback` clause. Fallback behavior uses ordinary typed control flow.

### 19.4 Variadics

```briev
env system: System;
frgn log(format: String, variadic args: ForeignArgs) -> Void from system;
```

A variadic foreign signature has an explicit final named variadic parameter. GLUE supplies ABI behavior. `...` is reserved for slicing.

### 19.5 Raw system transitions

Named system APIs use `frgn ... from system`. Raw target-specific kernel transitions use an explicit intrinsic such as `SysCall#(...)`. There is no `syscall` keyword.

The first argument names the transition. Two spellings are accepted:

- **A quoted op name** — `SysCall#("Exit", code, 0, 0, 0, 0, 0)`. The compiler
  resolves it through the active target's table, so one source tree is correct
  everywhere. This is the form the standard library uses and the form new code
  should write.
- **A raw number** — `SysCall#(60, code, …)`. Passed through unchanged. It is
  correct only on the target whose table it was written for: 231 is
  `exit_group` on x86_64 but `ioctl` on aarch64, and 60 is `exit` on x86_64
  but `umask` on aarch64.

An op name follows the same rule as an `Identifier` first argument: a name the
target's table does not define is **not** a syscall number, so it keeps ordinary
value semantics rather than being guessed. That rule exists so a `SysCall#`
wrapper can thread a number — or the name — through as a parameter; it also
means every op name the standard library uses must exist in every shipped
target's table, which `syscall_table_tests` in the backend pins per triple.

**The table is configuration.** `config/syscall-table.toml` holds one section
per ABI family (`[x86_64]`, `[asm-generic]`) mapping an op name to `n` (the
number) and `hdr` (the header macro it must equal). The compiler contains no
numbers: `resolve_syscall_number` reads the section the triple names. Each row
is authored from the target's own `asm/unistd_64.h` and re-proved on every
commit — `stdlib_header_conformance::syscall_table_matches_installed_headers`
compares `n == __NR_<hdr>` for every row against the installed cross headers, so
a transcribed number cannot survive. This is what turns "the AI remembers that
`getdents64` is 61" into a fact the machine checks.

**The standard library names ops, never numbers.** `SysCall#(45, …)` is
correct on exactly one ABI and silently wrong on the rest (`45` is `recvfrom`
on x86_64 and `brk` on aarch64), and no constant makes it visible — so a raw
numeric first argument is a review defect in `lib/std`. Two gates enforce the
rule over a recursive walk of `lib/std`: no `SYS_*` constant survives, and no
`SysCall#(<digits>` survives.

**An op that some targets lack is not portable — pick the portable spelling.**
`[x86_64]`-only rows exist for the legacy non-`*at` and `poll`/`fork` spellings
(`Open`, `Stat`, `MkDir`, `Unlink`, `ReadLink`, `Poll`, `Fork`); on asm-generic
they resolve to nothing. The portable spelling is the `*at` form with
`AT_FDCWD` (`Openat`, `UnlinkAt`, `MkDirAt`), or the newer call that exists on
every ABI — `PPoll` with a timespec and a NULL sigset IS `poll(2)`, and `Clone`
with `SIGCHLD` and a null stack IS `fork(2)`. Choosing the portable spelling is
the author's job; the table makes the choice visible instead of hiding it behind
a number that happens to work on the development machine.

### 19.6 Foreign layouts

Exact foreign field order, width, alignment, calling convention, and release policy live in GLUE/Data Briev configuration.

There is no `meld` declaration. Foreign shapes adapt through configured descriptors, declared protocol cast edges, ownership contracts, and effects.

### 19.7 MMIO

`frgn name @ address` is invalid. Memory-mapped I/O uses the declared surfaces
instead of an FFI attribute:

- **input**: an addressed trigger (`trg sensor @ 0x1000;`) is a readable pin, see
  §13.1;
- **output / mixed**: a `device` register file with per-field `rw`/`ro`/`wo`
  capabilities (`device uart @ 0x40010000 { data: Int rw; };`), see §13.1.1;
- **computed pointers**: `VolatileLoad#` / `VolatileStore#` over an address the
  program computes, for register blocks whose layout is not static.

Every one of these is a volatile access: the memory location is the observable.

### 19.8 Export

```briev
export defn add(left: Int, right: Int) -> Int {
    term left + right;
};
```

`export` is the sole export syntax. `#export` does not exist.

## 20. Assembly declarations

Inline assembly is declared with the `bad` keyword — a portable
assembly function whose body is real `.bad` grammar, compiled per-target
through the bad backend:

```briev
bad add_words(left: Int, right: Int) -> Int [result == left + right] {
    Add r0, r5, r4
}
```

`bad name(params) -> Ret [pre] [post] { body }` is an ordinary top-level
declaration. The body is compiled through the bad backend for the build
target, assembled to an object file, and linked into the binary; the LLVM
IR references the symbol via `declare`. Params bind per target through
the `abi_args`/`abi_args_fp` maps (Int → r-regs, Float → f-regs); the
body references the logical param names, which resolve to the target's
C-ABI registers. The trailing bracket is an implied postcondition — a
full Briev expression over the params and `result` (matching `.defn`
contract semantics); a leading group is the precondition. Call-site
contracts are checked by the ordinary contract machinery.

`bootstrap bad name() [post] { body }` (a plain `.bv` file) is the
**authored machine entry**: the body IS the reset vector / `.text.start`
routine. The compiler emits no owned `_start`; the author owns sp setup,
`.bss`, the vector table, and the handoff (`call main` / park / jump).
The body is parsed verbatim and its entry symbol auto-exported for the
linker; the postcondition is taken on authority (raw `.bad` stores
cannot carry typed-store proofs). QEMU-verified on the MPS2-AN385
Cortex-M3 (`examples/bad/boot_mps2.bv`).

`bad` replaces the earlier `asm<target>` declaration (see §20.1 note);
`asm<Target>` is retained for backward compatibility and deprecated.

### 20.1 The .bad assembly dialect

`.bad` files are portable assembly programs compiled by their own backend
(`brievc bad <file.bad>`); they never enter the .bv pipeline. A universal
core ISA — integer arithmetic/logic/shifts, the signed and unsigned
compare-and-branch families, sub-width and offset memory ops, stack
pairs, and a double-precision FP register class with its own branch
family — is lowered per target through `config/bad-isa.dbvl`; portable
registers `r0`-`r25` (where mapped), `sp`, `pc`, `f0`-`f15` map through
`config/bad-registers.dbvl` with caller/callee/ro proof properties and
width tokens (`.w8`/`.w16`/`.w32`). A branch `defn` selects a row by target family and inlines it at each call.

**Operand signatures.** Each target recipe starts with one space-separated
slot per source operand inside brackets. The ledger exposes these slots as
`operands` in JSON. A slash joins alternatives. Validate after binding
parameters and evaluating constants, before temporary copies. A slot without
an immediate alternative rejects literals even with a shared template.
`arg` is checked by its ABI routine and the resulting move or load.

| Slot | Admissible source |
|---|---|
| `g`, `base`, `fp` | Full integer register, integer register including sp, or floating register respectively. Target aliases use the same class. |
| `symbol`, `csr`, `syscall` | Symbol, assembler CSR name, or configured syscall name. A dotted local must exist in the current scope. Nonlocal symbols can resolve at link time. |
| `int`, `float` | Signed 64-bit integer expression or floating literal respectively. The selected recipe may use a scratch or literal pool. |
| `s12`, `s32`, `u8`, `u12`, `u16`, `u32` | Signed or unsigned field of the given width. `neg12` accepts −2047 through 2048 because the instruction encodes its negation. |
| `byte`, `half`, `word32` | Signed or unsigned spelling of an 8, 16 or 32-bit pattern. |
| `cr` | Control register number 0, 2, 3, 4 or 8. |
| `shift64`, `left32`, `right32` | Constant count 0–63, 0–31 or 1–32 respectively. Register counts keep hardware semantics. |
| `offset32`, `offset64` | Thumb −255…4095. AArch64 −256…255 or a multiple of eight from 0 through 32760. |
| `add12` | Magnitude 0…4095, optionally shifted left by 12. Negative values use the assembler's inverse operation. |
| `mask64` | Repeated 2, 4, 8, 16, 32 or 64-bit element containing one circular run of ones and at least one zero. |
| `mod32` | Thumb modified immediate, an eight-bit window shifted within a word or a byte replicated in alternating or all byte positions. |

Unencodable inline fields are errors. Load the constant separately if the
slot also allows a register. Assembly mode, special register combinations,
symbol relocation reach, named CSR availability and raw target code still
require the target toolchain.

The compiler's **Portability Ledger** (`brievc bad --portability`, generated at
`docs/architecture/bad-portability-ledger.md`; `--format json` for tooling, and
`--target <triple>` to narrow it) is the inspectable contract for strict default
lowering. For each core operation it records the semantic contract and flags,
per-target reg/imm templates, roles and clobbers, availability gaps, portable
register bindings, and the current allocator policy. Selection is deterministic:
by default, with no immediate operand the reg form is used. With any immediate, a distinct
imm form is used when the row defines one, otherwise the shared reg form when it
accepts immediates, otherwise each immediate is materialized through
`scratch_int`/`scratch_int2` and the reg form is emitted. The materializer
skips operand overlaps and temporaries whose values may be read along
either successor before a full overwrite. It rejects exhaustion without
adding a spill. This guarantee applies to shared immediate materialization.
For `@protect-right=A,B` rows only operand 3 selects the immediate form.
When that input aliases rA or rB, the compiler first copies it to a safe
temporary. A full destination written after the last input read may serve
as that temporary if it holds no input. This protects x86-64 `div` and
`mod` divisors in r0 or r2. The immediate form reads the dividend before
overwriting r1. Fixed clobbers and the caller-save convention still apply.
For `@count=N` rows only operand 3 selects the immediate form. A variable
shift whose initial move would destroy its count or whose count load would
destroy its value computes into a safe temporary and copies the result
back. If no free temporary exists, the shift may use a configured scratch
that holds the full left input when it is dead afterward and distinct from
the count. On x86-64 the variable count uses r1 (cl). Constant count limits follow the operand signature.
For `@accumulate=N` rows the compiler commutes the inputs of a high
product to keep an existing rN input in place or load a literal directly
into rN. A remaining literal in operand 3 requires a safe temporary.
Both rules reject temporary exhaustion and preserve the declared clobber
contract. On x86-64 high products use r0 and overwrite r0 and r2.

Standalone `brievc bad` controls extra integer temporaries for core recipes
with `--scratch=auto` (default), `--scratch=none` or `--scratch=reserved`.
Reserved mode requires `--reserve=rN[,rM]`, a nonempty, duplicate-free
subset of the target's canonical scratch pair. Selection retains target
order. Other modes reject this list. All modes preserve unread operands
and live successors when allocating temporaries. Exhaustion is a hard
error without a spill fallback. The options leave fixed hardware effects,
symbolic frame spills, raw assembly and the ABI unchanged.

In the ISA registry `$tmp` requests one temporary shared by every occurrence
in the selected form. Literal pool loads on AArch64 and RV64, RV64 floating
branches, literal RV64 `writecr` values and x86-64 `fabs` and `fneg` use it. The obsolete W4 pool
collision prediction is retired. `@value=2` selects on the written value,
independently of the numeric CSR selector. For AArch64 and Thumb remainder,
`$quot` uses the destination if distinct from both inputs, otherwise a
separate temporary. Literal inputs and recipe temporaries are allocated
together. A distinct output is legal even with `--scratch=none`.

The three arguments of `syscall` are read from one pre-instruction
snapshot. `@parallel=A,B,C,N` assigns them to rA, rB, rC, consuming
old rN before using rN to break a cycle. The syscall number loads last.
rN must be distinct from the argument destinations. These fixed registers
remain available to the recipe under `--scratch=none`. For `outb`,
`@pair=A,B` orders the two fixed moves to preserve unread inputs.
A cycle uses the target alternate after `~`. `inb` reads the port before
writing the result byte. Fixed clobbers are a conservative cross-target union.

For x86-64 scalar `fadd`, `fsub`, `fmul` and `fdiv`, `@tied` selects the
alternate after `~` when only the right input aliases the destination.
The operation retains left/right order even for addition and multiplication.
Only the low 64 bits of a portable floating register are defined. The
destination's high lane may change. These scalar operations and PTX
thread identifiers provide no portable packed vector or mask semantics.

A missing target row,
register binding, feature or operand constraint is a compile error: `.bad`
never silently falls back or remaps. Declared rewrites (such as low-product
`mul` by a positive power of two) are recorded as inactive canonicalisation
intent and are not applied in strict mode. Downstream CPU assemblers and linkers
encode and relax machine assembly but are not general optimizing compilers; PTX
final SASS is `ptxas`-defined. No external optimizing adapter such as
`--optimizer=llvm` is exposed until a verified `.bad` → IR lowering exists.

#### Portable operation contract (proposed)

This section defines the intended language. The [delivery plan](../docs/plans/2026-12-28-102317-bad-portable-branches.md)
tracks implementation. Use the [current ledger](../docs/architecture/bad-portability-ledger.md)
for availability. Integer equality uses three operands in `jeq` and
`jne`. Register tests against zero use two operands in `jz` and `jnz`.
These forms and indexed bit tests are implemented. `jset` and `jclear`
require an integer register, constant index and label. The ledger slots
`bit32` and `bit64` accept 0–31 and 0–63 respectively. Index zero selects
the least significant bit. Neither operation changes the tested register.
On RV64 the selected bit shifts into the sign position in one live-safe
temporary. PTX uses reserved %bit64 and %p1. Branch reach is target-specific.

**Observable behavior.** Each operation must specify operand roles and
classes, legal widths, signed interpretation, overflow, faults, reads,
writes, preserved state, flags, memory effects and control successors.
For each target publish the required capabilities, deterministic default,
alternatives, constraints, temporaries and clobbers. Classify a selected
form as Native (one machine operation), Expanded (a sequence), Specialised
(a feature or operand rule, with its underlying expansion) or Unsupported.
An unsupported form must identify the operand or missing capability, target,
source location and a legal remedy. Never substitute weaker semantics.

**Branches.** Evaluate inputs before any writes. A true predicate transfers
to the label, otherwise execution falls through. These operations require
no prior flag producer. A label occupies only the final operand position.

| Proposed spelling | Predicate |
| --- | --- |
| `jz a, L`, `jnz a, L` | a equals zero, or differs from zero |
| `jeq a, b, L`, `jne a, b, L` | equal, or unequal at operand width |
| `jlt jle jgt jge` with a, b, L | signed less, at most, greater, at least |
| `jlo jls jhi jhs` with a, b, L | unsigned below, at most, above, at least |
| `jset a, k, L`, `jclear a, k, L` | bit k set or clear, bit zero least significant, 0 ≤ k < width |

General comparisons accept a register or integer immediate on the right.
Reject an invalid bit index without wrapping. During migration diagnose
`jz r0, 7, L` with “use `jeq r0, 7, L`” and `jnz r0, 0, L` with
“use `jnz r0, L`”. The friendly aliases `JumpIfZero` and `JumpIfNotZero` take a
register and a label. `JumpIfEqual` and `JumpIfNotEqual` take two values
and a label. The old three-operand zero spellings are errors.
Keep flag-based `cmp` separate and capability checked.

**Values.** Three-operand `seq sne slt sltu sle sleu sgt sgtu sge sgeu`
write exactly zero or one to the first operand. Ordered comparisons with
suffix u are unsigned. `select dst, cond, yes, no` copies yes for any
nonzero condition and no otherwise. Read all inputs before replacing dst,
including when they overlap. Candidates include x86 test/cmov, AArch64
cmp/csel, RV64 Zicond sequences or a baseline expansion, PTX setp/selp
and WebAssembly select. These are candidates subject to width, side
effects, features and cost. WebAssembly support remains prospective.

**Registers.** Portable numbered bindings must be predictable from the
target profile. Report additional registers available to symbolic allocation
separately. Account for physical aliases including subregisters, implicit
operands, ABI reservations, fixed clobbers and live values on every successor.
Under `--scratch=auto` use a proven free temporary, under `reserved` use only
the explicitly reserved set, and under `none` require a scratch-free form.
Try legal alternatives before failing with a register-specific explanation.
Spills require permission and a valid stack contract, especially in
freestanding code. No expansion may destroy an unread input or silently
change preserved state. Apply the same rules to built-ins and overrides.

**Encoding and policy.** Validate each operand against its position,
range, alignment and immediate encoding. Consider direct, shifted, split,
materialised and literal-pool forms where legal. Respect relocation,
memory and scratch restrictions. Explain a rejected constant at source.
Keep strict predictable lowering as the initial default (`-O0`). Choose
efficient legal encodings within that contract. Enable proven local
simplifications at `-O1`. Reserve `-O2` for broader analysis and `-Os`
and `-Oz` for increasing size priority. Publish default changes explicitly.
An optional `--optimizer=llvm` requires a semantics-preserving IR translation.

At matching width consider low-product multiplication by powers of two
as a left shift, unsigned division as logical right shift and unsigned
remainder as masking. Signed division rounds toward zero, so arithmetic
right shift alone fails for negative odd dividends. Consider zero and one
identities, add zero, self moves, zero shifts, increment, negation, complement
and fused addressing only when flags, extension, traps, memory and aliases
agree. Zero tests may use x86 test plus branch, AArch64 CBZ/CBNZ or RV64
beq/bne against zero. Bit tests may use TBZ/TBNZ on AArch64. Require
counterexamples for each rule's excluded cases.

**Inspection and overrides.** Extend the ledger with program-specific
`brievc bad program.bad --explain`, optional `--format json`,
`--compare-targets`, `--registers` and `--features`. Trace each source
span to selected rules, reasons, physical bindings, rejected alternatives,
temporaries, clobbers and output. Distinguish pseudo-instructions, estimates
and verified machine sequences. Do not promise cycles. Feature-qualified
`target` arms (candidate names `x86_64.avx2`, `x86_64.avx512`,
`aarch64.neon`, `riscv64.v`) must match enabled capabilities before a
generic fallback. Diagnose ambiguity and warn on demonstrably redundant arms.

**Coverage.** Track capability families independently of target availability.

- Integer carry and borrow, wide and saturating arithmetic, min/max,
  absolute difference, multiply-accumulate, counts, rotates, reversal,
  extraction and insertion.
- Indexed and scaled memory, pre/post updates, alignment, volatile access,
  prefetch, ordered atomics and fences.
- Indirect transfers, jump tables, tail calls, conditional returns, traps
  and breaks. Gate privileged operations by target and execution environment.
- SIMD widths, lane types, arithmetic, shuffles, saturation and reductions.
- Reusable std/bad modules for bits, math, memory, search, sort, queues,
  graphics, spatial operations, fixed point, boot, debug and SIMD. Keep
  application algorithms in libraries and exercise them in real consumers.

**Qualification.** Compare reference semantics with assembled execution.
Cover widths, extremes, immediate boundaries, alias matrices, preservation,
flags, memory and both branch edges. Record native x86, emulated AArch64,
RV64 and Thumb, device PTX and eventual WebAssembly runtime evidence
separately. Missing device evidence stays unverified. For each operation
publish syntax, effect, example, pitfalls, mappings, cost evidence and
diagnostics in the reference. Derive Learn Briev, field manual and
AssemBLOCK explanations from the same contracts.

#### BAD 2.0 observable behavior and specialization (staged)

This contract governs the [progressive specialization rollout](../docs/plans/2026-12-30-100347-bad-v2-implementation.md).
**Implemented subset.** A standalone Linux process on x86-64, AArch64
or RV64 can use the two script forms below. After any BAD-007 prefix and definitions, start with a script
instruction, pipeline assignment, pin or marker. Use case-insensitive MOV, ADD, SUB, MUL, AND, OR and XOR with
the default 64 bits or an explicit .8, .16, .32 or .64 suffix. MOV takes
one source. Arithmetic takes one or two sources after the destination.
Use either case-sensitive symbolic names or available numbered registers
throughout. Read only previously written values. Decimal, 0x and 0b literals
follow BAD-004 rules 1 and 2. Completion accepts a literal or a defined
value. Markers are lowercase and occupy their own lines.

Private integer script definitions follow BAD-006 below. Each of these seven
operations can replace its suffix with a parenthesized width list.
For example, MOV(32, x86_64:64) selects 64 bits on x86-64 and 32 elsewhere.
The first field is a required fallback width. Further fields use distinct
x86_64, aarch64 or riscv64 keys and a colon. Validate every width and key,
including inactive arms. The selection applies to this operation alone.

Strict label-based assembly and definitions use the Target blocks grammar
below. Replacement blocks in scalar scripts and extensions remain staged.
See BAD-003 for script control flow and placement, and BAD-006 for helper pins.

**BAD-001.** Compare executions for the same selected target, ABI, entry
state, runtime assumptions and permitted inputs. Compare the selected source
implementation with its lowering. A target-specific width or explicit row
may intentionally differ from another target. The ledger must identify the
selection. It cannot certify cross-target equivalence from selection alone.

An optimized implementation must preserve the following observations.

* Returned values, declared outputs, ABI-preserved state and all values
  read on reachable successors, including overlapping register views and
  inputs to raw code. Capture logical inputs before replacing a destination.
* Externally visible memory, I/O and required ordering. Preserve the count,
  width and required order of volatile or device accesses. Respect atomic
  synchronization, scope and allowed outcomes. An unused result cannot
  justify deleting such an access.
* Required calls and their external effects, termination or divergence,
  exit status and the first specified fault with all preceding observable
  effects. Never speculate a potentially faulting load onto an untaken path
  without proving it safe.
* Live condition codes and explicit machine state under the selected
  operation contract. A branch comparing its own operands has no implicit
  dependency on earlier flags. A consumer of flags requires a defined
  producer on every incoming path. A call that may clobber flags breaks
  that guarantee. Require a new comparison or proven preservation.

A symbolic value can be propagated, coalesced or eliminated if no required
observation changes. Numbered registers identify documented locations.
A pin constrains placement across its live range. Neither declares a value
to be an exit result. An entry profile must identify its exposed final
state before dead writes can be removed. Preserve unknown live state
conservatively. A live pinned value must survive a call unless explicitly
replaced by an output. If preservation is impossible under the declared
stack and clobber constraints, reject the program.

Strict inspection follows the selected recipe. Optimized source stepping
may report folded or eliminated operations. A debug view cannot promise a
machine instruction for every source line. A forced instruction must survive
at its promised stage or fail qualification. Timing, instruction count and
incidental scratch contents are outside ordinary result equivalence except
where exposed by an explicit contract or machine operation.

| Discriminating case | Required result |
|---|---|
| Move six, then add six with only the final value exposed | Twelve. One move is legal in optimized mode. |
| Same result but a required flag consumer follows | Preserve the consumed flag or refuse the rewrite. |
| Define a dead temporary while a pinned two is live | A later read of the pinned value still yields two. |
| A required call traps before a different trap in its caller | Observe the callee's trap first. |
| Two paths join before a flag read and one path clobbers flags | Reject the undefined flag use, even through an empty label. |
| Pin 42, call an observer, repin and add ten | Return 52 or reject an impossible preservation requirement. |

**BAD-002 · script entry and completion.** A script has exactly one
executable region. The first unowned top-level instruction starts a flat
region, with no required label, export or entry directive. It continues to
the end of the source unit or a final `endprogram` line. Use the paired
form when placing definitions after the body or when the first label or
instruction would otherwise belong to an existing definition. A first
label alone never implies a script. The implicit and explicit regions below
have the same observable result under a process profile.

```text
MOV cargo, 6
MUL cargo, 3
endprogram cargo
```

```text
beginprogram
    MOV cargo, 6
    MUL cargo, 3
endprogram cargo
```

* Both markers occupy their own logical lines. `beginprogram` takes no
  operands and requires a matching `endprogram`. Only the latter may
  carry one integer result. No nesting, repeated regions, definitions
  inside a region or executable statements after its end. Reject a marker
  inside a definition body. A top-level `beginprogram` closes the preceding
  line-oriented definition just as another top-level declaration would.
* Imports, constants, data and closed definitions may precede either form.
  Only declarations may follow the end of a paired region. Files imported for their
  definitions must have no script or machine entry. Reject an imported
  entry at the import site and name both files. Importing code never runs it.
* A label inside the region is local to that region. A jump cannot enter
  the region from outside or escape into another definition. Resolve each
  branch against its own source scope. Preserve the existing standalone
  assembly form with top-level labels and no implicit script. Mixing a
  script with standalone top-level instruction labels is ambiguous and
  requires moving the instructions into a region or a definition.
* At image construction require one entry provider for an executable.
  Choose a script, an authored `bootstrap`, or a profile-selected external
  entry. A script and bootstrap conflict even if one is unreachable.
  Libraries need no entry. Neither `_start` nor `main` has special source
  semantics. Diagnose a collision with a generated linker symbol, including
  both locations. Linkage and code placement remain independent.
* Reaching flat EOF or a bare `endprogram` requests normal completion with
  status zero. Evaluate an explicit result once before handoff. No register
  is implicitly returned. A hosted profile returns the status through its
  runtime. A Linux process profile maps the low eight bits to exit status.
  In both examples the process status is 18. An execution harness may expose
  additional outputs explicitly. A bare script ending in `MOV R0, 6` still
  requests zero, even if an inspector shows six in R0.
* A freestanding profile must define its completion action and whether it
  accepts a status. Reject reachable fall-through with no action and reject
  unsupported status operands. Never synthesize a return to a nonexistent
  caller. Check stack permission after expansion and lowering, including
  startup, calls, helper routines and spills. A machine entry that supplies
  its own initialization retains control over the initial stack and handoff.

**BAD-003 · register values and placement.** Distinguish a symbolic value,
a numbered portable binding and a target register. Resolve numbered bindings
through the selected profile, never through an argument index. A native
name in a placement override selects a location for that target only.
Reject unavailable classes, reserved locations and overlapping live owners,
including implicit operands and subregister aliases. Preserve the constraints
of stack, link, program-counter and read-only registers.

**Current Linux script entry.** Use `pin cargo = R5` or
`pin cargo(R5, x86_64:rsi, aarch64:x7, riscv64:a6)`. The fallback is
a portable register or `auto` for ordinary allocation. Each family
may appear once. Check all named exceptions against their own register
tables, including inactive ones. Inside an exception, uppercase `R`
denotes a portable location and lowercase names denote full-width native
aliases. For example, `x86_64:r8` selects native r8 (portable R6), while
`x86_64:R8` selects portable R8. Select a mapped integer R0–R25.
R16–R25 map to x19–x28 on AArch64 and s2–s11 on RV64. They are
unavailable on x86-64.
The two immediate expansion registers are reserved. A second pin changes
the placement. `unpin cargo` releases the active rule, including an auto
fallback. A direct numbered read is allowed while its symbolic owner is
initialized and pinned. Writes go through the owner. Native spellings
in ordinary operands continue to denote symbolic names.

Entry pins survive INLINE and CALL. Append `{` to either pin form to
limit the change to a scope. A standalone `}` restores the previous rule
for that name, carrying its current value. Scopes nest in reverse closing
order. A previously unpinned name returns to ordinary allocation. Reject a
conflicting restoration, unmatched brace or program exit inside a scope.
Both locations are occupied during a transfer. The allocator may reuse a
released register for a value whose entire lifetime avoids its reservations.

**Control flow in Linux scripts and private definitions.** A simple ASCII label
such as `price:` occupies its own line. Use `beginprogram` for a leading
label. A branch occupies its own line and names a local label in the same
entry or definition. `JMP price` has no fallthrough. `JZ x, price` and `JNZ x, price`
test zero. Binary branches take two integer values and a destination,
as in `JLE cargo, 20, price`. Compare the full 64-bit values for equality
(`JEQ`, `JNE`), signed order (`JLT`, `JLE`, `JGT`, `JGE`) or unsigned order
(`JLO`, `JLS`, `JHI`, `JHS`). Each branch performs its own comparison.

At a join a value is defined only if every predecessor defines it.
Keep a common placement. Resolve a live disagreement with a leading group
of unscoped pins or releases as specified below. `unpin` here accepts a
mix of pinned and free arrivals. A complete overwrite may discard a dead
incoming value. Reject duplicate or missing labels and unreachable
instructions after JMP. Each private expansion has its own labels. A
jump cannot cross an invocation boundary. A definition must have a path
to its single final RET.

Put a scoped pin opener on its own line. A jump may target a label in
the same scope or any enclosing scope. Apply each exited scope's saved
rule from innermost to outermost with the value at the jump. A conditional
jump leaves the fallthrough placement intact. Reject jumps into a nested
or sibling scope, even when both scopes pin the same name to the same
register. A closing brace after an unconditional jump closes the lexical
scope without adding another control-flow edge.

A jump to an earlier label repeats from that label. The loop header
must accept the first arrival and every returning edge. A leading
`unpin total` at a loop header may accept an already free symbolic
value on the first arrival. A leading group can exchange two pin
destinations while preserving both inputs. A conditional back edge
transfers updated values only when taken. The fallthrough path retains
the values and placements at the test. The compiler bounds placement
analysis to 16 passes and diagnoses nonconvergence. This limit does
not restrict the number of runtime iterations.

A first complete destination write can introduce a symbolic name. A pin may
reserve a location before initialization. Neither a reservation nor reading
an uninitialized destination creates a value. Read all inputs before writing
the destination. Thus `ADD total, price` requires both values and means
`ADD total, total, price`. A read must have a definition on every reachable
incoming path, including the first iteration of a loop. A write in a body
that may execute zero times cannot establish that fact. An unknown name
does not implicitly allocate external storage.

```text
MOV cargo, 42
pin cargo = R0
pin cargo = R5
ADD cargo, 10
unpin cargo
endprogram cargo
```

Here the result is 52. Assignment while pinned updates the same logical
value. A pin holds at each source operation boundary for the live binding.
Repinning transfers its current bits and logical width. Releasing placement
keeps both. The compiler may coalesce transfers if all required observations
hold. A separate direct read of the bound register observes the pinned bits.
Reject conflicting writes through another name, including partial aliases.

* A scoped pin restores the previous rule with the **current** value on
  every outgoing edge. Control may not jump into a scope past its entry.
  Resolve simultaneous edge transfers as parallel copies, including cycles.
  If a swap has no legal scratch, exchange or permitted spill, diagnose it.
* A join retains the common incoming placement. If incoming rules disagree
  for a live value, the join must begin with a resolving pin or unpin before
  any other operation. Apply it on each incoming edge. Include back edges.
  Reject an unresolved conflict with both incoming locations. A dead value
  requires no reconciliation. No runtime register tag or implicit stack is
  required to implement these rules.
* At a call, consume inputs under the caller's rules, stage ABI arguments,
  and preserve all live-through values. Placement may be suspended during
  argument staging, callee execution and result capture. Reestablish it
  before the next caller operation. Capture results before restoring a
  conflicting caller register. Respect explicit outputs, aliasing and
  no-stack restrictions. A raw boundary must declare enough effects to
  prove preservation or the compiler must refuse it.

**BAD-004 · scalar widths (candidate defaults).** In the staged portable
integer model, ordinary unsuffixed register arithmetic and moves operate
on 64 bits. This is a fixed semantic default. Smaller targets may expand
the operation or reject an unsupported form. A pin cannot silently narrow
a result. Address width, ABI slots, explicit memory access widths and raw
target instructions retain their own contracts. The current strict dialect
continues to use its existing target recipes until cutover.

1. Choose a matching inline width, then its explicit fallback, then the
   ordinary default. Scalar integer widths are 8, 16, 32 and 64. Reject zero,
   conflicting suffix and selector lists, and duplicate selectors. Check
   each literal against the selected signed or unsigned bit-pattern range.
   For eight bits this admits −128 through 255. Diagnose 256 instead of
   silently truncating a literal. Explicit narrowing of a register is legal.
2. Use the low W bits of each integer input for a W-bit operation. ADD, SUB
   and low-product MUL wrap modulo 2^W. MOV copies the low W bits. Write
   a canonical zero-extended bit pattern and retain W as static source
   information. Upper bits of a previous destination never leak through.
   A backend using a partial x86 write or sign-extending RV64 word operation
   must repair observable high bits. A wider physical operation is legal
   only if it preserves every required effect.
3. `SEXT.64` and `ZEXT.64` extend from the last defined logical width to
   the requested width. A pin preserves that width. An unsuffixed MOV
   creates a new 64-bit result. When incoming widths differ, a normal
   operation can still use the canonical bits. An extension requiring an
   ambiguous source width must diagnose both definitions and request an
   explicit width-setting move before extension. Reject a narrowing extension.
4. Signed comparisons, DIV, MOD and SAR interpret bit W−1 as the sign bit.
   Signed division rounds toward zero. Remainder has the dividend's sign
   when nonzero. Division or remainder by zero and signed minimum divided
   or reduced by −1 fault before committing the destination. Preserve the
   first fault even for a dead result. Reject an unsupported fault contract.
5. SHL and SHR shift in zeros. SAR replicates the sign bit. Check the
   original count before narrowing. A count outside 0 through W−1 is a
   diagnostic for a constant and a fault for a dynamic count. Never rely
   on a machine's masked count. Count zero preserves the W-bit input.
6. Floating-point registers retain the existing binary64 arithmetic baseline.
   Explicit binary32 rounds at each operation. Require nearest-even rounding,
   gradual underflow and signed zero for the portable default. Do not silently
   fuse operations, assume finite inputs or replace division by an approximate
   reciprocal. NaN payload guarantees and observable floating status require
   an explicit profile before promising bit-exact target equivalence.

| Staged conformance case | Required result |
|---|---|
| MOV.8 255 then ADD.8 1 | Zero. An unsuffixed ADD instead produces 256. |
| MOV.32 0x80000000 then read as 64 bits | 0x0000000080000000 |
| Same narrow result, repin then SEXT.64 | 0xffffffff80000000 |
| ADD.8 1 to 127 followed by SAR.8 by one | 0xc0 in a zero-extended container |
| DIV.8 and MOD.8 of −7 by 2 | 0xfd and 0xff respectively |
| SHL.8 by 8, DIV.8 of −128 by −1, MOD.8 by zero | Diagnose invalid literal count or preserve the specified arithmetic fault |
| One path pins R0, one pins R5, join starts with unpin | Current path's value survives. A read before reconciliation is invalid. |

**BAD-005 ownership rule.** In the staged grammar there are exactly two
ways to specialize portable code by architecture.

1. An inline exception belongs to the parenthesized parameter list of
   its operation or binding, as in `MOV(32, x86_64:64) cargo, 6` or
   `pin cargo(R3, aarch64:x7)`. The override ends at the closing
   parenthesis. It cannot contain a replacement instruction sequence.
2. A replacement instruction or sequence belongs to an explicit `target`
   block. Use `target { … }` or `target … end target`. Only inside that
   block may a selector introduce a row with a colon. This includes
   definitions whose entire body is target-dependent.

```bad
target {
    add r0, r0, r1
    x86_64: leaq (r0,r1), r0
}
```

Here the leading portable instruction supplies the fallback. Only the sum
is required. Select the matching row or fallback, exactly once. Reject
duplicate selectors, ambiguity, missing coverage and mismatched closers.

Both `x86_64 => instr` and `x86_64: instr` outside a block are errors,
including directly after an instruction, at the beginning of a definition
and across blank lines or comments. Point at the stray selector and suggest
a parenthesized parameter or an explicit block. Never attach a row backwards.
Reserve selector headers in this position so they cannot silently become
labels. Preserve ordinary labels such as `retry:`, operand colons, literals,
comments and opaque native text. A raw block is an explicit native escape,
not another way to attach an exception. Reject `targ`, `trg` and arrow
rows in BAD. Other Briev dialects retain their own arrow grammar.

**Code labels.** A code label may be followed on its line only by zero,
one or two complete positional contract groups and a comment. Reject
trailing instructions, intervening text and unterminated groups. Start
instructions on the next line. Data labels retain their directive syntax.

**BAD-006 · definitions and calls.** Standalone Linux scripts may place
private, case-sensitive definitions before the first instruction or after
a paired region. Write the opening brace on the header line and the closing
brace on its own line. Each body ends with one RET and a scalar value.

```bad
defn triple(value) {
    MUL value, 3
    RET value
}
MOV cargo, triple(6)
endprogram cargo
```

* Resolve a definition in the source unit. Bind arguments by value in
  declaration order. Each invocation gets fresh symbolic parameters and
  locals. There is no implicit access to the caller's names. Check all
  definitions, even unused ones. Reject duplicate parameters, undefined
  reads, missing returns, wrong arity and recursion.
* A private integer definition may pin its own symbolic inputs and
  locals, including nested scoped pins. Close every scope before RET.
  A pin without braces belongs to this invocation. Read arguments before
  entering the helper and capture its result before restoring caller
  bindings. Only then write the destination. A machine function preserves
  explicitly pinned callee-saved registers, including those used by its
  inline helpers. These rules also apply when caller and helper use the
  same physical register or the result overwrites an input.
* A call can supply a MOV source or an endprogram result. A standalone
  invocation discards the result. Arguments and RET operands are literals
  or defined names. Use a temporary for nested expressions. Script calls
  use symbolic names. Existing numbered-register scripts stay available.
* An unqualified invocation permits the compiler to choose a legal
  boundary per target and source statement. All expansions of that
  statement share one decision. The current compiler requires a legal
  inline baseline for unqualified sites. It tries up to 32 changes,
  first grouping repeated sites by callee name in lexical order, then
  testing individual sites in source order. Keep the current selection
  on a tie, an illegal alternative or a higher score. Each trial scores
  the whole lowered program by assembly instruction lines plus one per
  stack operation (push, pop, storeoff, loadoff) and three per machine
  call. This heuristic gives no guarantee of optimality or runtime speed.
  `brievc bad --portability --calls file.bad --target aarch64` reports
  the choices, estimates and rejected alternatives. INLINE requires
  expansion at that site. A nested explicit CALL retains its own boundary.
  Register pressure can still require spills. Reject expansion beyond 64 active
  bodies or the compiler's expansion budget. Never silently introduce a
  machine call to resolve a cycle or resource limit.
* CALL requires a real machine call even if the result is unused. Both
  entries and private functions may call other definitions. The combined
  graph of explicit and implicit invocations must be acyclic, including
  unused definitions. Use the target integer
  ABI argument registers in order and R0 for the result. Preserve live
  caller values across the boundary. Reject excess arguments and unsupported
  frames. Private callees can spill. Save callee-saved pin and reload
  registers before allocating spill slots. Restore them after freeing
  those slots. At nested calls preserve
  the incoming return address and target stack alignment. A CALL at a site such
  as `MOV cargo, CALL triple(6)` has the same arithmetic result as above.
* Staged extensions include qualified namespace lookup, explicit export
  for foreign linkage and stack budgets.
  Reject ambiguous imports and duplicate exports.
  Recursive edges require an actual permitted boundary, a preserved link
  and a stack-capable profile. An enforced stack-free profile must refuse
  any remaining stack use after allocation. An automatic choice must
  respect any enforced profile constraints.

**BAD-007 · static data and Linux I/O.** The standalone Linux script
prefix accepts `import std.io`, `import std.system`, `import std.hardware` and `import std.simd`
in any order, each optional and at most once, then zero or more struct definitions,
then one optional `data {`
block closed by `}` on its own line, before private definitions and entry.
Names are unique case-sensitive ASCII identifiers within the data block.
Properties distinguish storage names from script registers.

```bad
import std.io
data {
    const greeting.utf8z = "こんにちは、世界！\n"
    const tag.8[3] = [0x42, 0, 0xff]
    ticks.64 = 42
    align 16 buffer.8[4096]
}
beginprogram
    MOV sent, CALL write(greeting.addr, greeting.bytes)
endprogram 0
```

* Use one declaration per line. Numeric widths are 8, 16, 32 or 64 bits.
  An optional positive decimal array length counts elements. An initializer
  has one integer per element, enclosed in brackets for an array. Accept
  decimal, 0x hexadecimal and 0b binary with the BAD-004 literal range.
  Store the low bits in little-endian order on the three Linux profiles.
  Each object is limited to 16 MiB. Use `align N` before the declaration
  to request a minimum byte alignment, a power of two through 4096.
  Natural element alignment always applies.
* A quoted initializer uses JSON string escapes. Default to UTF-8.
  Explicit encodings are `.ascii`, `.utf8`, `.utf8z` and `.utf16le`.
  Reject non-ASCII input for ASCII and interior zeros for UTF-8Z.
  Only UTF-8Z adds a zero. No BOM or newline conversion is implicit.
* Place initialized `const` objects in read-only storage, other initialized
  objects in writable storage and bare numeric declarations in zero-filled
  storage. No runtime heap allocation is required. `.addr` materializes
  a 64-bit address. `.bytes` counts payload bytes and `.size` includes
  a terminator. Neither includes alignment gaps between objects. `.units`
  counts numeric elements or payload code units. Text also has `.scalars`.
  These counts describe the initializer and never change after a store.
* `LOAD.16 x, [p]` zero-extends the addressed value. `STORE.16 [p], x`
  stores the low 16 bits. Widths and target overrides follow MOV. Use a
  register or `object.addr` inside brackets. ADD and SUB on addresses use
  byte offsets. Reject writes directly to const storage and accesses whose
  known width exceeds the named object. Register addresses are raw. The
  author must ensure alignment, permission, lifetime and bounds.
* With `std.io`, `CALL read(address, count)` and `CALL write(address, count)`
  perform one Linux syscall on stdin or stdout through a private ABI wrapper.
  Both require explicit CALL and symbolic registers. The import reserves
  these names. Return the signed Linux result in R0 before caller restoration.
  A negative value indicates an error. A read of zero bytes from a positive
  request indicates EOF. Handle short transfers explicitly. Reject known
  oversized counts on direct object addresses. The compiler inserts no
  dynamic bounds check, scan, buffering or retry.

**BAD-007 · system and hardware imports.** Each import reserves its own
function names. Only referenced wrappers are emitted. As with `std.io`,
system calls use explicit CALL and symbolic registers. Bind the full signed
Linux result with MOV before testing for a negative error.

| Import | Operation | Contract |
|---|---|---|
| `std.system` | `CALL getpid()` | Return the calling process ID. |
| `std.system` | `CALL sched_yield()` | Yield to the scheduler. Success returns zero and permits immediate resumption. |
| `std.system` | `CALL monotonic(stamp.addr)` | Invoke Linux clock_gettime with CLOCK_MONOTONIC. On success return zero and write seconds then nanoseconds as two signed 64-bit words. |
| `std.hardware` | `fence()` | Standalone, result-free statement. Emit one core fence at that point, with no function call. |

A monotonic sample needs 16 writable bytes aligned to eight. Direct addresses
are checked for extent, writability and declared alignment. For a register
pointer the caller guarantees all three. Read the output only on success.
The nanosecond field ranges from 0 to 999999999. Consecutive readings can
be equal. This clock excludes time spent suspended and has no calendar epoch.

The fence emits `mfence` on x86_64, `dsb sy` on AArch64 and
`fence iorw, iorw` on RV64. It orders memory operations according to the
target instruction. It supplies no atomic read-modify-write, cache flush,
instruction synchronization or scheduling guarantee.

**OPT-02 · cache hints and target capabilities.** Linux scripts with
`import std.hardware` accept the following operations. The compiler checks
the selected target's baseline ISA table at build time. The machine running
the compiler and optional extensions on the eventual CPU do not affect it.

| Script | Effect |
|---|---|
| `HAS result, PREFETCH.L2` | Write 1 for an available target recipe, otherwise 0. |
| `PREFETCH [base]` or `PREFETCH.L1 [base]` | Request a read hint for near reuse. |
| `PREFETCH.L2 [base + 64]` | Request a read hint with L2 locality. |
| `PREFETCH.write [base]` | Express intent to write the addressed data. |
| `REQUIRE PREFETCH.L1 [base]` | Require emission of the selected hint or fail compilation. |

HAS and REQUIRE accept all four hint spellings. Unknown hints are errors.
A branch on HAS cannot suppress a compile-time REQUIRE failure. Optional
hints without a recipe disappear along with their pure address arithmetic.
All hints use bracketed byte addresses with the same scale, displacement
and one-byte range checks as LOAD.8. Write hints reject direct constant
storage. The caller retains responsibility for dynamic addresses.

Strict core instructions `prefetchl1`, `prefetchl2` and `prefetchwrite`
take a register and always require a matching target row. The
[portability ledger](../docs/architecture/bad-portability-ledger.md)
lists the exact templates. A required hint guarantees instruction selection
only. A CPU can ignore a hint. No hint reads a value into a register, writes
the data, establishes ordering or guarantees cache state.

**OPT-02 · explicit runtime prefetch dispatch.** With `std.hardware`,
`HAS.runtime supported, PREFETCH.write` writes 1 if the implementation
can issue the hint and 0 otherwise. `DISPATCH PREFETCH.write [base + 64]`
issues the hint when available and otherwise continues without it. Both
forms require symbolic registers and accept the same hints as HAS. Address
checks apply even if the hint may be skipped. A query never issues a hint.

| Selected implementation | Query and dispatch behavior |
|---|---|
| Baseline recipe available | Constant 1 and direct instruction, including AArch64 write intent. |
| x86_64 write intent | Check maximum extended CPUID leaf, then leaf 0x80000001 ECX bit 8 before PREFETCHW. Requires user-mode CPUID access and consistent feature exposure across eligible CPUs. |
| Linux RV64 write intent | Request Zicbop through riscv_hwprobe. An error, unknown key or absent bit disables the hint. |
| No matching recipe or probe | Constant 0 and omission. RV64 Zicbop has no L1/L2 selector. |

Each runtime probe uses a fresh ABI call. DISPATCH checks independently
of earlier queries. Runtime support cannot satisfy a baseline REQUIRE.
Plain HAS, optional hints and strict instructions retain their existing
contracts. Code relying on a probe must run where the probe itself is
permitted. A sandbox that traps CPUID or terminates a process issuing a
restricted syscall can prevent fallback.

**OPT-02 · fixed-width packed integers.** Linux scripts with
`import std.simd` and symbolic registers accept `OP.4x32 dst, left, right`
and `OP.8x32 dst, left, right`. ADD, SUB and MUL compute the sum,
left minus right and product modulo 2³² independently in each lane.
AND, OR and XOR operate bitwise. Each operand is a vector name or a
bracketed pointer register or object address, such as `[samples.addr]`.

`LOAD.4x32 v, [src]` snapshots memory into a named vector.
`STORE.4x32 [dst], v` writes its current value. Both also accept 8x32.
These transfers take no capability modifiers. Vector names use symbolic
register spelling in a separate namespace local to the script entry or
each definition. Each name has one lane count and must be assigned by
LOAD or an operation on every incoming path before use. Assigning the
destination cannot initialize an input of the same instruction. Vectors
survive calls. Names carry no physical pin. The compiler may allocate
physical registers for a closed sequence of packed operations and
spill individual values to the stack. It may reschedule independent
scalar arithmetic within the same straight-line region. Packed memory
accesses retain their order and snapshot semantics. Across a branch or
loop the compiler may keep a vector in the same register or private
slot on every edge. Adjacent packed operations may share a helper
within a basic block. Each operation reads the values produced by
preceding operations on the executed path. A definition on a back edge alone cannot initialize a vector for the
first iteration. The fallback uses
private static storage in single-threaded, nonrecursive scripts.

All input lanes are read
before the first write. Exact and partial overlap are permitted. Access
exactly 16 or 32 bytes per operand, aligned to at least four bytes. Direct
object addresses are checked for size, alignment and writable destination.
The caller guarantees these properties for register pointers. Use ordinary
memory. The operation has no atomicity or device access guarantees.

| Request | Contract |
|---|---|
| Plain ADD | Use the baseline implementation. Splitting and scalarization preserve every lane. |
| `HAS dst, ADD.4x32` | Return 1 when the selected baseline supports a single full-width arithmetic instruction, otherwise 0. |
| `REQUIRE ADD.4x32 ...` | Require a single full-width compute instruction. Loads, stores and ABI calls are still permitted. |
| `HAS.runtime dst, ADD.8x32` | Query the available full-width implementation, including the x86_64 AVX2 probe. |
| `DISPATCH ADD.8x32 ...` | Use the guarded implementation when available. Otherwise execute the baseline operation. |

The table applies to all six operations at either width. The x86_64
SSE2 baseline uses multiple instructions for four-lane MUL, so HAS
returns zero and REQUIRE rejects it. AArch64 assumes Advanced SIMD.
Both split eight lanes into halves. Baseline RV64 uses scalar operations. Only the x86_64 eight-lane
runtime forms probe the CPU. They require user-mode CPUID access and
consistent capabilities across eligible CPUs. An earlier query cannot
satisfy REQUIRE or remove the check from DISPATCH. See the
[selection rules](../docs/architecture/bad-dialect.md#packed-integer-addition).

**BAD-009 · counted 32-bit arrays.** In Linux scripts with
`import std.simd` and symbolic registers, write
`OP.nx32 [dst], [left], [right], count`. ADD, SUB, MUL, AND, OR and XOR
use the same 32-bit lane arithmetic as fixed vectors. Each address is
a pointer register or direct object address. The count is a nonnegative
64-bit integer operand in elements, with a maximum of 2⁶¹−1.
The form accepts no capability modifiers or named vector operands.

For all six operations, the right input may instead be an unbracketed
scalar, as in `MUL.nx32 [dst], [left], 8, count`. Brackets select memory.
A scalar literal or numeric property must fit −2³¹ to 2³²−1. A symbolic
register supplies its low 32 bits. Capture the scalar once before any
write. It contributes no array extent. SUB computes left minus scalar.

For each index from zero to count−1 in increasing order, read the
array inputs at that index before writing the result there. Exact in-place
updates are valid. With shifted overlap a later read observes any earlier
write to that element. Fixed-width operations retain their snapshot
contract. Count zero accesses no array memory. No operation accesses
padding beyond the requested extent.

Direct objects must have at least four-byte alignment and destinations
must be writable. Each direct object limits count to its byte size
divided by four, rounded down. Invalid constant counts are compile errors.
A dynamic count outside the allowed range traps before the first array
access. For pointer registers the caller guarantees aligned, nonwrapping
ranges of at least count × 4 bytes with the appropriate permissions.

**BAD-009 · comparison masks.** `CMP.cc.nx32 [dst], [left], [right], count`
writes one 32-bit word per element, `0xffffffff` for true or zero for
false. Operands, count checks, zero length and increasing-index overlap
follow the counted array rules above. The left input is an array.
A bracketed right input reads a second array. An unbracketed right input
broadcasts one scalar to every lane, as in
`CMP.GT.nx32 [fast.addr], [speed.addr], 42, count`. A literal or numeric
data property must fit the normal 32-bit operand range (−2³¹ to 2³²−1).
A symbolic register supplies its low 32 bits. The scalar is captured
once before writing any results. Only the destination and left array
constrain the broadcast count. This shorthand applies to all ten
counted comparisons and only to their right input.
Each comparison uses the 32-bit lane values directly. No branch or
implicit condition state is involved.

| Relation | Equal | Unequal | Less | Less or equal | Greater | Greater or equal |
|---|---|---|---|---|---|---|
| Signed two’s complement | EQ | NE | LT | LE | GT | GE |
| Unsigned | EQ | NE | LO | LS | HI | HS |

The suffixes follow the corresponding conditional jumps. Masks can be
combined with counted AND, OR or XOR before use. Only the counted
comparison form is defined, without capability modifiers.

**BAD-009 · masked arrays.** `MASK.OP.nx32 [dst], [left], [right], [mask], count`
uses the six counted binary operations above. The same scalar right
input is allowed, as in `MASK.SUB.nx32 [dst], [left], 3, [mask], count`.
The mask remains an array of 32-bit words. At each index in increasing order, read the mask
word first. Zero skips the index without reading either data input or
accessing the destination through its data operand. Any nonzero value
enables the ordinary counted operation at that index. A write that
aliases a later mask word affects the later decision. Count zero reads
nothing, including the mask.

All direct array operands, including the mask, constrain the count even for disabled lanes.
Alignment, nonwrapping ranges and pre-access count checks still apply.
For pointer operands, the entire mask must be readable. Only enabled
data lanes require readable inputs and a writable destination. This
form takes no capability modifier or fixed-width suffix.

**BAD-009 · counted reductions.** `REDUCE.OP.nx32 dst, [source], count`
reads the first `count` 32-bit elements under the same import, alignment,
count and extent rules as counted arrays. The symbolic scalar destination
receives the zero-extended 32-bit result. Source address and count are
evaluated before assigning the destination. The source may be read-only.

| OP | Combination | Empty result |
|---|---|---|
| ADD | Sum modulo 2³² | 0 |
| MUL | Product modulo 2³² | 1 |
| AND | Bitwise intersection | 0xffffffff |
| OR | Bitwise union | 0 |
| XOR | Bitwise exclusive or | 0 |

An empty reduction reads no array memory. Implementations may regroup
these associative operations. SUB is excluded because regrouping can
change the result. Only the counted form is defined.

**BAD-009 · scalar value pipelines.** In standalone Linux `.bad` scripts
and their private definitions, `|>` supplies the previous result as the
first source of a binary scalar operation. A pipeline has one destination,
one seed and at least one stage. The following two assignments illustrate
alternative spellings given existing values for `a`, `b` and `mask`.

```text
result = a |> ADD b |> MUL 8 |> XOR mask

result = a
    |> ADD b
    |> MUL 8
    |> XOR mask
```

Both forms evaluate left to right as `((a + b) * 8) XOR mask`.
In particular, `a |> SUB b` computes `a - b`. Each binary stage takes
exactly one explicit source. The destination is assigned once, after
the last stage. A reference to the destination on the right reads its
incoming value. Intermediate results have no user-visible register,
store or flag effect. Each stage still observes its operation’s width
and wrapping rules. Stages accept ADD, SUB, MUL, AND, OR and XOR with the same scalar sources,
width suffixes and target-specific width lists as ordinary instructions.
Each unsuffixed stage selects 64 bits. All stages must select the same
width on the compilation target. Use separate instructions to change widths.

Recognize the contiguous token `|>` in a pipeline expression. A leading
`|>` continues the preceding expression across whitespace, comments or
blank lines. Indentation is cosmetic. A statement terminator, label,
directive or new instruction ends the expression. Reject orphan stages,
missing operands and stages with control flow, calls, stores or observable
intermediate effects. Keep dots for widths and properties. A dotted list
of mnemonics is not a pipeline.

**BAD-009 · counted value pipelines.** With the counted array prerequisites
above, a bracketed destination and seed select 32-bit lanes.

```bad
[position] = [position] |> ADD [velocity] |> MUL 2
[out], count = [source] |> SUB bias |> XOR [keys]
```

A bracketed data name abbreviates its direct address in this form only.
Use `[name.addr]` when a register of the same name is in scope. Use a
distinct register name for an indirect pointer. Without an explicit count,
all bracketed operands must be direct numeric 32-bit objects with equal
element counts. No implicit truncation or inference from a pointer.
An explicit count after the destination follows the counted array rules
above, including all direct bounds, zero length and pre-access traps.

Each stage takes one array or captured scalar using the same six operations
and broadcast rules as counted arithmetic. Use bare mnemonics or `.nx32`.
Evaluate left to right modulo 2³² for one index, then write once before
the next index. A repeated destination input reads the old lane. Shifted
overlap applies even to the last stage. Separate whole-array passes can
give different results. Either spelling permits optimization only when
the same memory dependencies, access bounds and observable effects hold.
No particular instruction count is guaranteed.

The number of distinct right-hand inputs is independent of the target
argument register count. A mask after an explicit element count guards
the entire expression, as in
`[out], n, [active] = [a] |> ADD [b] |> MUL scale |> SUB bias`.
Apply the masked array rules above to every stage. Read the mask first.
A zero word skips the seed, every array read and the destination write.
Any nonzero word enables the entire lane. Earlier writes can change
later mask decisions. Include the mask in all extent checks, even when
all words are zero. Count zero reads no mask or data lanes.

**BAD-007 · natural records and indexed memory.** Declare a record before
the data block. Put each integer field on its own line. Field names are
unique within a type. Type and object names share a namespace.

```bad
struct Stock {
    aisle.8
    price.32
    quantity.16
}
data {
    sample: Stock
    inventory: Stock[3]
}
MOV i, 1
STORE.32 inventory[i].price, 42
LOAD.32 price, inventory[1].price
STORE.32 sample.price, price
endprogram price
```

* Align each field to its byte width in declaration order. Round the
  record size up to the largest field alignment. Here `Stock.align` is 4,
  `Stock.price.offset` is 4, `Stock.quantity.offset` is 8 and `Stock.size`
  and `Stock.stride` are 12. Objects start zeroed including padding.
  `inventory.units` is 3, `inventory.stride` is 12 and `inventory.size` is 36.
  An explicit object alignment raises base alignment without changing
  stride. Use `inventory.align` for the resulting minimum alignment.
* A typed memory location is a field on one record, an indexed element
  of scalar storage or a field on an indexed record. Indices start at zero.
  The selected LOAD or STORE width must match the declared field or element.
  Numeric elements and text code units use their storage stride. The trailing
  zero in UTF-8Z lies outside the payload index range. Use byte addressing
  to access it. Record storage accepts no initializer or const qualifier yet.
* Compute base plus index times stride plus field offset. Reject literal
  indices outside the element count and writes to named constant storage.
  A register index uses wrapping 64-bit arithmetic with no implicit check.
  Use an unsigned comparison against `.units` before accepting external indices.
* Explicit byte addressing also accepts `[base + index * 4 + 8]`. Base is
  a register or an object's address. The index can be a register or a
  nonnegative literal. The optional scale is 1, 2, 4 or 8. The optional
  final displacement is a nonnegative literal in bytes. Check constant
  ranges against a named object's full extent. The author remains
  responsible for dynamic bounds and alignment. The layout here covers
  ordinary integer storage. Foreign ABI, packed and device layouts require
  separate contracts.

* In a native script data block, `align 8 const icon = embed "assets/icon.bin"`
  declares immutable bytes with optional alignment. The path is a JSON
  string relative to the source directory. Use normal path components and
  a regular file resolving beneath that directory. Absolute paths, parent
  traversal, escaping links, files over 16 MiB and missing source roots are
  errors. Treat the source tree as stable during compilation.
  Each distinct path is read once per selection. No encoding, padding
  within the object or terminator is added. Stride is one. `.bytes`,
  `.size` and `.units` equal the file length. There is no `.scalars`.
  The call ledger's `assets` map records source-relative paths, byte counts
  and BLAKE3 content digests. Include those inputs in external build keys.
* The compiler can fold a displacement or scaled index into the memory
  instruction. This preserves the same width, effective address and
  dynamic index obligations. The [portability ledger](../docs/architecture/bad-portability-ledger.md#addressing)
  describes current target choices.

#### Target blocks

A target block selects instructions at compile time inside a label or a
`defn`. A definition with only a target block selects a whole body.
The two forms below are equivalent. Execution continues
with the instruction following the block unless the selected code transfers
control.

```bad
double_value:
    target
        default: add r0, r0, r0
        aarch64: lsl r0, r0, #1
    end target
    ret

double_again:
    target {
        add r0, r0, r0
        aarch64: lsl r0, r0, #1
    }
    ret
```

- Open with `target` and close with `end target`, or open with `target {`
  and close with `}`. Each closer occupies its own line. The unbraced
  opener may include the first row header and its instructions, as in
  `target aarch64: nop`. The old `site … end site` spelling is invalid.
  Opening and closing forms must match.
- A row begins with `family:` or `default:`. Subsequent instruction
  lines belong to that row until the next header or the closing line.
  Leading instructions without a header form the default row.
- Exactly one row is selected. A matching family takes precedence over
  the default regardless of order. Compilation fails if neither exists.
  The default uses the portable instruction set and its checks. Family
  rows contain raw target assembly with register substitution.
- Empty blocks, duplicate rows (including two defaults), nested target
  blocks and contract lines inside the block are errors. A family row
  cannot attach to a preceding instruction outside a block.

`zextb`, `sextb`, `zexth` and `sexth` take a destination and source.
They zero-extend or sign-extend the low byte (b) or 16-bit halfword (h)
to register width. In-place extension is valid. For destructive binary
templates, `@commute` permits exchanging inputs to preserve a shared
destination. An `@ordered` template rejects destination overlap with
only the right input. These annotations belong to the ISA table.

Compile-time constants ride `.const NAME expr` and `.struct` layouts
through the comptime expression evaluator; local labels (`.name:`)
scope to their enclosing global label; `import "path.bad"` inlines
other .bad files at the import line. Contracts are **positional** — a
single bracket group is the postcondition (implied, matching `.bv`
function contracts), two groups are pre then post (`[r0 valid]
[r10 preserved]`); `[frame: N]` keeps its keyword (a different proof
kind) — and are proven at compile time from the register properties
(e.g. `[r10 preserved]` via
callee-saved status or balanced push/pop pairing; `[frame: N]` via
static sp tracking with 16-alignment at calls); proven proofs are
emitted as comments into the assembly. Friendly mnemonic aliases
(`Move`, `Add`, `JumpIfGreaterOrEqual`, …) load by default from
`std/bad/friendly.bad`; `brievc bad --raw` opts out (`_start` has no
alias — it is the universal entry). `;` separates instructions on one
line in every body context. **The acknowledge tier**: a `^` / `^^` /
`^^^` prefix on an instruction line silences probable-error warnings
(W1 caller-saved across `call`, W2 branch-path push/pop imbalance, W3
`ret` with sp delta, W5 defn-inlined
`ret`, W6 unresolved local label) for its scope — 1 caret this
instruction, 2 the whole line, 3 full override of predicted errors.
Hardware-capability and author-declared-contract failures are NEVER
ack-able; acknowledged warnings are recorded (never silent) and a named
warning that never fired is a loud error. **Raw blocks** —
`raw <target>` ... `end raw` — emit their lines verbatim (directives like
`.code32` included, unlike target rows) for the matching
family and skip them otherwise; the escape hatch for text the portable
core ISA cannot express (x86 real-mode MBR bodies, 32-bit multiboot
prologues). `int N` is the BIOS software-interrupt op (`int $N` on
x86_64; a loud error elsewhere). **Named raw blocks** — `raw <target>
<name>` ... `end raw` — emit a callable `<name>:` label only on the matching
family, making per-arch boot prologues stdlib data (`std/bad/arch.bad`:
`uart_init`/`putc` per target); a `.bv` file imports them at top level
(`import "std/bad/arch.bad"` — recorded, never parsed as Briev) and the
bad backend prepends them to `bootstrap bad` bodies. A `.bv` file may
call a `.bad` primitive as a TYPED function: a `bad fn` declaration
(SPEC §20) provides the typed, contract-checked surface and its body
tail-calls (`jmp`) the named raw block; params bind at ABI index 1 (the
`.bv` call passes `%state` first) and the bootstrap entry sets `sp` from
`_stack_top` before calling `.bv` code that uses frames. The
bootstrapper disk primitive (`std/bad/disk.bad`) pairs a portable
`load_image` copy-loop defn with per-arch raw disk sources (x86_64 INT
13h `read_sectors`). `brievc build --all-targets` compiles the source
for EVERY `[target.*]` profile in `folio.toml` in one invocation —
profiles may carry `triple`, `linker_script`, and `entry` (the bootstrap
bad symbol) as per-target overrides. Float literals ride a deduped `.rodata`
literal pool; `syscall` takes a NAMED kernel call (`syscall write, ...`)
whose per-target numbers live in config, routing the call through each
target's syscall ABI. `.export` names a C-ABI entry
point (argument registers per the `abi_args` map; args 7+ on the stack
at the `abi_stack_arg_base` offset); `--with-libc`
links libc; `--run` executes natively or under qemu per target with
cross toolchains from config. A pure-.bad stdlib lives in `std/bad/`.

`.bad` also carries the **assembly+** convenience layer, mixed per line
with raw instructions: symbolic values (`let x = expr`, `x = expr`,
`x += 1`, `let p = pin rN`), one-way `when` (no `else` — use a second
`when` or a `local` label), `loop` / `while` with `break` / `continue`,
inline `defn name(params) { … }` (expanded at the call site, no frame)
and callable `call defn name(params) -> Ret { … }` (real C-ABI call),
`bootstrap Name { … }` (the authored entry), and `data { … }` (section
inferred from the directive). `declarations { … }` holds file-scoped
register pins (`name: rN`), `extern fn name(params) -> Ret` (a typed
C-ABI signature for a raw label / external symbol), `extern data name`
(an external data symbol), and `stack N` (an N-byte `.bss` stack with
`__bad_stack`/`__bad_stack_top`). Engine verbs (`ReadControlReg`,
`WriteControlReg`, `Park`, `DisableInterrupts`, …) are ordinary defns in
`std/bad/engine.bad`, inlined at the call site. `outb` / `inb` are
x86-only port-I/O ops (a loud capability error elsewhere).
`--warn-unused-values` reports defined-but-never-read symbolic values — a
probable typo — without blocking compilation. The grammar is line-oriented, with braces grouping structured symbolic blocks; the full dialect reference is
`docs/architecture/bad-dialect.md`.

## 21. Rendered Briev

### 21.1 Document structure

An `.rbv` document contains Briev source plus `<view>` and optional `<style>` blocks. Legacy `<script>` wrappers are invalid.

**Artifact.** `brievc build <file>.rbv` emits ONE self-contained `.html` by
default (inline `<style>`, inline shim module, inline wasm as base64) — zero
external references, so it opens from `file://` or any static host. `--split`
keeps the separate assets (`.html` + `.mjs` + `.wasm` + `.css`) for a dev server
or a bundler. The runtime boots via `__web_boot` (runs `init_state` into the
long-lived state, then emits an initial flush of every state field so the
`b-text` bindings render the Briev-side seed, not the HTML literal); the shim
loads the state layout before `__web_boot` so that initial flush lands. A
stranger loads the page: `brievc build counter.rbv`, open `counter.html`, the
seeded value shows and a click round-trips to the DOM — the Phase 3 gate,
guarded by `benchmarks/rbv_browser_smoke.mjs` (`rbv_gate.sh` step 6).

**File-based routing (the seam).** A multi-page site is a *project* declared by
`folio.toml [web.pages]` (page key → `.rbv` file). The compiler's seam is
provenance-only and eternal: it stamps each page's declared key onto `<body>`
as `data-briev-page="<key>"` and (in `--split`) writes a `<stem>.page.json`
manifest (`{page, html, wasm, shim}`) beside the assets. `brievc web <dir>` is
thin orchestration over the per-file build — it compiles every page in the
`[web.pages]` set and writes `nav.json` (the ordered page set) + `nav.html`
(the shared `<a href>` set) from the per-file manifests. **The compiler never
interprets a key as a route.** Route *policy* (which key maps to which URL, how
the shared nav is generated) is the **framework**'s: the stdlib library
`std/web/pages.bv` (`page_href`, `route_name`, `current_path` over the browser
host) is a swappable convenience, NOT load-bearing — the seam works without it,
and an app can route with a plain `<a href>` to a sibling's `<stem>.html`. See
`docs/architecture/web-routing-boundary.md` for the full derivation.

#### Authored document head

An RBV document may contain one top-level `<head>` block
alongside its `<view>` and optional `<style>` blocks. The build inserts its
entries into the initial HTML head in bundled and split output.

```html
<head>
    <title>Contracts — Learn Briev</title>
    <meta name="description" content="Write contracts for reactive nodes.">
    <link rel="canonical" href="https://briev.randoz.art/learn/contracts.html">
    <link rel="icon" href="../assets/briev.svg">
    <meta property="og:image" content="https://briev.randoz.art/assets/contracts-preview.png">
</head>
```

The block accepts a text-only `<title>`, descriptive `<meta>` entries with
`name` or `property` and `content`, and `<link>` entries for canonical URLs
and icons. The build validates each entry and escapes text and attributes
when emitting HTML. An authored title takes precedence over the generated
title. The compiler supplies the charset and default viewport. A second
head, title, or canonical link, a reserved metadata entry, or an unsupported
element or attribute produces a source-located error. Repeated icons retain
source order. Attribute values must be quoted. Use HTTP(S) or relative URLs
for links. The head recognizes decimal and hexadecimal character references
and `amp`, `lt`, `gt`, `quot`, `apos`, and `nbsp`. Styles belong to `<style>`.

#### Static publication

Projects may opt into static publication with `[web.publish]` in
`folio.toml`. `[web.pages]` continues to map page identities to `.rbv` input
files; the publish configuration declares the public destination of every
page, shared asset, and explicit download:

```toml
[web.pages]
home = "src/home.rbv"
about = "src/about.rbv"

[web.publish]
dir = "dist"

[web.publish.pages]
home = "index.html"
about = "about/index.html"

[web.publish.assets]
"assets/site.css" = "static/site.css"

[web.publish.downloads]
"downloads/example.bv" = "src/example.bv"
```

`dir` and every declared output are relative POSIX paths inside the project;
absolute paths, `.`/`..` segments, URL delimiters (`?`, `#`, `%`, `:`) and
control characters are rejected. Every `[web.pages]` key must have a
`[web.publish.pages]` entry, and the declared map supplies the page's public
path. Page keys remain the identities stamped as
`data-briev-page="<key>"`; authored links must name those public paths and the
generated `nav.html`/`nav.json` use them.

`brievc web <dir>` compiles each page into an isolated build directory, then
stages only declared outputs: the page HTML, its compiler-generated runtime
siblings in `--split` mode (`.css`, `.mjs`, `.wasm`) placed beside the page
output under their compiled basenames, listed assets, listed downloads, and
navigation. Bundled output carries its runtime inline. Source
`.rbv` files, private files, compiler `.ll`/`.d.ts`, and `.page.json`
provenance manifests are excluded unless explicitly named as a download or
asset.

Before publication, the tool checks the staged tree for output collisions
(naming both owners, including the referring pages) and for missing local
pages, fragments, and asset references in HTML attributes, CSS `url()`/
`@import`, and inline styles. External schemes and protocol-relative URLs are
syntax-only inputs and never fetched. A successful build replaces the entire
previous publish directory, so removed pages leave no stale files; any build
or validation failure preserves the previous publish directory unchanged.

### 21.2 View attachment

```briev
render Counter {
    <button b-trigger:click="increment">
        <span b-text="count"></span>
    </button>
};
```

`render Name { ... }` is the sole attachment form. The compiler resolves whether `Name` is a struct, type, obj, or cell and applies the relevant visibility/lifecycle rules.
The body is UTF-8 markup. Preserve its text, including non-ASCII characters.
Braces in quoted HTML attributes and HTML comments belong to the markup.

### 21.3 Components

Components ARE objects. `obj Name` owns the component's state slots and member
transactions; `render Name { ... }` is the view fragment bound to that obj. The
fragment's directives bind only the obj's slots and trigger only its member
transactions — `render Name` requires `obj Name`, and any other reference is a
compile error, never silently dead DOM.

There are two mount forms, split by ownership:

- **Briev-side instance — the program owns it.** `let c1: Counter = Counter { count: 5 };`
  creates an instance seeded in Briev (the literal's field values are the
  initial state; the frontend invents nothing). `<c1 />` mounts the fragment
  routed to that instance's slots (`count` → `c1.count`); its `b-trigger`
  fires the per-instance txn variant (`increment_c1`).
- **HTML-side spawn — the reactor owns it.** `<Counter />` spawns an anonymous,
  pool-indexed instance (`Counter.0.count`, `Counter.1.count`, …) with
  zero-init defaults. It is not referenceable by Briev code; only its txn
  variants touch it.

There are NO HTML props (`<Counter count="5" />` is invalid). All seeding is
Briev source.

The tag namespace resolves deterministically: a declared instance var
(`<c1 />`) mounts the instance; else a component type (`<Counter />`) spawns
an anonymous instance; else a lowercase HTML element; else an unknown-tag
warning. An instance var shadowing a component type name or a reserved HTML
element name is a compile error — the namespaces stay separated.

A `render Name { ... }` block is a reusable view fragment: a mount splices the
fragment's HTML at that position (each mount gets its own element IDs; nested
fragments mount recursively). A render cycle (`A` mounts `B` mounts `A`) is a
compile error.

To share an object and its render fragment across pages, declare both in
one `.rbv` module and import their shared name in each page:

```briev
import { Counter } from "counter.rbv";
let first: Counter = Counter { count: 5 };
let second: Counter = Counter { count: 2 };

<view><first /><second /></view>
```

Each page builds independently. The importing page supplies its own
`<view>` and instance seeds. An invalid binding in a shared render
fragment is reported at its declaration in the shared file. The
[shared counter example](../examples/shared-counter/README.md) shows both
pages and the shared module.

Every instance is created at compile time as a fixed pool of dotted state
fields; each mount owns its own copy of the fields its fragment references,
plus per-mount variants of the member transactions that write them —
incrementing one counter does not move another.

**State ownership and writer scope.** The expanded qualified symbol is the
binding key: `count` in the root scope, `c1.count` for a Briev-side instance,
and `Counter.0.count`/`Counter.1.count` for HTML-side mounts. A component
member transaction may write only locals/parameters and its owning `obj`'s
slots; assigning to surrounding global state is a compile error because every
mount variant would otherwise duplicate that write outside its scope. A
`b-bind:value` binding must resolve to exactly one non-reset transaction whose
write set contains its qualified key; synthetic `__reset_*` lifecycle
transactions are excluded from that uniqueness count.

Module imports are the module boundary. An unselected dependency's state
receives a deterministic module-private identity and cannot be named or written
by the importer; exported transactions act as controllers over that private
state. An `export txn` is the explicit controller annotation: a module may
declare at most one exported controller transaction for each of its
non-exported states, checked at module resolution even when no root
`b-bind:value` exists. Exporting the state itself (`export let`) makes it an
explicit shared cell instead, governed by the one-writer rule when bound.
Selecting a state declaration for import makes it an explicit shared
cell whose qualified scope must still have one writer when it is bound. If a
feature needs private UI state, export an `obj` + `render` component and mount
it. Persistence is explicit application state, never implicit component
retention.

`b-when` unmounting a subtree releases the component instances inside it: the
shim fires each instance's **reset txn** (`__reset_c1`, `__reset_Counter_0`),
a callable transaction that re-applies the instance's initial state (the Briev
seeds for a Briev-side instance, the type defaults for an HTML-side spawn).
The reset flows through the reactive machinery — its contract is carried and
its write set drives the flush, so the DOM updates immediately; a slot with
neither a seed nor a type default is a compile error, never silently left
stale.

### 21.4 Directives

Runtime view directives use the `b-` prefix (**binding**): each directive binds a
signal, event, or transaction to an element. The prefix is a compiler-side
parsing convention — the `b-*` attributes are legal HTML attribute names and
are emitted verbatim into the rendered page (inert in the browser; the shim
binds via the injected `id` and its own binding table, not the `b-*` attrs).

Canonical directives include:

- `b-text`;
- `b-show`;
- `b-hide`;
- `b-when`;
- `b-style`;
- `b-class`;
- `b-each:name`;
- `b-key`;
- `b-bind:value`;
- `b-trigger:event`;
- `b-window:event`.

`b-if` is invalid.

`b-trigger:event` binds a DOM event on the element (`el.addEventListener`).
`b-window:event` binds a browser window event (`window.addEventListener`) —
the listener target is the `window`, not the element. It is the canonical way
to wire `popstate` (back/forward) and other global browser events to a
transaction. Both resolve their transaction through the same validity
inference: an unknown directive is a warning, a non-existent transaction is a
compile error (SRBV004/SRBV005), and the transaction's precondition is linted.
The event name is not validated (the browser owns the event vocabulary).
Event-handler arguments are marshalled from the target callable's Briev
parameter types: `String`/`Blob` values become `[len][bytes]` pointers, booleans
cross the numeric slot ABI, and numeric values stay numeric. This rule applies
equally to top-level triggers and to per-item `b-each` triggers after the item
expression is evaluated.

In top-level element and window triggers, a whole argument naming a scalar
state field reads its current value when the event fires. For example,
`copy(wakeIn)` reads the latest `wakeIn`. Event locals such as `event` and
`el` retain their host meaning where available. Compound browser expressions
are passed through without substituting field names. Quoted punctuation and
commas inside nested calls belong to the argument. A conditional expression's
colon does not introduce an argument label.

The browser shim installs view bindings and event listeners before it
initializes state. If startup misses `DOMContentLoaded` or `load`, the
shim replays that event's transaction once after the initial state flush.
An event that is still pending runs its transaction when the browser
delivers it. The HTML spelling `b-window:domcontentloaded` binds to the
browser's `DOMContentLoaded` event.

`b-window:event` is **global**: there is one `window`, so exactly one listener
is emitted regardless of where the directive appears. On a `b-each` container
(or an inner element) it produces a single Window-scope trigger binding — not
a per-item one — and the compiler emits an informational note explaining the
semantics (the likely author intent, "each item reacts to a window event,"
does not map to DOM reality). A per-item trigger uses `b-trigger:event`/
`b-on:event`.

`b-when` structurally mounts or unmounts a subtree. `b-show` changes presentation and preserves identity and state. `b-hide` inverts the complete condition. Both visibility directives accept fields, literals and `field <op> literal` comparisons. Combine these with `!`, `&&` and `||`, in descending precedence. A comparison is one term, so `!count == 0` means `!(count == 0)`. Parentheses override grouping up to 64 levels. Operators inside quoted literals are text. Every referenced field is watched, including fields in a currently short-circuited branch. A constant condition applies at initialization.

Inside `b-each` the same visibility grammar applies to the current item and its direct fields (`row`, `row.field`). An item condition cannot reference surrounding state. Calls, ternaries and concatenation remain compile errors. This extension leaves the scalar grammar of `b-when`, `b-class`, `b-attr`, `b-style`, item text and item trigger arguments unchanged.

Dynamic repetition requires a stable `b-key` whenever children may be inserted, removed, or reordered. Directive names are matched ASCII-case-insensitively; the item name and iterable identifier are user symbols and retain their source case. An unresolved or non-iterable `b-each` iterable is a compile error naming the directive, never a silently empty render.

`b-each` templates are bounded by the balanced matching close tag, including
nested same-tag wrappers, so every sibling subtree and its item bindings are
preserved. `b-each` renders over **any structurally iterable** value (§11.4): a type that
provides the iteration operations — Tier 2 (`op Count`+`op At`), Tier 1
(`op Iter`+`op Step`+`op IsEnd`+`op Current`), or a `String` operand (chars)
— `List<T>`, `Stack<T>`, `HashMap<K,V>`, `String` (chars), vectors, or a
user-declared collection. It never depends on a compiler-known collection
type. The web backend materializes the iterable into an array by driving the
same iteration operations; the shim decodes each element by its type tag. A
view expression `::Length` on an iterable field reads the materialized array's
stored length; a non-iterable `b-each` iterable is a compile error, never a
silently skipped render.

Reactive component nodes and view-event handlers obey the same no-implicit-concurrency rule as every other node: eligible simultaneous pairs require `async` or `sync<group>` classification.

`b-bind:value` accepts only an assignable logical field with a proven write contract. Computed expressions use separate value and trigger handlers.

The compiler resolves `b-bind:value`'s writer at build time: the target must be written by exactly one transaction (from the transition-graph write sets), and that transaction must take exactly one parameter — the input value is marshalled by that parameter's type. No writer, multiple writers, or a wrong-arity writer is a compile error, never an inert input.

#### Markdown inclusion

`b-markdown` fills an empty view element at build time. Its value is a
literal local file path relative to the containing RBV source, with an
optional heading fragment. A fragment selects the heading and its section
through the next heading of equal or higher rank. Build-only attributes are
removed from the emitted element; the build inserts the rendered HTML inside
it. Self-closing elements are filled as paired elements.

```html
<section b-markdown="../learn-briev/02-contracts.md"></section>
<section b-markdown="../learn-briev/02-contracts.md#contracts"
         b-markdown-prefix="lesson"></section>
```

Markdown is rendered to initial HTML at build time; the page carries no
browser-side Markdown parser. The build supports CommonMark plus tables,
strikethrough and task lists. Headings receive stable anchors derived from
their text (lowercase Unicode letters and digits separated by single
hyphens). `b-markdown-prefix`, when present, is an explicit identifier prefix
for every generated anchor in that include. Heading IDs are unique across the
final page; a collision is an error, and distinct prefixes let repeated
content coexist.

Rendering preserves literal text, Unicode, braces and operators. Raw HTML in
Markdown is escaped and displayed as text; fenced and inline code are escaped
literally. Generated content is inert document markup and is excluded from
RBV directive and component discovery, so Markdown examples that mention
`b-text`, `b-trigger` or component tags never create bindings. Authored
reactive bindings beside the included content retain their normal behavior.

Relative links and images inside an include resolve from the Markdown file's
directory and are rebased to the emitted HTML document for a standalone
build. Allowed URL schemes are `http`, `https`, `mailto` and `tel`; other
schemes, including `javascript:` and `data:`, are diagnosed before emission.
A fragment-only link matching a heading in the same include is rewritten to
that heading's generated ID, including its explicit prefix. A malformed,
remote, absolute, missing or unreadable include reports an error at the
referring RBV file, line and column; an unknown heading fragment reports the
same location and the missing fragment.

Each successful build records included Markdown files as dependencies.
`brievc watch` rebuilds the dependent page or pages when a recorded Markdown
file changes, including files outside the project directory. Static
publication uses the recorded source origins and its declared destination map
for local references when publication is enabled.

### 21.5 View expressions

Runtime directive expressions use Briev syntax. Ternaries and brace object literals are invalid.

View expressions are pure/read-only. Mutation, FFI, allocation, and spawning occur only in explicit event handlers or compiler-managed component lifecycle.

### 21.6 Web representations

View-bound values are not restricted to compiler-known primitive names. Web GLUE configuration supplies protocol casts and layout descriptors. Unsupported values are rejected by the target capability validator.

## 22. Data Briev

### 22.1 Shared principles

`.dbv` and `.dbvl` share one value/schema core but have distinct document grammars.

Values remain raw until interpreted by an asserted schema. Without a schema, arbitrary raw/scraped data is valid.

Quoted values are always supported.

### 22.2 `.dbv`

`.dbv` is structured/category data. `>` introduces entries under the current category.

```dbv
schema Person from "person.dbv";

> people
name: "Ada";
age: 37;
```

Schema imports use:

```dbv
schema Name from "file.dbv";
```

### 22.3 `.dbvl`

`.dbvl` is line-oriented. Each non-instruction physical line is exactly one record. Records may not span lines or merge across lines.

`>` introduces non-data instructions.

```dbvl
>schema Person from "person.dbv";
Ada,37
Grace,85
```

A schema key field derives the lookup key. Missing or duplicate keys are errors.

`.dbvl` supports lazy/streaming reads and append-only canonical writes.

### 22.4 Schema types

Canonical collection schema forms are:

```text
T[N]
List<T>
Map<K, V>
Option<T>
field?: T
```

`Vec[T]`, `T[]`, `Array<T>`, bare `Map`, and semicolon-separated generic arguments are invalid.

### 22.5 Validation

When a schema is asserted, validation covers:

- required and unknown fields;
- raw-token conversion;
- field types;
- constraints;
- named schemas;
- optional values;
- key presence and uniqueness.

### 22.6 Canonical serialization

Data Briev defines deterministic field/key ordering, quoting, numeric spelling, and instruction placement for reproducible builds and hashing.

`briev check file.dbv` and `briev check file.dbvl` select the correct parser mode and perform schema validation when asserted.

### 22.7 GLUE files

Human-authored per-language GLUE configuration is structured multiline `.dbv`:

```text
lib/glue/<language>/glue.dbv
```

Generated `bridge-exports.dbvl` remains line-oriented machine metadata.

### 22.8 Environment registry (staged)

`environment.dbvl` is the Data Briev registry for §7.6. Both compiler-distributed namespaces and project additions require explicit registration. Use the existing configuration search order, highest priority first.

1. An explicit `--config-dir`.
2. `BRIEV_CONFIG_DIR`.
3. Project-local `.briev/config/`.
4. The active user compiler profile.
5. The embedded configuration.

The selected environment can extend the distributed registrations. An explicit test configuration can therefore select a simulated provider without changing application source. Record the effective configuration and preserve the required interface. A broken or ambiguous registration is an error, never a reason to silently fall back. This registry is separate from `module-registry.dbvl` and its ordinary import search.

Each provider record occupies one line. The key names the namespace. One field supplies a default provider with an inferred interface. Two fields name the explicit interface and default provider. A third field restricts the row to a target. Paths follow configured module resolution. The following independent examples use illustrative paths.

```dbvl
Clock: src/interfaces/clock.bv; src/providers/system-clock.bv;
Database: src/database-api.bv; src/postgres.bv;
Renderer: src/graphics-api.bv; src/vulkan.bv;
```

Alternatively, derive the interface from the default provider's public surface, including its contracts, ownership and effects. Private helpers remain private. Capture that surface before substituting a provider. A change to the default can therefore change the inferred interface and requires revalidation. Use an explicit interface to keep a stable contract across independently evolving providers.

```dbvl
Clock: providers/system-clock.bv;
```

Target-specific alternatives share the same interface. The registration key includes the selector. Duplicate keys are errors. Resolve against the compilation target, including cross-compilation, and require a unique applicable provider. Do not select by row order.

```dbvl
Clock: std/interfaces/clock.bv; std/providers/posix-clock.bv; linux;
Clock: std/interfaces/clock.bv; std/providers/windows-clock.bv; windows;
Clock: std/interfaces/clock.bv; std/providers/web-clock.bv; wasm;
```

A provider supplied directly by the compiler, such as a platform linkage capability, must be identified explicitly as compiler-backed by its registered provider metadata. An ordinary file cannot acquire compiler privileges through its name. Registration supplies a checked interface and selection mechanism. It cannot register a new intrinsic, grant unchecked effects or override a target restriction.

### 22.9 Policy registry (staged)

Implementation note · The [native library subset](../docs/architecture/policy-annotations.md#native-library-subset--30-december-2026)
supports explicit DBV input and a whole-check contract gate. Native check
and build use the selected configuration directory (§4.5). Policy
definitions authored in Briev remain staged.

The external registry uses structured Data Briev, conventionally
`config/policies.dbv`. A generated DBVL index must preserve the same
validated data. The registry defines policy names and combinations.
Implementations validate underlying settings against typed descriptors
from the compiler or explicitly authorized providers. No backend may
derive behavior from a user policy's spelling.

| Record | Required semantics |
|---|---|
| Setting | Stable identity, type and domain, category, authority, applicability, target support, combination rule, consumer and decision deadline |
| Policy | Unique visible name, parameter schema, applicable scopes, included policies, assignments and resolution rules |
| Parameter | Position, type, optional default, constraints and binding to settings |
| Provider | Registered identity, version, capabilities and permitted outputs |
| Build selection | Authorized registry inputs, defaults, mandatory restrictions and provenance |

Validate serialized values against the consumer's type. Reject unknown
settings, invalid defaults, duplicate or ambiguous bindings, conflicting
compositions and cycles across source and registry definitions. Compose
only within the authority of each constituent setting. Policy data cannot
inject command lines, select arbitrary executables, load unregistered
extensions or evade the restrictions in §2.6. A policy may group several
settings without requiring a new compiler release. See the [illustrative
DBV registry](../docs/architecture/policy-annotations.md#4-a-registry-that-projects-can-maintain).

## 23. Diagnostics, tooling, and documentation

### 23.1 Shared language manifest

Lexer vocabulary, LSP vocabulary, highlighter grammar, extensions, profiles, and reserved words derive from one machine-readable manifest.

### 23.2 LSP

The LSP uses the compiler's real Briev/Data Briev parsers and semantic analyses. It does not maintain an independent language grammar.

### 23.3 Formatter

The canonical formatter must satisfy parse-format-parse AST equivalence. SPEC examples and repository rewrites use that formatter.

### 23.4 Repository conformance

CI parses and typechecks every active shipped `.bv`, `.ebv`, `.abv`, `.sbv`, `.rbv`, `.dbv`, and `.dbvl` file under its declared target/profile.

Excluded legacy material belongs under `archive/`.

### 23.5 Documentation hierarchy

1. `spec/SPEC.md` is normative.
2. `docs/architecture/` explains implementation and rationale.
3. `learn-briev/` teaches normative syntax.
4. Timestamped plans are historical records and are not retroactively rewritten.

### 23.6 Explanations and verified reuse (staged)

Expose the evidence actually consumed by analysis and lowering, including source locations, trust boundaries, remaining uncertainty, selected target and specialization. Distinguish eligibility from the chosen implementation. The tooling design is `brievc explain program.bv` with `--ownership`, `--effects`, `--proofs`, `--allocation`, `--parallelism`, `--layout`, `--optimization` and `--policies` views and structured JSON. See the [worked explanations](../docs/architecture/semantic-transparency.md#11-asking-the-compiler-for-evidence) for proposed flags.

A separately compiled summary must preserve contracts, conditional facts, provenance, effects, ownership and relevant dependencies. Revalidate a changed implementation before reusing its promises. Reuse dependent proofs only when their premises remain valid. Generated callers containing inlined code also depend on the body. Track unsuccessful lookups, provider identity, compile-time inputs, tools, ABI, target and policy where relevant. Cached and cold compilation must agree on semantics and obligations.

Resolved, typed HIR is the semantic authority. Preserve syntax provenance through binding resolution. Derive shared value, region, effect, ownership, initialization and progress facts before target selection. Keep the emitted representation attached to each value through physical verification. Explanations and proof consumers must use the same decisions. Reuse may cover parsed modules, typed HIR, summaries, evaluation, proofs and generated artifacts only with evidence appropriate to each layer.

Proof consumers may eliminate checks, temporary storage and redundant work, select direct destinations, or license bulk transfers, vectorization and parallel execution. Each transformation must preserve observable failure, termination, arithmetic, aliasing, explicit strategies and reactor classification. Retain the source guard. No source algorithm or provider spelling grants an optimization.

For policies, preserve the effective normalized settings on checked HIR
declarations and module instances. Report evaluated arguments, sources,
overridden settings, merge rules, provider and consumer identity, selected
implementation and evidence separately in text and JSON. For a conflict
name the competing sites. For an unmet requirement state the quantity,
limit, witness or unknown premise and a remedy.

Track changes to resolved registry inputs, source definitions, failed
lookups, arguments, imports and provider versions. Recompute affected
settings and invalidate consumers of changed outputs, including inlined
callers, physical checks, verdicts and generated interfaces where relevant.
Equivalent normalized settings may share otherwise valid semantic work.
Keep explanations and source attribution current even on reuse. A policy
hit supplies no proof. Policy explanations grant no runtime reflection.

### 23.7 Verification evidence (staged)

Distinguish proof, bounded exploration, sampling, violation with witness and unknown. Generate cases within declared bounds and contracts. Preserve replay inputs, seeds and witnesses and shrink counterexamples within the relevant assumptions. Use simulated clocks to exercise deadlines, missed releases, watchdogs and cancellation deterministically. Virtual-time model tests establish model behavior only. Claims about a live scheduler or device require corresponding evidence. Verification gates must demonstrate coverage and detect a forced violation for the intended reason. A zero violation count without evidence of inspected cases cannot certify a sweep.

## 24. Standard-library boundary

The compiler knows bootstrap primitives, semantic operation identities,
hashwords, intrinsics, grammar, and the `coll` scaffolding surface (§8.10).
Everything else — regex, formatting, options/results, platform handles,
host-language types, and collection *policy* — belongs to stdlib, plugins, or
configuration.

The dividing line is **what the compiler matches**: the compiler never matches
on collection *type names*. `coll` is the one sanctioned compiler-owned
collection scaffold (keyword-based, §8.10): the compiler owns sequence
scaffolding — hidden length/capacity, `op Count`/`op At`, construction, and
the grow-on-full capacity strategy. Collection *policy* — hashing, load
factors, rehashing, occupancy — is type-specific and stays in stdlib; the
`coll` surface hands the author the `op Grow`/`op Shrink` hooks and the
capacity intrinsics, never a hash-aware default.

Examples:

- Regex is implemented through `regex!(#r"...")` and plugins/stdlib, not a `/.../` lexer literal.
- Associative literals are type-directed and do not imply `HashMap`.
- Stack/queue conversions are type-defined.
- DOM handles and host ABI categories are GLUE configuration, not Rust type-name matches.
- A HashMap's load factor, occupancy, and rehash policy are stdlib logic, not
  compiler behavior; the compiler provides the `op Grow`/`op Shrink` hooks and
  `Capacity#`/`Resize#`/`EnsureCap#`/`TrimCap#`, never a hash-aware default.

## 25. Implementation staging

This specification supersedes active contradictory syntax documentation. Implementation must proceed through explicit migration phases.

Until a normative feature is implemented, the compiler must:

- reject it with a precise staged-feature diagnostic; or
- continue accepting only already-conforming subsets.

It must not retain removed aliases in the normal parser merely for compatibility. Briev is pre-adoption; active repository source is rewritten directly to canonical syntax.

No compatibility parser or `briev migrate` tool is part of this migration. The canonical parser accepts only this specification.

The implementation plan following this specification defines parser, AST, analysis, interpreter, backend, stdlib, tooling, documentation, and verification order.

### Indexed mutation capability (2026-11-03)

For a collection with a declared `op SetAt(i: Int, value: T) -> Void`,
`c[i] = value` dispatches that operation. `coll` scaffolds `SetAt` from its
sequence storage, alongside `At`. Scaffolded writes require an existing index
(0 <= i < Count); invalid indices trap and assignment never grows the sequence.
The operation is explicit and type-independent. It can also be invoked as the
declared member `c.SetAt(i, value)`. Pointer and array indexed assignment retain
their storage semantics.
