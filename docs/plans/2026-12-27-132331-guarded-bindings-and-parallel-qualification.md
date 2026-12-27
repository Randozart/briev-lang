---
schema: "codex-work-plan/v1"
created_at: "2026-12-27T13:23:31+01:00"
timezone: "Europe/Amsterdam"
status: "in_progress"
baseline_commit: "f3ff944da34c6a218be843867d44410a26cf40f6"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-26-213628-guard-declaration-identity.md"]
---

# guarded-bindings-and-parallel-qualification

## Purpose

Execute the living roadmap queue from f3ff944da. Start with four ignored guarded binding tests and reproduce conditional consumption.

## Approach and alternatives

Use shared lexical scope handling before HIR and verify both native routes. Reject name substitution and restoring whole path states when outer writes must survive. Run independent research from the 16 slots alongside integration, respecting their prerequisites.


## Scope and documentation

Preserve existing safety comments. Update HIR authority, BUGS and roadmap with observed scope and evidence. No change to the SPEC intended for lexical scope. Performance experiments use the prior reference and require new paired measurements before optimizations.

## Verification

- Disprove with ignored controls, then check guarded scope, ownership and compiler regressions, quick gate, conformance, build, Praetor and full before shared analysis push.

## Results and evidence

Save local logs under the private briev-guard run directory.

## Change history

- 2026-12-27T13:23:31+01:00 — Plan created before implementation.

## 27 December — First integration

On `f3ff944da`, all four ignored tests failed when selected explicitly. The
checker accepted an escaped name and gave an integer return the inner Boolean
type. Native compilation failed checking or LLVM dominance. The first repaired
build exposed a fixture issue on the skipped path. `Print#` wrote `-1` with
no separator. The fixtures now emit the asserted newline explicitly. Keep
the byte-for-byte observations for both branches and both emission modes.

The scope stack records declarations separately from writes. Tracking a
shadow at guard entry would miss a move before the declaration. Blindly
restoring pre-guard ownership would revive a consumed outer binding. The new
controls exercise both failures, a terminating edge, a consumed initializer,
nested writes and an aliased tuple. All 16 focused cases passed during
development. See [HIR boundaries](../architecture/hir-authority.md#bindings-and-flow)
for the remaining identity migration.

Free Caduceus Agnes 3.0 Flash workers suggested nested initializer and
ownership cases, reviewed slot handling and supplied design probes. Two
length-limited briefs were narrowed. Integration rejected a suggestion to
install initialized storage before the initializer, which would violate
the outer-read control. Review also incorrectly claimed that cleanup ran
only on terminating paths. Inspection established unconditional cleanup.

### Qualification and performance attribution

* #335 has [prior reduced evidence](2026-12-26-200659-batch-a-rbv-and-proof.md).
  The independent native control compared a runtime Boolean against both
  constants in both operand orders. Both emission modes produced
  `truefalsetruefalse` then `falsetruefalsetrue`. LLVM verification before
  and after O3 passed. A comparison of an i32 parameter as i64 failed at
  the intended operand. The Chromium fixture ran and the prior AssemBLOCK
  bundle passed four interactions. Inverting the first expected message
  produced the intended wait timeout.
* P10 follow-up used retained release artifacts from `43e6ee7e9` and the
  `6734a0874` candidate. The binaries for float_math_nonzero, knucleotide,
  stack_push_pop, interval_step, arena_bump and spsc_ring were byte identical
  between builds. Five ABBA cycles at BOUND=50000000 yielded one stdout hash
  and exit zero per workload. The accelerator fallback had different text
  sections and matching output in one ABBA cycle at BODYCOUNT=2048 and
  BOUND=50000. These comparisons address the earlier timing concern only.
  No controlled throughput or device claim follows.

### Independent work to integrate next

* T1 needs authored sides represented separately from logical truth.
  [Parser](../../src/parser/definitions.rs) sets explicit only for two
  written sides. [Body verification](../../briev-verify/src/verify.rs)
  filters on explicit, so accepting post-only syntax without changing this
  path could silently skip verification. Preserve both the negative post
  test and the balanced indexed array counterexample in the
  [round-trip matrix](2026-12-26-224951-native-stability-parallel-batch.md#e-carry-authored-contract-sides-through-the-pipeline).
  [BEAST decoding](../../src/beast/deserialize.rs) reads the authority marker
  but returns false for both authority and explicitness. Preserve the trust
  boundary when designing the wire format. Test old records separately.
* E1 can reuse [configuration precedence](../../src/config_resolver.rs).
  The ordinary [string registry](../../src/dbriev/config_db.rs) returns an
  empty map on parse failure. The environment registry must surface malformed
  rows and duplicate applicable targets. Keep the namespace and target fixed
  when introducing a competing provider.
* F3–F5 must replay negative lookups across roots. The current
  [resolver](../../src/import_resolver.rs) clears missing candidates and
  module identities for each root. Test one unchanged specifier and create
  the formerly absent higher-priority file. A worker proposal changed the
  specifier too, which would not exercise invalidation.
* S3 and P1 retain the [existing refusal controls](../../src/hir/loop_descriptor.rs).
  The suggested residual-write case already exists. A global bound still
  lacks the runtime extent and interference evidence needed for counted
  CPU fallback. Keep the existing lowering until the certificate is complete.

### 2026-12-27 13:42 CET — Nightly follow-up before editing the matrix

[Run 52099573920](https://github.com/Randozart/briev-lang/actions/runs/52099573920)
failed the full tier-one matrix on intrinsic_log at O0. The same clang
command locally failed with undefined log2f. Linking the math library after
the inputs yielded the same stdout at O0, O2 and O3. Update the shared
matrix linker in tests/opt_level_parity.rs and include this existing fixture
in its short set. Keep all optimization levels, fixture exclusions and
equality assertions. Verify the short and full matrices and record any
subsequent failure. No compiler semantic change. Record the separate AST
opt-out failures in BUGS.md and preserve their checks.

### 2026-12-27 13:46 CET — Inline boundary

The first quick run failed nested_local_dominance with six additional IR
lines. An inlined member inherits the caller's guard stack despite replacing
the caller's bindings. Its own entry slots then appear to need shadows.
Isolate the declaration stack at the same boundary as the member bindings,
restoring the original after emission. Keep the existing IR pin and require
the unchanged hit/miss fixture and guarded shadow tests to pass together.

### 2026-12-27 13:48 CET — Qualification and next experiments

The direct-equality AssemBLOCK application on the first integration
(compiler SHA-256 `800a84b396b6d0dfb68ff9a6d2605d81321018c53f747f1179c8482af9a5335e`)
built in 354.487 s with peak RSS 1,098,204 KiB. Its HTML hash
`5903b9af77193e9ba2b4f4ee40536026dc64ef1ac3da3e5f62fadd8af2db7fc0`
differed from the earlier build. Four Chromium actions matched and
inverting the expected first result produced the intended timeout.
Recheck after the inline boundary correction. These are elapsed times
under concurrent work, unsuitable for a performance comparison.

Separately, a retained compiler
(`43665494b2a1af23c3b5ee8b15ab88c4aa7c2f62ec5f8426453a4f04d3e7f0bd`)
reproduced the earlier HTML digest
`0d428334a02935b4a460af354e3a66e29912257e31086aa30f88b91eaadf5294`.
Sampling application compilation under GDB every 2.5 seconds yielded
218 stacks. Of 77 LLVM backend stacks, 73 included
`WidthChannel::harvest_new_definitions`. Of 86 HIR reclamation stacks,
the nearest Briev frame was NodeSet union in 20, page lookup in 13
and pending extension in 8. These are sample counts, not time shares.

* F1/C5. Measure bytes submitted, newly appended, reparsed and skipped
  per logical output stream. [HarvestState](../../src/ir_verify.rs)
  resets its offset on shrink. Check switching to a larger buffer too.
  If scanned volume tracks actual new output, reject repeated scanning
  as the explanation. Compare every width fact with a complete parse
  before changing the incremental algorithm.
* H4. Measure pages touched and changed per union and roots affected.
  Reject reuse if few redundant visits occur or the release plan changes.
  The samples alone justify neither skipping a check nor caching a result.
* F4/F5. [The existing tier-two runner](../../tests/tier2_test_runner.rs)
  already tests warm native reuse followed by creation of imports/helper.bv
  with the same specifier. Extend this to typed HIR and proof reuse only
  once their cache identities exist. A native hit cannot validate them.
* S5. With BRIEV_HIR_EMIT=0 a targeted 34-case run reproduced eight
  failures from the nightly. See [BUGS](../../BUGS.md). Both modes ran
  tests/saltpetre/gemm_baseline.bv with SALT_GEMM_BAD=0 and
  SALT_GEMM_SUM=131033.188 on this host. This does not resolve other
  device obligations. Only NVIDIA OpenCL was visible. circt-opt was absent.

### 2026-12-27 13:51 CET — Standard library stack safety and artifact identity

The repaired linker exposed json_encode_large crashing with signal 11 at
O0 on an 8 MiB stack. GDB showed repeated bytes_equal_at frames. A 64 MiB
diagnostic run and O2 returned 200000, 200002, true. Keep the 8 MiB limit
and the 200 KB fixture. Replace recursion in both cast libraries with
a bounded loop reading the same byte offsets in the same order. Keep
signatures and predicates intact. Avoid changing global tail lowering
policy or relying on optimizer settings. Test zero, mismatch and equality,
large round trip and matrix. First verify the unchanged skeletons after
the member correction, then regenerate only for the intentional helper
change and compare normalized functions outside the helper. Add the
large fixture to short parity coverage. Reject signal exits at every
level. Update BUGS and the roadmap. Recheck both library directories.

The artifact chronology was reproduced with the real release binary,
runtime archives and packaging script in an isolated Git fixture. A clean
copy of import_resolver.rs with a later timestamp passed revision and
archive hash checks, then failed freshness. Preserve the refusal for now.
An installation-time extraction alone would hide real source changes.
Require producer freshness plus exact source comparison on installation
and separate changed and extra input controls before changing the workflow.

### 2026-12-27 13:53 CET — Evidence for the remaining IR difference

The unchanged skeleton sweep now found exactly one difference at the
original 6,319 lines. Removing sequential register numbers from the diff
shows one i8 and two i64 allocas moved from inside .ss_main_loop to
the entry block with no other changes. The six duplicate instructions
are gone. Keeping the old placement would allocate on each iteration.
Accept the intentional hoist after this comparison and verify the updated
pin before measuring the separate standard library delta.

### 2026-12-27 13:55 CET — Loop and string evidence

The updated pin passed the complete sweep before the library edit. A
free Agnes worker supplied a foreach implementation. Integration retained
the original Bool result type and reverse traversal, and dropped a redundant
local. Under the default 8 MiB stack the release compiler's JSON IR linked
at O0, O2 and O3 and each executable reported input_len=200000,
encoded_len=200002 and roundtrip=true with exit 0. Both emission routes
returned true for empty and equal strings, false for first-byte mismatch,
last-byte mismatch and differing lengths. After regeneration, removing
register sequence numbers and the bytes_equal_at definition from all 21
snapshots gave identical remaining IR against the pre-library versions.
Each lost exactly one recursive call. The complete pin check passed again.

The final release compiler SHA-256 was
`09312cd8843b007bda65bd0344681ef57cd779da4e3072dbd04515e539a068dd`.
A runtime loop probe starts v=0 and stable=7. It resets v at i=1,
runs two inner iterations with a guarded shadow stable=i+2 added to v
only at j=0, breaks after i=3 and returns v+stable. Bounds 0,1,2,3,4,9
produced 7,9,10,14,19,19 in both modes. This complements the
[HIR generation checks](../../src/hir/fact_layer.rs) for nested writes.
It does not establish a general progress certificate.

### 2026-12-27 13:57 CET — HIR opt-out inventory

* [Analysis selection](../../src/backend/mod.rs) only constructs the
  registered HIR reclamation index when HIR emission is enabled. Its AST
  alternative returns empty tuple placement and region frame plans. This
  explains both the missing owner report and missing placement inputs.
  Preserve the independent AST reclamation comparison when separating
  analysis from emission.
* Allocation lifetime analysis still runs on post-insertion HIR. Check
  [HIR expression emission](../../src/backend/llvm/emit_expr.rs) against
  [the intrinsic consumer](../../src/backend/llvm/intrinsics.rs). A
  site ID must identify the same allocation in both paths. A missing ID
  must retain tracking. Avoid matching by name or expression text.
* The same expression emitter requests a division proof with the HIR
  expression ID. The [existing planner](../../src/backend/llvm/divrem.rs)
  handles the legal rewrites. A worker suggestion to introduce another
  planner would duplicate it. Test exact identity under repeated expressions
  with different guards before consuming a proof from the AST route.
* The application sample and these three differences concern distinct
  consumers. Neither a timing-report failure nor an extra tracking record
  alone demonstrates observable program corruption.

### 2026-12-27 14:02 CET — Local qualification

The fresh 09312cd8 compiler and checked application inputs produced HTML
SHA-256 `ca23315ad53d7b00b1431858a5abf7f60b5e147898acb58c54204bf90af9bd4f`.
The original Playwright module requested an absent Chromium revision.
Using the installed matching Chromium 1260 module, all four interactions
passed without page errors and the inverted first result timed out in
waitForFunction. The release executable checksum still matched afterward.

The final quick run passed 4,698 library tests (four ignored), 245
integrations, 85 verifier cases and two additional groups of three and
six. The separate conformance sweep and cargo build passed. Eight additional
checks covered cast symbols, short optimization parity and native cache
invalidation. The four loop and string IR modules passed LLVM verification
both before and after O3. Praetor reported 2,190 unproven diagnostics in
src versus 2,192 at baseline, 65 versus 67 in the checker and 575 on
both revisions in LLVM. The tests, snapshots and library directory scans
reported no findings. No bounded proof or device performance claim.

### 2026-12-27 14:22 CET — Qualification result for 0b387f528

The full workspace passed 5,838 tests with 24 skipped. All 17 focused
scope and browser checks passed. Both debug and release compiler builds
completed the full optimization matrix. The two inventories matched at
166 programs, each tested at O0, O2 and O3. The nightly release command
rebuilt the compiler with SHA-256
`196532516aeb38ec332f9a904da237e146367dfae089122efaab70c4ee350a25`.
Replaying the complete application produced byte-identical HTML to
the preceding qualification, passed all four interactions and failed
the inverted expectation at the intended wait. The compiler checksum
matched before and after the replay. GitHub confirmed #335 closed as
completed, with no remaining open issues or pull requests at review.

The guarded scope regressions meet S2. Durable cross-pass identity,
exclusive ownership paths, AST opt-out differences, typed cache evidence
and the staged language surface remain separate objectives.
