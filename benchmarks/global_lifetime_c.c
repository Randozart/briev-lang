// global_lifetime_c — C reference for global_lifetime.bv.
// Each store is immediately read back into a checksum (the same work as the
// Briev side, and impossible for Clang to fold into `sum += i`). The explicit
// free() matches the Briev scheduler's post-loop scheduled free; Briev's
// standard arena backing makes that call a runtime no-op, so the scheduler
// guarantee is pinned in emitted IR rather than a runtime counter.
#include <stdlib.h>
#include <stdio.h>

int main(void) {
    const char* env = getenv("BOUND");
    long N = env ? atol(env) : 50000000L;
    long* buf = malloc(64 * sizeof(long));
    long sum = 0;
    long checksum = 0;
    for (; sum < N; ) {
        long slot = sum % 64;
        buf[slot] = sum;
        checksum += buf[slot];
        sum++;
        if (sum % 5000000 == 0)
            fprintf(stdout, "%ld\n", buf[sum % 64]);
        if (sum == N)
            fprintf(stdout, "%ld\n", checksum);
    }
    free(buf);
    return 0;
}
