# Resumption research — post-handoff state and recommended next steps

**2026-12-01.** Research-only note (no source changes). Source: the Codex
handoff `~/.codex/project-resumption/4ac81177…/…-handoff.md`, verified against
the live tree. Companion canonical plans:
`docs/plans/2026-11-30-233021-plugin-scheduler-ownership.md`,
`docs/plans/2026-11-30-222409-qualify-metropolitan-wasm-generator.md`,
`docs/plans/2026-11-16-ffi-contract-and-metaprogramming.md`.

## 0. Repo state (verified)

- Working tree: `main`, **clean** except `fuzz/Cargo.lock` (mtime-only noise).
- Local HEAD `aa5ed14c0` (scheduler ownership) + parent `3c0aeb0e5` (WASM
  qualification) — **ahead of `origin/main` by 2**; remote tip is `db21183a5`
  (the handoff's claimed remote state, confirmed). **The two local commits are
  unpushed** — publishing them is a prerequisite before anything else
  (other agent sessions share this remote; push via temp branch +
  `git push origin HEAD:main` per project convention, after `git fetch`).
- Handoff claims cross-checked:
  - `check_types` is at `src/compile.rs:614`; AST hooks at `run_ast` lines 422
    (Parsed), 511 (Resolved), 778 (Typed), 859 (Normalized), 1059 (Verified),
    1112 (Allocated), 1152 (Provenanced) — matches
    `docs/plans/2026-11-16-ffi-contract-and-metaprogramming.md` §2.1.
  - `evaluate_stage_block` (`src/macros/eval.rs:143`) snapshots program+VFS+
    tainted indices and rolls back on error — the transaction covers AST and
    VFS, **not physical disk**.
  - `FileWrite$` (`src/macros/eval.rs:1361`) with `persist: true` writes to
    physical disk **immediately** — confirmed the handoff's scratch finding.
  - `lib/ffi/gen_protocol.bv` is malformed — **confirmed**, and worse than
    "missing header": it is *orphaned* (see §3).
  - `tests/wasm_ffi_bridge.sh` exists and already asserts artifacts
    (`test -s ffi-out/wasm/bridge.mjs` etc.) — the wasm bridge test meets the
    "require an artifact assertion in every generator test" bar; other
    generators do not.

## 1. Resume item 1 — late-phase edit validation (the critical-path item)

The scheduler plan's hardening step 2: "Define what each phase can edit and
which compiler facts an edit invalidates… route early generated declarations
through normal checks; for later stages, prefer read-only access and admit
mutations through checks covering the affected type, layout, proof and ABI
obligations. Include a negative control for an edit that would leave stale
facts."

What the code currently says:

- The **only** typecheck in the build path is `check_types` at
  `src/compile.rs:614`, after the `Resolved` hook (line 511) but before the
  `Typed` hook (line 778). Anything a `$(Typed)…$(Provenanced)` stage block
  synthesises is **never typechecked** — FFI contract plan G2
  (`2026-11-16-ffi-contract…md` §3). Generated items are already identifiable
  (tainted indices, `src/macros/eval.rs:199-210`, expansion traces), so the
  FFI plan's §5.1 option (b) — *refuse `proto`/`TypeDef`/`frgn` synthesis at
  `Typed`+* — is mechanically enforceable today with no second typecheck pass.
- **Inventory of mutating intrinsics** (needed before the plan, per the
  handoff): `Insert$` (AST splice), `Set$`, `Delete$`, `Quote$` (string →
  `TopLevel`), `InjectTypeLayout$` (universe facts), `FileWrite$` (VFS or
  disk), `FileRead$`, and scheduling calls (`Stage$.Insert$`, `Stage$.Disable$`).
  All run at every stage; none currently consult the stage when deciding what
  it may touch. `src/plugin/mod.rs` holds the capability sandbox
  (`Sandbox`, `Capability::DiskRead/DiskWrite`) but no *stage-scoped*
  capabilities.
- The mutation paths to trace through `src/macros/actions.rs` + `eval.rs`:
  `Insert$` at a specific index is tracked separately from appended items
  (`src/macros/eval.rs:190-210`); `Quote$` spans and lockfile entries carry
  provenance (`2026-11-16-ffi-contract…md` §2.2). The plan must map: each
  mutating intrinsic × stage → which downstream facts go stale (type facts,
  layout/universe facts, proof obligations from `verify_bodies` at
  `compile.rs:~838`, ABI facts consumed by `frgn_dispatch` at
  `compile.rs:1026` and HIR lowering).
- **Negative control design** (what the plan must pin): a `$(Verified)` block
  that inserts a malformed declaration must be *rejected by the compiler*,
  not silently emitted. Positive control: a `$(Resolved)` block whose generated
  declaration reaches `check_types` and normal checking. The FFI plan's S0
  spike (byte-identical IR vs hand-written `c.bv`) is the natural positive
  experiment; the S5 stage guard is the negative one.
- Decision the handoff asks for — **read-only late phases vs checked edit
  path**: the evidence favours the FFI plan's (b): read-only `Typed`+ for
  declaration synthesis, with the single exception of body-bearing generated
  `defn`s (admitted at `Typed`, gated by the existing `verify_bodies` pass).
  A "checked edit path" (re-run `check_types` after late hooks) is a second
  typecheck pass with its own staleness problems (facts computed between
  hooks — normalizer, proofs — are not re-derived for late-inserted items);
  the plan should record that alternative and why it loses.

**Recommendation: this is next.** It is the gate for everything else: FFI
generation quality (item 3) and artifact publication (item 2) both need the
stage rules to exist before they can rely on them.

## 2. Resume item 2 — artifact publication after success

Current semantics (`src/macros/eval.rs:143-168`, `:1361-1395`):

- Per-block rollback covers `program`, `pm.vfs`, `pm.tainted_indices`.
- `FileWrite$(path, content, true)` bypasses the VFS and hits disk
  immediately; a later failing statement in the same block leaves the file on
  disk (the handoff's scratch marker test confirms survival across a
  deliberate plugin failure).
- `$(Normalized @ highest)` blocks in `lib/ffi/*.bv` all use
  `FileWrite$(..., true)` — i.e. **every shipped generator publishes outside
  the transaction**.

Design constraints for the fix (from the scheduler plan's hardening step 3):
failed builds must preserve earlier successful artifacts; retries and
conflicting writes must behave deterministically. Natural shape:

- Stage artifacts into the VFS during the block; **publish to disk only when
  the whole stage (or the whole build) succeeds**. This unifies asset
  publication with the existing sandbox capability (`DiskWrite`) and removes
  the immediate-disk special case from `FileWrite$`.
- Tests to pin: failed build leaves earlier artifacts intact; a retry after
  failure re-publishes the same bytes (idempotence); two plugins writing the
  same path in one stage resolve deterministically (first-wins or explicit
  conflict error — the plan must choose); `virtual://` semantics unchanged.
- Interaction with item 1: publication belongs to the *stage transaction*, so
  the stage rules from item 1 are a prerequisite (publication is a stage
  completion event).

## 3. Resume item 3 — FFI follow-ups

### 3a. `gen_protocol.bv` is orphaned, not just malformed

- History: `f35191e3d` created it; `07a27a7db` (2026-07-24) converted its
  `when` chains to `match` (intentional — "cleaner and more efficient");
  `5f2107bc5` (2026-08-10, frgn fallback removal) deleted the file **header**
  (`$defn gen_protocol_shim(...)` + opening line) as a stray hunk — that is
  the "missing header" the handoff mentions; the body and the closing `};`
  survive.
- **It is dead code.** The only importer is `lib/ffi/metropolitan.bv:18`, and
  `metropolitan.bv` is imported by **nothing** in the tree (only
  `tests/wasm_ffi_bridge.sh` imports `ffi/gen_wasm` directly). `proto_shim`
  and `export_add.so` appear nowhere in tests or stdlib. So "restoration
  alone would revive the hardcoded library path and dropped arguments"
  (`lib/ffi/gen_protocol.bv:41-42`, `:74-77`) is a real concern: the repaired
  file would resurrect a hardcoded `export_add.so` dlopen path and a
  two-argument `sscanf` that drops arguments beyond two.
- **Recommendation:** do not restore from `5f2107bc5^` as-is. Either (a)
  delete `gen_protocol.bv` and its import from `metropolitan.bv` (the file has
  no live consumers, and a broken generator is worse than a missing one), or
  (b) repair it as data-driven — configurable library path (per the wasm
  generator's single-artifact-path pattern) and full argument forwarding
  (JS-rest-args style, or a parse loop) — then qualify it against the shared
  export ABI description with strict warnings, as the wasm plan step 5 says.
  Option (a) is cheaper and honest: the protocol bridge has no consumers,
  and the shared-ABI work (wasm plan step 4) should drive the design of any
  revived bridge. The plan should record which, with the orphan finding as
  evidence.

### 3b. Compile-time match expressions (wasm plan step 2)

- The evaluator handles match **statements** (`Statement::Match`,
  `src/macros/eval.rs:710-725`, pattern grammar with `|` alternatives,
  first-match-wins). Match **expressions** (`Expr::Match`) are only touched in
  `resolve_dollar_refs_in_expr` (`src/macros/eval.rs:2343`); in
  `eval_nav_chain` they fall through to the catch-all
  `Err("expected a $ navigation call, got ...")` (`eval.rs:622`). So a `let x
  = match ...` inside a stage block fails.
- Scope decision: the fix is small — evaluate the scrutinee, match with the
  same `pattern_matches_nav` used by the statement form, evaluate the chosen
  arm body as an expression value. The wasm generator intentionally avoids the
  old match tables, so this is a general-evaluator gap, not a bridge need.
  It belongs in the FFI follow-up sequence (wasm plan step 2), after item 1,
  with parity tests for first-match order, guards, assignments and return
  propagation against the statement form.

### 3c. Strict plugin imports (wasm plan step 3)

- No `strict`/`required` concept exists in `src/plugin/loader.rs` or
  `src/plugin/mod.rs` — imports that fail to parse currently recover. The
  contract: explicitly required plugins (imported by name) must fail the
  build if they don't load; opportunistic imports keep the lenient path.
- "Require an artifact assertion in every generator test": `wasm_ffi_bridge.sh`
  already does; `gen_c`/`gen_rust`/`gen_python`/`gen_node`/`gen_protocol`/
  `gen_shm` have no bridge tests at all. A per-generator assertion (file
  exists, non-empty, links) is the minimum gate.

### 3d. Shared export ABI description (wasm plan step 4)

- The FFI contract plan (`2026-11-16-ffi-contract…md` §5.2) already defines
  the target shape (`HirProtocol`/`HirBoundary` with emitted names, per-position
  representations, ownership, discipline, state/init). The wasm increment used
  AST reflection (`TypeInfo$`), which "does not carry all those facts" — the
  open gap. This is the largest open FFI piece and is exactly what item 1's
  stage rules are the prerequisite for (generated protocols must be produced
  at `Resolved` and typechecked; the ABI description must be a HIR fact, not a
  side channel).

## 4. Resume item 4 — GPU

`docs/plans/2026-11-30-190026-gpu-parity-and-derived-replay.md` (completed
first increment, eager CUDA replay opt-in) is a **separate workstream** on the
remote main. Next production increment: transfer-inclusive replay (graph owns
pinned input snapshots/output staging, publish-on-success, held-out workload
qualification before any default change). Not coupled to the plugin/FFI lane;
sequence after the local commits are published.

## 5. Recommended order

1. **Publish the two local commits** (`3c0aeb0e5`, `aa5ed14c0`) to
   `origin/main` (fetch first; temp-branch push per convention). Everything
   else builds on a shared trunk.
2. **Write the late-phase validation plan** (item 1): stage-capability rules,
   mutation-intrinsic inventory with fact-staleness map, positive control
   (early generated declaration → `check_types`), negative control (late
   declaration insertion refused), decision record for read-only late phases
   over re-checking. This is the FFI contract plan's G1/G2 closure (S0 spike +
   S5 stage guard).
3. **Artifact publication transaction** (item 2), once stage rules exist.
4. **FFI sequence** (item 3): match-expression evaluator parity (small,
   independent); `gen_protocol.bv` disposition (delete or data-driven repair);
   strict imports + artifact assertions per generator; shared ABI description
   (the FFI plan's S4/HIR work) — each with a dated plan per the AGENTS.md
   rule.
5. **GPU transfer-inclusive replay** — separate lane, after 1.

Gates for each step per the per-commit checklist: `bash scripts/gate.sh
quick` + conformance sweep; `praetor validate --warn --target <dir>` on
changed dirs; `ll_determinism_check.sh --quick`.
