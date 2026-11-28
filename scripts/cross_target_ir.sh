#!/usr/bin/env bash
# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
# Cross-target IR-validity gate.
#
# INVARIANT: a program the compiler accepts for the native triple must also be
# accepted — with verifiable emitted IR — for every target we SHIP. The corpus is
# SELF-CALIBRATING, with no hand-maintained list: a fixture that legitimately
# fails natively (the parse-error / termination / reactive-liveness probes) drops
# out on its own, so this check never needs a skip list that rots as the corpus
# grows.
#
# Why it exists: the Tier-2 "targets" step compiled ONE trivial fixture per
# triple, so an aarch64-only emission defect shipped unseen — the arena `brk`
# syscall asm had three operands and two input constraints, making EVERY
# arena/collection program unverifiable for aarch64 (BUGS.md 2026-11-24).
# `--llvm` is sufficient: the compiler runs LLVM verification on the emitted
# module, and no cross toolchain or linker is needed.
#
# 2026-11-25 (wasm32 supported-target plan, P0): wasm32 is a SHIPPED target — it
# is the web build, what a `.rbv` program compiles to — so it is gated here like
# any other. Three things changed and the old assumptions are withdrawn:
#   * the corpus includes `*.rbv` (`examples/`, `tests/`). Before this, NO `.rbv`
#     program was in any cross-target sweep, so the web path had never been
#     IR-verified against its own target by a broad gate.
#   * a triple's failure count is compared against a DECLARED baseline in
#     `config/cross-target-baseline.toml`. A count may only decrease; the file is
#     the record of how much is left, and `cargo test --test cross_target_baseline`
#     fails when reality is better than the record (a stale record is a lie).
#   * the sweep runs in PARALLEL (one process per program). Sequential it took
#     ~5 min for 100 programs, which is why it was never in PR CI; parallel it is
#     well inside the gate budget.
#
# Usage: bash scripts/cross_target_ir.sh [triple...]
#        bash scripts/cross_target_ir.sh --classify <logfile>
#   default: aarch64-unknown-linux-gnu — the same Linux/ABI class as the native
#   triple. Pass wasm32-unknown-wasi explicitly to check the web target.
#   JOBS=<n> overrides the parallelism (default: nproc).
set -euo pipefail
cd "$(dirname "$0")/.."

classify_failure() {
    local log="$1"
    if grep -qE 'rejected the module|LLVM rejected' "$log" 2>/dev/null; then
        printf 'FAIL\n'
    elif grep -qE 'walked the live program|try-mode miss|no endprogram' "$log" 2>/dev/null; then
        printf 'REFUSED\n'
    else
        printf 'FAIL\n'
    fi
}


BRIEVC="${BRIEVC:-./target/release/brievc}"
NATIVE="${NATIVE_TRIPLE:-x86_64-unknown-linux-gnu}"
BASELINE="${CROSS_TARGET_BASELINE:-config/cross-target-baseline.toml}"
JOBS="${JOBS:-$(nproc 2>/dev/null || echo 4)}"
TRIPLES=("$@")
if [ "${#TRIPLES[@]}" -eq 0 ]; then TRIPLES=(aarch64-unknown-linux-gnu); fi

if [[ ! -x "$BRIEVC" ]]; then
    echo "cross-target-ir: $BRIEVC is not executable; build the compiler first" >&2
    exit 1
fi



# Declared base path, for the relative paths in the failure list.
BRIEVC="$(cd "$(dirname "$BRIEVC")" && pwd)/$(basename "$BRIEVC")"
ROOT="$(pwd)"

# `--classify <log>`: apply the failure rule to ONE log and print FAIL / REFUSED.
# Exists so the rule can be tested without a four-minute sweep — the ordering bug
# this mode was added for was invisible until every log was inspected by hand.
if [ "${1:-}" = "--classify" ]; then
    if [ -z "${2:-}" ]; then
        echo "usage: $0 --classify <logfile>" >&2
        exit 2
    fi
    classify_failure "$2"
    exit 0
fi

# 2026-11-28 (stale-binary guard): a sweep against a binary OLDER than the
# sources measures the past, not the present — the 2026-11-28 width-channel
# session ran three "no change" sweeps against ./target/release/brievc built
# the previous day while the fix lived in /scratch. A gate that silently
# measures a stale build under-reports progress (and can even HIDE
# regressions). Fail hard when the resolved binary predates any tracked Rust
# source; CROSS_TARGET_ALLOW_STALE=1 overrides (records the override in the
# summary). This is the same 'gate reports success by inspecting nothing'
# class as the 2026-11-25 classifier bug.
BRIEVC_MTIME=$(stat -c %Y "$BRIEVC")
NEWEST_SRC=$(find src -name '*.rs' -newer "$BRIEVC" -print -quit 2>/dev/null || true)
STALE_OVERRIDE=""
if [[ -n "$NEWEST_SRC" ]]; then
    # 2026-11-29 (CI false-stale fix): git checkout flattens mtimes — a fresh
    # clone can legitimately have the binary newer-or-equal, but a source file
    # restored LATER in checkout order trips -newer. Cargo is the authority on
    # freshness: an incremental build is a no-op when current, and brings the
    # binary current when genuinely stale. Only refuse if cargo could not
    # reconcile it (a real edit after the last build).
    if command -v cargo >/dev/null 2>&1; then
        cargo build --release --bin brievc --quiet 2>&1 | head -3 >&2 || true
        NEWEST_SRC=$(find src -name '*.rs' -newer "$BRIEVC" -print -quit 2>/dev/null || true)
    fi
    if [[ -n "$NEWEST_SRC" ]]; then
        if [ "${CROSS_TARGET_ALLOW_STALE:-0}" = "1" ]; then
            STALE_OVERRIDE=" (CROSS_TARGET_ALLOW_STALE=1 override)"
        else
            echo "cross-target-ir: REFUSING to sweep — $BRIEVC is older than sources:" >&2
            echo "  newest: $NEWEST_SRC" >&2
            echo "  rebuild first (CARGO_TARGET_DIR=... cargo build --release) and pass" >&2
            echo "  BRIEVC=<fresh binary>, or set CROSS_TARGET_ALLOW_STALE=1 to override." >&2
            exit 1
        fi
    else
        BRIEVC_MTIME=$(stat -c %Y "$BRIEVC")
    fi
fi





OUT="${CROSS_TARGET_ARTIFACTS:-target/cross-target-ir}"
# One sweep per artifact directory. Two concurrent sweeps `rm -rf` each other's
# per-program result files mid-flight, which does not error — it produces a
# SMALLER failure count than reality (observed 2026-11-25: 97 checked / 8 failed
# instead of 129 / 27). A gate that can under-report is worse than a slow one, so
# claim the directory and refuse to share it.
if [ -f "$OUT/.claim" ]; then
    owner="$(cat "$OUT/.claim" 2>/dev/null || true)"
    if [ -n "$owner" ] && kill -0 "$owner" 2>/dev/null; then
        echo "cross-target-ir: $OUT is in use by a running sweep (pid $owner)." >&2
        echo "  Two concurrent sweeps under-report failures because they delete each" >&2
        echo "  other's result files. Wait for it, or set CROSS_TARGET_ARTIFACTS." >&2
        exit 1
    fi
fi
rm -rf "$OUT"
mkdir -p "$OUT"
echo "$$" > "$OUT/.claim"
trap 'rm -f "$OUT/.claim"' EXIT

# The corpus: compiler-feature fixtures plus every shipped web-path program.
# Sorted and deduplicated so the artifact names are deterministic.
mapfile -t CORPUS < <(
    {
        ls tests/tier1/*.bv tests/tier2/*.bv 2>/dev/null || true
        find examples tests -name '*.rbv' -not -path '*/archive/*' 2>/dev/null || true
    } | sort -u
)
if [ "${#CORPUS[@]}" -eq 0 ]; then
    echo "cross-target-ir: no corpus programs found" >&2
    exit 1
fi

# A path becomes one flat artifact name; `/` and `.` become `_` so two files that
# share a basename cannot overwrite each other's logs.
slug() { printf '%s' "$1" | sed 's|/|_|g; s|\.|_|g'; }


# One program: native acceptance decides membership, then the sibling triple must
# produce verifiable IR. Writes PASS / SKIP / FAIL to a per-program result file so
# the parallel fan-out needs no shared counter.
run_one() {
    local src="$1" triple="$2"
    local name
    name="$(slug "$src")"
    if ! "$BRIEVC" build "$src" --llvm --out "$OUT/native/$name" \
            >"$OUT/$name.native.log" 2>&1; then
        printf 'SKIP\n' >"$OUT/$name.result"
        return 0
    fi
    local log="$OUT/$name.$triple.log"
    if "$BRIEVC" build "$src" --llvm --triple "$triple" --out "$OUT/$triple/$name" \
            >"$log" 2>&1; then
        printf 'PASS\n' >"$OUT/$name.result"
        return 0
    fi
    # 2026-11-25 (S1): DEBT FIRST. A refusal and invalid IR are different failures,
    # but the order of these two tests is what decides whether the number is true.
    # The previous version tested the refusal markers FIRST, and
    # "walked the live program ... no endprogram, halt, or trap is reachable" is a
    # WARNING the compiler prints before it goes on to emit: 15 programs were
    # therefore reported as "refused (not IR debt)" while every one of their logs
    # contained `rejected the module`. That halved the debt on paper (27 -> 12).
    #
    # So: a module the compiler declared invalid is debt, full stop. A refusal is
    # only a refusal when there is no invalid module to speak of. And anything not
    # recognised is DEBT — a gate may under-count by being strict, never by being
    # charitable with an unexplained failure.
    if [ "$(classify_failure "$log")" = "REFUSED" ]; then
        printf 'REFUSED\n' >"$OUT/$name.result"
    else
        printf 'FAIL\n' >"$OUT/$name.result"
        printf '%s\n' "$src" >"$OUT/$name.failed-src"
    fi
    return 0
}
export -f run_one
export -f slug
export -f classify_failure
export BRIEVC OUT

# Declared baseline for one triple (0 when the file does not mention it).
# Takes the value AFTER `=` only: stripping non-digits from the whole line would
# read `wasm32`'s own digits as part of the count (wasm32 ... = 27 -> 3227).
baseline_for() {
    local triple="$1" n
    n="$(grep -E "^\s*\"?$triple\"?\s*=" "$BASELINE" 2>/dev/null | head -1 \
         | sed 's/^[^=]*=//' | grep -oE '[0-9]+' | head -1 || true)"
    printf '%s' "${n:-0}"
}

fail_total=0
stale_any=0
for triple in "${TRIPLES[@]}"; do
    rm -f "$OUT"/*.result "$OUT"/*.failed-src
    printf '%s\n' "${CORPUS[@]}" \
        | xargs -P "$JOBS" -I{} bash -c 'run_one "$@"' _ {} "$triple" >/dev/null 2>&1 || true

    checked=0
    failed=0
    refused=0
    for f in "$OUT"/*.result; do
        [ -f "$f" ] || continue
        case "$(cat "$f")" in
            PASS) checked=$((checked + 1)) ;;
            FAIL) checked=$((checked + 1)); failed=$((failed + 1)) ;;
            REFUSED) refused=$((refused + 1)) ;;
        esac
    done
    refused_note=""
    if [ "$refused" -gt 0 ]; then
        refused_note=", $refused refused (not IR debt)"
    fi

    declared="$(baseline_for "$triple")"
    # 2026-11-25 (Golden Rule 26's working-rules bullet): a gate that inspects nothing
    # must FAIL. Without this, a broken glob, a moved corpus, or a toolchain that
    # silently stops emitting `.ll` reads as "0 checked, 0 failed — green", which is
    # exactly how the 15-invalid-modules-as-"refused" reading survived a whole wave.
    # The floor is the smallest corpus this run is allowed to consider meaningful.
    if [ "$checked" -lt "${CROSS_TARGET_MIN_PROGRAMS:-100}" ]; then
        echo "cross-target-ir: $triple — GATE FLOOR BREACHED: only $checked programs inspected" >&2
        echo "  A sweep that examines nothing is not a pass. Expected at least" >&2
        echo "  ${CROSS_TARGET_MIN_PROGRAMS:-100}; check the corpus glob, the artifact dir, and BRIEVC." >&2
        fail_total=$((fail_total + 1))
        continue
    fi
    if [ "$failed" -gt "$declared" ]; then
        echo "cross-target-ir: $triple — $checked programs checked, $failed failed$refused_note (declared baseline $declared)" >&2
        echo "  NEW OR REGRESSED failures:" >&2
        for f in "$OUT"/*.failed-src; do
            [ -f "$f" ] || continue
            src="$(cat "$f")"
            echo "    $src" >&2
            grep -m2 -E 'error:|why:|invalid' \
                "$OUT/$(slug "$src").$triple.log" 2>/dev/null | sed 's/^/        /' >&2 || true
        done
        fail_total=$((fail_total + failed - declared))
    elif [ "$failed" -lt "$declared" ]; then
        echo "cross-target-ir: $triple — $checked checked, $failed failed$refused_note: BETTER than the declared baseline $declared."
        echo "  Lower the baseline (this is the ratchet, and the record must stay true):" >&2
        echo "    $BASELINE: \"$triple\" = $failed" >&2
        stale_any=1
    else
        echo "cross-target-ir: $triple — $checked programs checked, $failed failed$refused_note (matches declared baseline $declared)"
    fi
done

if [ "$fail_total" -ne 0 ]; then
    echo "cross-target-ir: FAIL — emitted IR is not valid for every shipped triple; logs in $OUT" >&2
    exit 1
fi
if [ "$stale_any" -ne 0 ]; then
    echo "cross-target-ir: PASS, but a baseline is stale (see above); fix the record" >&2
    exit 1
fi
echo "cross-target-ir: PASS — emitted IR is valid for every shipped triple, at or below the declared baselines"
echo "cross-target-ir: binary: $BRIEVC (built $(date -d @"$BRIEVC_MTIME" '+%Y-%m-%d %H:%M:%S'))$STALE_OVERRIDE"
