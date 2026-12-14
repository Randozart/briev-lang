# Briev native stability assessment

14 December 2026 • Release decision • Linux x86-64 • Evidence cutoff 14:30 CET

## 1. Release decision

**Do not label the current compiler native-stable.** Continue development with pinned compiler revisions and independent expected outputs. An executable can terminate normally and give a plausible but incorrect answer. This matters more than the number of failing suites.

The strongest evidence is a small program that adds 37 and 5 but prints 10. Two live results share the same destination. A second example passes the default build yet fails when the same emitted LLVM module is compiled separately. Neither problem is ruled out by successful parsing, type checking, LLVM verification or a single golden run.

### What the checks establish

- **Build and quick gate: passed** in the isolated compiler checkout, including the revised IR snapshots. The complementary conformance sweep passed one aggregate test. It checks active sources under their profiles, not the native output of every program.
- **Full gate: not green.** On the integration merge, nextest selected 4,950 tests across 193 binaries and reported 20 skipped. At cutoff, 11 distinct failures were visible; no final summary was available. This is a lower bound, not an overall pass rate.
- **Static analysis: not green.** Praetor reported 2,115 findings on both the configured baseline and the changed source scan. Comparing findings without line numbers showed no additions. That is a regression comparison, not a clean bill of health.
- **Target coverage: partial.** Two SAXPY CUDA images contained disassemblable functions and two SPIR-V modules passed spirv-val. No GPU execution was verified. No macOS validation was performed.

### Scope and provenance

Compiler changes through 98032ce7e were checked in isolation. The full run and fresh wrong-output probes used integration merge af39c08d3, including upstream dashboard 115cc0a20. That merge was not pushed. The consumer fix is local commit b1cc7fc in briev-infer, which has no configured remote. These are not claims about what GitHub users receive today.

**Recommended decision:** prioritize observable correctness over new optimization work. Keep ordinary development moving behind focused checks, but require the full gate before publishing shared-analysis changes. Do not equate an open issue with an unfixed bug or a local commit with delivery.

## 2. Native correctness blockers

### P0 — Live enum results overwrite each other (#231)

A nested match-arm call returns 37. Constructing the outer enum overwrites the inner payload before it is read, and the program prints 1. Moving the read before construction restores 37. Giving the inner call a separate, experimentally sized destination in the emitted IR changed 1 to 37 at -O0, -O2 and -O3. The negative-input control retained its error arm.

A stronger test keeps two results of the **same type** live. The first call returns 37, the second 5. Both receive the enclosing return pointer; the addition reads 5 twice. Both HIR and AST emission produced 10, not 42. A single-call control produced 42. The integration build reproduced both wrong outputs. Type equality therefore cannot establish that storage may be reused.

**Repair criterion:** forward a return destination only to the expression furnishing that result. Derive image size from the actual value and preserve lifetimes for escaping handles. Test nested calls, intermediate lets, independent siblings, immediate returns, error arms and escaping results. Prove direct forwarding still works where legal. Do not hardcode the experimental buffer size or replace every return with a heap allocation.

### P0 — Generic structure reads depend on lowering

The [generic structure fixture](../tests/tier1/generic_struct_match.bv) expects gen=7 plain=7. The normal integrated build printed exactly that. Standalone Clang builds of the same IR gave a large unrelated generic value at -O0 and zero at -O2 and -O3; the plain value stayed 7. Earlier inspection found a 16-byte allocation, a store at byte 8 and a read at byte 16. The output difference is confirmed; trace the exact producer and consumer before attributing every difference to that access.

**Repair criterion:** compare identical inputs through the normal link and standalone pipelines. Check bounds and field provenance, not only stdout. Exercise multiple generic instantiations and a plain control. A passing default build must not cancel an observed disagreement.

### P0 — Invalid IR prevents valid programs from building

The Newton N-body benchmark failed again on the merge. LLVM verification showed that the floating-point definition %t2134 does not dominate its print use. Trace predecessor paths and where the value is chosen; verify the corrected module and its numerical result. Separately, the chapter 6 string example references an undefined literal global (#244). Review PR #245 before duplicating its work. Symbol numbering varies; test that every reference resolves, not a specific suffix.

## 3. Full-gate failure inventory

These are the 11 individual failed tests visible in the integration log at cutoff. Several share symptoms. They are not 11 proven independent defects. Issue #242's earlier 14 of 152 figure counts suites in another selection and cannot be subtracted from this count.

### Native and reference execution

- **hir_emit_plumbing — 1.** The expected local list release was absent. Compare ownership facts, emitted release and actual lifetime. An assertion about a missing plan alone does not establish a leak.
- **interpreter_callable_txn — 2; interpreter_data_cast — 1.** Base64 loop, Base64 encoding and JSON reparse rejected StringData# on host-byte values without heap addresses. Review #247 against #246. Check literal, projected, copied and heap-backed strings, including lifetime after the original expression ends.
- **learn_briev_examples — 1.** The chapter 6 string module failed LLVM verification on an undefined string global. Test #245 on the actual example and an independently reduced callable with concatenated literals.
- **tier2_payload_abi — 1.** Count# was applied to Result<List<Int>, Int> without a declared Count operation. Establish whether the fixture needs an unwrap or whether typing lost a payload projection. This is not the GPU validation issue.

### Other targets and enforcement

- **rbv_list_each_wasm, rbv_router, wasm32_parity — 3.** All stopped before runtime: a value loaded as i64 was used as i32. Trace the width from the definition through the consuming instruction. Rerun runtime parity after the modules verify; this run cannot establish the previous router or exit-status behavior.
- **abv_runner_parity — 1.** The frontend rejected a shift of 64 on a 64-bit operand. The test expected different backend wording. Preserve the rejection, verify 63 is accepted and check variable shifts separately before updating the diagnostic assertion. The failure does not demonstrate incorrect device arithmetic.
- **width_literal_ratchet — 1.** Five LLVM files exceeded budgets by 57 occurrences combined: emit_expr +2, emit_stmt +1, intrinsics +6, mod +10 and reclamation +38. Classify target-derived widths versus genuine ABI constants. Do not raise limits just to pass.

**Triage rule:** rerun the failing test on the parent and candidate under identical conditions before assigning regression ownership. Record the first failure, including whether compilation, verification, linking or execution stopped. Keep timeouts and unavailable devices distinct from passes.

## 4. Issues, pull requests and delivery

GitHub listed 12 open issues and three open PRs at the snapshot. All three PRs were reported mergeable without textual conflicts. That does not establish semantic compatibility or passing checks.

### Locally addressed, not yet closed

- **#239 — qualified constructors.** Commit 734fb8209 extends post-import enum resolution to impl contracts and bodies. The original panic became d5=0. The A1 consumer with four qualified constructors matched its golden in both emission modes. Retain the unit and payload regression cases.
- **#240 — misleading PTX rejection.** Commit 98032ce7e checks selected kernel roots and follows their callees. A3's 32 host-only Count# errors disappeared. A3 still lacks an eligible GPU kernel. Add an actual device node to the consumer and compare tokens with its CPU reference. This is not general device Count# support.
- **#241 — reader offsets, not demonstrated stack exhaustion.** A synthetic 262,144-element walk succeeded. The real reader exited 139 with either correction alone. Together, a 12-byte array header and correct scalar widths walked 38 KV entries, found offset 6512968 and reproduced all 340 tensor rows on a 1 MiB stack. Consumer b1cc7fc removes the hardcoded offset. Other model formats and malformed files remain unverified.
- **#243 — fresh checkout.** Commit 63f5aac5e builds the required release binary before quick/full. Twenty-five wrapper tests passed. Commit 2e7f40510 made file mapping explicitly imported, resolving two standalone namespace collisions. Reviewers should note the import requirement. Twenty-one IR snapshots changed; normalized instruction sequences were compared before the standard gate passed.

### Remaining decisions

- **#244 / #245 and #246 / #247:** review the two string fixes separately, then together. Require before/after failures on real callers. Interpreter parity is useful only where the reference path itself works.
- **#231, #226, #232:** prioritize live-result corruption. For #226, a prior run exited 139; test whether post-call cleanup blocks loop lowering with a bounded-stack depth sweep. For #232, rerun repeated JSON updates with an allocating global and measure retained memory. Earlier reclamation work is not closure evidence.
- **#236:** establish whether the current PR preserves the overwrite-loop plan in release builds. Compare emitted IR and observed releases with ownership analysis enabled and deferred. Require nonzero eligible cases before accepting any build-time gain.
- **#242, #4, #2:** reconcile the historical suite list, obtain an actual macOS build and runtime result, and track C library export separately as a feature, not a demonstrated native regression.

## 5. Stabilization plan and release criteria

### Preserve representation freedom

Briev guarantees observable behavior, not a type-wide physical layout. Two values of one type may differ in representation. An unobservable value may disappear. A strategy keyword constrains only the behavior it specifies. Frame accessors describe the chosen representation; they do not justify forcing every instance into storage. See the [language specification](../spec/SPEC.md) and [type facts](architecture/type-facts.md).

For a compiler change, ask: which value owns this storage, who can still observe it, and which proof permits reuse? The same questions apply to widths, field offsets and return destinations. The evidence does not justify a universal enum layout or one explanation for all failures.

### Order of work

1. **Restore reliable checks.** Finish the full-run inventory, investigate any stalled tests and preserve failing inputs. Review #245 and #247. Record test selection, compiler revision, target, tool versions and skipped cases for each run.
2. **Eliminate silent wrong answers.** Land independent failing controls for #231 and generic field access. Test both emitters and optimization levels, explicit layout constraints and unconstrained values. Verify generated IR and compare actual outputs. Include error paths and more than one live value.
3. **Prove ownership and control flow.** Repair dominance, isolate #226, check #232 and resolve the missing list release. Evaluate #236 only with release-mode evidence. A valid module is necessary but does not establish correct lifetimes.
4. **Qualify each target separately.** Repair wasm width mismatches and rerun execution. Require device output against a CPU oracle before claiming GPU parity. Do not extend Linux evidence to macOS or other targets.

### Proposed exit criteria

A native candidate needs zero known reproducible wrong outputs in the supported corpus, zero unexpected invalid modules, and successful native goldens at a recorded nonzero coverage floor. Require passing quick, conformance and full gates on the exact publication candidate, with every exclusion accounted for. Resolve substantive static findings in changed logic and document outstanding baseline debt. Require a deliberate failure demonstration for each new gate. Record unresolved target limits explicitly.

### Delegation and evidence

Kintsugi and DeepSeek provided bounded drafts and controls, not autonomous repository execution. Keep inexpensive workers on reductions, tests and patch drafts; independently review compiler invariants and run local gates. Reject proposals that contradict the language contract. No measured cost saving is claimed.

Evidence: [working plan](plans/2026-12-14-131313-infer-unblock.md), [bug ledger](../BUGS.md), [gate wrapper](../scripts/gate.sh) and [follow-up inventory](../.opencode/plans/2026-12-14-followups.md). Full nextest run ID: d576d469-37ce-467d-9f78-150d707f5245. This assessment is a dated snapshot, not release certification.
