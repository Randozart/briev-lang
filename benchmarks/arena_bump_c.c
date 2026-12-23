// arena_bump_c.c — C reference for arena_bump.bv.
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>

#define CAP (1024 * 1024)
#define SLOTS (CAP / 64)

int main(void) {
    const char *b = getenv("BOUND");
    long n = b ? atol(b) : 0;
    unsigned char *base = malloc(CAP);
    long offset = 0;
    long sum = 0;
    for (long i = 0; i < n; i++) {
        if (offset + 64 > CAP) offset = 0;
        long *p = (long *)(base + offset);
        *p = i;
        sum += *p;
        offset += 64;
        // Keep the loop observable (otherwise -O3 folds the whole bump walk).
        if (i % 5000000 == 0) printf("%ld\n", sum);
    }
    printf("%ld\n", sum);
    // 2026-12-23 (WP-C, benchmark validity): observe the backing storage on
    // both sides so the allocator bump, stores, and reuse cannot be folded
    // away. A full cycle initializes every slot; a shorter run initializes
    // only the slots actually written through the current bump offset.
    long scanned = n >= SLOTS ? SLOTS : (n > 0 ? n : 0);
    long checksum = 0;
    for (long s = 0; s < scanned; s++)
        checksum += *(long *)(base + s * 64);
    printf("%ld\n", checksum);
    free(base);
    return 0;
}
