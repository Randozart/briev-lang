---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T13:28:57+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "ad71a39bbf95fe2786c437c4e76ec80e7874daf3"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-113254-portable-language-stages.md"]
---

# portable-only-hir-callables

## Purpose

Retire pass-specific plugin milestones and resume H1 at pointer summary identity.

## Approach and alternatives

Move generators and edit controls to Typed. Remove later mutation, keep independent BEAST observations, reject retired spellings. Key pointer summaries by arity, conservatively union ambiguous declarations. Falsify with a stale guard, dropped bridge output or a hidden pointer escape.

- Compatibility hooks perpetuate late invalidation and expose pass structure. Reusing an HIR across edits could hide invalidations.

## Scope and documentation

Parser, frontend, driver, native stage adapters, authored plugins, pointer safety and tests. Preserve rationale for proof invalidation. Update SPEC, roadmap, architecture, syntax grammar and bug ledger.

## Verification

- Baseline red controls, plugin and pointer probes, bridge output, Praetor deltas, build, quick, conformance, full, links. Logs ~/.cache/briev-resume-1000-ad71a39bb.

## Results and evidence

The baseline accepted an inline PreLex block without executing it. Both
the parser and installed-plugin discovery now reject retired stages. The
first migration passed 28 lifecycle and 36 pointer tests. A direct build
of the bridge published both exported wrappers. The glue protocol parity
test passed separately. DeepSeek V4.1 Flash proposed the test migration
and the declaration-order probes. The integrated tests keep registration
at Parsed, since Source cannot schedule a file from inside its own unit.

An isolated pointer-pass probe missed a borrowed local when a scalar
declaration followed the pointer declaration. The complete compiler
rejected the pointer annotation for an independent type mismatch but
accepted the same call with an integer annotation. The latter now reports
the dangling address. Keep all compatible candidates until the resolver
supplies exact declaration identities. The pre-guard ID supply and callable
are scoped to that check. No identity reuse across transformations or new
call-site disjointness permission is implied.

This supersedes the compatibility decision in the
[initial profile](2026-12-29-113254-portable-language-stages.md). Removing
the old callbacks also removes repeated post-edit validation and guard
deferral. All safety obligations run after the last editable milestone.
Final checks use a frozen file list and a private run register to preserve
the user's independent edits.

## Change history

- 2026-12-29T13:28:57+01:00 — Plan created before implementation.
- 2026-12-29T13:56:00+01:00 — The first quick gate passed. Conformance rejected
  proto_bridge, generator and test_bridge because Typed ran their disk
  requests during check. A regression reproduced the permission failure.
  Separate publication policy from milestone reachability. Validate the
  output expressions under the caller's permissions and discard physical
  output in check. Recheck all three sources through the sweep, plus the
  denied read, malformed content and build publication cases.
- 2026-12-29T13:57:05+01:00 — The next sweep left only proto_bridge. Its shell
  command tried to compile a file before publication. Move native linking
  to a Make target after publication and exercise both exported operations.
  Keep the shell sandbox intact.
- 2026-12-29T13:57:43+01:00 — All 29 plugin tests passed including denied nested read.
  The original protocol generator attempted to open its own executable
  as a shared library. The new `make -C benchmarks/bridge protocol`
  target links the shim to the exported Briev functions in a shared
  library. With the debug compiler, add 20 22, neg 5 and an unknown
  operation produced 42, -5 and -1. No Rust changes after the build.
