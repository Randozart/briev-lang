---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T12:30:30+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "4f5fc98da15e367d430aa5d7e437d6cfe913c896"
supersedes: []
superseded_by: []
related: ["2026-12-28-104630-hir-alias-provenance.md"]
---

# hir-pointee-writes

## Purpose

Preserve address exposure across reassignment and joins. Prove which arguments direct pointer writes can affect.

## Approach and alternatives

Use declaration identity for exposed storage and relative pointee effects for direct pointer parameters. Keep uncertain calls conservative. Reject narrowing if rebinding, unknown calls, recursion or a backedge can leave stale ranges.

Keep the public unknown write for LLVM and loop consumers. Internally distinguish a formal pointee from a formal binding. Blind substitution through a global pointer would credit the binding with a write to unrelated memory.

## Scope and documentation

Update src/hir/fact_layer.rs with rationale, the HIR authority guide, roadmap and BUGS.md. Preserve SPEC semantics and backend effect contracts. No performance claim. Private logs use the prov prefix in the wave cache.

## Verification

- Red/green HIR controls, normalized Praetor comparison, build, quick, complementary conformance, full workspace, native pointer probe and offline links.

## Results and evidence

Both initial HIR regressions failed. An address taken before a literal overwrite lost its escape, and a direct pointer store lost the range of an untouched integer in a reordered call. DeepSeek V4.1 Flash proposed separate formal pointee effects, declaration-based exposure, regression shapes and a shared-target control. Integration keeps those effects private to value invalidation and checks rebinding after unioning call edges. The first 28 fact tests passed before adding the shared-target case.

The scalar address probe constructs HIR after parsing and annotation. The checked compiler inferred a const pointer for the local scalar, so this is not evidence of a native miscompile. The native control uses a mutable pointer to an array element. It passes 42 through a reordered call, writes that element and sums it with the original integer. The pre-change debug binary printed 84 after Clang O3 linking. Require the same output after rebuilding. No claim about runtime speed or unrestricted pointee resolution.

See [HIR authority](../architecture/hir-authority.md#reactor-identities-and-memory-effects) and [roadmap](../ROADMAP.md). Final commands are cargo build, the repository quick and full gates, the complementary nextest conformance selection, Praetor over src/hir against 149 existing diagnostics, offline link checks and the native control. Full logs stay outside the checkout.

## Change history

- 2026-12-28T12:30:30+01:00 — Plan created before implementation.
