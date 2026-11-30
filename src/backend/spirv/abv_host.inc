// ===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// ===----------------------------------------------------------------------===//
// This section is compiled only for the native host entry point.
typedef struct {
    const char* name;
    BrievAbvType type;
    size_t count;
    size_t offset;
    size_t bytes;
    unsigned input;
    unsigned output;
} AbvField;

typedef struct {
    const AbvField* field;
    const void* input;
    void* output;
} AbvBinding;

static const AbvField* abv_field(const AbvField* fields, size_t n, const char* name) {
    if (!name) return NULL;
    for (size_t i = 0; i < n; ++i) {
        if (strcmp(fields[i].name, name) == 0) return &fields[i];
    }
    return NULL;
}

static int abv_binding_valid(const BrievAbvBuffer* binding, const AbvField* field) {
    return field && binding->type == field->type && binding->count == field->count
        && (binding->input || binding->output)
        && (!binding->input || field->input)
        && (!binding->output || (field->output
            && field->bytes <= UINTPTR_MAX - (uintptr_t)binding->output));
}

static int abv_binding_conflicts(const AbvBinding* left, const AbvBinding* right) {
    if (left->field == right->field) return 1;
    if (!left->output || !right->output) return 0;
    uintptr_t a = (uintptr_t)left->output;
    uintptr_t b = (uintptr_t)right->output;
    return a < b + right->field->bytes && b < a + left->field->bytes;
}

static int abv_resolve(const BrievAbvBuffer* bindings, size_t count,
                       const AbvField* fields, size_t n, AbvBinding* resolved) {
    if (count > n || (count && !bindings)) return 0;
    for (size_t i = 0; i < count; ++i) {
        const AbvField* field = abv_field(fields, n, bindings[i].name);
        if (!abv_binding_valid(&bindings[i], field)) return 0;
        resolved[i] = (AbvBinding){field, bindings[i].input, bindings[i].output};
        for (size_t j = 0; j < i; ++j) {
            if (abv_binding_conflicts(&resolved[i], &resolved[j])) return 0;
        }
    }
    return 1;
}

static void abv_copy_inputs(const AbvBinding* resolved, size_t count, unsigned char* state) {
    for (size_t i = 0; i < count; ++i) {
        const AbvBinding* binding = &resolved[i];
        if (binding->input) {
            memcpy(state + binding->field->offset, binding->input, binding->field->bytes);
        }
    }
}

static void abv_copy_outputs(const AbvBinding* resolved, size_t count, const unsigned char* state) {
    for (size_t i = 0; i < count; ++i) {
        const AbvBinding* binding = &resolved[i];
        if (binding->output) {
            memcpy(binding->output, state + binding->field->offset, binding->field->bytes);
        }
    }
}

// Pull immediately at each native launch boundary. A later kernel can
// reuse a device slot while the host still observes its earlier array.
static int abv_launch(uint32_t index, void* state, uint64_t work) {
#ifdef BRIEV_ABV_PREPARED
    if (abv_session) return abv_dispatch(index, work, 1);
#endif
    return briev_accel_launch_resident(index, state, work)
        && briev_accel_download(index, state);
}

static int abv_launch_2d(uint32_t index, void* state, uint64_t x, uint64_t y) {
#ifdef BRIEV_ABV_PREPARED
    if (abv_session) return abv_dispatch(index, x, y);
#endif
    return briev_accel_launch_resident_2d(index, state, x, y)
        && briev_accel_download(index, state);
}

#define briev_accel_launch_resident abv_launch
#define briev_accel_launch_resident_2d abv_launch_2d
// Retain the scheduler's source anchor used by standalone benchmark probes.
#ifdef BRIEV_ABV_PREPARED
#define main(...) abv_schedule_body(const BrievAbvBuffer* bindings, size_t count)
#else
#define main(...) briev_abv_run(const BrievAbvBuffer* bindings, size_t count)
#endif
#define ABV_STATUS(status) (status)
