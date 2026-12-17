# briev-infer-driven language/compiler proposals filed on briev-lang (issues #273–#287)

> Provenance: ported from the VITRIOL workspace (`VITRIOL/.opencode/plans/`), where the briev-infer engine is built as a forcing function on this compiler. Cross-references to `briev-infer` / engine timings point at that sibling project.

**Date:** 2026-12-16 08:52
**Filed with:** `briev-infer/tools/propose_features.py` (re-runnable; one issue per feature + umbrella)
**Umbrella tracker:** [#287](https://github.com/Randozart/briev-lang/issues/287)
**Context:** from-scratch inference engine in Briev — GGUF reader, 11 quant decoders, 64-layer hybrid
Qwen3.8-27B forward with bit-exact llama parity, 4-worker `on thread` reactor, batched prefill,
MTP speculative decoding, ChatML chat shell (2026-12-12 → 2026-12-16).

## Filed issues

| # | feature / tooling | type | evidence in briev-infer |
|---|---|---|---|
| 273 | reactor phase/epoch coordination: ordered guard sampling, phase declarations, `sync<group>` sequencing | language | 4 reactors (q15/q16/q17/q18) + #270 |
| 274 | pointer/slice parameters with mutation (`&value`, `Slice<T>`, `p[i]=v`); array params are by-value | language | per-worker kernel duplication, `Store#`-with-literal-width workaround |
| 275 | per-worker/thread-local storage + provable disjoint region writes | language | forced `g_delta0..3` splits + gather loops (#262) |
| 276 | atomic memory intrinsics: `AtomicLoad#`/`AtomicStore#`/`AtomicCAS#` (+`AtomicAddAt#`) | language | phase-advance spin via `AtomicAdd#` + `Load#` poll |
| 277 | `inline` control on defns; inline std leaf accessors (`ld1`/`ld2`) | language/toolchain | 27B decode 59 → 34 s/token (1.73×) from replacing noinline `ld1/ld2` with `Load#` |
| 278 | reactor tracing & stall diagnostics (`--trace-reactor`, `--reactor-stall-ms`) | tooling | two silent hangs (stale phase counter; sibling-`when` aliasing) |
| 279 | line-buffered stdout or a `flush` statement (64 KiB buffer flushed at exit) | tooling | phantom "hang" while debugging reactors |
| 280 | GPU: resident device arrays + re-armable counted work (`execute(n)`, seed-once) | GPU | `a4p_gemv` probe: execute is upload-bound; counter can't reset → no GMAC/s certifiable |
| 281 | GPU: byte-oriented device ports (`UInt8`/`Bit<8>`) for quantized kernels | GPU | import maps only I64/F32 |
| 282 | `--explain=thread/accel/reclaim` analysis explanations in source terms | tooling | #272/#270 diagnostics pointing at the wrong construct |
| 283 | test harness `// ENV:` / `// TIMEOUT:` directives (+ trace on timeout) | harness | env-driven heavy tests, opaque timeouts |
| 284 | docs: "Writing a .abv kernel" + warp-coalesced GEMV example (1 work item = 1 CUDA thread, block 64) | docs | thread model undocumented; `tools/a4p_gemv.*` reusable |
| 285 | bit-level float helpers (`Float.bits()`/`from_bits`) + explicit fp-contract guarantee | language | bit-exact golden testing, accumulation-order invariants |
| 286 | total byte→`Char` conversion and a bytes→String helper (`char_to_str` needs `c>=0`) | ergonomics | Q18 stdin REPL byte loop |

## Suggested sequencing (also in #287)

1. **F1 (#273) + #270 ordered eligibility** — unblocks the four threaded programs; everything else
   about workers (F3/#275) builds on it.
2. **Observability: #282, #278, #279** — cheap; removes the debugging tax that dominated bring-up.
3. **#277 inlining control** — a 1.7× regression with no source-visible cause; a warning generalises.
4. **#274 pointers/slices + #275 per-worker storage** — biggest remaining code-generation tax.
5. **#276 atomics** — finish the cross-worker primitive set (CAS instead of polling).
6. **GPU: #280, #281, #284** — prerequisites before the GPU lane is re-attempted; go/no-go criteria
   in `2026-12-16-0832-a4plus-research.md`.
7. **#283, #285, #286** — harness and ergonomics.

## Notes for planning

- Every proposal carries a *Motivation / Proposal / Acceptance criteria / References* structure, so
  each can be sized and closed independently; the umbrella exists only to group them.
- The four reactor programs are also offered as **acceptance fixtures** on #270 (they must compile
  unchanged and reproduce their single-line goldens; `tools/check_q16.sh`,
  `tools/check_q17_mtp.py` are ready-made parity checks).
- If a proposal's design changes, the matching invariant in the VITRIOL verification notes
  (`q13…q18`) is the test that pins it.
