// 2026-12-22: match the seeded FIFO, destructive extraction and output
// boundaries of queue_drain.bv. queue_drain_sym keeps the counter control.
#include <stdio.h>
#include <stdlib.h>

int main(void) {
    const char *env = getenv("BOUND");
    const long n = env ? atol(env) : 50000000L;
    long data[256] = {0};
    long read = 0, write = 1, sum = 0;
    for (long count = 0; count < n; ) {
        data[write++ % 256] = count;
        sum += data[read++ % 256];
        if (++count % 5000000 == 0)
            printf("%ld\n%ld\n", sum, write - read);
    }
    return 0;
}
