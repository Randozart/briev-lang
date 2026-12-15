---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T15:09:21+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "a8b9e0d5490df162f3d8aabf392187f47804f007"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-144136-software-hold-after-typed-edits.md", "docs/plans/2026-12-15-115943-hir-authority-and-native-stability.md"]
---

# shared-hir-hold-input

## Purpose

Use one frontend HIR lowering per hold derivation, pair authored writer bodies by source origin, and share the post-check HIR audit and snapshot.

## Approach and alternatives

Collect top-level callable origins during normal HIR lowering without a name lookup. Use paired HIR bodies and transaction guards to derive software hold writes. Preserve compatibility for TestBlock and other AST forms absent from HIR. Project writes before the existing type and proof checks. Build a single post-check frontend HIR when diagnostics or snapshots request it; later mutable stages still require their own revision.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Baseline a8b9e0d54. Compare rejection and observables across build/check/test, startup and activation in both emitters, source-origin mapping, and unchanged IR for hold and no-hold fixtures. Run focused, quick, complementary conformance, build, Praetor, determinism and AST/HIR parity. Evidence /tmp/briev-shared-hir.dgEc1V.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-15T15:09:21+01:00 — Plan created before implementation.

## 2026-12-15 design decision

The local VITRIOL worker Lapis Occultus recommended pairing by item ordinal.
An ordinal is valid only within the program that produced it. A plugin that
inserts a declaration changes the following ordinals, so rebuild the pairing
on edited inputs. Never look up writers by name or retain a pairing past a
stage mutation.

Use the same HIR for laws, globals, writer bodies and entry guards. Record
source declaration spans where the parser supplies them and report the hold
declaration alongside a conflicting writer. AST-only forms keep local
lowering and safety coverage. A mismatch between an authored body and its
HIR projection is an internal error because partial projection can drop code.

Hold elaboration must precede entry and guard proofs. The existing AST checker
rewrites the projected program, and later plugins can mutate it again. The
post-check audit/snapshot therefore share one separate HIR revision on demand.
A single typed semantic program for interpretation and backend analysis
requires moving those consumers and their checks. Constructing it eagerly
for the existing AST consumers would add an unused full-program lowering.

Update the IR architecture guide and software hold commentary alongside
the code. The slice fails if an origin control cannot distinguish same-named
writers, a guarded path changes acceptance, an unsupported body loses AST
coverage, or the two native baselines drift.

## 2026-12-15 implementation record

Origin ranges are recorded on demand in the normal lowering loop. The
hold projection checks body lengths and uses the paired transaction guard.
Definitions retain their existing conservative entry facts. Test blocks,
fuzzed items, and standalone operator definitions still lower locally.
The origin control uses two declarations with the same name and different
bodies, plus an item that produces no callable. The diagnostic control
pins the original hold keyword at the start of its line.

Run the existing hold, plugin pipeline, and HIR snapshot suites, the
origin control in the compiler library suite, the quick gate and omitted
conformance sweep, a locked build, Praetor, and LLVM parity and determinism.
Compare release IR with hold and no-hold baselines under
/tmp/briev-shared-hir.dgEc1V. The Typed audit and Typed snapshot consume
the same HIR when enabled together.
