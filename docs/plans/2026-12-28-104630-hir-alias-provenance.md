---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T10:46:30+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "56f6a5d918e50e88fa28741e8ddac4c36fa91db2"
supersedes: []
superseded_by: []
related: ["2026-12-28-085350-semantic-transparency-wave.md"]
---

# hir-alias-provenance

## Purpose

H1–H3. Distinguish declaration reads from access through addresses, and test callee substitution on 56f6a5d91.

## Approach and alternatives

Audit HIR fact_layer and LLVM consumers, reproduce with focused negative and positive controls. Preserve conservative invalidation where precise provenance is absent. Reject a design if reassignment or aliasing can leave stale ranges, or if clean forwarding loses its known binding. Update architecture, bug ledger and roadmap without changing language or layout contracts.

Retain foreign parameter identities for LLVM attribute decisions. Separate an indirect read from the pointer binding. Avoid treating every array as a pointer, which would discard precise global array writes. Validate counter guard and update reads against assignment identities.

## Scope and documentation

Update src/hir/fact_layer.rs and its rationale comments, BUGS.md, docs/ROADMAP.md and docs/architecture/hir-authority.md. Keep the existing global generation and conservative consumer contracts.

## Verification

- Focused mutation, cargo build, quick, complementary conformance, Praetor baseline comparison, IR and workspace gates. Keep evidence in private cache.

## Results and evidence

On the original producer the two focused regressions both failed. The read set for `*q` held just parameter zero, and the guard's count use had no version. The first corrected run passed 25 fact-layer tests. The mutation test starts from a proven loop and independently deletes and swaps the identities of the two guard operands, update read and target. All eight corruptions must defeat the fact.

No read substitution is licensed by argument spelling. A reassigned pointer can reach a global even when the original argument came from the caller. Keep the foreign read plus actual and unresolved reads. No new purity or layout rule. See [authority](../architecture/hir-authority.md#reactor-identities-and-memory-effects) and [roadmap](../ROADMAP.md).

Final evidence stays in the private wave directory under the alias prefix. Run `cargo build`, `bash scripts/gate.sh quick`, the AGENTS complementary conformance selection, `bash scripts/gate.sh full`, `praetor validate --warn --target src/hir` against the 149-diagnostic baseline, the pointer LLVM probe, local links and roadmap consistency. The baseline debug compiler already emitted memory(readwrite) for the probe. Do not claim a changed LLVM attribute without evidence.

## Change history

- 2026-12-28T10:46:30+01:00 — Plan created before implementation.
