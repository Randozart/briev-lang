# Smoke Build Metrics

Smoke tests emit one JSON file per fixture, profile, and slot when `BRIEV_BUILD_METRICS_DIR` is set.
Each file records `fixture`, `profile`, `slot`, `compile_us`, `link_us`, `ir_reused` and `llvm_ir_blake3`.
No metrics are written when the environment variable is unset, so metrics remain env-only.

## Gate-local IR reuse (2026-12-22)

Quick and full gates create a fresh private `BRIEV_SMOKE_IR_DIR` under
`target` and remove it on shell exit. Direct Cargo runs normally compile
every fixture. Only the Tier-1 harness and sweep share LLVM output. Each
consumer copies the IR, links with its own inputs and runs independently.
Sanitizers and synthetic programs bypass sharing. A build with staged
persistent writes cannot publish reusable IR.

The fixture lock covers validation through copying. The native fixture
fingerprint covers the compiler, arguments, source, environment, resolved
inputs, failed lookups and artifact bytes. An IR entry uses its own key.
Delete the stamp before rebuilding. A failed build never publishes an
entry. Without dependency evidence the next consumer must compile again.
The compile interval includes lock wait, validation and copying on a hit.
Count `ir_reused` directly when checking saved compiler invocations.

## Corpus runtime input (2026-12-22)

Each daily-use corpus sweep compiles the runtime C file once to an
ephemeral LTO object on the first program fixture. Workers share that
result through the end of the sweep. A runtime compilation failure is
reported against each affected program. Library fixtures remain independent.
The per-fixture link interval excludes this shared step. Single-fixture
and sanitizer tests still compile the runtime with their own flags.
Compare whole sweep elapsed time when assessing this change.

## Estimating repeated link work

Use a fresh directory for each run. After collecting a complete run, pass its
directory and expected record floor to `python3 scripts/smoke_link_cost.py
"$BRIEV_BUILD_METRICS_DIR" --min-records 222`. Adjust the floor to the
independently verified selection. The report rejects missing or malformed
metrics. Hard links or symbolic links to the same file count once, before
applying the record floor. Distinct files count separately even with equal
contents, because legitimate repeated builds can produce identical records.
Use a fresh directory to prevent copied records from inflating the result.

The 20 December sample contained 222 records and 46 excess occurrences
grouped by fixture, profile and IR hash. Retaining the cheapest link per group
leaves at most 116.476457 seconds of repeated link work out of 390.252374
accumulated link seconds. Compilation accounted for 1654.722001 seconds.
Parallel durations overlap. These sums cannot predict elapsed savings.
A matching tuple does not establish that the linker inputs, flags, target,
runtime or environment agree. Never use this grouping as a cache key.

## Compiler latency and conformance

Set `BRIEV_PHASE_TIMINGS=1` for frontend substeps and, on a complete
`build --llvm`, seven elapsed intervals in microseconds on stderr.
The frontend interval includes its substeps. Verification includes
normalization. Allocation includes narrowing and escape checks. Glue/layout
includes plugin processing, external inputs and view preparation. Checked HIR
covers the final lowering. Codegen includes backend analysis. Write/verify
covers the remaining driver work until scope exit, including cleanup and
any linking. Early exits can omit stages. Measure process time separately.

As of 20 December, each HIR reclamation analysis snapshots the type universe
once. Owner graphs share that snapshot through Arc, just like their casting
graph. Reclamation must treat the snapshot as read-only, including pending
member diagnostics. Each owner keeps its own solve state. No result crosses
compilations. Host assembly register setup runs only on the first host assembly
function. The data parser compares ASCII keyword prefixes directly and keeps
Unicode lowercase semantics for other inputs.

`BRIEV_CONFORMANCE_JOBS` selects a positive worker count for the library
sweep. It defaults to four. The sweep caps workers by available parallelism
and source count, partitions sorted inputs and collects failures in input
order. Use one worker for comparisons involving shared process state.

## Separating compilation and linking

The smoke report also subtracts the cheapest compilation in each group
from its accumulated compilation time. The two minima may belong to
different records. Treat both figures as independent upper bounds on
repeated work. Neither figure establishes that a build can be reused.

Set `BRIEV_CONFORMANCE_TIMINGS` to a positive integer to report that many
slowest sources on stderr from the library conformance sweep. Use
`cargo test -p briev-compiler --lib conformance_sweep -- --nocapture`
to see successful runs. Ties follow discovery order. Timing is off by
default. The worker count, failure order and minimum coverage stay unchanged.

## Separating shared analysis from backend work

With `BRIEV_PHASE_TIMINGS=1`, a successful driver codegen call also
prints one `codegen_timings` line. The four fields use microseconds.

| Field | Includes |
| --- | --- |
| `setup` | Operator bindings, target selection and initial checks |
| `analysis` | Shared analysis of the prepared HIR and remaining AST inputs |
| `validation` | Ownership diagnostics, worker planning and capability checks |
| `backend` | Target configuration, generation and target-specific finalization |

These intervals sit inside `codegen`. Adding them to the enclosing value
would count the same work twice. Rounding and the caller's work can leave
a small difference. Failed calls can exit before the report. Compare runs
with the same compiler profile, target, source and verification options.

### Shared analysis substeps

With `BRIEV_PHASE_TIMINGS=1`, each invocation of the shared analysis
pipeline emits one `analysis_timings` line. The fields are consecutive
microsecond intervals. Read them in execution order.

- `transitions`, `dependencies`, `loops`, `swan_songs`, `density` and
  `modulo` cover graph construction and loop decisions.
- `inlining`, `batches`, `lifetime`, `collections`, `workers` and
  `accelerator` include the related planning and metadata work.
- `liveness`, `boundary`, `reclamation`, `overwrite`, `escapes`,
  `releases` and `destinations` separate ownership analysis and insertion.
- `parallel`, `tail` and `finalize` cover parallel-loop decisions, tail
  planning and final result construction, including region analysis.

The driver's shared analysis intervals fit inside its `analysis` field
in `codegen_timings`. Debug builds can also reconstruct HIR before the
first checkpoint. Keep alternate emission modes and parity audits separate
when comparing measurements. Multiple invocations can produce multiple
lines. These measurements provide no evidence that results are reusable
across program revisions.

### Ownership worker costs (2026-12-22)

With `BRIEV_PHASE_TIMINGS=1`, HIR reclamation reports `owner_timings`.
`roots` counts owners. The remaining fields sum elapsed microseconds
per owner. `clone` copies the registered graph, `build` seeds inputs
and visits the body, `solve` propagates constraints, `plan` constructs
call summaries and ownership facts, and `reduce` merges results in
owner order. Parallel intervals overlap. Compare a field across builds
with the same inputs and worker count. Use `analysis_timings reclamation`
for elapsed time. Registration and final reclassification lie outside
the worker totals.

### Interpreting sparse ownership timings (2026-12-22)

Isolated unbuilt return images no longer require their own component in
`plan`. The cost of seeding registered allocating owners once lies outside
`reduce`. Compare both worker totals with elapsed reclamation and whole
process time. Check emitted LLVM equality for each fixture before treating
a difference as a compiler speed change.
