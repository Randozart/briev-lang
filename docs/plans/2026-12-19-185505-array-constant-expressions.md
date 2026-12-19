---
schema: "codex-work-plan/v1"
created_at: "2026-12-19T18:55:05+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "f364562cda4e697ec7509e46e02f0bccabfab3ee"
supersedes: []
superseded_by: []
related: []
---

# array-constant-expressions

## Purpose

Resolve compile-time formulas in fixed containment for GitHub #317.

## Approach and alternatives

Use the shared expression parser and resolve dimensions in the frontend before consumers derive layouts. Confirm constant scope, generic-shadowing behavior and how overlapping return-type contracts are distinguished before selecting the normalization boundary. A change to an existing valid contract interpretation falsifies a grammar proposal unless approved as a language change.

- Greedy expression parsing would consume existing contracts. A whitespace distinction could preserve spaced contracts but would change adjacent contracts; type-directed disambiguation would require keeping bracket syntax unresolved through name and type resolution.

## Scope and documentation

Shared type grammar, constant resolution, SPEC §16.6 and compiler regression coverage. Baseline f364562cd: arithmetic in let and top-level const initializers and single-name dimensions already pass; Int[N * 2] fails; defn f(x: Int) -> Int[x * 2] { x } currently checks as a contract.

## Verification

- Pin positive and negative check cases, changed contracts and canonical dimensions in Typed HIR. Check interpreter/native parity and cross-target IR for fixed arrays and slices. Run formatting, quick plus conformance, cargo build, affected-directory Praetor and the full gate before pushing shared frontend changes.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

The native extent regression discriminates the baseline (`15, 1, 1`) from
the expected output (`15, 15, 5`). A second probe checks that a selectively
imported function retains a private dimension constant independently of a
same-named constant in the caller. The edit test exercises recomputation
when the named constant changes or is removed. See [BUGS.md](../../BUGS.md)
for the failure mechanism.

## Change history

- 2026-12-19T18:55:05+01:00 — Plan created before implementation.

- 2026-12-19T18:58:53+01:00 — Baseline probes: grouped return types and contract-first literal outputs check successfully. Even a compile-time constant in an ungrouped arithmetic bracket after an output is currently parsed as a contract. Recommend preserving those contracts and putting formula returns in the existing grouped type syntax. Separately, with native dynamic indexing, let values: Int[N] for const N: Int = 4 emits a four-element array and reads back index 3, while values::Length observes 1. Include literal/name/formula equality for observable length in the acceptance checks. DeepSeek V4.1 Flash proposed a shared frontend resolution boundary; retain Briev expression AST and signed arithmetic semantics instead of its suggested duplicate unsigned grammar. Check imported names before type registration and resolve before backend consumers calculate dimensions.

- 2026-12-19T19:07:07+01:00 — 2026-12-19 first implementation slice: normalize existing named dimensions before type registration. Keep the resolved size alongside its source name in the checked AST so a plugin edit can refresh the size instead of retaining a stale literal. Reuse the scope-aware import walk and existing checked integer folder. Update LLVM array, slice and length consumers to take the same resolved extent. Exercise literal, named and chained named extents and rebuild emitted IR using the normal CLI. DeepSeek V4.1 Flash supplied separate review briefs for the frontend boundary and formula/contract parser compatibility. Full formula grammar remains a subsequent slice.

- 2026-12-19T21:13:09+01:00 — Formula extents slice: parse bracket expressions with the shared expression parser in ordinary type positions while preserving ungrouped return brackets as contracts (grouped `-> (Int[N * 2])` carries formula array returns, including protocol categories). Resolve literal/named/arithmetic formulas through a scope-aware fixed-point constant pass before type registration; cycles and non-positive results stay unresolved and become diagnostics. Add `Dimension::Expression` with `extent`/`known_extent`, share the resolved count across LLVM, SPIR-V, CIRCT, VM, plugin, reflection, memory, and typechecker consumers, and resolve type-parameter formulas on substitution. Local fixed-vector list literals now fill their declared aggregate slot instead of hitting the bare-list codegen guard. Evidence: `tests/issue317_formula_extents.rs` (4 tests) passed including interpreter parity and HIR modes; parser suite 367 passed; `native_raw_access_and_arrays` 6 + `pointer_slice_mutation` 17 passed; `hir_coll_length_parity` 4 + `import_splice_closure` 3 passed.

- 2026-12-20T00:01:09+01:00 — Completed #317. Literal/named/formula extents now parse, resolve through the shared frontend fixed point, and are consumed through `Dimension::extent`/`known_extent` across LLVM, SPIR-V, CIRCT, VM, plugin, reflection and typechecker paths. Added native/interpreter/negative regressions; fixed wasm32 width fallback and local fixed-vector literal codegen exposed during integration. Evidence: `tests/issue317_formula_extents.rs` 4 passed, focused unit suites passed, conformance sweep passed, quick gate 4704/4704 passed, full gate 5342 passed / 22 skipped. Logs: `/tmp/briev-gate-quick-5.log`, `/tmp/briev-gate-full-final.log`, `/tmp/briev-conformance-final.log`.
