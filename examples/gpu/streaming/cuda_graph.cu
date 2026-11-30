// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
#include <cuda_runtime.h>
#include <array>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>

using Pixel = std::int64_t;
constexpr int side = 16;
constexpr int extent = side * side;
constexpr int frames = 31;

static void check(cudaError_t result) {
    if (result != cudaSuccess) {
        std::fprintf(stderr, "%s\n", cudaGetErrorString(result));
        std::exit(1);
    }
}

__global__ void detect(const Pixel *pixels, Pixel *background, Pixel *changed) {
    const int index = threadIdx.x;
    const Pixel pixel = pixels[index];
    const Pixel old = background[index];
    const Pixel delta = pixel - old;
    changed[index] = delta >= 8 || delta <= -8;
    background[index] = (3 * old + pixel) / 4;
}

__global__ void summarize(const Pixel *changed, Pixel *summary) {
    const int tile = threadIdx.x;
    Pixel sum = 0;
    for (int lane = 0; lane < side; ++lane) {
        sum += changed[tile * side + lane];
    }
    summary[tile] = sum;
}

static cudaGraphExec_t capture(cudaStream_t stream, Pixel *input, Pixel *pixels,
                               Pixel *background, Pixel *changed, Pixel *summary,
                               Pixel *observed) {
    cudaGraph_t graph;
    cudaGraphExec_t executable;
    check(cudaStreamBeginCapture(stream, cudaStreamCaptureModeGlobal));
    check(cudaMemcpyAsync(pixels, input, extent * sizeof(Pixel),
                          cudaMemcpyHostToDevice, stream));
    detect<<<1, extent, 0, stream>>>(pixels, background, changed);
    check(cudaGetLastError());
    summarize<<<1, side, 0, stream>>>(changed, summary);
    check(cudaGetLastError());
    if (observed) {
        check(cudaMemcpyAsync(observed, summary, side * sizeof(Pixel),
                              cudaMemcpyDeviceToHost, stream));
    }
    check(cudaStreamEndCapture(stream, &graph));
    check(cudaGraphInstantiate(&executable, graph, 0));
    check(cudaGraphDestroy(graph));
    return executable;
}

static std::array<Pixel, side> reference_frame(int frame, Pixel *input,
                                               std::array<Pixel, extent>& reference) {
    std::array<Pixel, side> expected{};
    for (int i = 0; i < extent; ++i) {
        const Pixel pixel = (frame / 5 % 3) * 40 + (3 * i + frame) % 17;
        input[i] = pixel;
        expected[i / side] += std::abs(pixel - reference[i]) >= 8;
        reference[i] = (3 * reference[i] + pixel) / 4;
    }
    return expected;
}

int main(int argc, char **argv) {
    if (argc != 2 || (std::strcmp(argv[1], "1") && std::strcmp(argv[1], "10"))) {
        std::fprintf(stderr, "usage: %s 1|10\n", argv[0]);
        return 2;
    }
    const int period = std::atoi(argv[1]);
    const char *mode = std::getenv("BRIEV_DEFER");
    const bool deferred = mode && std::strcmp(mode, "1") == 0;
    const char *timing_mode = std::getenv("BRIEV_STREAM_TIMING");
    const bool timing = timing_mode && std::strcmp(timing_mode, "1") == 0;
    const int slots = deferred ? period : 1;
    Pixel *input, *observed, *pixels, *background, *changed, *summary;
    check(cudaMallocHost(&input, slots * extent * sizeof(Pixel)));
    check(cudaMallocHost(&observed, side * sizeof(Pixel)));
    check(cudaMalloc(&pixels, extent * sizeof(Pixel)));
    check(cudaMalloc(&background, extent * sizeof(Pixel)));
    check(cudaMalloc(&changed, extent * sizeof(Pixel)));
    check(cudaMalloc(&summary, side * sizeof(Pixel)));
    check(cudaMemset(background, 0, extent * sizeof(Pixel)));
    cudaStream_t stream;
    check(cudaStreamCreate(&stream));
    std::array<cudaGraphExec_t, 10> step{}, read{};
    for (int slot = 0; slot < slots; ++slot) {
        Pixel *frame = input + slot * extent;
        step[slot] = capture(stream, frame, pixels, background, changed, summary, nullptr);
        read[slot] = capture(stream, frame, pixels, background, changed, summary, observed);
    }

    std::array<Pixel, extent> reference{}, actual{};
    std::array<Pixel, frames> window_ns{};
    int observations = 0;
    using Clock = std::chrono::steady_clock;
    auto start = Clock::now();
    for (int frame = 0; frame < frames; ++frame) {
        const int slot = frame % slots;
        const auto expected = reference_frame(frame, input + slot * extent, reference);
        const bool observe = (frame + 1) % period == 0 || frame + 1 == frames;
        check(cudaGraphLaunch(observe ? read[slot] : step[slot], stream));
        // The observed frame completes the group before any input slot is reused.
        if (!deferred || observe) check(cudaStreamSynchronize(stream));
        if (!observe) continue;
        window_ns[observations] = std::chrono::duration_cast<std::chrono::nanoseconds>(
            Clock::now() - start).count();
        if (std::memcmp(observed, expected.data(), side * sizeof(Pixel))) {
            std::fprintf(stderr, "summary mismatch at frame %d\n", frame + 1);
            return 3;
        }
        ++observations;
        start = Clock::now();
    }
    check(cudaMemcpy(actual.data(), background, extent * sizeof(Pixel),
                     cudaMemcpyDeviceToHost));
    if (actual != reference) {
        std::fprintf(stderr, "final background mismatch\n");
        return 4;
    }

    for (int slot = 0; slot < slots; ++slot) {
        check(cudaGraphExecDestroy(read[slot]));
        check(cudaGraphExecDestroy(step[slot]));
    }
    check(cudaStreamDestroy(stream));
    check(cudaFree(summary));
    check(cudaFree(changed));
    check(cudaFree(background));
    check(cudaFree(pixels));
    check(cudaFreeHost(observed));
    check(cudaFreeHost(input));
    if (timing) {
        for (int i = 0; i < observations; ++i)
            std::printf("%lld\n", (long long)window_ns[i]);
    }
    std::printf("%d\n", observations);
}
