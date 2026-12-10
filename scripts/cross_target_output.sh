#!/usr/bin/env bash
# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
# Cross-target OUTPUT parity gate (G2, 2026-12-08).
#
# INVARIANT: a program that produces correct output natively must produce the
# SAME output on every target we SHIP. This gate extends `cross_target_ir.sh`
# (IR-validity only) to runtime output comparison — catching the class of bug
# where valid IR produces wrong behavior on a specific target (e.g. the
# stdlib syscall-number bug: `SysCall#(1, ...)` is `write` on x86_64 but
# `ioctl` on aarch64).
#
# Flow per program (PARALLEL):
#   1. brievc build --llvm --triple <target> --out <dir>  # emit IR
#   2. clang --target=<target> -O3 <dir>/<name>.ll lib/runtime/briev_rt.c \
#        -fuse-ld=<cross-ld> -o <dir>/<name>-bin          # link
#   3. qemu-<target> QEMU_LD_PREFIX=... <dir>/<name>-bin  # execute (with timeout)
#   4. Compare stdout + rc against native output
#
# Failure modes:
#   - **Link failure**: cross linker rejects the IR (new bug class).
#   - **Execution hang**: QEMU timeout (rc=124) — recorded as a finding.
#   - **Output mismatch**: stdout or rc differs from native — **blocks the gate**.
#
# Usage: bash scripts/cross_target_output.sh [triple...]
#   default: aarch64-unknown-linux-gnu
#   JOBS=<n> overrides parallelism (default: nproc)
#   TIMEOUT=<s> per-program execution timeout (default: 10s)
#   MAX_PROGS=<n> limit corpus size (default: 50 for quick mode)
set -euo pipefail
cd "$(dirname "$0")/.."

BRIEVC="${BRIEVC:-./target/release/brievc}"
NATIVE="${NATIVE_TRIPLE:-x86_64-unknown-linux-gnu}"
JOBS="${JOBS:-$(nproc 2>/dev/null || echo 4)}"
TIMEOUT="${TIMEOUT:-10}"
MAX_PROGS="${MAX_PROGS:-10}"
TRIPLES=("$@")
if [ "${#TRIPLES[@]}" -eq 0 ]; then TRIPLES=(aarch64-unknown-linux-gnu); fi

if [[ ! -x "$BRIEVC" ]]; then
    echo "cross-target-output: $BRIEVC is not executable; build the compiler first" >&2
    exit 1
fi

# Cross-toolchain detection
declare -A CROSS_LD QEMU_BIN QEMU_LD_PREFIX
for triple in "${TRIPLES[@]}"; do
    family="${triple%%-*}"
    if [[ "$family" == "aarch64" ]]; then
        CROSS_LD[$triple]="/usr/aarch64-linux-gnu/bin/ld"
        QEMU_BIN[$triple]="qemu-aarch64"
        QEMU_LD_PREFIX[$triple]="/usr/aarch64-linux-gnu"
    elif [[ "$family" == "riscv64" ]]; then
        CROSS_LD[$triple]="/usr/riscv64-linux-gnu/bin/ld"
        QEMU_BIN[$triple]="qemu-riscv64"
        QEMU_LD_PREFIX[$triple]="/usr/riscv64-linux-gnu"
    elif [[ "$family" == "wasm32" ]]; then
        CROSS_LD[$triple]=""
        QEMU_BIN[$triple]="node"
        QEMU_LD_PREFIX[$triple]=""
    else
        echo "cross-target-output: unsupported triple $triple" >&2
        exit 1
    fi
    # Verify toolchain exists
    if [[ ! -x "${CROSS_LD[$triple]}" ]]; then
        echo "cross-target-output: cross linker ${CROSS_LD[$triple]} not found" >&2
        exit 1
    fi
    if ! command -v "${QEMU_BIN[$triple]}" &>/dev/null; then
        echo "cross-target-output: ${QEMU_BIN[$triple]} not found" >&2
        exit 1
    fi
done

# Self-calibrating corpus.
#
# 2026-12-09: `corpus_files=$(... | head -n "$MAX_PROGS")` was a latent abort —
# `pipefail` plus `head` closing the pipe early makes `printf` die of SIGPIPE
# (141), and `set -e` then killed the whole sweep *before it compared anything*.
# It is a race (the write usually lands before `head` exits), so the gate passed
# or vanished depending on timing. Array slicing has no pipe to break.
mapfile -t corpus_all < <(find tests/ examples/ -name '*.bv' -o -name '*.rbv' 2>/dev/null | sort)
total=${#corpus_all[@]}
echo "Corpus: $total programs (using max $MAX_PROGS)"

if [ "$total" -le "$MAX_PROGS" ]; then
    corpus_files=$(printf '%s\n' "${corpus_all[@]}")
else
    corpus_files=$(printf '%s\n' "${corpus_all[@]:0:$MAX_PROGS}")
fi
limited=$(printf '%s\n' "$corpus_files" | wc -l)
echo "Selected: $limited programs"

native_dir=$(mktemp -d)
trap 'rm -rf "$native_dir"' EXIT

# Parallel native reference build
echo "=== Building native reference (parallel) ==="
tmp_manifest="$native_dir/manifest.txt"
: > "$tmp_manifest"

# Slug: the scratch-directory key for one corpus program. MUST be unique per
# file, so duplicates of a basename (`tests/x/main.bv` and `examples/y/main.bv`)
# cannot share — and clobber — one scratch dir. That collision was live: two
# distinct `main` programs wrote the same native_stdout.txt, so the gate compared
# one program's native output against the other's target output and reported a
# MISMATCH that belonged to neither. `cross_target_ir.sh` slugs for the same
# reason.
slug() { printf '%s' "$1" | sed 's|^\./||; s|/|_|g; s|\.|_|g'; }

run_one_native() {
    local bv="$1"
    local stem label
    stem=$(basename "$bv" | sed 's/\.[^.]*$//')
    label=$(slug "$bv")
    local out_dir="$native_dir/$label"
    mkdir -p "$out_dir"

    # A program that pins its own triple (`// target: thumbv7m-none-eabi`) is not
    # a candidate for cross-target comparison: it is bare-metal firmware for a
    # different ISA, so running it as a Linux userspace binary tests nothing.
    # `hello_arm.b.bv` writes the MPS2-AN385 UART over MMIO and never terminates,
    # so it hung the sweep for 10s per target and mislabeled as a portability bug.
    # `sed -n '1,5p'` not `head -5`: under `pipefail` a `head` that exits early can
    # SIGPIPE `sed`, turning the match into a silent false negative.
    # `// cross-target: skip <reason>` is the explicit form: the program is a real
    # oracle but its own scope is not portable (a `Fork`-based child process, a
    # loader fixture that names x86_64 numbers on purpose). The reason is
    # mandatory, so the declaration is reviewable and cannot decay into a silent
    # exclusion list.
    if sed -n '1,10p' "$bv" | grep -qE '^[[:space:]]*//[[:space:]]*cross-target:[[:space:]]*skip[[:space:]]+.'; then
        echo "$label" >> "$native_dir/skipped.txt"
        return 1  # skip: declared out of scope for cross-target comparison
    fi
    if sed -n '1,5p' "$bv" | grep -qE '^[[:space:]]*//[[:space:]]*target:[[:space:]]*[a-zA-Z]'; then
        return 1  # skip: pinned to its own target
    fi

    if ! "$BRIEVC" build "$bv" --llvm --triple "$NATIVE" --out "$out_dir" 2>"$out_dir/compile.log"; then
        return 1  # skip
    fi
    
    # If the IR emits _start (freestanding), link WITHOUT briev_rt.c.
    # If the IR does NOT emit _start (C runtime), link WITH briev_rt.c.
    local rt_flag="lib/runtime/briev_rt.c"
    local nostdlib_flag=""
    if grep -q "define void @_start" "$out_dir/$stem.ll" 2>/dev/null; then
        rt_flag=""
        nostdlib_flag="-nostdlib"
    fi
    if ! clang -O3 $nostdlib_flag "$out_dir/$stem.ll" $rt_flag -o "$out_dir/$stem-bin" 2>"$out_dir/link.log"; then
        return 1  # skip
    fi
    
    local native_out
    native_out=$(timeout 30 "$out_dir/$stem-bin" 2>"$out_dir/run_stderr.log")
    local native_rc=$?

    # An oracle must terminate cleanly. A program that times out (124) or dies
    # on a signal (>=128) natively has no defined output to compare, so it is
    # skipped — comparing "both hung" would report success while proving
    # nothing. `examples/apps/task_board/backend/main.bv` is an open-ended
    # reactor (runs forever by design) and used to be reported as a target HANG.
    if [ "$native_rc" -ne 0 ] && { [ "$native_rc" -eq 124 ] || [ "$native_rc" -ge 128 ]; }; then
        echo "$label" >> "$native_dir/skipped.txt"
        return 1  # skip: native reference did not terminate cleanly
    fi

    echo "$native_out" > "$out_dir/native_stdout.txt"
    echo "$native_rc" > "$out_dir/native_rc.txt"
    echo "$label" >> "$native_dir/manifest.txt"
}
# `slug` is called from the exported per-program shell, so it must be exported
# too — an unexported helper is a silent "command not found" under `set -e`.
export -f slug
export -f run_one_native
export native_dir BRIEVC NATIVE

# Parallel native build
printf '%s' "$corpus_files" | xargs -P "$JOBS" -I {} bash -c 'run_one_native "$@"' _ {} 2>/dev/null || true

native_ok=$(wc -l < "$native_dir/manifest.txt")
skipped=$( [ -f "$native_dir/skipped.txt" ] && wc -l < "$native_dir/skipped.txt" || echo 0 )
echo "Native OK: $native_ok programs (skipped $skipped that did not terminate cleanly)"

# Positive floor: at least 5 programs must actually run and compare
POSITIVE_FLOOR=5

# Declared cross-target failures: known COMPILER bugs, each tied to a BUGS.md id.
# The declaration is not an amnesty. The gate fails on any failure NOT listed
# here (so a new portability bug cannot be laundered into a green tick), and it
# also fails when a listed program passes on every target (so the entry must be
# deleted rather than quietly outliving the bug). Key = slugged program path.
declare -A DECLARED_FAILURES=(
    [tests_tier1_generic_struct_match_bv]="BUGS.md: generic-param struct layout (mono key does not reach the constructor)"
)
DECLARED_SEEN="$(mktemp)"
trap 'rm -f "$DECLARED_SEEN"' EXIT
if [ $native_ok -lt $POSITIVE_FLOOR ]; then
    echo "cross-target-output: only $native_ok programs ran natively (floor: $POSITIVE_FLOOR)" >&2
    exit 1
fi

# Per-target sweep (parallel)
for triple in "${TRIPLES[@]}"; do
    echo "=== Sweeping $triple (parallel) ==="
    
    # Clear previous results
    rm -f "$native_dir/target_failures.txt"
    : > "$native_dir/target_failures.txt"
    
    run_one_target() {
        local bv="$1"
        local stem label
        stem=$(basename "$bv" | sed 's/\.[^.]*$//')
        label=$(slug "$bv")
        local out_dir="$native_dir/$label"
        
        # Skip if native didn't run
        if [ ! -f "$out_dir/native_rc.txt" ]; then
            return 0  # skip, not a failure
        fi
        
        # Target build
        if ! "$BRIEVC" build "$bv" --llvm --triple "$triple" --out "$out_dir" 2>"$out_dir/compile_target.log"; then
            echo "$label: target compile failed" >> "$native_dir/target_failures.txt"
            return 1
        fi
        
        # Link target binary (with sysroot for riscv64/aarch64).
        # If the IR emits _start (freestanding), link WITHOUT briev_rt.c.
        # If the IR does NOT emit _start (C runtime), link WITH briev_rt.c.
        local sysroot_flag=""
        if [ -n "$SYSROOT_PATH" ]; then
            sysroot_flag="--sysroot=$SYSROOT_PATH"
        fi
        local rt_flag="lib/runtime/briev_rt.c"
        local nostdlib_flag=""
        if grep -q "define void @_start" "$out_dir/$stem.ll" 2>/dev/null; then
            rt_flag=""
            nostdlib_flag="-nostdlib"
        fi
        if ! clang --target="$triple" -O3 $sysroot_flag -fuse-ld="$CROSS_LD_PATH" $nostdlib_flag \
            "$out_dir/$stem.ll" $rt_flag -o "$out_dir/$stem-target-bin" 2>"$out_dir/link_target.log"; then
            echo "$label: target link failed" >> "$native_dir/target_failures.txt"
            cat "$out_dir/link_target.log" >> "$native_dir/target_details.txt"
            return 1
        fi
        
        # Run target binary with timeout
        local target_out
        target_out=$(timeout "$TIMEOUT" env QEMU_LD_PREFIX="$QEMU_LD_PREFIX_PATH" \
            "$QEMU_BIN_PATH" "$out_dir/$stem-target-bin" 2>"$out_dir/run_target_stderr.log")
        local target_rc=$?
        
        local native_out
        native_out=$(cat "$out_dir/native_stdout.txt")
        local native_rc
        native_rc=$(cat "$out_dir/native_rc.txt")
        
        # Normalize: strip trailing whitespace
        local target_out_clean native_out_clean
        target_out_clean=$(echo "$target_out" | sed 's/[[:space:]]*$//')
        native_out_clean=$(echo "$native_out" | sed 's/[[:space:]]*$//')
        
        if [ $target_rc -eq 124 ]; then
            echo "$label: HANG (timeout rc=124)" >> "$native_dir/target_failures.txt"
        elif [ $target_rc -ne $native_rc ]; then
            echo "$label: MISMATCH rc target=$target_rc native=$native_rc" >> "$native_dir/target_failures.txt"
        elif [ "$target_out_clean" != "$native_out_clean" ]; then
            echo "$label: MISMATCH stdout differs" >> "$native_dir/target_failures.txt"
        fi
        return 0
    }
    export -f slug
    export -f run_one_target
    export triple TIMEOUT native_dir
    CROSS_LD_PATH="${CROSS_LD[$triple]}"
    QEMU_BIN_PATH="${QEMU_BIN[$triple]}"
    QEMU_LD_PREFIX_PATH="${QEMU_LD_PREFIX[$triple]}"
    SYSROOT_PATH=""
    if [[ "$triple" == riscv64-* ]]; then
        SYSROOT_PATH="/usr/riscv64-linux-gnu"
    elif [[ "$triple" == aarch64-* ]]; then
        SYSROOT_PATH="/usr/aarch64-linux-gnu"
    fi
    export CROSS_LD_PATH QEMU_BIN_PATH QEMU_LD_PREFIX_PATH SYSROOT_PATH
    
    printf '%s' "$corpus_files" | xargs -P "$JOBS" -I {} bash -c 'run_one_target "$@"' _ {} 2>/dev/null || true
    
    failures=$(wc -l < "$native_dir/target_failures.txt")
    if [ "$failures" -gt 0 ]; then
        new_failures=""
        declared_here=""
        while IFS= read -r line; do
            label_only="${line%%:*}"
            if [ -n "${DECLARED_FAILURES[$label_only]+x}" ]; then
                declared_here+="$line"$'\n'
                echo "$label_only" >> "$DECLARED_SEEN"
            else
                new_failures+="$line"$'\n'
            fi
        done < "$native_dir/target_failures.txt"

        if [ -n "$declared_here" ]; then
            echo "=== $triple DECLARED FAILURES (known compiler bugs, not regressions) ===" >&2
            printf '%s' "$declared_here" >&2
        fi
        if [ -n "$new_failures" ]; then
            echo "=== $triple NEW FAILURES ===" >&2
            printf '%s' "$new_failures" >&2
            if [ -s "$native_dir/target_details.txt" ]; then
                echo "--- details ---" >&2
                cat "$native_dir/target_details.txt" >&2
            fi
            exit 1
        fi
    fi
    echo "$triple: PASS ($native_ok programs compared)"
done

# Ratchet. A declared failure that passes everywhere means the bug is fixed; the
# entry must go, or the gate is carrying a lie forward.
for label in "${!DECLARED_FAILURES[@]}"; do
    if ! grep -qx "$label" "$DECLARED_SEEN"; then
        echo "RATCHET: '$label' is declared as a cross-target failure but passed on every target." >&2
        echo "  Remove it from DECLARED_FAILURES in scripts/cross_target_output.sh and close:" >&2
        echo "  ${DECLARED_FAILURES[$label]}" >&2
        exit 1
    fi
done

echo "=== cross-target-output: PASS ==="
