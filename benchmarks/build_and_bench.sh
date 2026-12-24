#!/usr/bin/env bash
# Briev Optimization Benchmarks — Builds, times, and tags all benchmarks
#
# Every benchmark is tagged as either --runtime (FFI in hot loop, timing valid)
# or --optimizer (pure computation, LLVM may eliminate loop, timing meaningless).
# The harness detects precomputed binaries by size comparison and reports
# correctness for all.
#
# Usage:
#   bash benchmarks/build_and_bench.sh                          # all benchmarks
#   bash benchmarks/build_and_bench.sh --runtime                # runtime only
#   bash benchmarks/build_and_bench.sh --optimizer              # optimizer only
#   bash benchmarks/build_and_bench.sh --correctness            # output verification only
#   bash benchmarks/build_and_bench.sh iir_filter               # single benchmark
#   bash benchmarks/build_and_bench.sh --fuzz <N>               # with fuzzing

set -euo pipefail

# 2026-12-12: the timer is a separate process, so aborting this script used to leave
# it running (observed twice: 4:59:55 and 2:20:48). `jobs -p` does NOT cover it --
# the timer runs inside a command substitution, which is a child but not a job;
# verified twice that a trap alone does NOT reap it: the timer is a grandchild
# through `timeout` and gets reparented when its parent dies. The GUARANTEE is
# BENCH_TIME_CAP: every timer invocation is wrapped in `timeout`, so an orphan lives
# at most `cap` seconds (120 by default) instead of hours. The trap below is
# best-effort cleanup of direct children on top of that.
trap 'pkill -P $$ 2>/dev/null || true' EXIT INT TERM
cd "$(dirname "$0")/.."

[[ ${BENCH_REPS:-5} =~ ^[1-9][0-9]*$ ]] || { echo "BENCH_REPS must be positive" >&2; exit 1; }
BENCH_TIME_CAP=${BENCH_TIME_CAP:-120}
[[ $BENCH_TIME_CAP =~ ^([0-9]*[1-9][0-9]*([.][0-9]+)?|0*[.][0-9]*[1-9][0-9]*)$ ]] || {
    echo "BENCH_TIME_CAP must be a positive number of seconds" >&2
    exit 1
}
# 2026-12-23: exact toolchain flags shared by the builders and per-row records.
BRIEV_LINK_FLAGS=(
    -O3 -flto -march=native -ffp-contract=off
    -fdata-sections -ffunction-sections -Wl,--gc-sections
)
C_OPT_FLAGS=(-O3 -march=native)
C_FP_FLAGS=(-fno-fast-math -ffp-contract=off)

MODE="all"
SELECTED_BENCH=""
FUZZ_N=""
CORRECTNESS_ONLY=false
DERIVE_MODE=false

while [[ $# -gt 0 ]]; do
    case "$1" in
        --fuzz) FUZZ_N="$2"; shift 2 ;;
        --runtime)   MODE="runtime"; shift ;;
        --optimizer) MODE="optimizer"; shift ;;
        --correctness) CORRECTNESS_ONLY=true; shift ;;
        --derive)    DERIVE_MODE=true; MODE="derive"; shift ;;
        all)   MODE="all"; shift ;;
        *)     SELECTED_BENCH="$1"; MODE="single"; shift ;;
    esac
done

# ── RESULT COLLECTION ───────────────────────────────────────────
# Collected as "name|briev|c|ratio|winner|correctness|geometry|flags|bsys|csys|bwall|cwall".
declare -a RESULTS=()
# 2026-10-17 (suite tolerance): one broken benchmark must never abort the
# suite (the bridge_glue build failure silently ended every full run from
# 2026-10-13 — nobody saw a complete suite until 10-17). Entries are
# "name" (briev build failed → run skipped) or "name:C" (C reference
# failed → run skipped so a stale C binary can never feed the comparison).
# The suite still exits non-zero at the end so failures are loud.
declare -a BUILD_FAILURES=()
record_build_fail() { BUILD_FAILURES+=("$1"); }
build_failed() {
    local name="$1"
    local e
    for e in ${BUILD_FAILURES[@]+"${BUILD_FAILURES[@]}"}; do
        [ "${e%%:*}" = "$name" ] && return 0
    done
    return 1
}
record_result() {
    local correct="$6"
    local geometry="${7:-}" flags="${8:-}"
    local bsys="${9:-}" csys="${10:-}" bwall="${11:-}" cwall="${12:-}"
    # 2026-12-24: UNAVAILABLE is an explicit optional-prerequisite outcome for
    # the custom bridge checks (node/koffi). It is visible in the Correct
    # column and must not be read as PASS or as a benchmark failure.
    case "$correct" in
        MATCH|PASS|UNAVAILABLE) ;;
        *) build_failed "$1" || record_build_fail "$1: $correct" ;;
    esac
    RESULTS+=("$1|$2|$3|$4|$5|$correct|$geometry|$flags|$bsys|$csys|$bwall|$cwall")
}

print_summary_table() {
    local has_metadata=false
    echo ""
    echo "╔═══════════════════════════╦════════════╦════════════╦══════════╦════════╦═══════════╗"
    echo "║ Benchmark                 ║ Briev      ║ C          ║ Ratio    ║ Winner ║ Correct   ║"
    echo "╠═══════════════════════════╬════════════╬════════════╬══════════╬════════╬═══════════╣"
    for entry in "${RESULTS[@]}"; do
        IFS='|' read -r name briev c ratio winner correct geometry flags bsys csys bwall cwall <<< "$entry"
        printf "║ %-25s ║ %-10s ║ %-10s ║ %-8s ║ %-6s ║ %-9s ║\n" \
            "$name" "$briev" "$c" "$ratio" "$winner" "$correct"
        if [[ -n $geometry || -n $flags || -n $bsys ]]; then has_metadata=true; fi
    done
    echo "╚═══════════════════════════╩════════════╩════════════╩══════════╩════════╩═══════════╝"
    if [[ $has_metadata == true ]]; then
        echo ""
        echo "  Row metadata (geometry, flags, mean user/system/wall timing):"
        for entry in "${RESULTS[@]}"; do
            IFS='|' read -r name briev c ratio winner correct geometry flags bsys csys bwall cwall <<< "$entry"
            if [[ -z $geometry && -z $flags && -z $bsys ]]; then continue; fi
            echo "  $name"
            if [[ -n $geometry ]]; then echo "    geometry: $geometry"; fi
            if [[ -n $flags ]]; then echo "    flags: $flags"; fi
            if [[ -n $bsys ]]; then
                echo "    timing: Briev user=$briev sys=$bsys wall=$bwall; C user=$c sys=$csys wall=$cwall"
            fi
        done
    fi
}

# ── TAGS ──────────────────────────────────────────────────────────────
# Every benchmark must be tagged as runtime or optimizer.
#   runtime:   FFI call in hot loop body → timing is meaningful
#   optimizer: All const inputs, no FFI in hot loop → LLVM may eliminate

declare -A TAG
# 2026-08-06 (accel plan): per-benchmark extra env + default timing bound.
# nbody_newton_accel needs BODYCOUNT (get_env_int! default 0 → empty sim) and a
# modest bound (each step is O(BODYCOUNT); 50M steps × 2048 bodies is ~1e11).
declare -A BENCH_ENV
# 2026-12-12 (measured): SEVEN benchmarks ignore BOUND — their workload is fixed in
# the source (ring_buffer: `const TOTAL: Int = 50_000_000`): ring_buffer,
# async_counters_idio, recommender, ws_frame, precompute_sum, bit_clear, iir_filter.
# BENCH_BOUND cannot scale them; their measured runtime is the truth and
# BENCH_TIME_CAP is the only bound that applies.
#
# nbody_newton_accel does not blow up because of its step bound: it exceeds 25 s at
# BOUND=1000 (>2e6 inner steps should be milliseconds), so its accel entry-loop is
# the suspect. Excluded from the timed suite until diagnosed (BUGS.md 2026-12-12).
BENCH_ENV[nbody_newton_accel]="BODYCOUNT=2048"
declare -A BENCH_BOUND
BENCH_BOUND[nbody_newton_accel]=50000
# Per-benchmark compile-time normalization budget used by build_bench and the
# recorded row flags.
declare -A BENCH_BUDGET
BENCH_BUDGET[nbody_newton]=2048
BENCH_BUDGET[nbody_newton_accel]=2048
BENCH_BUDGET[nbody_sqrt]=2048
BENCH_BUDGET[nbody_sqrt_idio]=2048
TAG[iir_filter]=optimizer
TAG[precompute_sum]=optimizer
TAG[const_heavy]=optimizer
TAG[async_counters_idio]=optimizer
TAG[ring_buffer]=runtime
TAG[async_counters_sym]=runtime
TAG[async_counters_runtime]=runtime
TAG[float_math]=runtime
TAG[float_math_nonzero]=runtime
TAG[sparse_dispatch]=runtime
TAG[print_loop]=runtime
TAG[nbody_newton]=runtime
TAG[nbody_newton_accel]=runtime
TAG[nbody_sqrt]=runtime
TAG[nbody_sqrt_idio]=runtime
TAG[fasta]=runtime
TAG[fannkuch_redux]=runtime
TAG[mandelbrot]=runtime
TAG[kalman_filter_runtime]=runtime
TAG[knucleotide]=runtime
TAG[cancel_math]=runtime
TAG[bridge_glue]=runtime
TAG[bridge_multi]=runtime
TAG[bit_clear]=runtime
TAG[queue_drain]=runtime
TAG[queue_drain_sym]=runtime
TAG[queue_drain_idio]=runtime
TAG[stack_push_pop]=runtime
TAG[interval_step]=runtime
TAG[gpu/saxpy]=runtime
TAG[iir_filter_runtime]=runtime
# 2026-10-17 (sweep): the UTF8_ops entry is RETIRED — `utf8_ops.bv` moved to
# benchmarks/archive/legacy-stdlib/ in 80c89d4c when its dependencies
# (std/core/ring_buffer, std/types/UTF8view) were deleted, so the entry can
# never build again (adjudicated in benchmarks/results/2026-09-30-b1-rebaseline.md
# §5). Every run recorded a false BUILD-FAIL/SKIP row for it. The C reference
# (utf8_ops_c.c) stays for the archive.
TAG[ring_buffer_runtime]=runtime
TAG[precompute_sum_runtime]=runtime
TAG[binary_trees]=runtime
TAG[meld-bridge]=runtime
TAG[meld-bridge-sym]=runtime
# 2026-07-31: Real-program periodic-guard benchmarks.
TAG[telemetry_stream]=runtime
TAG[pid_control]=runtime
TAG[matrix_pipeline]=runtime
TAG[accumulator_flush]=runtime
TAG[sweep_sparse]=runtime
TAG[sweep_mid]=runtime
TAG[sweep_dense]=runtime
TAG[sweep_arr]=runtime
TAG[series_converge]=runtime
TAG[global_lifetime]=runtime
TAG[deep_recursion]=runtime
TAG[arena_churn]=runtime
TAG[linked_list]=runtime
TAG[hash_ops]=runtime
TAG[hash_ops_idio]=runtime
TAG[enemy_swarm]=runtime
TAG[recommender]=runtime
TAG[ws_frame]=runtime
TAG[fsm_dispatch]=runtime
TAG[arena_bump]=runtime
TAG[spsc_ring]=runtime
# 2026-10-09 (T2b): hot-loop-over-slice — measures the contiguous-slice
# zero-copy VIEW vs the copy path. Self-contained (Briev vs Briev A/B); no C
# reference, so it is NOT in the BENCHMARKS timing list (would SKIP on the
# missing C ref). Built+timed ad hoc for the T2b A/B; see the plan.
TAG[slice_reduce]=runtime

BENCHMARKS=(
    "iir_filter"
    "precompute_sum"
    "const_heavy"
    "async_counters_idio"
    # "utf8_ops" retired 2026-10-17 — source archived in 80c89d4c, deps deleted
    # (benchmarks/results/2026-09-30-b1-rebaseline.md §5).
    "ring_buffer"
    # "async_counters_sym"   # excluded from timing (40 min at 50M)
    "float_math"
    "float_math_nonzero"
    "sparse_dispatch"
    "print_loop"
    "nbody_newton"
    "nbody_newton_accel"   # accel entry-loop over bodies (Design A); needs BODYCOUNT env
    "nbody_sqrt"
    "nbody_sqrt_idio"
    "fasta"
    "fannkuch_redux"
    "mandelbrot"
    "kalman_filter_runtime"
    "knucleotide"
    "cancel_math"
    "bit_clear"
    "queue_drain"       # generic obj (RingBuffer<Int>) via std/collections.bv + countdown
    "queue_drain_sym"    # mirrors C step-for-step (enabled 2026-08-01: the missing import is fixed)
    "queue_drain_idio"   # Briev-native drain (enabled 2026-08-01: import { List } added; matches queue_drain_sym)
    "stack_push_pop"    # generic obj (Stack<Int, 256>) push/pop cycle via <- ops
    "interval_step"
    # 2026-07-31: Real-program periodic-guard benchmarks (countdown dispatch A/B).
    "telemetry_stream"
    "pid_control"
    "matrix_pipeline"
    "accumulator_flush"
    "sweep_sparse"
    "sweep_mid"
    "sweep_dense"
    "sweep_arr"     # Float[16] array-state sweep — array machinery is competitive (1.17x)
    "series_converge"   # watchdog liveliness — fires print_best(x) on convergence
    "global_lifetime"   # garbage-scheduled heap buffer (free after last consumer)
    "deep_recursion"    # runtime-depth recursion
    "arena_churn"       # tick-local 64-byte allocation and reuse
    "linked_list"       # Malloc# heap nodes + pointer chasing
    "hash_ops"          # hash-indexed flat table ops
    "hash_ops_idio"     # idiomatic HashMap via std/collections.bv — restored
    #                     # 2026-08-18: the map is a real 2*N open-addressing
    #                     # table (never fills); the C reference mirrors that
    #                     # structure (was a 256-ring, a different workload).
    #                     # Verified MATCH at BOUND=50M, ~1.05x parity.
    "enemy_swarm"       # SoA reactive swarm (array-state)
    # 2026-10-16 (plan 2026-10-16-cpp-vs-briev-contributor-findings.md):
    # neighborhood-CF recommender core, derived from Otto Westerlund's
    # cpp-vs-briev corpus (attributed in the .bv header). Self-contained —
    # the MovieLens inputs are synthesized in-program by a shared LCG, so
    # the correctness gate is byte-stable. Multi-node async + defn-extracted
    # hot kernel; compiles clean at -O2/-O3.
    "recommender"
    # 2026-10-18 (fixture campaign, fixture 1): WebSocket frame-codec decode
    # (RFC 6455) — deterministic corpus spanning all three length encodings
    # and masked/unmasked; per-byte codec-call checksum. The gate that found
    # the sequential-guard fall-through bug (BUGS.md 2026-10-18).
    "ws_frame"
    "fsm_dispatch"  # fixture 4: exhaustive TCP-subset FSM dispatch
    "arena_bump"    # fixture 3: contract-proven bump allocator + reset
    "spsc_ring"     # fixture 2: SPSC ring, acquire/release atomics
    "bridge_glue"
    "bridge_multi"
    # "gpu/saxpy"        # no .bv file exists
    # "meld-bridge"      # no .bv file exists
    # "meld-bridge-sym"  # no .bv file exists
)

# ── DERIVE BENCHMARKS ─────────────────────────────────────────────────
# These benchmarks use derivation-only .bv files (:= { ... } without body).
# The pipeline: briev derive --stochastic → .opt.bv → compile → time.
# Results appear in a separate "MCMC Optimized" column.

DERIVE_BENCHMARKS=(
    "popcount_derive"
    "minmax_derive"
    "abs_derive"
)

# ── BUILD FUNCTIONS ───────────────────────────────────────────────────

build_bench() {
    local name="$1"

    echo ""
    echo "================================================"
    echo "  Building: $name  (tag: ${TAG[$name]})"
    echo "================================================"

    local bin="benchmarks/${name}"
    rm -f "$bin" "benchmarks/${name}.o" "benchmarks/${name}.ll" "benchmarks/${name}_c" "benchmarks/${name}_c.o"

    # 2026-07-27: Skip if no .bv file (e.g. bridge_glue uses Makefile).
    if [ ! -f "benchmarks/${name}.bv" ]; then
        echo "  No .bv source — custom build"
        return 0
    fi

    local budget=${BENCH_BUDGET[$name]:-256}

    # 2026-07-10: Set BOUND so getenv_int# at module init evaluates correctly.
    # Without this, benchmarks using getenv_int#("BOUND") get N=0 and all loops
    # are dead code (zero iterations → output "0" instead of correct checksum).
    # 2026-07-14: --llvm removed — compiler now produces binary by default.
    # 2026-12-14: the one-step fallback names its runtime explicitly.
    # Deleting shared objects here breaks concurrent links. Any future
    # cleanup must be confined to artifacts owned by this invocation.
    # 2026-12-12 (measured: benchmarks/results/2026-12-12-runtime-cost-budget.md):
    # the default is 50 M steps and every benchmark is timed 5 repetitions x 2
    # binaries, so the suite is ~2 h BY DESIGN. BENCH_REPS and BENCH_TIME_CAP are
    # the levers; the cap is also the backstop for a wrong bound.
    local bound="${BOUND:-50000000}"
    if [ -n "${BENCH_BOUND[$name]:-}" ]; then
        bound="${BENCH_BOUND[$name]}"
    fi
    if [ "${QUICK:-0}" = "1" ]; then
        case "$name" in
            nbody_newton|nbody_sqrt|nbody_sqrt_idio)
                bound=5000000
                ;;
        esac
    fi
    # 2026-08-06 (fix): `env` is required — a variable EXPANSION (e.g.
    # ${BENCH_ENV[$name]} -> "BODYCOUNT=2048") is treated by bash as a command
    # name, not an env assignment, so the direct `BOUND=.. $EXP cmd` form
    # fails with "BODYCOUNT=2048: command not found". `env` handles it.
    env BOUND="$bound" ${BENCH_ENV[$name]:+"${BENCH_ENV[$name]}"} ./target/release/brievc build "benchmarks/${name}.bv" \
        --out benchmarks --optimize-budget "$budget" 2>&1 \
        || return 1

    if [ ! -f "$bin" ]; then
        # 2026-07-26: One-step link with briev_rt.c (no pre-compiled .o files).
        # This avoids duplicate symbol conflicts between FFI cache objects
        # and the harness's separate briev_rt.o.
        clang "${BRIEV_LINK_FLAGS[@]}" "benchmarks/${name}.ll" "lib/runtime/briev_rt.c" \
            -o "$bin" -lm 2>&1 \
            || return 1
    fi
    if [ -f "$bin" ]; then
        echo "  Briev binary ready."
    else
        echo "  (no binary — linking deferred)"
    fi
}

# ── DERIVE BUILD ──────────────────────────────────────────────────────

# Build a derivation benchmark: run briev derive --stochastic, then compile .opt.bv
build_derive_bench() {
    local name="$1"
    local bv_file="benchmarks/${name}.bv"
    local derive_opt="benchmarks/${name}.opt.bv"

    if [ ! -f "$bv_file" ]; then
        echo "  SKIP — no .bv source: $bv_file"
        return 1
    fi

    echo "  Deriving: $name"

    # Step 1: Run derivation + MCMC to produce .opt.bv
    BOUND=50000000 ./target/release/brievc derive --stochastic --iterations 10000 "$bv_file" 2>&1 | sed 's/^/    /'

    if [ ! -f "$derive_opt" ]; then
        echo "  SKIP — no .opt.bv produced (derive step may have failed)"
        return 1
    fi

    # Step 2: Build the .opt.bv into a binary
    echo "  Building MCMC-optimized binary..."
    BOUND=50000000 ./target/release/brievc build "$derive_opt" --out benchmarks 2>&1 | sed 's/^/    /'

    local bin="benchmarks/${name}_mcmc"
    if [ -f "benchmarks/${name}.ll" ]; then
        clang "${BRIEV_LINK_FLAGS[@]}" "benchmarks/${name}.ll" "lib/runtime/briev_rt.c" \
            -o "$bin" -lm 2>&1 | sed 's/^/    /'
    fi

    if [ -f "$bin" ]; then
        echo "  MCMC binary ready."
        return 0
    else
        echo "  SKIP — no MCMC binary produced"
        return 1
    fi
}

build_c() {
    local name=$1
    local src
    if [ -f "benchmarks/${name}_c.c" ]; then
        src="benchmarks/${name}_c.c"
    else
        # 2026-07-27: No direct C source — check for cross-reference.
        # 2026-10-17: a cross-reference is NOT a build failure — the timing
        # phase reads `benchmarks/${ref_name}_c`, built by the reference's own
        # build_c call (builds run before any timing). Returning 1 here made
        # the build-failure tolerance record a false `queue_drain_idio:C`
        # BUILD-FAIL and skip its row. Only a missing cross-ref target (or a
        # failed clang, guarded below) is a real failure.
        local ref_name="${BRIEV_CROSS_REF[$name]:-}"
        if [ -n "$ref_name" ] && [ -f "benchmarks/${ref_name}_c.c" ]; then
            echo "  No C source — uses ${ref_name}_c for cross-reference timing"
            return 0
        fi
        return 1
    fi

    # 2026-12-14: use the same floating-point contract as Briev's default.
    # Fast math changed the Kalman and sweep results at the timed bound.
    # Keep target optimization while preserving source order and rounding.
    echo "  Building C reference..."
    # 2026-12-22: split optional flags once without expanding filename globs.
    local -a flags=()
    read -r -a flags <<< "${extra_flags:-}"
    if ! clang "${C_OPT_FLAGS[@]}" -o "benchmarks/${name}_c" "$src" "${flags[@]}" "${C_FP_FLAGS[@]}" -lm 2>&1; then
        return 1
    fi
    echo "  C binary ready."
}

# ── TIMING HARNESS ────────────────────────────────────────────────────

# Native-only correctness: run the Briev binary at a smoke and timed bound,
# require a clean exit (and non-empty timed output), never a C comparison.
check_native() {
    local name=$1 bin=$2 bound=$3 cap=$4 require_output=${5:-0}
    LAST_CORRECTNESS=FAIL
    echo "  checking BOUND=$bound"
    if ! env ${BENCH_ENV[$name]:+"${BENCH_ENV[$name]}"} BOUND="$bound" timeout -k 2 "$cap" "$bin" >"$work/briev" 2>"$work/err"; then
        echo "  Briev failed or timed out"
        head -c 200 "$work/err" >&2
        return 1
    fi
    telemetry_only "$work/err" || return 1
    if [[ $require_output == 1 && ! -s "$work/briev" ]]; then
        echo "  timed output is empty"
        return 1
    fi
    LAST_CORRECTNESS=PASS
    return 0
}

# Run a correctness-only row: compile and output-check it against its C
# reference at the smoke and effective bounds, but never time it and never
# record a ratio or winner. 2026-12-24 (WP-F) — replaces misleading ratios for
# timer-granular/folded rows with an explicit class.
run_correctness_only() {
    local name=$1 bin=$2 ref=$3 bound=$4 cap=${BENCH_TIME_CAP}
    local geometry flags
    geometry=$(benchmark_geometry "$name" "$bound")
    flags=$(benchmark_flags "$name")
    if ! check_pair "$name" "$bin" "$ref" 5 10 1 ||
       ! check_pair "$name" "$bin" "$ref" "$bound" "$cap" 0; then
        echo "  correctness: $LAST_CORRECTNESS"
        record_result "$name" "" "" "" "correctness-only" "$LAST_CORRECTNESS" "$geometry" "$flags"
        return
    fi
    echo "  correctness: MATCH (correctness-only — no timing ratio)"
    record_result "$name" "" "" "" "correctness-only" MATCH "$geometry" "$flags"
}

# Run a Briev-native benchmark with no C reference. It never records a
# winner/ratio; timing is reported for observation only.
run_native_only() {
    local name=$1 bin=$2 bound=$3 reps=${BENCH_REPS:-5} cap=$BENCH_TIME_CAP
    local geometry flags
    geometry=$(benchmark_geometry "$name" "$bound")
    flags=$(benchmark_flags "$name")
    if ! check_native "$name" "$bin" 5 10 0 ||
       ! check_native "$name" "$bin" "$bound" "$cap" 1; then
        echo "  correctness: $LAST_CORRECTNESS"
        record_result "$name" "" "" "" "native" "$LAST_CORRECTNESS" "$geometry" "$flags"
        return
    fi
    if [[ $CORRECTNESS_ONLY == true ]]; then
        record_result "$name" "" "" "" "native" PASS "$geometry" "$flags"
        return
    fi
    local samples="$work/native.samples" i sample
    : > "$samples"
    for ((i=0;i<reps;i++)); do
        if ! sample=$(time_sample "$name" "$bound" "$bin" native); then
            echo "  timing failed at BOUND=$bound, sample $((i+1))"
            record_result "$name" "" "" "" "native" FAIL "$geometry" "$flags"
            return
        fi
        printf '%s\n' "$sample" >> "$samples"
    done
    local b_u b_s b_w
    b_u=$(awk '{u+=$1} END {printf "%.6f", u/NR}' "$samples")
    b_s=$(awk '{s+=$2} END {printf "%.6f", s/NR}' "$samples")
    b_w=$(awk '{w+=$3} END {printf "%.6f", w/NR}' "$samples")
    echo "  Briev-native (no C parity): ${b_u}s user, ${b_s}s sys, ${b_w}s wall"
    record_result "$name" "${b_u}s" "-" "N/A" "native" PASS "$geometry" "$flags" \
        "${b_s}s" "-" "${b_w}s" "-"
}

# 2026-12-14: use a fresh timer in a private directory. Never reuse
# unchecked binaries or fall back to cleaning the shared temporary root.
work=$(mktemp -d)
trap 'pkill -P $$ 2>/dev/null || true; rm -rf -- "$work"' EXIT
TIMER_BIN="$work/timer"
cat > "$work/timer.c" << 'CEOF'
#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <sys/wait.h>
#include <sys/resource.h>
#include <time.h>
#include <unistd.h>

// 2026-07-21: wait4 excludes parent fork/wait CPU. The warmup preheats the
// dynamic linker and cache.
// 2026-12-23: report user CPU (the comparison metric), system CPU, and
// monotonic wall time so page-fault/IO cost and scheduling are visible.
static double seconds_between(const struct timespec *start, const struct timespec *end) {
    return (double)(end->tv_sec - start->tv_sec)
        + (double)(end->tv_nsec - start->tv_nsec) / 1e9;
}

static int run(char **argv, struct rusage *usage, double *wall) {
    struct timespec begin, end;
    if (clock_gettime(CLOCK_MONOTONIC, &begin) != 0) { perror("clock_gettime"); return 1; }
    pid_t pid = fork();
    if (pid < 0) { perror("fork"); return 1; }
    if (pid == 0) {
        if (!freopen("/dev/null", "w", stdout)) _exit(126);
        execvp(argv[0], argv);
        _exit(127);
    }
    int status;
    pid_t result;
    do { result = wait4(pid, &status, 0, usage); } while (result < 0 && errno == EINTR);
    if (result != pid) { perror("wait4"); return 1; }
    if (clock_gettime(CLOCK_MONOTONIC, &end) != 0) { perror("clock_gettime"); return 1; }
    *wall = seconds_between(&begin, &end);
    if (WIFSIGNALED(status)) {
        fprintf(stderr, "%s died from signal %d\n", argv[0], WTERMSIG(status));
        return 1;
    }
    return WIFEXITED(status) ? WEXITSTATUS(status) : 1;
}

int main(int argc, char **argv) {
    if (argc < 2) return 1;
    struct rusage usage;
    double wall = 0;
    if (run(argv + 1, &usage, &wall)) { fputs("warmup failed\n", stderr); return 1; }
    if (run(argv + 1, &usage, &wall)) { fputs("measurement failed\n", stderr); return 1; }
    printf("%.6f %.6f %.6f\n",
        usage.ru_utime.tv_sec + usage.ru_utime.tv_usec / 1e6,
        usage.ru_stime.tv_sec + usage.ru_stime.tv_usec / 1e6,
        wall);
    return 0;
}
CEOF
gcc -O2 -o "$TIMER_BIN" "$work/timer.c"


# ── SIZE-GATED PRECOMPUTE DETECTION ──────────────────────────────────

# Returns true (0) if the benchmark is precompute_ok.
# Checks: briev binary .text size < 25% of C binary .text size,
#         or briev binary is missing (linking failed).
is_precompute_ok() {
    local name="$1"
    local briev_bin="benchmarks/${name}"
    local c_bin="benchmarks/${BRIEV_CROSS_REF[$name]:-$name}_c"

    # Optimizer-tagged benchmarks are always precompute_ok
    if [ "${TAG[$name]}" = "optimizer" ]; then
        return 0
    fi

    # Missing briev binary → no timing possible
    if [ ! -f "$briev_bin" ]; then
        return 0
    fi

    # Size comparison
    local briev_text=0
    local c_text=0
    if command -v size &>/dev/null; then
        briev_text=$(size "$briev_bin" 2>/dev/null | tail -1 | awk '{print $1}')
        if [ -f "$c_bin" ]; then
            c_text=$(size "$c_bin" 2>/dev/null | tail -1 | awk '{print $1}')
        fi
        if [ "$briev_text" -eq 0 ]; then
            return 0
        fi
        if [ "$c_text" -gt 0 ] && [ "$briev_text" -lt $(( c_text / 4 )) ]; then
            return 0
        fi
    fi

    return 1
}

# ── Cross-benchmark correctness references ──────────────────────────
# Some benchmarks (e.g. queue_drain_idio) have no C reference of their own —
# they are compared against a different benchmark's C reference (e.g.
# queue_drain_sym_c). The BRIEV_CROSS_REF array maps (benchmark, c_ref).
declare -A BRIEV_CROSS_REF

# 2026-12-23 (WP-B/C): benchmarks with no semantically matched C reference.
# They run Briev correctness/timing only and never produce a C ratio. The
# former queue_drain_idio -> queue_drain_sym cross-reference compared a real
# List drain against a counter-only C loop; classify it native-only until a
# matched C queue implementation exists.
declare -A BRIEV_NATIVE_ONLY
BRIEV_NATIVE_ONLY["queue_drain_idio"]=1

# 2026-12-24 (plan 2026-12-24-075823-benchmark-validity-completion.md, WP-F):
# Rows kept for compile and correctness evidence whose timings are not a valid
# C-parity measure (the timer cannot resolve them, or LLVM folds the work).
# They are still built and matched against their C references at BOUND=5 and
# the effective bound, but never timed and never contribute a ratio/winner.
declare -A BENCH_CORRECTNESS_ONLY
BENCH_CORRECTNESS_ONLY[deep_recursion]=1
BENCH_CORRECTNESS_ONLY[series_converge]=1
BENCH_CORRECTNESS_ONLY[bit_clear]=1

# 2026-12-24: Fixed-work rows ignore BOUND (the workload is fixed in the
# source), so per-row geometry must say WORK=fixed instead of claiming BOUND
# selected the work. Keep this set identical to FIXED_WORK in
# tests/benchmark_compile.rs; that test pins both declarations.
declare -A BENCH_FIXED_WORK
BENCH_FIXED_WORK[async_counters_idio]=1
BENCH_FIXED_WORK[bit_clear]=1
BENCH_FIXED_WORK[iir_filter]=1
BENCH_FIXED_WORK[precompute_sum]=1
BENCH_FIXED_WORK[recommender]=1
BENCH_FIXED_WORK[ring_buffer]=1
BENCH_FIXED_WORK[ws_frame]=1

# Describe the effective run geometry and the exact build/link flags for each
# result row. Geometry includes values that override BOUND or scale the work.
benchmark_geometry() {
    local name=$1 bound=$2
    local geometry
    if [[ -n ${BENCH_FIXED_WORK[$name]:-} ]]; then
        geometry="WORK=fixed(BOUND ignored)"
    else
        geometry="BOUND=$bound"
    fi
    if [[ -n ${BENCH_ENV[$name]:-} ]]; then geometry+=" ENV=[${BENCH_ENV[$name]}]"; fi
    geometry+=" REPS=${BENCH_REPS:-5} CAP=${BENCH_TIME_CAP}s"
    if [[ -n ${BENCH_CORRECTNESS_ONLY[$name]:-} ]]; then
        geometry+=" CLASS=correctness-only"
    fi
    if [[ -n ${BRIEV_NATIVE_ONLY[$name]:-} ]]; then
        geometry+=" C_REF=native-only"
    elif [[ -n ${BRIEV_CROSS_REF[$name]:-} ]]; then
        geometry+=" C_REF=${BRIEV_CROSS_REF[$name]}"
    fi
    printf '%s' "$geometry"
}

benchmark_flags() {
    local name=$1
    local budget=${BENCH_BUDGET[$name]:-256}
    local cflags="${C_OPT_FLAGS[*]}"
    if [[ -n ${extra_flags:-} ]]; then cflags+=" ${extra_flags}"; fi
    cflags+=" ${C_FP_FLAGS[*]} -lm"
    printf 'Briev[optimize-budget=%s, link=%s -lm]; C[%s]' \
        "$budget" "${BRIEV_LINK_FLAGS[*]}" "$cflags"
}

# ── CORRECTNESS CHECK ────────────────────────────────────────────────

LAST_CORRECTNESS=""

# 2026-12-14: share validation and timing across native and derive paths.
# Check the smoke case and actual geometry. Only compare successful children.
check_pair() {
    local name=$1 bin=$2 ref=$3 bound=$4 cap=$5 allow_empty=${6:-0} rc
    LAST_CORRECTNESS=FAIL
    echo "  checking BOUND=$bound"
    # 2026-08-09 (Bug 5): diagnostics must never match as output. Since
    # 2026-09-30 device timestamps are legitimate Briev stderr telemetry.
    if ! env ${BENCH_ENV[$name]:+"${BENCH_ENV[$name]}"} BOUND="$bound" timeout -k 2 "$cap" "$bin" >"$work/briev" 2>"$work/err"; then
        echo "  Briev failed or timed out"
        head -c 200 "$work/err" >&2
        return 1
    fi
    telemetry_only "$work/err" || return 1
    if ! env ${BENCH_ENV[$name]:+"${BENCH_ENV[$name]}"} BOUND="$bound" timeout -k 2 "$cap" "$ref" >"$work/c" 2>"$work/err" || [[ -s "$work/err" ]]; then
        echo "  C reference failed or timed out"
        head -c 200 "$work/err" >&2
        return 1
    fi
    local -a compare_args=()
    if [[ $allow_empty == 1 ]]; then compare_args+=(--allow-empty); fi
    if python3 benchmarks/compare_output.py "${compare_args[@]}" "$work/briev" "$work/c"; then
        LAST_CORRECTNESS=MATCH
        return 0
    else
        rc=$?
        if (( rc == 2 )); then LAST_CORRECTNESS=MISMATCH; fi
        return 1
    fi
}

telemetry_only() {
    awk '!/^# gpu_time: / {print substr($0,1,200) > "/dev/stderr"; exit 1}' "$1"
}

time_sample() {
    local name=$1 bound=$2 bin=$3 side=$4 sample
    sample=$(env ${BENCH_ENV[$name]:+"${BENCH_ENV[$name]}"} BOUND="$bound" timeout -k 2 "$BENCH_TIME_CAP" "$TIMER_BIN" "$bin" 2>"$work/err") || {
        head -c 200 "$work/err" >&2
        return 1
    }
    if [[ $side == C && -s "$work/err" ]]; then return 1; fi
    telemetry_only "$work/err" || return 1
    [[ $sample =~ ^[0-9]+[.][0-9]{6}[[:space:]]+[0-9]+[.][0-9]{6}[[:space:]]+[0-9]+[.][0-9]{6}$ ]] || return 1
    echo "$sample"
}

run_pair() {
    local name=$1 bin=$2 ref=$3 label=$4 bound=$5
    local reps=${BENCH_REPS:-5} cap=$BENCH_TIME_CAP
    local geometry flags
    geometry=$(benchmark_geometry "$name" "$bound")
    flags=$(benchmark_flags "$name")
    # BOUND=5 is a smoke/exit check: many periodic-output benchmarks have not
    # printed yet, so only that call allows empty matching streams.
    if ! check_pair "$name" "$bin" "$ref" 5 10 1 ||
       ! check_pair "$name" "$bin" "$ref" "$bound" "$cap" 0; then
        echo "  correctness: $LAST_CORRECTNESS"
        record_result "$name" "" "" "" "" "$LAST_CORRECTNESS" "$geometry" "$flags"
        return
    fi
    if [[ $label == precomputed ]]; then
        record_result "$name" precomputed "" "" "" MATCH "$geometry" "$flags"
        return
    fi
    if [[ $CORRECTNESS_ONLY == true ]]; then
        record_result "$name" "" "" "" "" MATCH "$geometry" "$flags"
        return
    fi
    local briev_samples="$work/briev.samples" c_samples="$work/c.samples"
    : > "$briev_samples"
    : > "$c_samples"
    local i sample
    for ((i=0;i<reps;i++)); do
        if ! sample=$(time_sample "$name" "$bound" "$bin" "$label"); then
            echo "  timing failed at BOUND=$bound, pair $((i+1))"
            record_result "$name" "" "" "" "" FAIL "$geometry" "$flags"
            return
        fi
        printf '%s\n' "$sample" >> "$briev_samples"
        if ! sample=$(time_sample "$name" "$bound" "$ref" C); then
            echo "  timing failed at BOUND=$bound, pair $((i+1))"
            record_result "$name" "" "" "" "" FAIL "$geometry" "$flags"
            return
        fi
        printf '%s\n' "$sample" >> "$c_samples"
    done
    local stats b_u b_s b_w c_u c_s c_w ratio winner status
    if ! stats=$(python3 benchmarks/bench_stats.py "$briev_samples" "$c_samples" "$label"); then
        echo "  timing statistics failed at BOUND=$bound"
        record_result "$name" "" "" "" "" FAIL "$geometry" "$flags"
        return
    fi
    IFS=$'\t' read -r b_u b_s b_w c_u c_s c_w ratio winner status <<< "$stats"
    if [[ $status == UNRESOLVED ]]; then
        echo "  $label: ${b_u}s user, ${b_s}s sys, ${b_w}s wall"
        echo "  C:     ${c_u}s user, ${c_s}s sys, ${c_w}s wall"
        echo "  Ratio: unresolved (zero user CPU on at least one side)"
        echo "  Geometry: $geometry"
        echo "  Flags: $flags"
        record_result "$name" "${b_u}s" "${c_u}s" N/A "" UNRESOLVED "$geometry" "$flags" \
            "${b_s}s" "${c_s}s" "${b_w}s" "${c_w}s"
        return
    fi
    echo "  $label: ${b_u}s user, ${b_s}s sys, ${b_w}s wall"
    echo "  C:     ${c_u}s user, ${c_s}s sys, ${c_w}s wall"
    echo "  Ratio: ${ratio}x  →  ${winner} wins"
    echo "  Geometry: $geometry"
    echo "  Flags: $flags"
    record_result "$name" "${b_u}s" "${c_u}s" "${ratio}x" "$winner" MATCH "$geometry" "$flags" \
        "${b_s}s" "${c_s}s" "${b_w}s" "${c_w}s"
}

# ── BENCHMARK RUNNER ─────────────────────────────────────────────────

# Run one custom bridge lane and classify its exit status. Exit 0 = matched,
# 77 = a documented optional prerequisite is unavailable, anything else =
# FAIL. Output is indented as before so the row remains readable.
bridge_run() {
    local label=$1 rc=0
    shift
    "$@" 2>&1 | sed 's/^/    /' || rc=$?
    case $rc in
        0) echo "  $label: PASS" ;;
        77) echo "  $label: UNAVAILABLE (optional prerequisite missing)" ;;
        *) echo "  $label: FAIL (exit $rc)" ;;
    esac
    return "$rc"
}

# Custom bridge rows are not timed C-ratio rows: record a consistent class
# (Winner column) and explicit verdict (Correct column), no placeholder in the
# Briev/C/Ratio cells.
record_bridge_result() {
    local name=$1 verdict=$2
    case "$verdict" in
        PASS|UNAVAILABLE) ;;
        *) verdict=FAIL ;;
    esac
    record_result "$name" "" "" "" "bridge" "$verdict" "CLASS=bridge"
}

bench_self_term() {
    local name="$1"
    local briev_bin="benchmarks/${name}"
    # 2026-07-27: Cross-reference C binary — for benchmarks like queue_drain_idio
    # that compare against a different benchmark's C reference (queue_drain_sym_c).
    local ref_name="${BRIEV_CROSS_REF[$name]:-$name}"
    local ref_c_bin="benchmarks/${ref_name}_c"

    echo ""
    echo "=== $name ==="

    # 2026-07-22: Bridge benchmark uses Python harness, not compiled binary
    if [ "$name" = "bridge_glue" ]; then
        local py_bench="benchmarks/bridge/bench_glue_cross.py"
        if [ ! -f "$py_bench" ]; then
            echo "  bridge_glue: UNAVAILABLE (no Python harness)"
            record_bridge_result "$name" UNAVAILABLE
        elif [ ! -x "$(command -v python3)" ]; then
            echo "  bridge_glue: UNAVAILABLE (python3 not installed)"
            record_bridge_result "$name" UNAVAILABLE
        else
            # 2026-08-09 (Bug 5): honor the Python harness's verdict — a wrong
            # bridge result exits 1 (FAIL), never SKIP. 2026-12-24 (WP-F): 0
            # is PASS and 77 is an unavailable optional prerequisite.
            local rc=0
            bridge_run "bridge_glue" python3 "$py_bench" || rc=$?
            case $rc in
                0) record_bridge_result "$name" PASS ;;
                77) record_bridge_result "$name" UNAVAILABLE ;;
                *) record_bridge_result "$name" FAIL ;;
            esac
        fi
        return
    fi

    # 2026-07-24: Multi-language bridge benchmark
    if [ "$name" = "bridge_multi" ]; then
        echo "  Python ctypes + protocol, Node.js koffi + protocol, shell protocol"
        local verdict=PASS rc=0
        local multi_dir="benchmarks/multi_lang"
        # 2026-12-24 (WP-F): a lane exits 0 only when it ran and matched; 77
        # means an optional prerequisite (Node/koffi) is unavailable. A
        # mismatch is nonzero and fails the row. UNAVAILABLE never prints PASS.
        bridge_run "python3" python3 "$multi_dir/bench_multi_lang.py" || rc=$?
        case $rc in
            0) ;;
            77) [[ $verdict == FAIL ]] || verdict=UNAVAILABLE ;;
            *) verdict=FAIL ;;
        esac
        if [ -x "$(command -v node)" ]; then
            rc=0
            bridge_run "node (koffi)" node "$multi_dir/bench_node.mjs" || rc=$?
            case $rc in
                0) ;;
                77) [[ $verdict == FAIL ]] || verdict=UNAVAILABLE ;;
                *) verdict=FAIL ;;
            esac
        else
            echo "  node (koffi): UNAVAILABLE (node not installed — optional prerequisite)"
            [[ $verdict == FAIL ]] || verdict=UNAVAILABLE
        fi
        rc=0
        if [ -x "$(command -v bash)" ] && [ -x "$multi_dir/bench_shell.sh" ]; then
            bridge_run "shell" bash "$multi_dir/bench_shell.sh" || rc=$?
            case $rc in
                0) ;;
                77) [[ $verdict == FAIL ]] || verdict=UNAVAILABLE ;;
                *) verdict=FAIL ;;
            esac
        else
            echo "  shell: FAIL (missing benchmark script or bash)"
            verdict=FAIL
        fi
        record_bridge_result "$name" "$verdict"
        return
    fi

    local bound="${BOUND:-50000000}"
    if [ -n "${BENCH_BOUND[$name]:-}" ]; then
        bound="${BENCH_BOUND[$name]}"
    fi
    if [ "${QUICK:-0}" = "1" ]; then
        case "$name" in
            nbody_newton|nbody_sqrt|nbody_sqrt_idio)
                bound=5000000
                ;;
        esac
    fi

    if [[ -n ${BENCH_CORRECTNESS_ONLY[$name]:-} ]]; then
        if build_failed "$ref_name"; then
            record_result "$name" "" "" "" "correctness-only" FAIL \
                "$(benchmark_geometry "$name" "$bound")" "$(benchmark_flags "$name")"
            return
        fi
        run_correctness_only "$name" "$briev_bin" "$ref_c_bin" "$bound"
        return
    fi

    if [[ -n ${BRIEV_NATIVE_ONLY[$name]:-} ]]; then
        run_native_only "$name" "$briev_bin" "$bound"
        return
    fi

    local label=Briev
    if build_failed "$ref_name"; then
        record_result "$name" "" "" "" "" FAIL
        return
    fi
    if is_precompute_ok "$name"; then label=precomputed; fi
    run_pair "$name" "$briev_bin" "$ref_c_bin" "$label" "$bound"
}

# ── DERIVE BENCHMARK TIMING ───────────────────────────────────────────

bench_derive_self_term() {
    local name="$1"
    local mcmc_bin="benchmarks/${name}_mcmc"
    local c_bin="benchmarks/${name}_c"

    echo ""
    echo "=== ${name} (MCMC) ==="

    # Build C reference
    build_c "$name" || {
        echo "  SKIP — no C reference"
        record_result "$name" "SKIP" "SKIP" "" "" "SKIP"
        return
    }

    if [ ! -f "$mcmc_bin" ]; then
        echo "  SKIP — no MCMC binary"
        record_result "$name" "SKIP" "SKIP" "" "" "SKIP"
        return
    fi

    run_pair "$name" "$mcmc_bin" "$c_bin" MCMC 50000000
}

# ── FILTER ────────────────────────────────────────────────────────────

filter_name() {
    local name="$1"
    if [ "$MODE" = "single" ] && [ "$name" != "$SELECTED_BENCH" ]; then
        return 1
    fi
    if [ "$MODE" = "runtime" ] && [ "${TAG[$name]}" != "runtime" ]; then
        return 1
    fi
    if [ "$MODE" = "optimizer" ] && [ "${TAG[$name]}" != "optimizer" ]; then
        return 1
    fi
    return 0
}

# ── DERIVE BENCHMARK FILTER ──────────────────────────────────────────

filter_derive_name() {
    local name="$1"
    if [ "$MODE" = "single" ] && [ "$name" != "$SELECTED_BENCH" ]; then
        return 1
    fi
    return 0
}

# ── MAIN ──────────────────────────────────────────────────────────────

# 2026-07-01: Pre-build disabled — run `cargo build --release --bin brievc`
# manually before executing this script to avoid the long build hiding benchmark output.
#echo "=== Building Briev compiler (release) ==="
#cargo build --release --bin brievc 2>&1
#echo ""

# ── MAIN LOOP ─────────────────────────────────────────────────────────

if [ "$DERIVE_MODE" = false ]; then
for name in "${BENCHMARKS[@]}"; do
    filter_name "$name" || continue
    if [ "$CORRECTNESS_ONLY" = true ]; then
        continue  # skip build in correctness-only mode
    fi
    if ! build_bench "$name"; then
        record_build_fail "$name"
        echo "  BUILD-FAIL: $name (recorded — suite continues)"
        continue
    fi
    if [ "$name" = "bridge_glue" ]; then
        echo "  bridge_glue: building C + Briev .so files..."
        if ! make -C benchmarks/bridge PROJECT_ROOT="$PWD" BRIDGE_DIR="$PWD/target/bridge_bench" BRIEVC="$PWD/target/release/brievc" all 2>&1 | sed 's/^/    /'; then
            record_build_fail "$name"
            echo "  BUILD-FAIL: bridge_glue make (recorded — suite continues)"
        fi
    elif [ "$name" = "bridge_multi" ]; then
        echo "  bridge_multi: building Briev .so + protocol shim..."
        if ! make -C benchmarks/multi_lang PROJECT_ROOT="$PWD" BUILD_DIR="$PWD/target/multi_lang" BRIEVC="$PWD/target/release/brievc" all 2>&1 | sed 's/^/    /'; then
            record_build_fail "$name"
            echo "  BUILD-FAIL: bridge_multi make (recorded — suite continues)"
        fi
    elif [[ -n ${BRIEV_NATIVE_ONLY[$name]:-} ]]; then
        echo "  $name: Briev-native only (no matched C reference — C build skipped)"
    else
        ref_name="${BRIEV_CROSS_REF[$name]:-$name}"
        if [[ $MODE == single && $ref_name != "$name" ]]; then
            build_c "$ref_name" || record_build_fail "$name:C"
        elif ! build_c "$name"; then
            # C reference missing/stale must never feed a Briev-vs-C ratio.
            record_build_fail "$name:C"
            echo "  BUILD-FAIL: ${name}_c (C reference — comparison skipped)"
        fi
    fi
done
fi  # end of DERIVE_MODE=false gate

echo ""
echo "================================================"
echo "  RUNNING BENCHMARKS"
echo "================================================"

if [ "$DERIVE_MODE" = false ]; then
for name in "${BENCHMARKS[@]}"; do
    filter_name "$name" || continue
    # 2026-10-17: a failed build (recorded above) must skip its run — a
    # stale or absent binary in the run loop produces misleading numbers.
    if build_failed "$name"; then
        record_result "$name" "BUILD-FAIL" "" "" "" "SKIP"
        continue
    fi
    bench_self_term "$name"
done
fi  # end of DERIVE_MODE=false gate

if [ -n "$FUZZ_N" ]; then
    echo ""
    echo "================================================"
    echo "  FUZZING (n=$FUZZ_N)"
    echo "================================================"
    for name in "${BENCHMARKS[@]}"; do
        filter_name "$name" || continue
        echo ""
        bash benchmarks/fuzz.sh "$name" --mode runtime --runs "$FUZZ_N"
    done
fi

# ── DERIVE MAIN LOOP ──────────────────────────────────────────────────

if [ "$DERIVE_MODE" = true ]; then
    echo ""
    echo "================================================"
    echo "  BUILDING DERIVE BENCHMARKS (MCMC)"
    echo "================================================"
    for name in "${DERIVE_BENCHMARKS[@]}"; do
        filter_derive_name "$name" || continue
        if ! build_derive_bench "$name"; then
            record_build_fail "$name"
            echo "  BUILD-FAIL: $name (derive — recorded, suite continues)"
        fi
    done

    echo ""
    echo "================================================"
    echo "  BENCHMARKING DERIVE BENCHMARKS (MCMC)"
    echo "================================================"
    for name in "${DERIVE_BENCHMARKS[@]}"; do
        filter_derive_name "$name" || continue
        if build_failed "$name"; then
            record_result "$name" "BUILD-FAIL" "" "" "" "SKIP"
            continue
        fi
        bench_derive_self_term "$name"
    done
fi

echo ""
echo "================================================"
echo "  SUMMARY"
echo "================================================"
echo "  ${BENCH_REPS:-5} samples per timed benchmark; mean child user/system CPU via wait4"
echo "  and monotonic wall time. Ratios use user CPU; zero user time is UNRESOLVED."
echo "  Default BOUND=${BOUND:-50000000}; effective bound/env/reps/cap and flags are per row."
echo "  C reference: ${C_OPT_FLAGS[*]} ${C_FP_FLAGS[*]} -lm."
echo "  Briev link: ${BRIEV_LINK_FLAGS[*]} -lm."
echo "  Tags: runtime=FFI in hot loop, optimizer=precompute_ok."
echo "  Winner/class: timed parity rows name the winner; native=timed no C ref,"
echo "    correctness-only=compile+output check only, bridge=custom bridge check."
echo "================================================"

if [ ${#RESULTS[@]} -gt 0 ]; then
    print_summary_table
else
    record_build_fail "no benchmark selected"
fi

# 2026-12-12: one line per benchmark run in benchmarks/RUNS.md, so a number can
# always be traced to a time and a commit. Best effort by design: a log failure
# must never fail a benchmark suite.
# 2026-12-24 (WP-F): keep optional-prerequisite gaps visible in the run log
# instead of folding them into an unqualified pass count.
unavailable=0
for entry in ${RESULTS[@]+"${RESULTS[@]}"}; do
    IFS='|' read -r _ _ _ _ _ correct _ <<< "$entry"
    if [[ $correct == UNAVAILABLE ]]; then unavailable=$((unavailable + 1)); fi
done
rec_detail="rows=${#RESULTS[@]} failures=${#BUILD_FAILURES[@]} unavailable=$unavailable"
python3 "$(dirname "$0")/../scripts/run_record.py" \
    --what "bench:build_and_bench" \
    --outcome "$([ ${#BUILD_FAILURES[@]} -eq 0 ] && echo pass || echo fail)" \
    --detail "$rec_detail" \
    --evidence "benchmarks/results/" 2>/dev/null || \
    echo "bench: warning: could not append to benchmarks/RUNS.md" >&2

# 2026-10-17 (suite tolerance): failures are loud AFTER the full suite has
# run — record and continue during the loops, aggregate non-zero exit here.
if [ ${#BUILD_FAILURES[@]} -gt 0 ]; then
    echo ""
    echo "================================================"
    echo "  BENCHMARK FAILURES (${#BUILD_FAILURES[@]})"
    echo "================================================"
    for e in "${BUILD_FAILURES[@]}"; do
        echo "  - $e"
    done
    echo "  (failed rows have no winner.)"
    exit 1
fi
