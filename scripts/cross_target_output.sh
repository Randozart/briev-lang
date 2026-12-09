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

# Self-calibrating corpus
corpus_files=$(find tests/ examples/ -name '*.bv' -o -name '*.rbv' 2>/dev/null | sort)
total=$(printf '%s' "$corpus_files" | wc -l)
echo "Corpus: $total programs (using max $MAX_PROGS)"

# Limit corpus to MAX_PROGS (first N in sorted order)
corpus_files=$(printf '%s' "$corpus_files" | head -n "$MAX_PROGS")
limited=$(printf '%s' "$corpus_files" | wc -l)
echo "Selected: $limited programs"

native_dir=$(mktemp -d)
trap 'rm -rf "$native_dir"' EXIT

# Parallel native reference build
echo "=== Building native reference (parallel) ==="
tmp_manifest="$native_dir/manifest.txt"
: > "$tmp_manifest"

run_one_native() {
    local bv="$1"
    local name
    name=$(basename "$bv" | sed 's/\.[^.]*$//')
    local out_dir="$native_dir/$name"
    mkdir -p "$out_dir"
    
    if ! "$BRIEVC" build "$bv" --llvm --triple "$NATIVE" --out "$out_dir" 2>"$out_dir/compile.log"; then
        return 1  # skip
    fi
    
    # If the IR emits _start (freestanding), link WITHOUT briev_rt.c.
    # If the IR does NOT emit _start (C runtime), link WITH briev_rt.c.
    local rt_flag="lib/runtime/briev_rt.c"
    local nostdlib_flag=""
    if grep -q "define void @_start" "$out_dir/$name.ll" 2>/dev/null; then
        rt_flag=""
        nostdlib_flag="-nostdlib"
    fi
    if ! clang -O3 $nostdlib_flag "$out_dir/$name.ll" $rt_flag -o "$out_dir/$name-bin" 2>"$out_dir/link.log"; then
        return 1  # skip
    fi
    
    local native_out
    native_out=$(timeout 30 "$out_dir/$name-bin" 2>"$out_dir/run_stderr.log")
    local native_rc=$?
    
    # Skip programs that hang or crash natively (rc != 0 and != 0)
    # For now, accept any rc (the gate compares target vs native)
    echo "$native_out" > "$out_dir/native_stdout.txt"
    echo "$native_rc" > "$out_dir/native_rc.txt"
    echo "$name" >> "$native_dir/manifest.txt"
}
export -f run_one_native
export native_dir BRIEVC NATIVE

# Parallel native build
printf '%s' "$corpus_files" | xargs -P "$JOBS" -I {} bash -c 'run_one_native "$@"' _ {} 2>/dev/null || true

native_ok=$(wc -l < "$native_dir/manifest.txt")
echo "Native OK: $native_ok programs"

# Positive floor: at least 5 programs must actually run and compare
POSITIVE_FLOOR=5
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
        local name
        name=$(basename "$bv" | sed 's/\.[^.]*$//')
        local out_dir="$native_dir/$name"
        
        # Skip if native didn't run
        if [ ! -f "$out_dir/native_rc.txt" ]; then
            return 0  # skip, not a failure
        fi
        
        # Target build
        if ! "$BRIEVC" build "$bv" --llvm --triple "$triple" --out "$out_dir" 2>"$out_dir/compile_target.log"; then
            echo "$name: target compile failed" >> "$native_dir/target_failures.txt"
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
        if grep -q "define void @_start" "$out_dir/$name.ll" 2>/dev/null; then
            rt_flag=""
            nostdlib_flag="-nostdlib"
        fi
        if ! clang --target="$triple" -O3 $sysroot_flag -fuse-ld="$CROSS_LD_PATH" $nostdlib_flag \
            "$out_dir/$name.ll" $rt_flag -o "$out_dir/$name-target-bin" 2>"$out_dir/link_target.log"; then
            echo "$name: target link failed" >> "$native_dir/target_failures.txt"
            cat "$out_dir/link_target.log" >> "$native_dir/target_failures.txt"
            return 1
        fi
        
        # Run target binary with timeout
        local target_out
        target_out=$(timeout "$TIMEOUT" env QEMU_LD_PREFIX="$QEMU_LD_PREFIX_PATH" \
            "$QEMU_BIN_PATH" "$out_dir/$name-target-bin" 2>"$out_dir/run_target_stderr.log")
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
            echo "$name: HANG (timeout rc=124)" >> "$native_dir/target_failures.txt"
        elif [ $target_rc -ne $native_rc ]; then
            echo "$name: MISMATCH rc target=$target_rc native=$native_rc" >> "$native_dir/target_failures.txt"
        elif [ "$target_out_clean" != "$native_out_clean" ]; then
            echo "$name: MISMATCH stdout differs" >> "$native_dir/target_failures.txt"
        fi
        return 0
    }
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
    if [ $failures -gt 0 ]; then
        echo "=== $triple FAILURES ===" >&2
        cat "$native_dir/target_failures.txt" >&2
        exit 1
    fi
    echo "$triple: PASS ($native_ok programs)"
done

echo "=== cross-target-output: PASS ==="
