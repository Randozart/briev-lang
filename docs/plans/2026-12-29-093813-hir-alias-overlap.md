---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T09:38:13+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "4ea77833b1596295fcba78e4c392ef68066bcf63"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-070510-hir-pointer-origin-identity.md"]
---

# hir-alias-overlap

## Purpose

Resolve mutable writes and calls on the same HIR as pointer escapes at 4ea77833b.

## Approach and alternatives

Share one immutable body and binding resolution, retain offsets and parameter write summaries. Falsify with expired shadows that mask true overlaps or introduce false ones. Preserve rationale in modules and update HIR authority, roadmap and BUGS.

- Scope-restoring string maps would duplicate binding rules and still conflate declarations in the write census.

## Scope and documentation

Early pointer safety, independent lifetime and lowering assessment, native qualification. No syntax or runtime optimization.

## Verification

- Red/green pointer controls, native probes, build, Praetor directory deltas, quick, conformance and full before push. Evidence outside repository in ~/.cache/briev-overlap.*.

## Results and evidence

The baseline accepted overlapping writes and calls after expired guards and
lost a possible root on conditional reassignment. Further red controls caught
a match binding, helper return and typed integer round trip. The focused run
covered 32 pointer tests and six lifetime tests. Both native emitters and the
interpreter returned 37 for both outcomes of the new guarded pointer probe.
DeepSeek V4.1 Flash proposed the HIR port, tests and adversarial cases. The
integrated checker shares one lowering and declaration projection, unions roots
instead of collapsing rebindings and treats unresolved origins conservatively.

The remaining compiler-wide work requires an owner shared across phases.
The second lowering in escapes.rs is test-only. software_hold.rs lowers on
fallback when the caller provides no callable. The LLVM statement and loop
bridges still have standalone paths. Count these by owner and phase before
introducing a cache. Allocation lifetime already reuses unchanged evidence
between synchronous waves. Its diagnostic mode disables reuse, so compare
equal plans with and without reuse separately from measuring default costs.
No speedup or expanded reclamation permission is claimed here.

Full logs are local under `~/.cache/briev-overlap.lmOUg8kS`. Recheck the
focused tests, build, changed-directory Praetor baseline, offline links, quick,
conformance and full on the final tree. Direct gate records to the private
directory because the default register contains unrelated work.

## Change history

- 2026-12-29T09:38:13+01:00 — Plan created before implementation.
