// 2026-12-22: mirror arena_churn.bv's one 64-byte request per tick.
// The allocation expires before the next tick, so reuse is legal.
#include <stdio.h>
#include <stdlib.h>

int main(void) {
    const char *env = getenv("BOUND");
    const long n = env ? atol(env) : 50000000L;
    long slot[64 / sizeof(long)];
    long sum = 0;
    for (long ops = 0; ops < n; ) {
        slot[0] = ops;
        sum += slot[0];
        if (++ops % 5000000 == 0)
            printf("%ld\n", sum);
    }
    return 0;
}
