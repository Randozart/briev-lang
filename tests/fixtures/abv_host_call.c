// ===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// ===----------------------------------------------------------------------===//
#include "briev_accel_rt.h"
#include <assert.h>
#include <stdio.h>

#ifdef HOST_F32
typedef float HostValue;
#define HOST_TYPE BRIEV_ABV_F32
#define OTHER_TYPE BRIEV_ABV_I64
#define SEED 512
#else
typedef int64_t HostValue;
#define HOST_TYPE BRIEV_ABV_I64
#define OTHER_TYPE BRIEV_ABV_F32
#define SEED INT64_C(9007199254741000)
#endif

static unsigned init_calls;
static int fail_download;

int __real_briev_accel_init(const BrievKernelDesc*, uint32_t);
int __wrap_briev_accel_init(const BrievKernelDesc* descs, uint32_t count) {
    ++init_calls;
    return __real_briev_accel_init(descs, count);
}

int __real_briev_accel_download(uint32_t, void*);
int __wrap_briev_accel_download(uint32_t index, void* state) {
    if (fail_download) return 0;
    return __real_briev_accel_download(index, state);
}

static void run_and_check(BrievAbvBuffer* bindings, HostValue* input,
                          HostValue* left, HostValue* right, HostValue seed) {
    for (int i = 0; i < 32; ++i) {
        input[i] = seed + 2 * i;
        left[i] = right[i] = -1;
    }
    assert(briev_abv_run(bindings, 3) == BRIEV_ABV_OK);
    for (int i = 0; i < 32; ++i) {
        assert(input[i] == seed + 2 * i);
        assert(left[i] == seed + 3 * i + 1);
        assert(right[i] == 0);
    }
}

static void check_invalid_bindings(BrievAbvBuffer binding) {
    BrievAbvBuffer original = binding;
    binding.name = "absent";
    assert(briev_abv_run(&binding, 1) == BRIEV_ABV_INVALID_BINDING);
    binding = original;
    binding.type = OTHER_TYPE;
    assert(briev_abv_run(&binding, 1) == BRIEV_ABV_INVALID_BINDING);
    binding = original;
    --binding.count;
    assert(briev_abv_run(&binding, 1) == BRIEV_ABV_INVALID_BINDING);
    binding = original;
    binding.input = binding.output;
    assert(briev_abv_run(&binding, 1) == BRIEV_ABV_INVALID_BINDING);
    assert(briev_abv_run(NULL, 1) == BRIEV_ABV_INVALID_BINDING);
    assert(init_calls == 0);
}

int main(void) {
    HostValue input[32] = {0}, left[32] = {0}, right[32] = {0};
    BrievAbvBuffer bindings[] = {
        {"input", HOST_TYPE, 32, input, NULL},
        {"left", HOST_TYPE, 32, NULL, left},
        {"right", HOST_TYPE, 32, NULL, right},
    };
    check_invalid_bindings(bindings[1]);
    BrievAbvBuffer duplicated[] = {bindings[1], bindings[1]};
    assert(briev_abv_run(duplicated, 2) == BRIEV_ABV_INVALID_BINDING);
    BrievAbvBuffer overlapping[] = {bindings[1], bindings[2]};
    overlapping[1].output = left;
    assert(briev_abv_run(overlapping, 2) == BRIEV_ABV_INVALID_BINDING);
    assert(init_calls == 0);
    for (int i = 0; i < 32; ++i) assert(left[i] == 0 && right[i] == 0);
    puts("PASS validation before device initialization");

    run_and_check(bindings, input, left, right, SEED);
    run_and_check(bindings, input, left, right, (-SEED));
    fail_download = 1;
    assert(briev_abv_run(bindings, 3) == BRIEV_ABV_DEVICE_ERROR);
    for (int i = 0; i < 32; ++i) {
        assert(left[i] == (-SEED) + 3 * i + 1);
        assert(right[i] == 0);
    }
    fail_download = 0;
    run_and_check(bindings, input, left, right, 17);
    assert(init_calls == 4);
    puts("PASS full outputs, fresh calls, and recovery after failed readback");
    return 0;
}
