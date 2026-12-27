---
schema: "codex-work-plan/v1"
created_at: "2026-12-27T15:20:06+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "b9d29e01d637eeeba862f72da45cf8acd5baf54f"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-27-143034-optout-proof-and-artifact-parity.md"]
---

# parallel-hir-evidence-and-compiler-cost

## Purpose

Execute the sixteen roadmap assignments from b9d29e01d in dependency order, prioritizing measurement of compiler work, proof safety and contract provenance.

## Approach and alternatives

Instrument logical progress in width harvesting and ownership with no decisions changed. Compare emitted bytes against the original compiler. Exercise identity, loop and cache invalidation witnesses. Require proven entry premises before extending definition ranges.

- Reject a rescan hypothesis if measured bytes follow actual output. Never change optimization policy based on samples alone. Before performance changes require full before/after benchmark tables and generated IR comparisons. Keep independent proof controls.

## Scope and documentation

First integration is diagnostic instrumentation and correctness coverage. Record worker findings for the remaining tracks. Preserve rationale and update roadmap, HIR authority, BUGS and related docs. No new syntax until authored side provenance survives the pipeline.

## Verification

- Disprove counters against known operation sequences, ensure opt-in output and unchanged artifacts. Run focused, CI status, Praetor, build, quick, conformance, full before push. Isolate wall-clock experiments from competing builds.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-27T15:20:06+01:00 — Plan created before implementation.

## 15:32 CET · Integration and counterexamples

Free Agnes 3.0 Flash workers proposed controls for binding identity, skipped resets, import resolution and contract sides, and reviewed the work counters. Integration used a guarded assignment because ordinary foreach has no HIR continue statement. A worker's overflow example did not test admission under warnings. The native regression uses a normal signed quotient and remainder with a runtime argument.

The baseline compiler rejected the instrumented timing test with `missing width_work`. After integration 13 focused tests passed. The fixed operation trace adds two disjoint pages, repeats the union and adds one fresh node. The line trace feeds an incomplete suffix, completes it in a nested scope and then shrinks the buffer. This catches counting partial lines, losing a parent counter and confusing operations with progress. The CLI comparison requires nonempty reports when enabled, absence when disabled and byte-identical LLVM.

### H6 · A declaration alone is insufficient

Using the previous [division probe](2026-12-27-143034-optout-proof-and-artifact-parity.md), pass the runtime argument first and 17 second. Both emission routes reject the unproved definition call under deny. In a separate resource root with warning policy the definition computes the signed result. The transaction gates entry. Neither the repository config nor the exemption list changed.

| Input | Definition under warning | Transaction |
|---:|---:|---:|
| -9 | 2 | 0 |
| -1 | 3 | 0 |
| 0 | 4 | 4 |
| 11 | 8 | 8 |

The [permanent regression](../../tests/contract_gate_parity.rs) simplifies the expression to 4 + x/8 + x%8. All seven contract tests passed and the new case separately passed with AST emission. A change enabling unsigned arithmetic from the declared bound would change the negative cases. The next producer needs call-edge evidence or a guarded specialization. Do not extend the callable kind filter alone.

### T1 · Migration boundary

The [parser](../../src/parser/definitions.rs) already observes two bracket flags locally. The [AST](../../briev-verify/src/ast/top.rs) also uses explicitness to decide proof duties for tool-created contracts. Preserve that distinction when threading authored sides into [HIR](../../src/hir/program.rs). Replacing explicitness blindly with two formatting bits could skip verification. The [formatter](../../briev-verify/src/ast/canonical.rs) currently guesses from literal truth in one case. Exercise written truth, no sides, either side alone, inversion, indexed predicates and watchdogs before retiring that fallback. Syntax remains staged.

### Qualification

The first quick invocation was interrupted during release compilation. Repeat quick with an external artifact directory, complementary conformance, cargo build, full workspace, rustfmt, Praetor per affected directory, offline link checks, release IR comparisons and the retained AssemBLOCK application probe. Private logs are in the wave directory of the local resumption checkpoint. Hosted CI run 52120099969 concerns the parent revision. Its quarantined device job reports missing libcuda.so.1. No GPU addressing changes or new proof harnesses in this batch.

## 15:33 CET · Controlled scaling

Generate N definitions with one Int parameter, returning that parameter plus a distinct literal from 1 through N. In a beginprogram node, initialize x from `get_env_int!("BOUND")`, assign each successive call result to x and print x. Compile with `BRIEV_PHASE_TIMINGS=1` and `build --llvm`. Compare the saved release compiler from b9d29e01d with the rebuilt release executable. Every pair matched byte for byte. All three passed llvm-as, opt with default O3 then verify, and Clang O3 compilation.

| N | Harvest calls | Bytes parsed | LLVM bytes | Recognized definitions | Textual SSA assignments | Changed / total unions | Pending extensions | Nodes enqueued |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 754 | 133509 | 162728 | 2683 | 2850 | 23774 / 43454 | 26743 | 3821 |
| 32 | 909 | 143610 | 172835 | 2869 | 3036 | 25603 / 45407 | 30680 | 3821 |
| 128 | 1389 | 175774 | 204999 | 3445 | 3612 | 31267 / 51455 | 55064 | 3821 |

Each ran twice from offset zero with one shrink. The number of recognized definitions increased by exactly the increase in independently counted indented SSA assignments. The absolute difference of 167 includes definitions outside the observed work or outside the recognizer. These are different populations. The additional 42265 bytes parsed for 42271 additional output bytes contradict a claim that more definitions alone always cause quadratic replay. The pending extension count more than doubled without growth in fresh nodes. Measure empty inputs separately from redundant nonempty merges before changing the solver. These are work counts collected under competing load. No wall-clock speedup claim.

## 15:38 CET · AssemBLOCK changes the priority

Rebuilt the retained input after checking its source hashes. The output HTML matched the saved SHA-256 `ca23315ad53d7b00b1431858a5abf7f60b5e147898acb58c54204bf90af9bd4f`. Chromium reproduced all four responses and the release compiler hash remained unchanged. This establishes application parity on the retained input only.

| Width observation | Count |
|---|---:|
| Harvest calls | 157153 |
| Complete bytes parsed | 18999647004 |
| Returned and independently measured LLVM bytes | 29839959 |
| Starts from zero / shrinks | 1868 / 1795 |
| Recognized register definitions including repeats | 360446305 |
| Textual SSA assignments in final IR | 464932 |
| Function definitions in final IR | 2097 |

Parsed bytes are 636.7 times the output size. Summing the byte offsets of all lines beginning with `define ` in final IR gives 22406913394 bytes. Replaying a module prefix on many body switches could account for the scale. The aggregate does not establish that mechanism. Next attribute bytes to the actual output stream, saved cursor and function boundary. Distinguish append, truncation, reused storage with equal length and speculative buffers. Validate against an independent full parse at each width query in a small reproducer. Reject a cursor optimization if any lookup, diagnostic, artifact or refusal changes. Never reuse width facts across functions by register name.

Across 2030 ownership roots, 43557771 of 316955775 unions changed the destination. They presented 13708683564 source pages in total. The 76344604 pending extensions enqueued 82016059 nodes. Split page volume by changed versus unchanged and empty versus nonempty sources before optimizing. Counting operations alone cannot attribute time. Width replay is first priority because of the application amplification and prior stack samples.
