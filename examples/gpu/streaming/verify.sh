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
    BRIEV_ACCEL_VERBOSE=1 BRIEV_ACCEL_DEVICE="$device" BRIEV_OBSERVE_EVERY="$period" \
        "$out/native/host" >"$out/briev-$period.out" 2>"$out/briev-$period.log"
    for node in detect count; do
        grep -Fq "kernel '$node' compiled on '$device'" "$out/briev-$period.log"
    done
    "$out/cuda_graph" "$period" >"$out/cuda-$period.out"
    for implementation in briev cuda; do
        [[ $(cat "$out/$implementation-$period.out") == "$expected" ]]
    done
    printf 'Observe every %s frames: %s correct observations on %s and CUDA Graphs\n' \
        "$period" "$expected" "$device"
done

mkdir -p "$out/control"
cp "$source_dir/frames.abv" "$out/control/"
sed 's/actual\[tile\] != expected\[tile\]/actual[tile] != expected[tile] + 1/' \
    "$source_dir/host.bv" >"$out/control/host.bv"
"$brievc" build "$out/control/host.bv" --out "$out/control/bin" >"$out/control/build.log" 2>&1
status=0
BRIEV_ACCEL_DEVICE="$device" BRIEV_OBSERVE_EVERY=1 "$out/control/bin/host" \
    >"$out/control/host.out" 2>"$out/control/host.log" || status=$?
[[ "$status" == 7 ]]
echo "Corrupted summary oracle rejected"
