---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T00:22:20+01:00"
timezone: "Europe/Amsterdam"
status: "active"
baseline_commit: "f757fca508a2a9984d2b18de7d28bc59298d61d3"
supersedes: []
superseded_by: []
related: []
---

# full-hir-declaration-coverage

## Purpose

Make full semantic HIR the destination and reconcile declaration coverage inside expression blocks.

## Approach and alternatives

Compare conservative ownership keys with resolved use versions on the same lowered body. Preserve declaration slots and boxed unknowns. Keep early AST bridges until correspondence is proved.

- A global ID rewrite risks conflating unrelated revisions. Begin with missing declarations in one revision.

## Scope and documentation

Baseline f757fca50. Update roadmap, HIR authority, bug ledger, ownership traversal, comments and tests. No language, ABI or layout change.

## Verification

- Fail nested binding coverage on baseline. Require focused HIR, cargo build, quick, conformance, Praetor src/hir, offline links and diff checks. Run full before pushing.

## Results and evidence

The focused ownership selection passed all three tests after the change. Seven declaration keys now agree across both projections in the fully referenced fixture. The second fixture preserves all three declarations including the unused typed local. Cross-pass identity remains open.

## Change history

- 2026-12-29T00:22:20+01:00 — Plan created before implementation.

## Evidence behind the migration

The destination is [full semantic HIR](../architecture/hir-authority.md#full-hir-migration).
Keep completeness, authority and retirement of competing paths separately
visible in the [roadmap](../ROADMAP.md#ii-authoritative-semantic-hir).

At the baseline, [standalone lowering](../../src/hir/lower.rs) starts a new
ID supply. The same number in two programs does not identify a shared
declaration. Within a program, [ownership](../../src/hir/ownership.rs)
already has structured declaration keys. A generation in the
[fact layer](../../src/hir/fact_layer.rs) adds the current value. The
declaration must still exist if unused or if its value is unknown.
Preserve existing comments on conservative decisions and update the
skeleton descriptions as these projections gain consumers.

The [type checker](../../src/typechecker/mod.rs) runs pointer checks before
returning checked guards. Both the [pipeline](../../src/pipeline.rs)
and [library export](../../src/library.rs) reach this point. The direct
library path returns typed items and a universe without constructing a
CheckedProgram here. Guard lowering and edited revisions make a final-only
pointer diagnostic unsafe to assume equivalent. Start with a per-owner
correspondence at the checked revision. Test rejected inputs separately
where final HIR cannot exist. Never infer equivalence by traversal order,
source span, spelling or numerical ID equality across independent lowerings.

## Research and alternatives

* Rust 1.88 separates [owner and local identity](https://github.com/rust-lang/rust/blob/1.88.0/compiler/rustc_hir/src/hir_id.rs#L70-L88)
  and records a [lowering map](https://github.com/rust-lang/rust/blob/1.88.0/compiler/rustc_ast_lowering/src/lib.rs#L127-L139).
  Adapt explicit correspondence only where a common checked owner is unavailable.
* LLVM's [dependent analysis invalidation](https://github.com/llvm/llvm-project/blob/llvmorg-20.1.0/llvm/include/llvm/IR/PassManager.h#L283-L304)
  and Blood's [cold oracle](https://github.com/anomalyco/blood/blob/ba9c35bb9e3e3d6dbcdc4bcb030f88851f117a48/compiler/drive/build/incremental_diff_tests.blood#L595-L610)
  inform the separate reuse investigation. Require fresh agreement after a
  provider appears, callee effects change under an unchanged signature,
  recursive edges change, or a broken edit is repaired. Keep the
  [persistent proof boundary](../architecture/incremental-compilation.md#persistent-proof-boundary--27-december-2026).
* Retain the [four-language review](../architecture/optimization-prior-art.md)
  for independent checks, value-based loop reasoning, legality before
  profitability and guarded lookup. No upstream code or dependencies added.

## Independent experiments

1. Compare exact structured keys on a fully referenced callable. Require a
   positive binding count. Separately check unused declarations, statement
   arms, nested blocks and conservative ownership. A versioned use without
   its declaration refutes completeness. Key set equality alone cannot
   detect two uses exchanged between live bindings.
2. Before retiring the occurrence bridge, compare each source use to its
   checked declaration. Force a swap between visible binders and drop a
   mapping. Both must fail. Include loop bounds, initializers, transformed
   guards, shadowing, generated occurrences and negative escape cases.
3. Separately count lazy body lowerings and measure per-owner graph setup
   against propagation. Reclamation already shares body payloads. Do not
   assume a graph clone duplicates statements. Follow the [previous
   comparisons](2026-12-27-215124-reusable-evidence-and-worktree-lifecycle.md).
   Reject reuse if validation erases savings, cold results differ, memory
   grows without bound or a representative workload regresses. No speed
   claim or optimization change in this declaration work.
4. Keep target qualification independent. CPU fallback cannot certify GPU
   execution. Keep contract delimiter work separate from identity changes.

- 2026-12-29T00:27:42+01:00 — At f757fca50, expression uses resolved seven distinct keys while ownership listed only three. Two DeepSeek V4.1 Flash briefs proposed the callable walk and independent key-set checks. Keep statement recursion separate from expression discovery. Verify unused binders independently. Evidence logs are kept outside the checkout under briev-hir.E9xi6Z4n.
