// stack_push_pop_c — C reference for stack_push_pop.bv
// Fixed-size stack: push the counter, pop it, each tick.
// The stack starts with one element [0] (len = 1) via init.

#include <stdlib.h>
#include <stdio.h>

int main(void) {
    const char* env = getenv("BOUND");
    long N = env ? atol(env) : 50000000L;
    long count = 0, sum = 0;
    long st[256];
    long len = 1;
    st[0] = 0;

    for (; count < N; ) {
        st[len] = count; len++;
        len--;
        long value = st[len];
        sum += value;
        count++;
        // 2026-12-23 (WP-C, benchmark validity): observe the destructive pop
        // at both the periodic and completion boundaries, without repeating a
        // record when BOUND lands exactly on a periodic boundary.
        if (count % 5000000 == 0 || count == N)
            fprintf(stdout, "%ld\n", sum);
    }

    return 0;
}
