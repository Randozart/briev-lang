---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T11:27:51+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "ada3d530238612ad678eabbd4fadb9666fda1814"
supersedes: []
superseded_by: []
related: []
---

# callable-prepared-abv

## Purpose

Expose preparation, execution and explicit typed output reads to native Briev callers of an imported accelerator module.

## Approach and alternatives

Reuse the generated scheduler and its typed ports. Use an exclusive, generation-checked session over a shared device allocation, prepare inputs once, execute the declared node chain and publish only a requested result. Keep run compatible. Check eligibility where device storage or host observations would invalidate deferred reads.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Build and typecheck native callers, exercise repeated execution, invalid lifecycle calls, fixed buffer types, and full output oracle on both drivers. Update runner guide and architecture notes and run repository gates.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-30T11:27:51+01:00 — Plan created before implementation.

## Implemented interface and verification

The native import receiver exposes prepare(), execute(session), close(session), and
typed upload/read methods named after its declared ports. The token is positive
and thread-affine. Arrays persist across executions, and host scalars restart
from their initializers. Compiling an imported module extends output lifetimes
through caller observation. Vulkan pipelines bind the same device-local
projection and CUDA kernels share a device allocation. Both execute the
generated reactor scheduler. The earlier [residency study](2026-11-30-110454-prepared-reactor-stdlib-residency.md)
used recorded submissions. This implementation reuses device resources and still
waits on individual dispatches.

The [native example](../../examples/gpu/prepared/host.bv) runs two stdlib dot!
nodes. Its initial device run exposed a SPIR-V vector-tile eligibility defect
at 32 elements. The fix selects the existing scalar cooperative path for
incomplete tiles. Check the device lifecycle, publication and prior one-shot
ABI using the abv_runner_parity integration suite and the ignored device
tests per driver. Run quick, complementary conformance, release build,
IR determinism, and toolchain matrix. Local verification logs are under
`target/callable-prepared/`.

- 2026-11-30T12:03:04+01:00 — Implemented typed prepared sessions for native imports. The full sweep exposed its missing native import driver, now exercised through the checked workspace CLI. Final quick gate passed 4190 tests and the complementary conformance sweep passed. All 8 non-device runner tests and five device tests per backend passed. RTX 3060 CUDA and Vulkan produced 2048 from the release example and 8192 after changing only weights in the integration test. Debug and release builds, SPIR-V validation, the tile arithmetic Kani proof and the 13-program IR determinism check passed. Praetor comparison found no new diagnostics. Clang 23 passed the available matrix workload, with two dataset-dependent workloads skipped because u.data was absent. This qualifies the demonstrated behavior, with no new latency measurements.
