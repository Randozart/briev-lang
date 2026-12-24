// hash_ops_idio_c — C reference for hash_ops_idio.bv.
// The IDIOMATIC workload: a REAL open-addressing hash table matching the
// Briev HashMap constructor: capacity N, insert((i, i*2)) + get(i) per
// iteration, sum of the read-backs observable.
//
// 2026-12-24 (benchmark validity W1): the Briev HashMap is constructed with
// capacity N and rehashes on the insert that finds `count >= cap`. This
// reference now uses the same initial capacity and the same rehash-on-full
// path with linear probing (capacity N holds exactly the N inserts, so the
// rehash path is mirrored but not reached here). Keys and values are 64-bit;
// occupancy is a 1-byte column because the plan allows C's narrower occupancy.
// The Briev HashMap's occupied column is Int (8 bytes), so the remaining
// 24-vs-17 bytes per slot (i64 occupancy vs byte occupancy) is an explicit
// Briev target, not a hidden C advantage.
#include <stdlib.h>
#include <stdio.h>

static void rehash(long **keys, long **vals, unsigned char **occupied,
                   long old_cap, long new_cap) {
    long *new_keys = (long *)malloc((size_t)new_cap * sizeof(long));
    long *new_vals = (long *)malloc((size_t)new_cap * sizeof(long));
    unsigned char *new_occ =
        (unsigned char *)calloc((size_t)new_cap, sizeof(unsigned char));
    for (long i = 0; i < old_cap; i++) {
        if (!(*occupied)[i]) continue;
        long h = (*keys)[i] % new_cap;
        for (long q = 0; q < new_cap; q++) {
            long p = (h + q) % new_cap;
            if (!new_occ[p]) {
                new_keys[p] = (*keys)[i];
                new_vals[p] = (*vals)[i];
                new_occ[p] = 1;
                break;
            }
        }
    }
    free(*keys);
    free(*vals);
    free(*occupied);
    *keys = new_keys;
    *vals = new_vals;
    *occupied = new_occ;
}

int main(void) {
    const char *env = getenv("BOUND");
    long N = env ? atol(env) : 50000000L;
    // Briev HashMap::init maps a zero constructor capacity to 256.
    long CAP = (N == 0) ? 256 : N;
    long *keys = (long *)malloc((size_t)CAP * sizeof(long));
    long *vals = (long *)malloc((size_t)CAP * sizeof(long));
    unsigned char *occupied =
        (unsigned char *)calloc((size_t)CAP, sizeof(unsigned char));
    long i = 0, count = 0, sum = 0;
    while (i < N) {
        // Mirror HashMap::insert: grow before probing when the table is full.
        if (count >= CAP) {
            long new_cap = CAP * 2;
            rehash(&keys, &vals, &occupied, CAP, new_cap);
            CAP = new_cap;
        }
        long h = i % CAP;
        long p = h;
        // insert((i, i*2)): probe for a free or matching slot, early-exit.
        for (long q = 0; q < CAP; q++) {
            p = (h + q) % CAP;
            if (!occupied[p] || keys[p] == i) break;
        }
        keys[p] = i;
        vals[p] = i * 2;
        occupied[p] = 1;
        count++;
        // get(i): probe for the matching slot, early-exit.
        for (long q = 0; q < CAP; q++) {
            p = (h + q) % CAP;
            if (occupied[p] && keys[p] == i) break;
        }
        sum += vals[p];
        i++;
        if (i % 5000000 == 0) fprintf(stdout, "%ld\n", sum);
    }
    free(keys);
    free(vals);
    free(occupied);
    return 0;
}
