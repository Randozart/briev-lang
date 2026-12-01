#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
set -euo pipefail
cd "$(dirname "$0")/../../.."
source_dir=examples/gpu/streaming
out=$(realpath -m "${1:-target/streaming-baseline}")
brievc=$(realpath "${BRIEVC:-target/release/brievc}")
mkdir -p "$out"
device=${BRIEV_ACCEL_DEVICE:-vulkan}

"$brievc" build "$source_dir/host.bv" --out "$out/native" >"$out/build.log" 2>&1
"${NVCC:-nvcc}" -O3 -arch=sm_86 "$source_dir/cuda_graph.cu" -o "$out/cuda_graph"
for period in 1 10; do
    expected=31
    if [[ "$period" == 10 ]]; then expected=4; fi
    for mode in 0 1; do
        stem=$period-$mode
        BRIEV_ABV_TRACE_WAITS=1 BRIEV_ACCEL_VERBOSE=1 BRIEV_ACCEL_DEVICE="$device" \
            BRIEV_DEFER="$mode" BRIEV_OBSERVE_EVERY="$period" \
            "$out/native/host" >"$out/briev-$stem.out" 2>"$out/briev-$stem.log"
        for node in detect count; do
            grep -Fq "kernel '$node' compiled on '$device'" "$out/briev-$stem.log"
        done
        BRIEV_DEFER="$mode" "$out/cuda_graph" "$period" >"$out/cuda-$stem.out"
        for implementation in briev cuda; do
            [[ $(cat "$out/$implementation-$stem.out") == "$expected" ]]
        done
        batches=31
        completions=$((63 + expected))
        if [[ "$mode" == 1 ]]; then
            batches=$expected
            completions=$((2 + 2 * expected))
        fi
        [[ $(grep -Ec 'completion .* commands=[1-9][0-9]*$' "$out/briev-$stem.log") == "$batches" ]]
        [[ $(grep -Fc '[briev_abv] completion ' "$out/briev-$stem.log") == "$completions" ]]
        printf 'Observe every %s, deferred=%s: %s observations, %s Briev completions\n' \
            "$period" "$mode" "$expected" "$completions"
    done
done

for period in 1 10; do
    BRIEV_ACCEL_VERBOSE=1 BRIEV_ACCEL_DEVICE=cuda BRIEV_DEFER=0 BRIEV_OBSERVE_EVERY="$period" \
        "$out/native/host" >"$out/briev-cuda-$period.out" 2>"$out/briev-cuda-$period.log"
    for node in detect count; do
        grep -Fq "kernel '$node' compiled on 'cuda'" "$out/briev-cuda-$period.log"
    done
    cmp "$out/briev-$period-0.out" "$out/briev-cuda-$period.out"
    printf 'Briev CUDA matched the Vulkan oracle at period %s\n' "$period"
done

"$brievc" build "$source_dir/frames.abv" --backend vulkan --out "$out/runtime" >"$out/runtime.log" 2>&1
"${CC:-cc}" -O2 -I "$out/runtime" "-DABV_BRIDGE=\"$out/native/host.abv-import.c\"" \
    "$source_dir/deferred_failure.c" "$out/runtime/libbriev_accel_rt.a" "$out/runtime/libbriev_gpu_rt.a" \
    -Wl,--wrap=briev_vk_submit_batch -ldl -lpthread -lm -o "$out/deferred_failure"
BRIEV_ACCEL_DEVICE="$device" "$out/deferred_failure"

mkdir -p "$out/control"
cp "$source_dir/frames.abv" "$out/control/"
sed 's/actual\[tile\] != expected\[tile\]/actual[tile] != expected[tile] + 1/' \
    "$source_dir/host.bv" >"$out/control/host.bv"
"$brievc" build "$out/control/host.bv" --out "$out/control/bin" >"$out/control/build.log" 2>&1
status=0
BRIEV_ACCEL_DEVICE="$device" BRIEV_DEFER=1 BRIEV_OBSERVE_EVERY=1 "$out/control/bin/host" \
    >"$out/control/host.out" 2>"$out/control/host.log" || status=$?
[[ "$status" == 7 ]]
echo "Corrupted summary oracle rejected"
