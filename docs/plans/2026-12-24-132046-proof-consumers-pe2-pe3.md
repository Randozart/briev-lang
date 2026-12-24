# PE-2 + PE-3 — Alias/effects consumer and canonical loop/accel CPU lowering

- Created: 2026-12-24T13:20:46+01:00 (Europe/Amsterdam)
- Baseline: `99bb10a8777d867234c80796a9887ad686a1d091` (`main`, synced with `origin/main`)
- Related: [PE-1 plan](2026-12-24-120056-hir-fact-layer-pe1.md), [proof-efficiency programme](2026-12-24-102621-proof-efficiency-programme.md), [inventory](../architecture/proof-efficiency-inventory.md)

## Purpose

Turn the PE-1 producer into two default-on consumers with observable, measured
effects:

1. **PE-2** — use settled alias/effect facts to give LLVM a sound, narrower
   callable memory contract and then use that contract to reduce redundant
   state traffic;
2. **PE-3** — make the canonical loop fact the shared lowering input and make
   the accel CPU lane execute the whole work-item map as one counted loop,
   with lane-aware claims and twin-output checks.

No benchmark names, type names, or shape-specific shortcuts. No new speed
keywords. Every fact-derived claim must have a positive floor and a
forced-failure control.

## Shared pre-step — census baseline

Run the PE-0 census with the PE-1 fact audit enabled on the representative
corpus and record the baseline in the PE-2/PE-3 change log. Keep raw output
outside the checkout. The baseline must include `consumed`, `missing_fact`,
`proven_unconsumed`, and the loop/effects family counts so the consumer delta
is attributable.

## PE-2 — Alias/effects consumer

### Scope

- Build the revision-bound `HirFactLayer` once from the final HIR in
  `AnalysisResults`; do not rebuild per function or per call site.
- Add a consumer-facing query that resolves a top-level callable by its
  stable `DefId` and returns its `EffectSummary` status. Names are used only
  to map the AST emitter back to the HIR identity, never as fact keys.
- **First emitter consumer (default on):** use a proven `EffectSummary` to
  select a read-only LLVM memory attribute for a defn when all of these hold:
  - no writes, no observable effects, no unknown effect sites;
  - no reads outside the function's pointer/parameter arguments;
  - no `may_escape`;
  - existing trap/raw-memory/exit guards are clear.
  Otherwise retain the existing `#8`/`#13`/`#15` behaviour. Add a dedicated
  attribute group rather than weakening an existing group.
- Record the fact consumption in the proof census with the canonical `FactId`
  token; do not count an attribute choice as consumed when the fact is
  `Unknown` or `Defeated`.
- **Second consumer (same workstream if the first gate passes):** preserve a
  state-field load across a direct call only when the callee's proven effect
  summary cannot read/write/escape that field or unknown memory; invalidate
  on any may-write, unknown call, `vol`, atomic, or raw pointer escape.
- Forced failures: change the callee body to (a) write the field, (b) call an
  unknown function, or (c) read a global; the narrowed attribute/load reuse
  must disappear and the old conservative emission must return.

### Verification

- Synthetic fixtures with generic names: read-only defn, writing defn,
  unknown-call defn, global-reading defn, `vol`/raw-memory defn, and a caller
  with repeated state loads around them.
- IR assertions: read-only proven defn gets the new narrower memory attribute;
  unsafe controls keep the old attribute. Where load reuse lands, assert the
  LLVM IR/asm actually has fewer loads with the exact benchmark link flags
  from AGENTS (not `llc` alone).
- Interpreter/native output equality; forced-failure variants; census consumed
  count and `missing_fact` reason under the guarded path.
- Baseline A/B on `../briev-compiler-baseline`; unrelated rows must not
  regress outside noise. Compile-time cost of building the fact layer once is
  recorded.

## PE-3 — Canonical loop descriptor and accel CPU lowering

### Scope

- Expose the settled loop fact as the canonical descriptor view used by the
  loop consumers, preserving `LoopShape` as the parity control until all
  consumers migrate.
- Make the accel CPU lane in `@txn_<name>` run the whole work-item map as a
  counted loop:
  - obtain the work-item count from the existing shape/descriptor;
  - reset/iterate the work-item counter until it reaches the bound;
  - call the single-item `@txn_<name>_cpu` body inside that loop;
  - fast-forward/leave the counter at the bound so the reactor exit contract
    is unchanged;
  - hoist the resident invalidation to once after the batch;
  - keep GPU dispatch semantics unchanged.
- If the loop fact is `Defeated` or `Unknown`, keep the conservative
  single-item CPU lane rather than emitting a counted loop. Record the
  defeated term in census.
- Countdown-loop eligibility consumes the same descriptor (or a parity-gated
  view of it), so a loop lowering decision cannot silently disagree between
  the two lanes.
- Lane-aware claim gate: the IR gate must distinguish CPU and GPU lanes; a
  claim that is only true on one lane must name that lane.
- Preserve exact FP order; no reassociation without an `approx` licence.

### Verification

- Accel fixture plus the identical source without `accel`; compare outputs at
  multiple `(BOUND, BODYCOUNT)` geometries including zero and non-multiple
  bounds.
- IR assertions: CPU lane contains the counted loop, no per-item
  `briev_accel_invalidate_resident` (one batch invalidation), and the GPU
  lane still dispatches once. Forced failure removing the loop fact or
  setting it `Defeated` must revert to the single-item CPU path.
- Existing loop-shape/countdown/vector/SLP/tail tests with positive floors;
  census `PROVEN_UNCONSUMED` for the accel CPU site becomes `CONSUMED`.
- Canonical determinism and compile-time budget checks.

## Ordering and delegation

1. Commit this plan.
2. Start one isolated implementation workstream for PE-2 and one for PE-3,
   with DeepSeek 4.1 Flash agents where available; keep the shared main
   checkout clean.
3. Each workstream commits its code and tests separately; integrate one at a
   time, resolve conflicts, then run quick/full gates and the exact benchmark
   IR A/B checks.
4. Record actual commits, census deltas, IR evidence, and any deferred slice
   in this plan's change history.

## Affected contracts/docs

- `src/hir/fact_layer.rs`, `src/hir/facts.rs`, `src/backend/mod.rs`,
  `src/backend/llvm/mod.rs`, `src/backend/llvm/emit_toplevel.rs`,
  `src/backend/llvm/loop_engine/**`, `src/backend/llvm/tests.rs`.
- `docs/architecture/backend-contracts.md`: memory-attribute and accel CPU
  lane contracts.
- `docs/architecture/proof-efficiency-inventory.md` and the programme plan:
  PE-2/PE-3 status and evidence.
- No user-facing syntax change.

## Change history

- 2026-12-24T13:20:46+01:00 — Plan created from PE-1 completion and baseline `99bb10a87`.

## PE-2 workstream amendment — 2026-12-24T13:41:00+01:00

- **Workstream / branch:** `pe2-alias-effects`, isolated worktree
  `../briev-pe2`; baseline `951723dab` (PE-2/PE-3 plan commit).
- **Purpose (hypothesis):** a settled `EffectSummary` is a sound, narrower
  LLVM memory contract for a unique top-level defn. Proving no writes,
  observable effects, unknown sites, may-escape or non-parameter reads lets
  the emitter choose a new `memory(argmem: read)` group instead of the
  existing `memory(argmem: readwrite)` group. This is expected to expose
  load CSE/hoisting across direct calls in the linked binary.
- **Scope:** `src/hir/fact_layer.rs` (contract-expression effects and explicit
  volatile/atomic defeat), `src/hir/facts.rs` / `src/hir/mod.rs` (fact-layer
  query surface), `src/backend/mod.rs` (one revision-bound layer in
  `AnalysisResults`), `src/backend/llvm/{context,mod,emit_toplevel}.rs`
  (attribute #16, name→DefId mapping, consumption census), tests and
  `docs/architecture/backend-contracts.md`.
- **Approach:** build `HirFactLayer` once from the final HIR; map emitter
  names to unique top-level `DefId`s (names never become fact keys); query
  `effects_for_callable(def_id)`; select #16 only through the consumer’s
  explicit eligibility predicate. A missing, unknown or defeated fact keeps
  #8/#13/#15 unchanged. Contract expressions are part of the callee’s real
  IR effects, so the PE-1 producer must include them; `vol`/atomic accesses
  are explicitly defected rather than assumed harmless.
- **Second consumer (after the first gate passes):** a scalar state-field
  load cache that survives only direct calls whose settled summary proves no
  read/write/escape of that field and no unknown/pointer-argument memory
  effect. It is cleared at function/block boundaries, every non-state store,
  unknown/intrinsic/raw call, `vol`/atomic access, and any control-flow
  merge. The field identity is the HIR global `NodeId`, never a field name.
- **Alternatives rejected:** (1) matching function names/known helpers —
  violates Rule 15; (2) relying only on LLVM auto-inference — insufficient
  for a callee that provably writes one unrelated field; (3) a whole-program
  alias pass now — broader than the measured PE-2 slice.
- **Falsifiers / verification:** forced controls must flip #16 back to #8:
  callee writes a field, calls an unknown function, reads a global, uses
  `vol`/atomic/raw memory, or has a postcondition with an external effect.
  Fixtures use generic names and declare generic types only where syntax
  needs them; assert IR attribute groups and the exact linked-binary load
  count (`-O3 -flto -march=native -ffp-contract=off -fdata-sections
  -ffunction-sections -Wl,--gc-sections`). Run quick gate, conformance
  selection, praetor validate, determinism and baseline A/B.
- **Docs/contracts:** update `docs/architecture/backend-contracts.md` and
  `docs/architecture/proof-efficiency-inventory.md` in the same commit as
  the implementation.
