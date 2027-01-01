<!-- SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception -->
# BIRD — Briev Intermediate Representation Dialect

**Design proposal · 1 January 2027** · [Planning record](../plans/2027-01-01-030647-bird-lowering-dialect.md) · [Lowering roadmap](../ROADMAP.md#iii-compiler-structure-and-lowering)

BIRD would give Briev a common language for expressing computation after
semantic checking and before instruction selection. The long-term goal is
to make LLVM optional for qualified targets. The first experiment is much
smaller. Can two backends consume the same verified integer function,
produce the same observable results and explain their different choices?

At `c5fe21719` this is a proposal. There is no BIRD parser, compiler flag,
file extension or supported input format. The existing [LLVM backend](../../src/backend/llvm/mod.rs)
and [Briev Assembly backend](../../src/backend/bad/mod.rs) remain in place.

See [Writing BIRD](bird-syntax.md) for the proposed `defn` and `term`
syntax, parameterized blocks, arithmetic and effect contracts, and the
four inspection views. Its examples refine the early spelling below.

## Naming and scope

The [November decision](ir-layers-and-naming.md#4-bird-naming-decision)
reserved BIRD for round-trippable HIR. This proposal revises the intended
payload. A serialized HIR preserves source-level semantic structure.
BIRD would instead expose explicit control flow, value definitions and
effects after lowering. Several HIR constructs can yield the same BIRD
graph, so round-tripping BIRD promises no reconstruction of source or HIR.

Retain the earlier requirements for a versioned grammar, deterministic
round trips and a real consumer. Leave BEAST snapshots, live AST plugins,
`.beastpack`, `.bounty` and HIR dumps unchanged. Any distribution migration
or deprecation needs a separate compatibility decision. Adoption requires
an explicit decision on the change of scope before stabilizing the format.

## Proposed paths

```text
Checked Briev HIR ──┬── existing LLVM path (reference during migration)
                    └── BIRD ──┬── LLVM IR ── LLVM backend
                               └── virtual BAD ── target lowering ── machine code
                                       ▲
Handwritten .bad ── checked assembly ───┘
```

- **HIR owns meaning.** Resolve names, types, ownership, transactions,
  observable behavior and proof obligations there. BIRD consumes checked
  decisions. It must never rediscover them from source spellings.
- **BIRD owns computation.** Make data dependencies and legal transformations
  explicit. A backend can share constant folding, dead code elimination,
  value propagation and loop analysis without sharing a register model.
- **Virtual BAD owns instruction choices.** Accept typed operations,
  virtual operands and target constraints through an in-memory interface.
  Printed `.bad` is useful for inspection. Compiling through generated text
  would make correctness depend on naming and parser conventions.
- **Target lowering owns physical realization.** Select instructions, assign
  registers, insert spills, honor calling conventions and schedule legal
  sequences. Stack machines and SIMT targets need their own lowering rules.

Do not force handwritten assembly through an optimizer that could erase
register pins, flag dependencies, raw instructions or explicit target rows.
A direct HIR-to-BAD prototype is a useful comparison. Prefer that simpler
path if BIRD only copies HIR or duplicates the assembly representation
without enabling a shared optimization or an independent check.

## One computation, two decisions

Consider a function returning the low 32 bits of `(a + b) * 8`. The words
are unsigned and both operations wrap. The spelling below is illustrative.

```text
fn scale(%a: u32, %b: u32) -> u32 {
entry:
    %sum = add.wrap.u32 %a, %b
    %out = mul.wrap.u32 %sum, 8
    return %out
}
```

A legal candidate replaces the multiplication with a left shift by three.
Both yield 40 for inputs 2 and 3. Both yield 0 for 0xffffffff and 1.
For 0x20000000 and 0 they also yield 0. A checked multiplication would
have to report overflow on that last input. A plain shift would lose it.

BIRD can establish equivalence under the wrapping contract. Target selection
can then compare a shift, multiply or folded addressing mode against the
surrounding uses and register pressure. No universal speed ranking follows.
Record the chosen form, rejected alternatives and reason in the
[portability ledger](bad-portability-ledger.md). A user constraint must be
honored or diagnosed. An unspecified choice permits a cost-based decision.

## Minimum contract

| Area | Required invariant |
|---|---|
| Values | Typed SSA values have one definition. Uses are dominated by their definitions. Block parameters and incoming arguments agree in count and type. |
| Control flow | Every block ends in a terminator. Branches, calls, returns and traps have explicit successors or exit behavior. |
| Arithmetic | Width, extension, signed interpretation, overflow, division and out-of-range shift rules are explicit. Unsupported semantics stop lowering. |
| Memory | Carry address space, extent, alignment, provenance and access width. Order reads, writes, volatile accesses and atomics according to their effects. Unknown calls invalidate affected assumptions. |
| Observability | Preserve preconditions, traps, transaction commits, scheduling boundaries and externally visible effects. A discarded result alone cannot justify removing an operation. |
| Target constraints | Keep portable value identity separate from physical location. Preserve required pins, clobbers, ABI obligations and target-specific effects. |
| Provenance | Map each operation back to its source span, HIR identity and transformation history, including merged or removed operations. |

Start with pure functions. Add each effectful operation only after its
semantics, verifier and negative tests exist. The verifier runs after
lowering, after each transforming pass in qualification builds and on
deserialization. Reject unknown versions, malformed graphs and unsupported
operations with a location and reason.

### Proof transport

Use the [HIR fact layer](../../src/hir/fact_layer.rs) as the producer of
revision-bound evidence. Record the producing revision, value version,
premises, valid control-flow region and consumer. A rewrite must preserve
the mapping or invalidate the fact. A serialized claim cannot authorize
an optimization until independently checked against the receiving graph.

For example, a bounds check may disappear only if evidence covers the
actual index and the current extent on every incoming path. Introduce a
resize through an alias on one path. The verifier must reject reuse of
the earlier proof or keep the check. Apply the same discipline to
non-aliasing, lifetime, purity and vectorization decisions. An unknown
premise permits conservative code generation where the language allows it.

## Delivery sequence

Each milestone is proposed. The existing path stays available throughout.

| Step | Deliverable | Evidence required to advance |
|---|---|---|
| 1 | Specify a pure integer subset, typed blocks and verifier | Reject duplicate definitions, wrong widths, invalid joins and missing terminators. |
| 2 | Lower checked HIR and implement a small independent evaluator | Compare full-width results, branches and traps with Briev semantics over boundary and generated inputs. |
| 3 | Add deterministic text, parser and BIRD-to-LLVM emission | Parse and print to a stable fixed point. Verify LLVM IR and compare with the existing direct path. |
| 4 | Lower the same subset into virtual BAD | Trace each operation to its origin and explain target selection. Diagnose unsupported constraints. |
| 5 | Run a freestanding integer program without LLVM code generation | Check results with a native harness on x86-64 and emulation on AArch64 and RV64. Record any external assembler, linker and runtime dependencies. |
| 6 | Extend register allocation, spilling, calls and ABI support | Stress register pressure, nested calls, preserved registers, stack alignment and foreign-call boundaries. |
| 7 | Add memory, aggregates, floating point, SIMD and transactions incrementally | Test aliasing, masks, tails, ordering, rounding, traps and observable commits independently for each family. |
| 8 | Introduce proof-driven transformations | Corrupt premises and require refusal. Compare optimized and unoptimized behavior, compile time, code size and runtime. |
| 9 | Emit objects, relocations and debug information | Link mixed-language programs, inspect symbols and step through source mappings. |
| 10 | Qualify the standard library and representative applications | Record unsupported features, exact tool dependencies and per-target parity. Include AssemBLOCK as a downstream workload. |
| 11 | Offer LLVM-free builds on qualified targets | Rebuild from clean inputs without LLVM tools or libraries. Publish a support matrix and keep explicit fallback diagnostics. |

For every differential test compare outputs, memory effects and failure
behavior. A process exit code can conceal upper-bit differences. Resolve
disagreement against the language contract and an independent model.
Agreement with LLVM alone cannot establish correctness. Benchmark both
paths with identical inputs, target features and optimization settings.
Reconsider the extra layer if it loses evidence, creates another semantic
authority or adds measurable cost without a compensating benefit.

## AssemBLOCK inspection

Start with a read-only trace for the integer example. Selecting the MUL
block should highlight its source expression, BIRD value, legal alternatives,
selected BAD operation, physical operands and eventual bytes. Switching
targets should keep the selected computation in view. Show whether each
choice was required by the author, justified by a proof or selected by a
cost estimate. Explain why a checked multiply still needs an overflow test.

Later, let the user constrain a choice in an editable assembly copy and
recompile it. Preserve the original trace and compare results before
accepting the change. Keep predicted register use visibly separate from
observed compiler output. This would give the dialect a concrete consumer
without requiring a second compiler implementation in the editor.
