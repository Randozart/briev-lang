// ===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// ===----------------------------------------------------------------------===//

#define _POSIX_C_SOURCE 200809L
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

// The benchmark replays one admitted trace of the generated reactor. Both
// devices use its actual images and offsets, never a second kernel authoring.
#define BRIEV_ABV_LIBRARY
#include "reactor_batch_runner.c"
#undef main
#undef briev_accel_launch_resident
#undef briev_accel_launch_resident_2d

static void require(int ok, const char *message) {
    if (ok) return;
    fprintf(stderr, "%s\n", message);
    exit(2);
}

#include "vulkan_reactor_batch.h"

static uint64_t now(void) {
    struct timespec ts;
    require(clock_gettime(CLOCK_MONOTONIC, &ts) == 0, "monotonic clock");
    return (uint64_t)ts.tv_sec * 1000000000u + (uint64_t)ts.tv_nsec;
}

static const BrievField *field(const char *name) {
    for (size_t i = 0; i < sizeof(fields) / sizeof(fields[0]); ++i) {
        if (fields[i].name && !strcmp(fields[i].name, name)) return &fields[i];
    }
    fprintf(stderr, "missing field %s\n", name);
    exit(2);
}

static void check_layout(const BrievField *input, const BrievField *output[3]) {
    const char *names[] = { "first", "second", "third" };
    require(N_KERNELS == 3 && input->count > 0 && input->count <= UINT32_MAX - 255,
        "expected three nonempty plain dispatches");
    for (size_t i = 0; i < 3; ++i) {
        require(!strcmp(descs[i].txn_name, names[i]) && !descs[i].n_images &&
            !descs[i].block_per_workitem && descs[i].program_bytes == descs[0].program_bytes,
            "expected shared buffer-backed trace");
        require(input->count == output[i]->count && output[i]->elem_bytes == sizeof(float) &&
            input->elem_bytes == sizeof(float), "expected equal-sized Float32 arrays");
        for (size_t j = 0; j < i; ++j) {
            uint64_t a = output[i]->proj_offset, b = output[j]->proj_offset;
            uint64_t bytes = input->count * sizeof(float);
            require(a + bytes <= b || b + bytes <= a, "outputs unexpectedly alias");
        }
    }
}

static void run_cuda(const BrievField *input, int repeat) {
    size_t ranges[] = { input->proj_offset, input->host_offset, input->count * sizeof(float) };
    if (repeat) require(briev_accel_push_ranges(state, ranges, 1), "CUDA input upload");
    for (uint32_t node = 0; node < N_KERNELS; ++node) {
        require(briev_accel_launch_resident(node, state, input->count), "CUDA launch");
    }
    require(briev_accel_download(N_KERNELS - 1, state), "CUDA result download");
}

static float sample_value(size_t element, unsigned sample) {
    return (float)((element * 13 + sample * 17) % 113) - 56.0f;
}

static void fill_input(unsigned char *memory, size_t count, unsigned sample) {
    for (size_t i = 0; i < count; ++i) {
        float x = sample_value(i, sample);
        memcpy(memory + i * sizeof(x), &x, sizeof(x));
    }
}

static int verify(const unsigned char *memory, size_t count, unsigned sample, size_t stage) {
    for (size_t i = 0; i < count; ++i) {
        float got;
        memcpy(&got, memory + i * sizeof(got), sizeof(got));
        float first = sample_value(i, sample) + 2.0f;
        float second = first * first + 3.0f;
        float expected = stage == 0 ? first : stage == 1 ? second : second - 5.0f;
        if (got != expected) {
            fprintf(stderr, "oracle mismatch sample=%u stage=%zu element=%zu expected=%g got=%g\n",
                sample, stage, i, (double)expected, (double)got);
            return 0;
        }
    }
    return 1;
}

int main(int argc, char **argv) {
    Vulkan vk = {0};
    if (argc == 2 && !strcmp(argv[1], "--list")) {
        select_device(&vk, NULL);
        vkDestroyInstance(vk.instance, NULL);
        return 0;
    }
    require(argc == 4, "usage: reactor_batch MODE DEVICE_UUID SAMPLES");
    int cuda_async = !strcmp(argv[1], "cuda-async");
    int cuda = cuda_async || !strcmp(argv[1], "cuda");
    int eager = !strcmp(argv[1], "vk-eager");
    int batch = !strcmp(argv[1], "vk-batch");
    int negative = !strcmp(argv[1], "vk-negative");
    require(cuda || eager || batch || negative || !strcmp(argv[1], "vk-deferred"), "invalid mode");
    char *end = NULL;
    unsigned long samples = strtoul(argv[3], &end, 10);
    require(end && !*end && samples > 0 && samples <= 100000, "invalid sample count");
    const BrievField *input = field("input");
    const BrievField *outputs[] = { field("scratch"), field("intermediate"), field("output") };
    check_layout(input, outputs);
    uint64_t start = now();
    if (cuda) {
        require(setenv("BRIEV_ACCEL_DEVICE", "cuda", 1) == 0 &&
            unsetenv("BRIEV_ACCEL_BENCH_ITERS") == 0, "set CUDA mode");
        require((cuda_async ? setenv("BRIEV_ACCEL_ASYNC", "1", 1)
                            : unsetenv("BRIEV_ACCEL_ASYNC")) == 0, "set CUDA synchronization");
        require(briev_accel_init(descs, N_KERNELS) && briev_accel_cuda_lane(),
            "CUDA reference unavailable or selected a fallback");
        printf("# CUDA device=%s\n", briev_accel_device_name());
    } else {
        setup_vulkan(&vk, argv[2]);
    }
    printf("# setup_ns=%" PRIu64 " submits=%d input_bytes=%" PRIu64 " output_bytes=%" PRIu64 "\n",
        now() - start, cuda ? -1 : batch || negative ? 1 : 3, input->count * input->elem_bytes,
        (eager ? 3 : 1) * input->count * input->elem_bytes);
    size_t bytes = input->count * sizeof(float);
    unsigned char *caller_input = malloc(bytes), *caller_output = malloc(bytes);
    require(caller_input && caller_output, "allocate caller arrays");
    const unsigned warm = 8;
    for (unsigned sample = 0; sample < (negative ? 1 : warm + samples); ++sample) {
        size_t off = cuda ? input->host_offset : input->proj_offset;
        unsigned char *memory = cuda ? state : vk.mapped;
        fill_input(caller_input, input->count, sample);
        start = now();
        memcpy(memory + off, caller_input, bytes);
        if (cuda) run_cuda(input, sample > 0);
        else run_vulkan(&vk, input, outputs, eager, batch || negative, negative);
        size_t output_offset = cuda ? outputs[2]->host_offset : outputs[2]->proj_offset;
        memcpy(caller_output, memory + output_offset, bytes);
        uint64_t elapsed = now() - start;
        double device = cuda ? -1 : vulkan_gpu_time(&vk);
        int valid = verify(caller_output, input->count, sample, 2);
        for (size_t stage = 0; eager && stage < 2; ++stage) {
            valid &= verify(memory + outputs[stage]->proj_offset, input->count, sample, stage);
        }
        if (!valid) {
            free(caller_input);
            free(caller_output);
            if (cuda) briev_accel_shutdown();
            else close_vulkan(&vk);
            return 3;
        }
        if (!sample) printf("# first_call_ns=%" PRIu64 "\n", elapsed);
        if (sample >= warm) printf("%u,%" PRIu64 ",%.0f\n", sample, elapsed, device);
    }
    free(caller_input);
    free(caller_output);
    if (cuda) briev_accel_shutdown();
    else close_vulkan(&vk);
    return 0;
}
