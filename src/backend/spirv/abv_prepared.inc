// ===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// ===----------------------------------------------------------------------===//
// The generated native-import bridge holds abv_lock around every operation.
// Device contexts on the CUDA driver belong to the preparing OS thread.
#include <pthread.h>
static pthread_mutex_t abv_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_t abv_thread;
static int64_t abv_generation, abv_session;
static int abv_seeded, abv_executed, abv_fault, abv_cuda;
static void *abv_owner;

static BrievPreparedCommand abv_commands[BRIEV_PREPARED_BATCH_CAP];
static size_t abv_pending;
static int abv_batching;

static int abv_flush(void) {
    if (abv_fault) return 0;
    if (!abv_pending) return 1;
    int ok = abv_cuda ? briev_cuda_submit_batch(abv_owner, abv_commands, abv_pending)
                      : briev_vk_submit_batch(abv_owner, abv_commands, abv_pending);
    abv_pending = 0;
    abv_fault = !ok;
    return ok;
}

static int abv_queue(BrievPreparedCommand command) {
    if (abv_pending == BRIEV_PREPARED_BATCH_CAP && !abv_flush()) return 0;
    abv_commands[abv_pending++] = command;
    return 1;
}

static int abv_owns(int64_t token) {
    return token > 0 && token == abv_session && pthread_equal(pthread_self(), abv_thread);
}

static int abv_transfer(size_t offset, void *data, size_t bytes, int upload) {
    return abv_cuda ? briev_cuda_prepared_io(abv_owner, offset, data, bytes, upload)
                    : briev_vk_prepared_io(abv_owner, offset, data, bytes, upload);
}

// The generated scheduler supplies the dispatch order and extents. The
// reflected field table supplies each dispatch's scalar input snapshots.
static int abv_scalar(const BrievField *f) {
    void *value = state + f->host_offset;
    if (!abv_batching || (f->elem_bytes != 4 && f->elem_bytes != 8) || f->proj_offset % 4) {
        return abv_flush() && abv_transfer(f->proj_offset, value, f->elem_bytes, 1);
    }
    BrievPreparedCommand command = { .kind = BRIEV_PREPARED_SCALAR,
        .scalar = { .offset = f->proj_offset, .bytes = f->elem_bytes } };
    memcpy(&command.scalar.value, value, f->elem_bytes);
    return abv_queue(command);
}

static int abv_dispatch(uint32_t index, size_t x, size_t y) {
    if (abv_fault) return 0;
    const BrievKernelDesc *desc = descs + index;
    for (uint32_t i = 0; i < desc->n_fields; ++i) {
        const BrievField *f = desc->fields + i;
        if (f->kind == BRIEV_FIELD_SCALAR && !abv_scalar(f)) return 0;
    }
    void *kernel = briev_prepared_kernel(index);
    if (abv_batching) {
        return abv_queue((BrievPreparedCommand){ .kind = BRIEV_PREPARED_DISPATCH,
            .dispatch = { kernel, x, y } });
    }
    if (abv_cuda) return briev_cuda_prepared_dispatch(abv_owner, kernel, x, y);
    return briev_vk_prepared_dispatch(abv_owner, kernel, x, y);
}

// A host guard that inspects a device value is itself an observation.
static void *abv_observe(size_t host, size_t projection, size_t bytes) {
    if (abv_session && (!abv_flush() || !abv_transfer(projection, state + host, bytes, 0)))
        abv_fault = 1;
    return state + host;
}
#define ABV_INDEX(t,h,p) (*(t*)abv_observe(h,p,sizeof(t)))

static int64_t abv_prepare(void) {
    if (abv_session || briev_accel_available() || abv_generation == INT64_MAX)
        return -BRIEV_ABV_DEVICE_ERROR;
    briev_cuda_request_prepared_context(1);
    int initialized = briev_accel_init(descs, N_KERNELS);
    briev_cuda_request_prepared_context(0);
    if (!initialized) {
        // Some contexts can open successfully yet reject an image at JIT.
        // Try the ordinary runtime initialization before failing prepare.
        briev_accel_shutdown();
        if (!briev_accel_init(descs, N_KERNELS)) goto fail;
    }
    for (uint32_t i = 0; i < N_KERNELS; ++i) {
        if (!briev_prepared_kernel(i)) goto fail;
    }
    abv_owner = briev_prepared_kernel(0);
    abv_cuda = briev_accel_cuda_lane();
    size_t bytes = descs[0].program_bytes;
    if (!(abv_cuda ? briev_cuda_prepare(abv_owner, bytes) : briev_vk_prepare(abv_owner, bytes)))
        goto fail;
    memset(state, 0, sizeof(state));
    seed_state();
    abv_thread = pthread_self();
    abv_batching = !abv_cuda || briev_cuda_can_batch();
    abv_pending = 0;
    abv_seeded = abv_executed = abv_fault = 0;
    abv_session = ++abv_generation;
    return abv_session;
fail:
    briev_accel_shutdown();
    return -BRIEV_ABV_DEVICE_ERROR;
}

static int abv_seed(void) {
    size_t bytes = descs[0].program_bytes;
    unsigned char *projection = calloc(1, bytes);
    if (!projection) return 0;
    for (size_t i = 0; i < sizeof(fields) / sizeof(fields[0]); ++i) {
        const BrievField *f = fields + i;
        memcpy(projection + f->proj_offset, state + f->host_offset, f->count * f->elem_bytes);
    }
    int ok = abv_transfer(0, projection, bytes, 1);
    free(projection);
    return ok;
}

static int abv_port_io(int64_t token, size_t index, void *array, int upload) {
    if (!abv_owns(token) || !array || (!upload && !abv_executed)) return BRIEV_ABV_INVALID_BINDING;
    if (abv_fault) return BRIEV_ABV_DEVICE_ERROR;
    const BrievField *f = fields + index;
    size_t bytes = f->elem_bytes * f->count;
    void *mirror = state + f->host_offset;
    if (upload && !abv_seeded) memcpy(mirror, array, bytes);
    else if (!abv_transfer(f->proj_offset, upload ? array : mirror, bytes, upload)) {
        abv_fault = 1;
        return BRIEV_ABV_DEVICE_ERROR;
    }
    if (upload) abv_executed = 0;
    else memcpy(array, mirror, bytes);
    return BRIEV_ABV_OK;
}
