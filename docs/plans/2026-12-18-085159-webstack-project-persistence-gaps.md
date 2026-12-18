---
schema: "codex-work-plan/v1"
created_at: "2026-12-18T08:51:59+01:00"
timezone: "Europe/Amsterdam"
status: "done"
baseline_commit: "e9b25180893c9f459495f576721776b9a25d1ed3"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-17-233500-issue-300-wasm-struct-handles.md", "docs/plans/2026-12-17-232729-issue302-state-liveness-through-observables.md"]
---

# webstack-project-persistence-gaps

## Purpose

Fix the three Briev compiler/runtime defects recorded while implementing AssemBLOCK SAVE-002, in one isolated worktree, so the browser project editor can drop its workarounds:

1. **GAP-07 — String to Int cast / `str_to_int`** returns `-1` for `"9"` and multi-digit values on webstack (`Int` is i32 while the portable parser clamps with 64-bit `I64_MAX`/`I64_MIN`).
2. **GAP-08 — `std/json::json_parse`** crashes Chromium near 254 parsed array entries (a 22,290-byte, 256-instruction canonical project); encoding the same project succeeds.
3. **GAP-09 — WASM transaction/struct ABI shapes** produce invalid IR or dropped writes for imported `Result<Struct>` values in transactions, match-tail struct returns, foreign-returned String length reads, and conditional-only transaction writes.

## Baseline

- Clean worktree `/home/randozart/Desktop/Projects/briev-lang-gaps` on branch `fix/webstack-project-persistence-gaps` at `e9b25180893c9f459495f576721776b9a25d1ed3`, exactly matching `origin/main`.
- Main checkout `/home/randozart/Desktop/Projects/briev-lang` is clean and aligned with the same commit; do not edit it.
- AssemBLOCK `/home/randozart/Desktop/Projects/AssemBLOCK` is clean at `a381ee2` and contains the concrete repros/workarounds in `ISSUES.md` GAP-2026-12-17-07/08/09.

## Approach and hypotheses

- **Cast:** Inspect `lib/std/cast_portable.bv` and the prelude-web injection. Confirm that `I64_MAX` is truncated to i32 on webstack; `(I64_MAX - d) / 10` then turns into `-1` for `d = 9` and overflows for multi-digit accumulation. Replace the native-width assumption with a target-`Int`-range-safe algorithm or a general target-int-limit mechanism. Keep native 64-bit behavior and `strtol` clamping semantics. Add browser tests for `"0"`, `"9"`, `"10"`, `"65535"`, `"1000000000"`, signs and clamping.
- **JSON parser:** Reproduce with the current commit; verify the crash is inside `json_parse`, narrow whether it is stack growth in `parse_value`/`parse_array`, WebHeap allocation limits, or a wasm32 integer-width issue in the iterative parser. Fix the shared parser rather than adding a project-specific limit. Add a webstack regression parsing a 256/512-instruction canonical project and round-tripping its structure.
- **Transaction/ABI:** Reproduce minimal RBV/WASM shapes at the current commit, checking recent #300/#302/ownership fixes first. Fix the general lowering/analysis boundary (transaction state writes, imported Result struct handling, match-join struct representations, or foreign string-length lowering) rather than leaving a primitive-only snapshot workaround. Add WASM regression fixtures and validate emitted IR with the module verifier.

## Alternatives and tradeoffs

- Keeping per-application guards (AssemBLOCK's byte parsers, 16 KiB JSON guard and primitive status snapshots) is rejected as the final state: those were emergency workarounds, not language contracts.
- Adding project-specific compiler special cases or JSON chunking for one file is rejected. The fixes must be general for every Briev program.
- Changing `Int` from 32-bit to 64-bit on webstack is rejected: it would break the wasm32 ABI and is not the defect. The portable parser must respect target `Int` width.

## Affected contracts and documentation

- `lib/std/cast_portable.bv` (and `lib/std/cast_lanes.bv` if shared behavior changes), `lib/std/constants.bv` if target-int bounds become a shared facility, `lib/std/json.bv`, and the relevant WASM/transaction lowering in `src/backend/llvm` and/or `src/backend/webstack`.
- Update `docs/architecture/web-host-boundary-decision-record.md`, the relevant cast/codegen architecture docs, and `BUGS.md` for each confirmed defect and its regression. Preserve existing rationale comments and append dated findings.
- Update AssemBLOCK only after the compiler fixes are verified, in a separate follow-up: remove byte parsers, the 16 KiB guard and primitive transaction snapshots, then rerun SAVE-002 browser/QEMU gates.

## Verification

- Focused reproduction tests for each gap that fail on `e9b251808` and pass after the fix.
- `cargo build` (no new warnings), `bash scripts/gate.sh quick`, the complementary conformance-sweep command, and `bash scripts/gate.sh full` before any push.
- `praetor validate --warn --target` on every changed source directory; inspect emitted optimized IR for changed lowering paths.
- Browser/Playwright checks for `to_int` and `json_parse`; WASM module validation and runtime checks for transaction/struct shapes.
- Cross-check AssemBLOCK's SAVE-002 suite only after updating its pinned compiler; do not silently weaken the existing browser guard before the parser fix is verified.

## Falsifiers

- If `to_int("9")` still returns `-1` with a target-range-safe parser, the cast lane is not the faulty layer.
- If `json_parse` still crashes at 254 entries after the identified parser fix, the crash is in the wasm runtime/WebHeap rather than the parser.
- If a transaction regression already passes on `e9b251808`, record it as verified rather than inventing a change; if a fix changes unrelated ABI widths, reject it.

## Results and evidence

Investigation in progress; findings and exact verification results will be appended here.

## Change history

- 2026-12-18T08:51:59+01:00 — Plan created before compiler edits; clean worktree and baseline recorded.

## Verification record — 2026-12-18

Focused regressions run successfully during implementation:

- `BRIEVC=$PWD/target/release/brievc cargo test --release --test wasm32_parity -- --nocapture`
  — 9 passed, including the GAP-07 i32 cast fixture, 512-instruction JSON parse,
  50,000-step statement-match tail loop, 20,000-step nested-sret tail loop,
  match-bound struct call, match-tail struct return, callable-txn stale-alloca,
  and conditional-only transaction write.
- Manual emitted-IR checks: `json_parse_core` is in `TailLoopPlan`, has zero
  recursive self-calls, and all parser result allocas are in its entry block;
  the three GAP-09 probes now emit valid wasm and exit successfully.

Final gate commands to run against the frozen worktree:

```sh
cargo build --release --bin brievc
bash scripts/gate.sh quick
cargo nextest run -p briev-compiler --lib \
  -E 'test(~conformance_sweep)' --no-tests fail
praetor validate --warn --target src/analysis src/hir src/backend/llvm tests
```

Full-suite gate before any push: `bash scripts/gate.sh full`. Evidence logs are
kept under `/tmp/briev-webstack-gaps-evidence` (outside the repository).

- Scope note: the GAP-09 shared-root namespace collision for identical
  non-exported helpers in two modules remains a separate scoping change
  (module-qualified internal symbols); the transaction/struct ABI defects and
  regression shapes in this plan are resolved.

### Follow-up exposed by the reset fix

The comprehensive function-boundary reset exposed that an immutable `let s:
String = "hello"` had never actually emitted the heap copy promised by SPEC
§17.2; its `HeapGrowable` reflection had been an accidental stale-map hit. The
emitter now copies immutable bound String literals through
`briev_bits_to_str`, records `Malloc`, and the HIR owned-storage pass marks
those bindings fresh. Reassigned mutable literal accumulators keep their
static initializer so path-dependent ownership stays conservative. The
`string_concat_probe` skeleton and `storage_class_reflection` suite pin both
halves.

### Follow-up exposed by the quick gate: escaping sret results stay heap-owned

The first complete quick-gate run after the GAP-08 pooling change hung in
`daily_use_smoke::tier1_corpus_compiles_links_and_runs`: `http_client_smoke`
segfaulted after `host_ipv4("127.0.0.1")` returned. `parse_dotted_quad` returns
`Result<Int, String>` through a hidden sret slot, while `host_ipv4` is boxed
and returns that call directly. The entry-slot pool was consulted before the
existing boxed-enum-return escape rule, so `host_ipv4` returned a pointer into
its own frame and later reads hit a corrupted `Result`.

The destination resolver now keeps the boxed-return heap path ahead of entry
slot pooling; object-sret bound slots also retain precedence over pooled slots.
Regression:
`test_boxed_enum_return_delegation_does_not_return_pooled_stack_slot` in
`src/backend/llvm/tests.rs` pins that the sret leaf receives heap storage in a
boxed wrapper. The tier-1 corpus (160 program fixtures, 160 golden pins) and
`wasm32_parity` (9 tests) pass after the fix.

Final clean verification at `6918fefd4`:

- `bash scripts/gate.sh quick` — pass, 4592/4592 tests; manifest
  `target/gate-results/20261218T113240Z-d54f6b3356b5/manifest.json`.
- `cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail`
  — 1 passed.
- `BRIEVC=$PWD/target/release/brievc cargo test --release --test wasm32_parity -- --nocapture`
  — 9 passed.

### Follow-up exposed by AssemBLOCK workaround cleanup

While removing SAVE-002's primitive transaction snapshots in AssemBLOCK,
`json_parse` was found to zero the first field of `%State` (`modelCount`) even
when called with a valid JSON string. The cause was a hidden-parameter ordering
bug in `finish_user_call`: hoisted tail-recursion sret slots were appended to
`call_args` before `%state`/`%enum_out`, while `emit_definition` puts
`%state`, `%plain`, `%enum_out`, `%object_out`, hoisted sret slots and carriers
first. A non-self call to a tail-recursive sret defn (parse_value ->
json_parse_core) therefore shifted every argument; the parser wrote its enum
result through the `%state` pointer.

`finish_user_call` now builds the hidden prefix in signature order
(state, plain, enum_out, object_out, hoisted sret, carriers, user args).
Regression:
`test_non_self_call_to_tail_recursive_sret_keeps_prefix_order` in
`src/backend/llvm/tests.rs`.

### Final verification at `ac9c94fb5`

- `cargo build --release --bin brievc` — passed.
- `BRIEVC=$PWD/target/release/brievc cargo test --release --test wasm32_parity -- --nocapture`
  — 9 passed.
- `cargo test --test ir_skeleton -- --nocapture` — 3 passed (21 fixtures).
- `cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail`
  — 1 passed.
- `bash scripts/gate.sh quick` — pass, 4593/4593 tests; manifest
  `target/gate-results/20261218T132425Z-bd632184839e/manifest.json`.
- `praetor validate --warn --target tests` — passed. `src/backend/llvm` still
  reports its pre-existing complexity diagnostics (notably `finish_user_call` at
  `emit_expr.rs:10511`); the new regression test reports no diagnostics.
- No push performed.

### Change history

- 2026-12-18T08:51:59+01:00 — Plan created before compiler edits.
- 2026-12-18T14:34:22+01:00 — GAP-07/08/09 and hoisted-sret prefix-order fix verified; plan completed.
