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
#include "cuda_reactor_graph.h"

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

typedef enum {
    VK_EAGER, VK_DEFERRED, VK_BATCH, VK_REPLAY, VK_NEGATIVE,
    CUDA_CURRENT, CUDA_CURRENT_ASYNC, CUDA_STREAM, CUDA_GRAPH, CUDA_NEGATIVE
} Mode;

static Mode parse_mode(const char *name) {
    const char *names[] = {
        "vk-eager", "vk-deferred", "vk-batch", "vk-replay", "vk-negative",
        "cuda", "cuda-async", "cuda-stream", "cuda-graph", "cuda-negative",
    };
    for (size_t i = 0; i < sizeof(names) / sizeof(names[0]); ++i) {
        if (!strcmp(name, names[i])) return (Mode)i;
    }
    fprintf(stderr, "invalid mode: %s\n", name);
    exit(2);
}

typedef struct {
    Mode mode;
    Vulkan vk;
    CudaTrace trace;
    const BrievField *input;
    const BrievField *outputs[3];
} Reactor;

static void setup(Reactor *run, const char *uuid) {
    if (run->mode <= VK_NEGATIVE) {
        setup_vulkan(&run->vk, uuid);
        return;
    }
    if (run->mode >= CUDA_STREAM) {
        setup_cuda_trace(&run->trace, uuid);
        return;
    }
    require(setenv("BRIEV_ACCEL_DEVICE", "cuda", 1) == 0 &&
        unsetenv("BRIEV_ACCEL_BENCH_ITERS") == 0, "set CUDA mode");
    require((run->mode == CUDA_CURRENT_ASYNC ? setenv("BRIEV_ACCEL_ASYNC", "1", 1)
        : unsetenv("BRIEV_ACCEL_ASYNC")) == 0, "set CUDA synchronization");
    require(briev_accel_init(descs, N_KERNELS) && briev_accel_cuda_lane(),
        "CUDA reference unavailable or selected a fallback");
    printf("# CUDA device=%s\n", briev_accel_device_name());
}

static void prepare(Reactor *run) {
    if (run->mode == VK_REPLAY || run->mode == VK_NEGATIVE) {
        // Flags zero creates a reusable buffer. All submits fence completion
        // before the mapped staging input and fence are used again.
        record_vulkan_batch(&run->vk, run->input, run->outputs[2], 0, run->mode == VK_NEGATIVE);
    }
    if (run->mode == CUDA_GRAPH || run->mode == CUDA_NEGATIVE) {
        prepare_cuda_graph(&run->trace, run->input, run->outputs[2], run->mode == CUDA_NEGATIVE);
    }
}

static void execute(Reactor *run, unsigned sample) {
    switch (run->mode) {
        case VK_EAGER:
        case VK_DEFERRED:
        case VK_BATCH:
            run_vulkan(&run->vk, run->input, run->outputs, run->mode == VK_EAGER,
                run->mode == VK_BATCH);
            return;
        case VK_REPLAY:
        case VK_NEGATIVE:
            submit(&run->vk);
            return;
        case CUDA_CURRENT:
        case CUDA_CURRENT_ASYNC:
            run_cuda(run->input, sample > 0);
            return;
        case CUDA_STREAM:
            enqueue_cuda_trace(&run->trace, run->input, run->outputs[2], 0);
            break;
        case CUDA_GRAPH:
        case CUDA_NEGATIVE:
            CUDA_CHECK(run->trace.launch_graph(run->trace.replay, cu_stream));
            ++run->trace.launches;
            break;
    }
    CUDA_CHECK(p_cuStreamSynchronize(cu_stream));
}

static void finish(Reactor *run) {
    if (run->mode <= VK_NEGATIVE) close_vulkan(&run->vk);
    else if (run->mode >= CUDA_STREAM) close_cuda_trace(&run->trace);
    else briev_accel_shutdown();
}

static int measure(Reactor *run, unsigned samples) {
    int current = run->mode == CUDA_CURRENT || run->mode == CUDA_CURRENT_ASYNC;
    int eager = run->mode == VK_EAGER;
    int negative = run->mode == VK_NEGATIVE || run->mode == CUDA_NEGATIVE;
    const BrievField *input = run->input, *output = run->outputs[2];
    size_t bytes = input->count * sizeof(float);
    unsigned char *memory = current ? state : run->vk.mapped ? run->vk.mapped : run->trace.mapped;
    size_t in_offset = current ? input->host_offset : input->proj_offset;
    size_t out_offset = current ? output->host_offset : output->proj_offset;
    unsigned char *caller_input = malloc(bytes), *caller_output = malloc(bytes);
    require(caller_input && caller_output, "allocate caller arrays");
    const unsigned warm = 8;
    int valid = 1;
    for (unsigned sample = 0; sample < (negative ? 1 : warm + samples); ++sample) {
        fill_input(caller_input, input->count, sample);
        uint64_t start = now();
        memcpy(memory + in_offset, caller_input, bytes);
        execute(run, sample);
        memcpy(caller_output, memory + out_offset, bytes);
        uint64_t elapsed = now() - start;
        double device = vulkan_gpu_time(&run->vk);
        valid = verify(caller_output, input->count, sample, 2);
        for (size_t stage = 0; eager && stage < 2; ++stage) {
            valid &= verify(memory + run->outputs[stage]->proj_offset, input->count, sample, stage);
        }
        if (!valid) break;
        if (!sample) printf("# first_call_ns=%" PRIu64 "\n", elapsed);
        if (sample >= warm) printf("%u,%" PRIu64 ",%.0f\n", sample, elapsed, device);
    }
    free(caller_input);
    free(caller_output);
    if (run->mode == VK_REPLAY) {
        require(run->vk.recordings == 1 && run->vk.submissions == warm + samples,
            "Vulkan replay must reuse exactly one recording");
    }
    if (run->mode == CUDA_GRAPH) {
        require(run->trace.launches == warm + samples, "CUDA Graph must launch once per call");
    }
    printf("# recordings=%" PRIu64 " submissions=%" PRIu64 "\n",
        run->trace.graph ? 1 : run->vk.recordings, run->vk.submissions + run->trace.launches);
    return valid ? 0 : 3;
}

int main(int argc, char **argv) {
    Reactor run = {0};
    if (argc == 2 && !strcmp(argv[1], "--list")) {
        select_device(&run.vk, NULL);
        vkDestroyInstance(run.vk.instance, NULL);
        return 0;
    }
    require(argc == 4, "usage: reactor_batch MODE DEVICE_UUID SAMPLES");
    run.mode = parse_mode(argv[1]);
    char *end = NULL;
    unsigned long samples = strtoul(argv[3], &end, 10);
    require(end && !*end && samples > 0 && samples <= 100000, "invalid sample count");
    run.input = field("input");
    run.outputs[0] = field("scratch");
    run.outputs[1] = field("intermediate");
    run.outputs[2] = field("output");
    check_layout(run.input, run.outputs);
    uint64_t start = now();
    setup(&run, argv[2]);
    uint64_t prepared = now();
    prepare(&run);
    uint64_t replay_setup = now() - prepared;
    size_t bytes = run.input->count * run.input->elem_bytes;
    printf("# setup_ns=%" PRIu64 " replay_setup_ns=%" PRIu64 " input_bytes=%zu output_bytes=%zu\n",
        prepared - start, replay_setup, bytes, (run.mode == VK_EAGER ? 3 : 1) * bytes);
    int status = measure(&run, (unsigned)samples);
    finish(&run);
    return status;
}
