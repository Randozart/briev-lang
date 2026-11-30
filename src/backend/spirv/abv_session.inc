// ===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// ===----------------------------------------------------------------------===//
int briev_abv_run(const BrievAbvBuffer *bindings, size_t count) {
    if (pthread_mutex_lock(&abv_lock)) return BRIEV_ABV_DEVICE_ERROR;
    int status = abv_session || briev_accel_available() ? BRIEV_ABV_DEVICE_ERROR
        : abv_schedule_body(bindings, count);
    pthread_mutex_unlock(&abv_lock);
    return status;
}

static int abv_close(int64_t token) {
    if (!abv_owns(token)) return BRIEV_ABV_INVALID_BINDING;
    int ok = !abv_deferred || abv_submit_pending(0, "close");
    abv_discard_pending();
    abv_drop_recording();
    briev_accel_shutdown();
    abv_owner = NULL;
    abv_session = abv_fault = abv_deferred = 0;
    return ok ? BRIEV_ABV_OK : BRIEV_ABV_DEVICE_ERROR;
}

static int abv_wait(int64_t token) {
    if (!abv_owns(token)) return BRIEV_ABV_INVALID_BINDING;
    return abv_submit_pending(0, "explicit wait") ? BRIEV_ABV_OK : BRIEV_ABV_DEVICE_ERROR;
}

static int abv_execute(int64_t token, int defer) {
    if (!abv_owns(token)) return BRIEV_ABV_INVALID_BINDING;
    if (abv_fault) return BRIEV_ABV_DEVICE_ERROR;
    if (defer && abv_cuda) return BRIEV_ABV_UNSUPPORTED;
    if (!defer && abv_deferred && !abv_submit_pending(0, "synchronous execute")) return BRIEV_ABV_DEVICE_ERROR;
    abv_deferred = defer;
    if (!abv_seeded && !abv_seed()) {
        abv_fault = 1;
        return BRIEV_ABV_DEVICE_ERROR;
    }
    abv_seeded = 1;
    for (size_t i = 0; i < sizeof(fields) / sizeof(fields[0]); ++i) {
        const BrievField *f = fields + i;
        if (f->kind == BRIEV_FIELD_SCALAR) memset(state + f->host_offset, 0, f->elem_bytes);
    }
    seed_state();
    abv_segmented = 0;
    int status = abv_schedule_body(NULL, 0);
    if (status == BRIEV_ABV_OK && !defer && !abv_submit_pending(!abv_segmented, "synchronous execute"))
        status = BRIEV_ABV_DEVICE_ERROR;
    if (status != BRIEV_ABV_OK) abv_discard_pending();
    abv_executed = status == BRIEV_ABV_OK;
    abv_fault = !abv_executed;
    return status;
}

static int abv_named_io(int64_t token, const char *name, void *array, int upload) {
    for (size_t i = 0; i < sizeof(fields) / sizeof(fields[0]); ++i) {
        if (fields[i].name && !strcmp(name, fields[i].name))
            return abv_port_io(token, i, array, upload);
    }
    return BRIEV_ABV_INVALID_BINDING;
}

int64_t briev_abv_import_prepared(int64_t op, int64_t token, uintptr_t address) {
    if (pthread_mutex_lock(&abv_lock)) return op == 0 ? -BRIEV_ABV_DEVICE_ERROR : BRIEV_ABV_DEVICE_ERROR;
    int64_t result = BRIEV_ABV_INVALID_BINDING;
    switch (op) {
    case -2: result = abv_wait(token); break;
    case -1: result = abv_execute(token, 1); break;
    case 0: result = abv_prepare(); break;
    case 1: result = abv_execute(token, 0); break;
    case 2: result = abv_close(token); break;
    default:
        if (op >= 3 && (uint64_t)(op - 3) < sizeof(abv_operations) / sizeof(abv_operations[0]) - 1) {
            result = abv_named_io(token, abv_operations[op - 3].name, (void*)address,
                                  abv_operations[op - 3].upload);
        }
    }
    pthread_mutex_unlock(&abv_lock);
    return result;
}
