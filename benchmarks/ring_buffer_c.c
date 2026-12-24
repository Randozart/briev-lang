// Ring Buffer — C reference for Briev LLVM backend
//
// Allocates a 1024-slot ring buffer, initializes the first half, then performs
// a symmetric dequeue (head) + enqueue (tail) per iteration, mirroring
// ring_buffer.bv. Head and tail address different slots and wrap independently
// at CAP; the dequeued payloads accumulate into a checksum printed every 5M
// operations, and a final checksum also reads live ring slots so small and
// non-multiple BOUND values produce matching non-empty output.
//
// 2026-12-24 (benchmark validity W1): replaced the enqueue-only loop (head
// never advanced) with the symmetric FIFO path; the former final chk only
// observed two producer-written slots.

#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>

int main(void) {
    const char* env = getenv("BOUND");
    const long total = env ? atol(env) : 50000000L;
    const long cap = 1024;
    const long half = cap / 2;

    int64_t* data = (int64_t*)malloc((size_t)cap * sizeof(int64_t));
    long head = 0;
    long tail = 0;
    long ops = 0;
    int64_t sum = 0;

    // Matches fill_ring: initialize the half that keeps head and tail distinct.
    while (tail < half) {
        data[tail] = tail;
        tail++;
    }

    while (ops < total) {
        int64_t value = data[head % cap];
        sum += value;
        data[tail % cap] = ops;
        head++;
        tail++;
        ops++;
        if (ops % 5000000 == 0) {
            printf("%ld\n", (long)sum);
        }
    }

    // The Briev node fires only when total > 0; its final checkpoint runs on
    // the last iteration. Keep the same guard so BOUND=0 produces no output on
    // either side (the fill still ran in both programs).
    if (total > 0) {
        int64_t chk = sum + data[head % cap] + data[(head + cap - 1) % cap];
        printf("%ld\n", (long)chk);
    }

    free(data);
    return 0;
}
