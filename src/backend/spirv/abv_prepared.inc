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
static int abv_batching, abv_deferred, abv_trace;

static BrievPreparedCommand abv_exemplar[BRIEV_PREPARED_BATCH_CAP];
static size_t abv_exemplar_count;
static int abv_segmented, abv_record_attempted, abv_eager_recording;
static void *abv_recording;

static void abv_drop_recording(void) {
    if (!abv_recording) return;
    if (abv_cuda) briev_cuda_drop_batch(abv_recording);
    else briev_vk_drop_batch(abv_recording);
    abv_recording = NULL;
}

// Equality over command operands, independent of C padding. Session
// ownership preserves the projection and kernel bindings until close.
static int abv_same_command(const BrievPreparedCommand *a, const BrievPreparedCommand *b) {
    if (a->kind != b->kind) return 0;
    if (a->kind == BRIEV_PREPARED_SCALAR) {
        return a->scalar.offset == b->scalar.offset && a->scalar.bytes == b->scalar.bytes
            && a->scalar.value == b->scalar.value;
    }
    return a->kind == BRIEV_PREPARED_DISPATCH && a->dispatch.kernel == b->dispatch.kernel
        && a->dispatch.x == b->dispatch.x && a->dispatch.y == b->dispatch.y;
}

static int abv_replay_matches(void) {
    if (abv_exemplar_count != abv_pending) return 0;
    for (size_t i = 0; i < abv_pending; ++i) {
        if (!abv_same_command(abv_commands + i, abv_exemplar + i)) return 0;
    }
    return 1;
}

static int abv_run_pending(int may_replay) {
    int matches = may_replay && abv_replay_matches();
    // A mismatch or segment boundary restores ordinary batching so the
    // observed-batch path can learn the actual command list afresh.
    if (abv_eager_recording && !matches) {
        if (abv_trace) fprintf(stderr, "[briev_abv] eager CUDA recording discarded\n");
        abv_drop_recording();
        abv_exemplar_count = abv_record_attempted = abv_eager_recording = 0;
    }
    if (matches && !abv_record_attempted) {
        abv_record_attempted = 1;
        abv_recording = abv_cuda ? briev_cuda_record_batch(abv_owner, abv_commands, abv_pending)
                                  : briev_vk_record_batch(abv_owner, abv_commands, abv_pending);
    }
    if (matches && abv_recording) {
        if (abv_eager_recording && abv_trace)
            fprintf(stderr, "[briev_abv] replaying eager CUDA recording\n");
        // A failed launch may have executed device effects. Never retry it.
        return abv_cuda ? briev_cuda_replay_batch(abv_recording)
                        : briev_vk_replay_batch(abv_owner, abv_recording);
    }
    int ok = abv_cuda ? briev_cuda_submit_batch(abv_owner, abv_commands, abv_pending)
                      : briev_vk_submit_batch(abv_owner, abv_commands, abv_pending);
    if (ok && may_replay && !abv_record_attempted) {
        memcpy(abv_exemplar, abv_commands, abv_pending * sizeof(abv_commands[0]));
        abv_exemplar_count = abv_pending;
    }
    return ok;
}

static void abv_discard_pending(void) {
    for (size_t i = 0; i < abv_pending; ++i) {
        BrievPreparedCommand *command = abv_commands + i;
        if (command->kind == BRIEV_PREPARED_UPLOAD) free((void *)command->upload.data);
    }
    abv_pending = 0;
}

static void abv_completion(const char *reason, size_t commands) {
    if (abv_trace) fprintf(stderr, "[briev_abv] completion %s commands=%zu\n", reason, commands);
}

static int abv_submit_pending(int may_replay, const char *reason) {
    if (abv_fault) return 0;
    if (!abv_pending) return 1;
    abv_completion(reason, abv_pending);
    int ok = abv_run_pending(may_replay && !abv_deferred);
    abv_discard_pending();
    abv_fault = !ok;
    return ok;
}

static int abv_flush(const char *reason) {
    abv_segmented = 1;
    return abv_submit_pending(0, reason);
}

static int abv_queue(BrievPreparedCommand command) {
    if (abv_pending == BRIEV_PREPARED_BATCH_CAP && !abv_flush("command capacity")) return 0;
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

static int abv_upload(size_t offset, const void *data, size_t bytes) {
    if (!abv_deferred || bytes > BRIEV_PREPARED_INLINE_UPLOAD_MAX || (offset | bytes) % 4) {
        if (!abv_submit_pending(0, "upload staging limit")) return 0;
        abv_completion("synchronous upload", 0);
        return abv_transfer(offset, (void *)data, bytes, 1);
    }
    // The host may reuse the source array as soon as upload returns.
    // Vulkan records these bytes inline before the batch releases its copy.
    void *snapshot = malloc(bytes);
    if (!snapshot) return 0;
    memcpy(snapshot, data, bytes);
    BrievPreparedCommand command = { .kind = BRIEV_PREPARED_UPLOAD,
        .upload = { offset, bytes, snapshot } };
    if (abv_queue(command)) return 1;
    free(snapshot);
    return 0;
}

// The generated scheduler supplies the dispatch order and extents. The
// reflected field table supplies each dispatch's scalar input snapshots.
static int abv_scalar(const BrievField *f) {
    void *value = state + f->host_offset;
    if (!abv_batching || (f->elem_bytes != 4 && f->elem_bytes != 8) || f->proj_offset % 4) {
        if (!abv_flush("scalar staging")) return 0;
        abv_completion("scalar upload", 0);
        return abv_transfer(f->proj_offset, value, f->elem_bytes, 1);
    }
    BrievPreparedCommand command = { .kind = BRIEV_PREPARED_SCALAR,
        .scalar = { .offset = f->proj_offset, .bytes = f->elem_bytes } };
    memcpy(&command.scalar.value, value, f->elem_bytes);
    return abv_queue(command);
}

static int abv_dispatch(uint32_t index, size_t x, size_t y) {
    if (abv_fault) return 0;
    const BrievKernelDesc *desc = descs + index;
    const BrievField *fields = desc->fields;
    uint32_t count = desc->n_fields;
    if (abv_cuda && cuda_scalar_inputs[index].fields) {
        fields = cuda_scalar_inputs[index].fields;
        count = cuda_scalar_inputs[index].count;
    }
    for (uint32_t i = 0; i < count; ++i) {
        const BrievField *f = fields + i;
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
    if (!abv_session) return state + host;
    if (!abv_flush("host guard")) abv_fault = 1;
    else {
        abv_completion("host guard readback", 0);
        if (!abv_transfer(projection, state + host, bytes, 0)) abv_fault = 1;
    }
    return state + host;
}
#define ABV_INDEX(t,h,p) (*(t*)abv_observe(h,p,sizeof(t)))

// 2026-11-30: measure eager setup against the observed-batch default.
// Capture borrows prepared bindings and never runs the scheduler or seed.
static void abv_record_cuda_candidate(void) {
    size_t count = sizeof(cuda_replay_candidate) / sizeof(cuda_replay_candidate[0]) - 1;
    if (!abv_cuda || !abv_batching || !count || count > BRIEV_PREPARED_BATCH_CAP) return;
    const char *policy = getenv("BRIEV_ABV_EAGER_REPLAY");
    if (!policy || strcmp(policy, "1")) return;
    for (size_t i = 0; i < count; ++i) {
        uint64_t items = cuda_replay_candidate[i].items;
        if (items > SIZE_MAX) return;
        void *kernel = briev_prepared_kernel(cuda_replay_candidate[i].kernel);
        if (!kernel) return;
        abv_exemplar[i] = (BrievPreparedCommand){ .kind = BRIEV_PREPARED_DISPATCH,
            .dispatch = { kernel, (size_t)items, 1 } };
    }
    abv_recording = briev_cuda_record_batch(abv_owner, abv_exemplar, count);
    if (!abv_recording) return;
    abv_exemplar_count = count;
    abv_eager_recording = abv_record_attempted = 1;
    if (abv_trace) fprintf(stderr, "[briev_abv] recorded eager CUDA batch commands=%zu\n", count);
}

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
    abv_trace = getenv("BRIEV_ABV_TRACE_WAITS") != NULL;
    abv_batching = !abv_cuda || briev_cuda_can_batch();
    abv_pending = abv_exemplar_count = 0;
    abv_record_attempted = abv_eager_recording = 0;
    abv_seeded = abv_executed = abv_fault = abv_deferred = 0;
    abv_record_cuda_candidate();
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
    abv_completion("initial projection", 0);
    int ok = abv_transfer(0, projection, bytes, 1);
    free(projection);
    return ok;
}

static int abv_read(const BrievField *f, void *mirror, size_t bytes) {
    if (!abv_submit_pending(0, f->name)) return 0;
    abv_completion(f->name, 0);
    return abv_transfer(f->proj_offset, mirror, bytes, 0);
}

static int abv_port_io(int64_t token, size_t index, void *array, int upload) {
    if (!abv_owns(token) || !array) return BRIEV_ABV_INVALID_BINDING;
    if (abv_fault) return BRIEV_ABV_DEVICE_ERROR;
    if (!upload && !abv_executed) return BRIEV_ABV_INVALID_BINDING;
    const BrievField *f = fields + index;
    size_t bytes = f->elem_bytes * f->count;
    void *mirror = state + f->host_offset;
    if (upload && !abv_seeded) memcpy(mirror, array, bytes);
    else if (upload ? !abv_upload(f->proj_offset, array, bytes)
                    : !abv_read(f, mirror, bytes)) {
        abv_fault = 1;
        return BRIEV_ABV_DEVICE_ERROR;
    }
    if (upload) abv_executed = 0;
    else memcpy(array, mirror, bytes);
    return BRIEV_ABV_OK;
}
