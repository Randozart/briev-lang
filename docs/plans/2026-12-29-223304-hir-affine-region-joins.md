---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T22:33:04+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "c467a10aa0b279db6002b338b4aa911d474a6a99"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-183252-hir-authority-and-native-qualification.md"]
---

# hir-affine-region-joins

## Purpose

Move affine regions onto HIR and stop carrying stale offsets across loop iterations. Integrate the graphics merge at c467a10aa.

## Approach and alternatives

Share prepared callable identities and lexical write sites, lower guards separately. Reject false disjointness and preserve precision under shadowing.

- A name-only rescan loses precision on shadowing and can miss later iterations. A stale range or a lost known-disjoint control falsifies the migration.

## Scope and documentation

Change array_regions, resource_effects and pointer preparation. Preserve affine collapse and context caching rationale. Update BUGS, HIR architecture and ROADMAP. No syntax or layout change.

## Verification

- Red controls then pointer and region tests, build, quick, conformance, full, Praetor delta, offline links, compare release benchmark IR. Logs in ~/.cache/briev-region-c467a10aa.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-29T22:33:04+01:00 — Plan created before implementation.

## 29 December implementation

DeepSeek Flash independently examined joins and conversion semantics.
Use its proposal to invalidate loop-carried offsets before entry, with
existing HIR keys in place of another lexical resolver. The free Agnes
review reached its output limit and timed out on retry.

The baseline reported only index zero for a two-trip loop that rebinds
a pointer to index two after the first store. It discarded an outer
offset when the assignment targeted a shadow and treated a narrowing
cast of 256 as an exact index of 256. See the [regressions](../../tests/pointer_slice_mutation.rs).
These are analysis probes. They do not assert that every synthetic
fragment is an executable program.

The region evaluator consumes the same revision as the resource graph.
Standalone guards lower separately. Dynamic, ambiguous and variadic calls
cannot supply precise regions. Explicit casts require conversion evidence
before offsets can be reused. An unrepresentable signed coefficient
cannot supply a stride. The [architecture](../architecture/hir-authority.md)
records the remaining name-based environment and the cost of preparing
scalar forwarders. No persistent proof reuse or speedup is claimed.

Compare generated LLVM with the 42 stored module hashes from 4b7fc77be,
the last published main before graphics integration. This comparison
covers the combined changes. Rebuild the runtime suite in an isolated
directory and keep timing provisional when running concurrent tests.

### 22:59 validation amendment

The first quick run failed test_both_async_is_classified. Preparing all
free bodies exposed a false opaque-pointer effect for bare scalar
assignments in pre-check inputs. Classify a direct identifier by binding
storage and reserve opaque pointee diagnostics for indirect accesses.
Keep the original classification test and unknown-pointer controls.
Repeat the required gates and the release comparison at the new revision.
