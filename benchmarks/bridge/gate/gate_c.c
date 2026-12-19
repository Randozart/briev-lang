// gate_c.c — Gate A + B for C: Briev feature_hash/add vs native feature_hash/add.
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
typedef long long ll;
ll feature_hash(ll count, ll seed);
ll add(ll a, ll b);
#include "native_fh.c"
static double now_ns(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1e9 + t.tv_nsec; }
int main(int argc, char** argv) {
    ll r = atoll(argv[1]);
    const int N = 200000, N2 = 2000000;
    volatile ll sink = 0;
    feature_hash(1000, r);
    double t0 = now_ns();
    for (int i = 0; i < N; i++) sink += feature_hash(1000, r);
    printf("BRIEV_FH %.1f\n", (now_ns() - t0) / N);
    native_fh(1000, r);
    t0 = now_ns();
    for (int i = 0; i < N; i++) sink += native_fh(1000, r + i);
    printf("NATIVE_FH %.1f\n", (now_ns() - t0) / N);
    add(r, 4);
    t0 = now_ns();
    for (int i = 0; i < N2; i++) sink += add(r, 4);
    printf("BRIEV_ADD %.2f\n", (now_ns() - t0) / N2);
    ll (*na)(ll, ll) = 0; (void)na;
    t0 = now_ns();
    for (int i = 0; i < N2; i++) sink += (r + (i & 7));
    printf("NATIVE_ADD %.2f\n", (now_ns() - t0) / N2);
    (void)sink;
    return 0;
}
