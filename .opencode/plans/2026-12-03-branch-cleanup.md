# Branch Cleanup 2026-12-03

## Experiment branches rejected (deleted 2026-12-03)

### `experiment/nested-b3-hoist` (commit `2805db650`)
**What it did:** Explored nested enum layouts over hoisted sret — testing whether a
nested inline enum payload could be passed through a hoisted sret call without
re-materializing the payload.
**Why rejected:** The approach required a new sret-passthrough path in the
emitter that conflicted with the existing `inline_field_handle` mechanism. The
nested enum layout was already handled by the general `resolve_struct_mono`
path (landed in #196, `d47e97859`), making the experiment redundant.

### `experiment/nested-enum-b3` (commit `9a922d045`)
**What it did:** Explored nested inline layout and sret passthrough for enums
with inline payloads — a specific layout strategy for `struct X { e: E }`
where `E` is an inline enum.
**Why rejected:** The general struct layout machinery (field offset resolution
via `lookup_field_offset` + `inline_struct_bytes`) already handles nested
inline enums correctly. The experiment's specialized path was not needed.

### `experiment/nested-sret` (commit `2ed66530c`)
**What it did:** Tested sret passthrough for nested struct values — whether a
struct returned via sret could be forwarded without a copy when the caller
immediately destructures it.
**Why rejected:** The sret forwarding optimization was superseded by the
`inline_field_handle` mechanism (issues #191–#195, landed `57c1ac332`), which
handles struct value representation at the boxed-word level without needing
sret forwarding.

### `experiment/effect-state-carry` (commits `67973adc5`, `3c1611d27`)
**What it did:** Carried effect state through direct loops — an experiment to
see if loop-carried effect facts could improve the proof engine's handling of
stateful defns in loop bodies.
**Why rejected:** The approach required changes to the proof engine's
`SymbolicState` that conflicted with the existing field-assignment tracking
(landed `c732c0b02`). The general proof machinery already handles loop-carried
state correctly; the experiment's specialized carry was not needed.

### `experiment/task-board-structured` (commit `67d140f77`)
**What it did:** WIP on structured task board rendering — an experiment in the
web/frontend layer for rendering task boards as structured data.
**Why rejected:** The web frontend layer was reworked in the `.rbv` view
compiler (universal chaining, `docs/architecture/universal-chaining.md`),
making the experiment's rendering approach obsolete.

### `experiment/struct-collection-each` (commit `948838f5e`)
**What it did:** Partial implementation of `b-each` for struct collections in
the web view compiler — iterating over a collection of structs and rendering
each struct's fields.
**Why rejected:** The `b-each` directive was generalized in the iterable
protocol rework (`docs/architecture/iterable-protocol.md`), which handles
struct collections through the general `Iterable` protocol rather than a
specialized `b-each` path.

### `feat/canonical-effect-abi` (commit `777dec047`)
**What it did:** Attempted a canonical EffectCtx ABI — a uniform representation
of effect contexts across all defns, with a diagnostic gate to enable it.
**Why rejected:** The commit explicitly documents the abandonment: "abandon
canonical EffectCtx branch with findings." The experiment showed that a
canonical ABI would require changes to the entire effect system (state
prefix, hidden `%state` argument, FFI calling convention) that were not
justified by the performance gains. The existing effect ABI (hidden `ptr
%state` + native widths) is sufficient.

## Merged local branches deleted (2026-12-03)

These branches were fully merged into `main` and had no active worktrees:

- `epoch-fix` — stage-C epoch fix (merged, reverted, re-landed)
- `feat/bad-dialect` — BAD dialect Phase 5 (merged)
- `feat/e14a-intent-synthesis` — E14A intent synthesis (merged)
- `feat/evented-net` — evented net (merged)
- `feat/net-socket-tcp` — TCP socket (merged)
- `feat/proof-result-cache` — SMT proof caching (merged)
- `feat/typed-hir` — typed HIR (merged)
- `followup-wave` — followup stages (merged)
- `land-161-pr162` — PR #161/#162 landing (merged)
- `land-wave-185` — PR #185 landing (merged)
- `pr161`, `pr162`, `pr163` — PR branches (merged)
- `pr199-land` — PR #199 landing (merged)
- `stage-c-reland` — stage-C re-land (merged)
- `wave6` — wave-6 (merged)

## Stale unmerged local branches deleted (2026-12-03)

These branches had commits ahead of main but were stale or superseded:

- `fix/aggregate-arg-handle-abi` — only merge commits (main already merged in)
- `backup/pre-a2-cleanup` — old backup branch
- `feat/counsel-seed-v2` — superseded by v3
- `feat/counsel-seed-v3` — superseded (counsel campaign moved to counsel-lab)
- `pr164` — PR #164 closed/superseded
- `review/network-framing` — only merge commits
- `stage-c-investigation` — investigation complete
- `feat/entry-convergence-fix` — single fix, already addressed in main
- `feat/net-server-lifecycle` — single feat, duplicate of pr128
- `pr128` — duplicate of net-server-lifecycle
- `fix/wasm-tuple-abi` — docs only
- `fix/webstack-opts-fields` — test fix, already in main

## Worktrees removed (2026-12-03)

- `/tmp/briev-llvm-integration.AL9NhZ` (branch `integration/llvm-182-181`)
- `/tmp/briev-network-pr-fixes.QMY6T6` (branch `review/network-framing`)

## Origin remote branches deleted (2026-12-03)

23 merged `origin/*` branches deleted (see list above).

## Kept (unmerged, active work)

- `feat/counsel-lab` (51 ahead) — active campaign
- `recovery-branch` (35 ahead) — width-first emission
- `feat/verify-mask-offset-kernel` (9 ahead) — CI + verify
- `fix/call-contract-fact-scope` (8 ahead) — active worktree
- `feat/counsel-merge-test` (7 ahead) — counsel merge test
- `h5-phase-c4` (6 ahead) — HIR emit audit
- `feat/counsel-expand` (5 ahead) — counsel docs
