//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

        #include <stddef.h>
        #include <stdint.h>
        #include <stdlib.h>
        static volatile int live;
        static int fail_malloc_after = -1, fail_resize;
        void *__real_malloc(size_t);
        void __real_free(void *);
        void *__real_realloc(void *, size_t);
        void *__wrap_malloc(size_t size) {
            if (fail_malloc_after == 0) return NULL;
            if (fail_malloc_after > 0) --fail_malloc_after;
            void *allocated = __real_malloc(size);
            if (allocated) ++live;
            return allocated;
        }
        void __wrap_free(void *address) { if (address) --live; __real_free(address); }
        void *__wrap_realloc(void *address, size_t size) {
            if (fail_resize) { fail_resize = 0; return NULL; }
            void *resized = __real_realloc(address,size);
            if (!address && resized) ++live;
            if (address && size == 0 && !resized) --live;
            return resized;
        }
        extern void __briev_region_transfer(void *);
        extern void __briev_region_finish(void);
        extern void __briev_region_enter(void *);
        extern void __briev_region_enter_closed(void *, void *);
        extern void __briev_region_leave(void *);
        extern void *__briev_region_suspend(void);
        extern void __briev_region_restore(void *);
        extern void *__briev_region_malloc(uint64_t);
        extern void *__briev_region_adopt(void *);
        extern void *__briev_region_realloc(void *, uint64_t);
        extern void __briev_region_free(void *);
        /* 2026-11-11: closed-owner chain. A closed scope owns allocations made
           beneath an ordinary barrier; nested scopes adopt into it; an
           independently closed child becomes the nearest owner; both normal
           exit and program-end unwind pop closed records. */
        static int closed_scopes(void) {
            void *outer[3], *inner[3], *nested[3], *outer_closed[2], *inner_closed[2];
            __briev_region_enter_closed(outer, outer_closed);
            void *saved = __briev_region_suspend();
            __briev_region_enter(nested);
            char *published = __briev_region_malloc(32);
            published[0] = 73;
            __briev_region_leave(nested);
            if (live != 2 || published[0] != 73) return 10;
            __briev_region_enter_closed(inner, inner_closed);
            char *local = __briev_region_malloc(16);
            local[0] = 42;
            __briev_region_enter(nested);
            __briev_region_malloc(8);
            __briev_region_leave(nested);
            if (live != 6 || local[0] != 42) return 11;
            __briev_region_leave(inner);
            if (live != 2 || published[0] != 73) return 12;
            published = __briev_region_realloc(published, 20000);
            if (!published || published[0] != 73) return 13;
            __briev_region_free(published);
            if (live != 0) return 14;
            __briev_region_malloc(8);
            __briev_region_restore(saved);
            __briev_region_leave(outer);
            if (live != 0) return 15;
            __briev_region_enter_closed(outer, outer_closed);
            __briev_region_malloc(8);
            __briev_region_suspend();
            __briev_region_enter_closed(inner, inner_closed);
            __briev_region_malloc(16);
            __briev_region_enter(nested);
            __briev_region_malloc(32);
            __briev_region_finish();
            if (live != 0) return 16;
            char *unowned = __briev_region_malloc(8);
            unowned[0] = 19;
            __briev_region_enter(nested);
            __briev_region_malloc(8);
            __briev_region_leave(nested);
            if (live != 1 || unowned[0] != 19) return 17;
            __briev_region_free(unowned);
            return live != 0;
        }
        static int returned_storage(void) {
            void *owner[3], *caller[3], *callee[3];
            __briev_region_enter(owner);
            void *borrowed = __briev_region_malloc(8);
            __briev_region_enter(caller);
            __briev_region_enter(callee);
            void *fresh = __briev_region_malloc(8);
            __briev_region_transfer(borrowed);
            __briev_region_transfer(fresh);
            __briev_region_leave(callee);
            if (live != 4) return 30;
            __briev_region_leave(caller);
            if (live != 2) return 31;
            __briev_region_leave(owner);
            return live != 0;
        }
        extern void __briev_region_replace(void *, void *, void *);
        extern void __briev_region_commit(void *);
        static int replace_generations(void) {
            void *parent[3], *kept[3], *batch[3];
            __briev_region_enter(parent);
            char *borrowed = __briev_region_malloc(8);
            __briev_region_enter(kept);
            __briev_region_enter(batch);
            char *old = __briev_region_malloc(8);
            old[1] = 41;
            __briev_region_replace(kept, batch, old);
            __briev_region_enter(batch);
            __briev_region_malloc(8);
            __briev_region_replace(kept, batch, borrowed);
            if (old[1] != 41 || live != 6) return 20;
            __briev_region_enter(batch);
            char *inner = __briev_region_malloc(8);
            inner[1] = 42;
            __briev_region_replace(kept, batch, inner + 1);
            if (old[1] != 41 || inner[1] != 42 || live != 8) return 21;
            __briev_region_enter(batch);
            char *child = __briev_region_malloc(8);
            child[0] = 43;
            char **next = __briev_region_malloc(sizeof(*next));
            *next = child;
            __briev_region_replace(kept, batch, next);
            if (live != 6 || **next != 43) return 22;
            __briev_region_commit(kept);
            if (live != 6 || **next != 43) return 23;
            __briev_region_leave(parent);
            return live != 0;
        }
        int main(void) {
            void *outer[3], *inner[3], *nested[3];
            int transfer = returned_storage();
            if (transfer) return transfer;
            int generations = replace_generations();
            if (generations) return generations;
            char *borrowed = __briev_region_malloc(32);
            borrowed[0] = 42;
            __briev_region_enter(outer);
            void *external = __wrap_malloc(24);
            if (__briev_region_adopt(external) != external) return 7;
            void *first = __briev_region_malloc(16);
            void *growing = __briev_region_malloc(16);
            __briev_region_free(first);
            __briev_region_enter(inner);
            growing = __briev_region_realloc(growing, 20000);
            if (!growing) return 2;
            __briev_region_malloc(64);
            void *saved = __briev_region_suspend();
            __briev_region_enter(nested);
            __briev_region_malloc(8);
            __briev_region_free(growing);
            __briev_region_leave(nested);
            __briev_region_restore(saved);
            __briev_region_leave(inner);
            fail_malloc_after = 1;
            if (__briev_region_malloc(16)) return 4;
            fail_malloc_after = -1;
            char *preserved = __briev_region_malloc(32);
            preserved[0] = 73;
            fail_resize = 1;
            if (__briev_region_realloc(preserved,20000)) return 5;
            if (preserved[0] != 73) return 6;
            void *zero = __briev_region_malloc(8);
            __briev_region_realloc(zero,0);
            __briev_region_leave(outer);
            __briev_region_enter(outer);
            __briev_region_malloc(8);
            __briev_region_enter(inner);
            __briev_region_malloc(16);
            __briev_region_finish();
            if (borrowed[0] != 42) return 3;
            __briev_region_free(borrowed);
            if (live != 0) return 8;
            return closed_scopes();
        }
    