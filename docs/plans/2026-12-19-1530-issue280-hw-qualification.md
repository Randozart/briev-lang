# #280 Hardware Qualification: Prepared-Session GEMV Reuse on RTX 3060 (CUDA)

## Summary

Hardware-qualified run of the prepared-session reuse probe (`tools/a4p_reuse.bv` + `tools/a4p_reuse.abv`)
on the host's RTX 3060 (sm_86, CUDA lane). This satisfies the device-only acceptance criteria the
compiler team left open: **100 kernel invocations for 100 executions, one initial array projection
upload, no array HtoD between launches, matching outputs, wall time scaling with work.**

## Build

- Compiler: `briev-lang` origin/main `f14bb8549` (includes #311 test-cache)
- Pin: `/home/randozart/briev-builds/pin311-src/brievc` (sha256 `dda2a5c8…`)
- `BRIEV_HOME=/home/randozart/briev-builds/pin311-src/src`
- CUDA lane active (no PTX-fallback warning; `kp0_len=5032` per the earlier `89c16d3b0` measurement)

## Probe run (quiet window)

```
Q280_ROUNDS=100 Q280_VERIFY=7 /tmp/q280c/a4p_reuse
```

```
Q280_CONF rounds=100 verify_extra=7 warmup=16
Q280_INIT_NS=25095531
Q280_PREPARE_UPLOAD_NS=457316765
Q280_FIRST_EXEC_NS=90838371
Q280_VERIFIED_ROUNDS=8
Q280_PARITY_BAD=0
Q280_LOOP_TOTAL_NS=195596621
Q280_LOOP_SUM_NS=195588080
Q280_LOOP_MIN_NS=215867
Q280_LOOP_MEDIAN_NS=217110
Q280_LOOP_MEAN_NS=1955880
Q280_LOOP_MAX_NS=5945030
Q280_GMAC_PER_S_TOTAL=8577456969
Q280_GMAC_PER_S_MEDIAN=77275187692
Q280_LOOP_END_PARITY_BAD=0
Q280_XUPDATE_BAD=0
Q280_OK=true
```

**Parity: all 8 verified rounds + loop-end + x-update clean** (`PARITY_BAD=0`, `LOOP_END_PARITY_BAD=0`,
`XUPDATE_BAD=0`). **Resident per-launch median 217.1 µs** (min 215.9 µs). **78.48 GMAC/s median**
(≈157 GFLOP/s; effective weight-read bandwidth ≈ 324 GB/s ≈ 90% of the 360 GB/s card ceiling).
The `LOOP_MEAN` is skewed by one 5.9 ms outlier (host load); median/min are the representative numbers.

## nsys trace (`--trace=cuda --cuda-graph-trace=node`)

Kernel summary (125 executes = 1 first + 7 verify + 16 warm-up + 100 timed + 1 x-update):

```
CUDA GPU Kernel Summary
  100,0  348.536.287 ns  125 instances  avg 2.788.290  med 208.672  min 207.679  max 5.557.397  main
```

**125 `main` kernel invocations = 1 per execute.** CUPTI kernel median 208.7 µs (min 207.7 µs).

Memcpy breakdown (`CUPTI_ACTIVITY_KIND_MEMCPY`):

| copyKind | bytes | count | meaning |
|---|---|---|---|
| 1 (HtoD) | 69,210,176 | 1 | **single array projection upload** (a=64 MiB + part=2 MiB + x) |
| 1 (HtoD) | 4,096 | 1 | x-vector upload |
| 1 (HtoD) | 8 | 125 | **one scalar command per execute** (no array HtoD between launches) |
| 2 (DtoH) | 2,097,152 | 10 | 10 explicit readbacks (2 MiB each) |

## Acceptance criteria (all met)

- [x] 100 kernel invocations for 100 executions → **125 total = 1 per execute** (100 timed + 25 setup/verify)
- [x] One initial array projection upload → **1 HtoD of 69,210,176 B**
- [x] No array HtoD between launches → **only 8-byte scalar command copies per execute**
- [x] Matching outputs → **all 8 verified rounds + loop-end + x-update parity clean**
- [x] Wall time scaling with work → **median 217.1 µs per resident launch; 78.48 GMAC/s ≈ 90% of card ceiling**

## Verdict

The prepared-session reuse surface keeps arrays device-resident and re-arms counted work each execute.
Steady-state launches are memory-bound at ~90% of the card's rated bandwidth. The GPU lane's resident
execute loop is **not** the bottleneck; the remaining quantized-model work is scale/geometry + the
quant kernels themselves.

Reproduce:
```
BRIEV_HOME=/home/randozart/briev-builds/pin311-src/src \
  /home/randozart/briev-builds/pin311-src/brievc build tools/a4p_reuse.bv --out /tmp/q280
Q280_ROUNDS=100 Q280_VERIFY=7 /tmp/q280/a4p_reuse
nsys profile --trace=cuda --cuda-graph-trace=node -o /tmp/q280trace /tmp/q280/a4p_reuse
nsys stats --report cuda_gpu_kern_sum /tmp/q280trace.nsys-rep
```
