/* SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception */

/*
 * briev_reactor_trace.c — opt-in native reactor tracing (#278).
 *
 * Compiled and linked only for builds that request --trace-reactor or
 * --reactor-stall-ms. Default binaries never reference this unit, so the
 * normal tick loop and link inputs stay unchanged.
 *
 * The compiler emits three fixed-arity calls around each node decision:
 *
 *   briev_reactor_trace_begin(node_id, name, fire, worker)
 *   briev_reactor_trace_value(name, kind, bits)   (zero or more)
 *   briev_reactor_trace_end()
 *
 * plus one call per reactor tick and one tick-end stall check. Full lines are
 * formatted in thread-local storage and written to stderr in one stream call,
 * so concurrent worker threads cannot interleave fragments.
 */

#define _POSIX_C_SOURCE 200809L

#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <pthread.h>

#define BRIEV_TRACE_LINE_CAP 1024
#define BRIEV_TRACE_MAX_NODES (1 << 20)

/* Kinds are shared with src/backend/llvm/reactor_trace.rs. */
enum {
    BRIEV_TRACE_SIGNED = 0,
    BRIEV_TRACE_UNSIGNED = 1,
    BRIEV_TRACE_BOOL = 2,
    BRIEV_TRACE_F32 = 3,
    BRIEV_TRACE_F64 = 4,
    BRIEV_TRACE_PTR = 5,
    BRIEV_TRACE_UNAVAILABLE = 6,
};

static int64_t g_node_count = 0;
static int64_t g_trace_enabled = 0;
static int64_t g_stall_ms = 0;
static int64_t g_stall_abort = 0;
static uint64_t g_tick = 0;
static uint64_t g_last_fire_ns = 0;
static uint64_t g_tick_started_ns = 0;
static int g_tick_in_progress = 0;
static int g_tick_had_fire = 0;
static int64_t g_last_fired_node = -1;
static int64_t g_last_fired_worker = 0;
static int g_stall_reported = 0;

static char *g_lines = NULL;
static int64_t *g_node_worker = NULL;
static const char **g_node_names = NULL;

static __thread char tls_line[BRIEV_TRACE_LINE_CAP];
static __thread size_t tls_len = 0;
static __thread int tls_truncated = 0;
static __thread int64_t tls_node_id = -1;
static __thread uint64_t tls_tick = 0;
static __thread int tls_fire = 0;
static __thread int64_t tls_worker = 0;

static uint64_t briev_now_ns(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) {
        return 0;
    }
    return (uint64_t)ts.tv_sec * 1000000000ULL + (uint64_t)ts.tv_nsec;
}

static void trace_append(const char *fmt, ...) {
    if (tls_truncated) {
        return;
    }
    char tmp[192];
    va_list ap;
    va_start(ap, fmt);
    int n = vsnprintf(tmp, sizeof(tmp), fmt, ap);
    va_end(ap);
    if (n < 0) {
        return;
    }
    size_t used = (size_t)n;
    if (used >= sizeof(tmp)) {
        used = sizeof(tmp) - 1;
    }
    if (tls_len + used + 1 >= BRIEV_TRACE_LINE_CAP) {
        tls_truncated = 1;
        memcpy(tls_line + BRIEV_TRACE_LINE_CAP - 4, "...", 3);
        tls_line[BRIEV_TRACE_LINE_CAP - 1] = '\0';
        tls_len = BRIEV_TRACE_LINE_CAP - 1;
        return;
    }
    memcpy(tls_line + tls_len, tmp, used);
    tls_len += used;
    tls_line[tls_len] = '\0';
}

static void trace_append_value(int64_t kind, uint64_t bits) {
    char tmp[192];
    switch (kind) {
        case BRIEV_TRACE_SIGNED:
            snprintf(tmp, sizeof(tmp), "%lld", (long long)(int64_t)bits);
            break;
        case BRIEV_TRACE_UNSIGNED:
            snprintf(tmp, sizeof(tmp), "%llu", (unsigned long long)bits);
            break;
        case BRIEV_TRACE_BOOL:
            snprintf(tmp, sizeof(tmp), "%s", (bits & 1ULL) ? "true" : "false");
            break;
        case BRIEV_TRACE_F32: {
            union { uint32_t u; float f; } v;
            v.u = (uint32_t)bits;
            snprintf(tmp, sizeof(tmp), "%.7g", (double)v.f);
            break;
        }
        case BRIEV_TRACE_F64: {
            union { uint64_t u; double d; } v;
            v.u = bits;
            snprintf(tmp, sizeof(tmp), "%.15g", v.d);
            break;
        }
        case BRIEV_TRACE_PTR:
            snprintf(tmp, sizeof(tmp), "0x%llx", (unsigned long long)bits);
            break;
        default:
            snprintf(tmp, sizeof(tmp), "%s", "<unavailable>");
            break;
    }
    trace_append("%s", tmp);
}

static uint64_t trace_stall_threshold_ns(void) {
    if (g_stall_ms <= 0) {
        return 0;
    }
    return (uint64_t)g_stall_ms > UINT64_MAX / 1000000ULL
               ? UINT64_MAX
               : (uint64_t)g_stall_ms * 1000000ULL;
}

static void trace_print_snapshots(void) {
    for (int64_t i = 0; i < g_node_count; i++) {
        if (!g_lines || !g_node_worker) {
            break;
        }
        size_t offset = (size_t)i * BRIEV_TRACE_LINE_CAP;
        const char *line = g_lines + offset;
        if (line[0] == '\0') {
            continue;
        }
        fprintf(stderr, "worker=%lld %s\n", (long long)g_node_worker[i], line);
    }
}

static void *briev_reactor_trace_monitor(void *unused) {
    (void)unused;
    for (;;) {
        uint64_t threshold = trace_stall_threshold_ns();
        uint64_t sleep_ns = threshold / 4;
        if (sleep_ns < 1000000ULL) {
            sleep_ns = 1000000ULL;
        } else if (sleep_ns > 50000000ULL) {
            sleep_ns = 50000000ULL;
        }
        struct timespec pause;
        pause.tv_sec = (time_t)(sleep_ns / 1000000000ULL);
        pause.tv_nsec = (long)(sleep_ns % 1000000000ULL);
        nanosleep(&pause, NULL);

        if (g_stall_ms <= 0 || __atomic_load_n(&g_stall_reported, __ATOMIC_RELAXED) != 0) {
            continue;
        }
        uint64_t now = briev_now_ns();
        int in_progress = __atomic_load_n(&g_tick_in_progress, __ATOMIC_ACQUIRE);
        int had_fire = __atomic_load_n(&g_tick_had_fire, __ATOMIC_ACQUIRE);
        uint64_t started = __atomic_load_n(&g_tick_started_ns, __ATOMIC_ACQUIRE);
        uint64_t last_fire = __atomic_load_n(&g_last_fire_ns, __ATOMIC_ACQUIRE);
        int active_stall = in_progress && had_fire && now >= started &&
                           now - started >= threshold;
        int idle_stall = !in_progress && now >= last_fire &&
                         now - last_fire >= threshold;
        if (!active_stall && !idle_stall) {
            continue;
        }
        if (__atomic_exchange_n(&g_stall_reported, 1, __ATOMIC_RELAXED) != 0) {
            continue;
        }

        uint64_t tick = __atomic_load_n(&g_tick, __ATOMIC_RELAXED);
        flockfile(stderr);
        if (active_stall) {
            int64_t node = __atomic_load_n(&g_last_fired_node, __ATOMIC_ACQUIRE);
            int64_t worker = __atomic_load_n(&g_last_fired_worker, __ATOMIC_ACQUIRE);
            const char *name = "<unknown>";
            if (g_node_names && node >= 0 && node < g_node_count && g_node_names[node]) {
                name = g_node_names[node];
            }
            fprintf(stderr,
                    "reactor stall: worker=%lld has a node in flight (last sampled node '%s') and did not complete within %lld ms (tick=%llu)\n",
                    (long long)worker, name, (long long)g_stall_ms,
                    (unsigned long long)tick);
        } else {
            fprintf(stderr,
                    "reactor idle: no node fired for %lld ms (tick=%llu)\n",
                    (long long)g_stall_ms, (unsigned long long)tick);
        }
        trace_print_snapshots();
        fflush(stderr);
        funlockfile(stderr);

        if (g_stall_abort) {
            exit(1);
        }
    }
    return NULL;
}

void briev_reactor_trace_init(int64_t node_count, int64_t trace_enabled,
                              int64_t stall_ms, int64_t stall_abort) {
    free(g_lines);
    free(g_node_worker);
    free(g_node_names);
    g_lines = NULL;
    g_node_worker = NULL;
    g_node_names = NULL;

    g_node_count = node_count;
    if (g_node_count < 0) {
        g_node_count = 0;
    }
    if (g_node_count > BRIEV_TRACE_MAX_NODES) {
        g_node_count = BRIEV_TRACE_MAX_NODES;
    }
    g_trace_enabled = trace_enabled != 0;
    g_stall_ms = stall_ms > 0 ? stall_ms : 0;
    g_stall_abort = stall_abort != 0;
    g_tick = 0;
    g_stall_reported = 0;
    g_tick_in_progress = 0;
    g_tick_had_fire = 0;
    g_last_fired_node = -1;
    g_last_fired_worker = 0;
    g_last_fire_ns = briev_now_ns();
    g_tick_started_ns = g_last_fire_ns;

    /* Snapshots are only needed for stall diagnostics; --trace-reactor alone
     * formats and writes each line directly without per-node retention. */
    if (g_node_count > 0 && g_stall_ms > 0) {
        size_t n = (size_t)g_node_count;
        g_lines = (char *)calloc(n, BRIEV_TRACE_LINE_CAP);
        g_node_worker = (int64_t *)calloc(n, sizeof(int64_t));
        g_node_names = (const char **)calloc(n, sizeof(const char *));
        pthread_t monitor;
        if (pthread_create(&monitor, NULL, briev_reactor_trace_monitor, NULL) == 0) {
            pthread_detach(monitor);
        }
    }
}

void briev_reactor_trace_tick(void) {
    __atomic_store_n(&g_tick_started_ns, briev_now_ns(), __ATOMIC_RELEASE);
    __atomic_store_n(&g_tick_had_fire, 0, __ATOMIC_RELEASE);
    __atomic_store_n(&g_last_fired_node, -1, __ATOMIC_RELEASE);
    __atomic_store_n(&g_tick_in_progress, 1, __ATOMIC_RELEASE);
    __atomic_add_fetch(&g_tick, 1, __ATOMIC_RELAXED);
}

void briev_reactor_trace_begin(int64_t node_id, const char *node, int64_t fire,
                               int64_t worker) {
    if (node_id >= 0 && node_id < g_node_count && g_node_names) {
        g_node_names[node_id] = node;
    }
    tls_node_id = node_id;
    tls_fire = fire != 0;
    tls_worker = worker;
    tls_tick = __atomic_load_n(&g_tick, __ATOMIC_RELAXED);
    tls_len = 0;
    tls_truncated = 0;
    tls_line[0] = '\0';
    trace_append("tick=%llu node=%s fire=%s", (unsigned long long)tls_tick,
                 node ? node : "<unknown>", tls_fire ? "true" : "false");
}

void briev_reactor_trace_value(const char *name, int64_t kind, int64_t bits) {
    trace_append(" %s=", name ? name : "<unknown>");
    trace_append_value(kind, (uint64_t)bits);
}

void briev_reactor_trace_end(void) {
    if (g_node_count > 0 && tls_node_id >= 0 && tls_node_id < g_node_count &&
        g_lines && g_node_worker) {
        size_t offset = (size_t)tls_node_id * BRIEV_TRACE_LINE_CAP;
        memcpy(g_lines + offset, tls_line, tls_len + 1);
        g_node_worker[tls_node_id] = tls_worker;
    }

    if (g_trace_enabled) {
        char out[BRIEV_TRACE_LINE_CAP + 64];
        int n = snprintf(out, sizeof(out), "%s\n", tls_line);
        if (n > 0) {
            size_t len = (size_t)n;
            if (len >= sizeof(out)) {
                len = sizeof(out) - 1;
            }
            flockfile(stderr);
            fwrite(out, 1, len, stderr);
            funlockfile(stderr);
        }
    }

    if (tls_fire) {
        __atomic_store_n(&g_last_fire_ns, briev_now_ns(), __ATOMIC_RELAXED);
        __atomic_store_n(&g_last_fired_node, tls_node_id, __ATOMIC_RELEASE);
        __atomic_store_n(&g_last_fired_worker, tls_worker, __ATOMIC_RELEASE);
        __atomic_store_n(&g_tick_had_fire, 1, __ATOMIC_RELEASE);
        __atomic_store_n(&g_stall_reported, 0, __ATOMIC_RELAXED);
    }
}

void briev_reactor_trace_tick_end(void) {
    __atomic_store_n(&g_tick_in_progress, 0, __ATOMIC_RELEASE);
}
