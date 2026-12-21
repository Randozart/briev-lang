---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T17:18:29+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "7fe25e60d684e580f32437169cd755f8c8abe13b"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-21-155654-checked-consumers-and-feedback.md"]
---

# batch-three-checked-lowering

## Purpose

Resolve #332 and #289 acceptance gaps and consume checked facts across native compilation.

## Approach and alternatives

Sixteen concurrent DeepSeek assignments against 7fe25e60d. Qualify changes on real fixtures. Measure clean runtime baseline and interleaved IR experiments before optimizing. Reject changes on unequal outputs, unchanged work, or no repeatable gain.

- Avoid per-benchmark recognition and blanket cache reuse. Retain fallback when fact validity is unknown.

## Scope and documentation

RBV and Learn, width and representation routes, specialization, HIR reuse and authority, receiver and lifetime proofs, interpreter, cache, test costs, device validity, collections, loops and concurrency. Keep contracts, rationale and observability intact. Update architecture and BUGS for changes.

## Verification

- 5522 workspace and 4812 quick tests at parent, 168 IR hashes, seven concrete gaps. Run disproof controls, quick and complementary conformance, build, Praetor delta, device tests when applicable, full before pushing. Record all before and after results for performance work.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-21T17:18:29+01:00 — Plan created before implementation.

## 2026-12-21 — Integration decisions

Sixteen DeepSeek V4.1 Flash assignments ran in parallel. One truncated
response needed a narrower follow-up. Integration used the reviewed changes
and discarded speculative representation rules. No new syntax or layout
commitment. See [compiler correctness](../architecture/compiler-correctness.md)
and [fixture reuse](../architecture/test-runner.md).

| Assignment | Verified outcome or remaining work |
|---|---|
| RBV boot, #332 | Replayed the issue in Chromium on AssemBLOCK c8bb28a, with the exclusive address bound widened before arithmetic. Probe read 1 and 65535 on parent and candidate. Its hosted-machine fixture returned 1 after checking framebuffer and input readiness, zero RGBA, write at 76 and rejection at 80. Added a native and wasm32 nested Result initializer regression. No new boot fix was needed for that checkout. |
| Learn, #289 | Site bb5289d built locally. Ran both welcome examples, reset and ran the first again in Chromium. Real kernel browser runner passed 72 checks, Node passed 47 playground and two site tests. No deployment. |
| Width routes | Three previously absent integer routes now carry empty semantic paths. Missing and stale routes have independent negative controls. |
| Representation | Four concrete gaps in onnx_tensor_copy_bounds remain. Two Data to Int64, one List<Int> to Data and one Tensor to Data. Both emission modes printed 66. A successful replay cannot license a general representation rule. |
| Generics | Partial explicit substitution preserves U until the second binding. Reannotation checks the resulting route. |
| Lowering | One shared pre-plugin advisory HIR replaces three lowerings for build and two for check when enabled. No cross-edit reuse. |
| Authority | HIR and AST advisory modes agree on the diagnostic fixture. Keep AST fallback and debug parity. Broader migration still needs consumer-specific evidence. |
| Receivers | Report state candidates separately. Retain the type-wide veto until aliases and binding identities are proved at each use. |
| Lifetime | A scalar result permits a local region in the paired early-return fixture. Returning an interior alias adds a barrier. The original control returned a pointer, which can require caller-owned storage even without escape of the fresh allocation. |
| Interpreter | Direct product reads borrow the binding, preserving mutation and nested access. No cached index or assumed layout. |
| Cache | A command with a different working directory now bypasses fixture reuse. Persistent frontend caching remains separate. |
| Test costs | Two reporter tests passed. Quick manifest recorded 59.729 s discovery, 73.832 s compiler library execution and 364.070 s compiler integration execution. These are command observations during verification, not isolated speedups. |
| GPU | Six opt-in prepared tests passed. On accel_lane_report the diagnostic identified host init touching a. Enabled and disabled IR matched. No residency policy change. |
| Collections | hash_ops_idio sizes for N versus C's 2N. Compare matched load factors before changing probing. queue_drain_idio performs collection operations where the symmetric version uses a counter. |
| Loops | Removing four region calls in disposable arena_bump IR left most of the gap. Preserve lifetime machinery. See the runtime record for the experiment. |
| Ordering | spsc_ring immediately pushes and pops on one thread. The helpers contain two acquire loads, two monotonic loads and two release stores. This cannot establish a weaker order under contention. |

### Verification

The initial focused run failed five of 15 cases. Four exposed missing width
routes, partial substitution and cache context. One exposed the pointer
control described above. All 21 focused cases passed after integration.
The wider verifier run caught the obsolete no-route fixture. Its replacement
uses Data to Int64 and a separate test removes a required integer route.
All 102 selected tests then passed.

All 168 tier-one IR hashes matched the parent. Of 17,627 casts, 14,581
have steps, 1,698 have empty routes and 1,348 lack routes. Of these, 1,344
are generic. No unresolved operands. Quick passed 4,820 tests and the
separate conformance sweep passed. Full passed 5,536 with 23 skipped.
Cargo build warning messages matched the parent. Praetor still reports
2,144 source diagnostics against 2,145 before. The new helper complexity
findings were eliminated before the final suite.

The [before and after table](../../benchmarks/results/2026-12-21-checked-lowering.md)
records all 42 timed pairs, both bridges, the interrupted first candidate
run, the arena IR trial and the interpreter probe. The candidate had 25
lower means versus 27 at the parent. All benchmark LLVM files matched.
