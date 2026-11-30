// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
#include ABV_BRIDGE
#undef main

static int submissions;
static int reject_submission;
int __real_briev_vk_submit_batch(void *, const BrievPreparedCommand *, size_t);

int __wrap_briev_vk_submit_batch(void *owner, const BrievPreparedCommand *commands, size_t count) {
    ++submissions;
    if (reject_submission) {
        // A submission failure can leave work applied. Exercise that path.
        if (count > 1) __real_briev_vk_submit_batch(owner, commands, count / 2);
        return 0;
    }
    return __real_briev_vk_submit_batch(owner, commands, count);
}

static void expect(int condition, const char *message) {
    if (!condition) {
        fprintf(stderr, "%s\n", message);
        exit(1);
    }
}

static int64_t operation(const char *name, int upload) {
    for (size_t i = 0; abv_operations[i].name; ++i)
        if (!strcmp(abv_operations[i].name, name) && abv_operations[i].upload == upload)
            return (int64_t)i + 3;
    expect(0, "prepared port missing");
    return -1;
}

int main(void) {
    const int64_t summary = operation("summary", 0);
    const int64_t pixels = operation("pixels", 1);
    const int64_t background = operation("background", 0);
    int64_t result[16], input[256] = {0};
    int64_t session = briev_abv_import_prepared(0, 0, 0);
    expect(session > 0, "prepare failed");
    expect(briev_abv_import_prepared(-1, session, 0) == BRIEV_ABV_OK, "enqueue failed");
    expect(submissions == 0, "enqueue submitted a batch");

    reject_submission = 1;
    for (size_t i = 0; i < 16; ++i) result[i] = -1;
    expect(briev_abv_import_prepared(summary, session, (uintptr_t)result)
           == BRIEV_ABV_DEVICE_ERROR, "read did not report the queued failure");
    expect(submissions == 1, "failing batch must run exactly once");
    for (size_t i = 0; i < 16; ++i) expect(result[i] == -1, "failed read published output");
    expect(briev_abv_import_prepared(-2, session, 0) == BRIEV_ABV_DEVICE_ERROR,
           "wait did not retain the failure");
    expect(briev_abv_import_prepared(2, session, 0) == BRIEV_ABV_DEVICE_ERROR,
           "close did not retain the failure");
    expect(submissions == 1, "faulted session retried a batch");

    reject_submission = 0;
    int64_t next = briev_abv_import_prepared(0, 0, 0);
    expect(next > session, "faulted close did not release the session");
    expect(briev_abv_import_prepared(-2, session, 0) == BRIEV_ABV_INVALID_BINDING,
           "stale handle was accepted");
    expect(briev_abv_import_prepared(-1, next, 0) == BRIEV_ABV_OK, "new enqueue failed");
    int64_t reference[256] = {0}, actual[256];
    // 17 steps exceed the command capacity. All must still execute in order.
    for (size_t i = 0; i < 16; ++i) {
        for (size_t pixel = 0; pixel < 256; ++pixel) {
            input[pixel] = (int64_t)((i * 31 + pixel * 17) % 256);
            reference[pixel] = (3 * reference[pixel] + input[pixel]) / 4;
        }
        expect(briev_abv_import_prepared(pixels, next, (uintptr_t)input) == BRIEV_ABV_OK,
               "upload across capacity failed");
        expect(briev_abv_import_prepared(-1, next, 0) == BRIEV_ABV_OK,
               "enqueue across capacity failed");
    }
    expect(briev_abv_import_prepared(-2, next, 0) == BRIEV_ABV_OK, "wait failed");
    expect(submissions == 3, "expected one capacity drain and one explicit drain");
    expect(briev_abv_import_prepared(summary, next, (uintptr_t)result) == BRIEV_ABV_OK,
           "read after wait failed");
    expect(briev_abv_import_prepared(background, next, (uintptr_t)actual) == BRIEV_ABV_OK,
           "background read after wait failed");
    expect(!memcmp(actual, reference, sizeof(actual)), "capacity drain changed state");
    expect(briev_abv_import_prepared(2, next, 0) == BRIEV_ABV_OK, "close failed");
    puts("Deferred failure, explicit wait, capacity drain and stale handle verified");
}
