# Next leg: bridge the quant GPU probe into the engine

> **Provenance**: Briev-native inference engine (`briev-infer`, compiled by `brievc`).
> This plan is the forward plan for the GPU lane, following the operator's
> "build the desired architecture first" and "flag gaps, don't silently fall back."

## Where we are (grounded)

- **CPU engine is complete and bit-identical.** `q18_chat.bv` is the full
  qwen35 chat shell (ChatML template, batch-4 prefill, single-token generation,
  multi-turn KV/conv/delta reuse, stdin REPL). Golden `Q18_TOK_OK`. All quant
  decoders (`qb4_acc_iq4_xs`, `qb4_acc_iq3_xxs`, …) are pure CPU in
  `q35bat.bv`/`q35lib.bv`.
- **GPU probes are standalone and parity-clean.** `tools/a4p_iq4.{abv,bv}`
  (IQ4_XS GEMV, byte-port + scale-geometry, `A4IQ4_PARITY_BAD=0` on 512 rows),
  `a4p_gemv` (f32 GEMV), `a4p_reuse` (#280 session-reuse, measured at 90 % of the
  360 GB/s card ceiling). All synthetic-data, self-contained, in `tools/`.
- **The gap**: the reactor (`q16_reactor`/`q35bat`/`q18_chat`) has **zero GPU** —
  no `.abv` import, no `gpu.*` call. The probe kernels and the engine are two
  disconnected worlds.

## The next leg: wire the proven IQ4_XS GPU kernel into the engine

The goal is not to optimize the probe — it is to make the **engine's GEMV run on
the GPU** using the already-parity-proven kernel. This is the "desired
architecture" move: the quant kernel the reactor runs becomes a device kernel,
with the CPU path kept as the parity oracle.

### Step 1 — Make `a4p_iq4` a reusable kernel module (not a probe)

- Promote `tools/a4p_iq4.abv` → `src/` as a standalone device kernel module
  (like `a4_gemv.abv`), sized to the model's real tensor shapes, with a
  **byte-port `upload_w`** that takes the *actual* GGUF-decoded weight bytes.
- The host driver (`a4p_iq4.bv`) keeps the CPU reference, so parity stays a
  first-class gate.
- **Acceptance**: parity vs CPU reference on real tensor sizes (e.g. one
  projection row set of 2560 / 4352 rows), `PARITY_BAD=0`.

### Step 2 — Wire the reactor's IQ4_XS GEMV through the GPU

- In the reactor's GEMV phase (the `qb4_acc_iq4_xs` / `qb4_row` path), add a
  **GPU-backed branch**: when a device is present, the GEMV reads weights from
  the resident device array (via the session API from #280) and the activations
  from host→device, writes partials, and reduces on host.
- The CPU path remains the **oracle** and the **no-GPU fallback** (env-gated,
  so the default run stays bit-identical — per the existing `Q18_*` gate
  convention).
- **Acceptance**: with the GPU gate on, the engine's token chain is **identical**
  to the CPU golden (the quant decode is bit-identical; only the reduction order
  may differ → use the owner tolerance ruling: identical argmax + top-k set,
  `max|Δlogit| ≤ 1.0` — the same bar as A3R-I6/Q13-I2).

### Step 3 — Scale geometry to the real tensor layout

- The probe uses one work item = one 32-element super-block. The real GEMV has
  rows × cols that don't always divide by the work-item block size (see the
  1536/4352 divisibility finding). Define the work-item decomposition so the
  kernel covers a full tensor pass exactly (no partial-row special-casing),
  mirroring how the CPU `qb4_row` lays out the accumulation.
- **Coalescing**: resolve the G001/G002 warnings (cross-thread stride on `w`
  and `x`) by choosing a block layout where consecutive work items read
  consecutive bytes — this is the "probably efficient architecture" part.

### Step 4 — Parity + performance evidence

- **Parity gate**: GPU engine run == CPU golden (owner tolerance).
- **Performance evidence**: with the GPU GEMV live, measure the engine's
  decode t/s vs the CPU baseline (the 4m10s baseline). The #280 probe already
  shows the execute loop hits 90 % of the card ceiling, so the engine should
  move meaningfully once GEMV is offloaded.
- Record both in a report (`.opencode/plans/`), with the fingerprint/argv for
  traceability.

## Invariants (contract-first)

- **I1 (parity)**: with the GPU gate OFF (default), the engine is bit-identical
  to the CPU golden — no behavior change to the default run. Pinned by the
  existing Q18 golden.
- **I2 (quant decode is bit-identical)**: the GPU decode of a block must match
  the CPU decode of the same block **exactly** (the IQ4_XS decode is a pure
  function of the bytes). Pinned by `a4p_iq4` parity (PARITY_BAD=0) before it
  is wired in.
- **I3 (reduction tolerance)**: the only allowed difference between GPU and CPU
  is the accumulation order of the reduction → owner tolerance (argmax + top-k
  set + `max|Δlogit| ≤ 1.0`). Pinned by the Step 2 acceptance.
- **I4 (no silent fallback)**: the GPU path is env-gated and explicit; if no
  device is present the engine uses CPU and says so (no silent re-route).

## Open items / flags (no silent fallback)

- **Which tensor first**: pick ONE projection (e.g. the first attention QKV) as
  the integration target, not the whole model at once. This keeps the parity
  gate tractable.
- **Scale-geometry for non-divisible rows**: the 1536/4352 finding means the
  work-item decomposition must handle the remainder explicitly (a tail block),
  not silently drop it.
- **The f16 table**: `g_f16tab` (65,536 entries) is uploaded as a device array;
  confirm the upload cost is acceptable (it's a one-time ~256 KB HtoD, fine).
- **Coalescing (G001/G002)**: the probe currently has unproven coalescing
  warnings. Step 3 must resolve them for the real layout — this is where the
  "efficient architecture" payoff is.

## What this is NOT

- **Not a `.dbv`/`.dbvl` refactor** — decided (weights are already GGUF-parsed;
  tables are small; data-dialect buys no cleanliness, see DISCUSS 2026-12-19).
- **Not a performance chase** — the operator's rule: build the desired
  architecture first; performance follows from the correct layout.
- **Not a 5-lane expansion** — closed (row-count divisibility), see q20c-scope.

## Effort & sequencing

1. **Step 1** (probe → reusable kernel module, real tensor sizes, byte-port of
   actual weights) — small, parity-gated, independent.
2. **Step 2** (reactor GEMV through GPU, env-gated, CPU oracle) — the core
   integration.
3. **Step 3** (scale geometry + coalescing for the real layout) — the
   architecture work.
4. **Step 4** (parity + perf evidence, report).

Steps 1–2 are the critical path; 3 is the payoff; 4 is the proof.

## Status (2026-12-19)

- **Step 1 DONE** (`e8505d0`): `src/a4q_iq4_xs.{abv,bv}` — reusable batch-4
  IQ4_XS GEMV kernel at real geometry (512×2560, 136-B blocks), engine-exact
  `g_iq4nl` + `fp16_to_f32` tables, byte-port. CUDA lane active; decode
  bit-identical, per-block partials + GEMV within the f32 reduction tolerance
  (rel 1e-4, measured max 8.2e-5). `brievc test src` 42/42.
- **Step 2 BLOCKED on an operator decision** (residency architecture):
  - The model `Qwen3.8-27B-…-IQ3_S…gguf` is **12 GB**. The 3060 has **12 GB
    VRAM** (GPU 0 free ~10.5 GB, GPU 1 is busy). **Full-model device
    residency is infeasible** — the quant weights cannot all sit on-card.
  - So the GPU GEMV must operate on a **subset** of tensors, which is a
    design choice: (a) per-layer **streaming** (upload a layer's quant bytes,
    GEMV, swap) — VRAM-friendly but adds HtoD traffic; under the `PHB` host-
    bridge topology PCIe is ~16 GB/s, so streaming a 12 GB model per forward
    pass is ~0.75 s of pure upload, which can erase the GPU compute gain;
    (b) a **partial-residency** split (hot tensors resident, cold streamed);
    (c) keep GEMV on CPU, GPU only for the batch-prefill matmuls.
  - The reactor has **100 `qb4_row`/`q_row_dot` call sites** through a 4-
    worker × 59 KB generator. Rewiring them to batched GPU launches is a
    large, risky change to the bit-identical engine. **Which of (a)/(b)/(c),
    and whether the upload cost is acceptable, is the operator's call.**
- Steps 3–4 are downstream of the Step-2 decision.
