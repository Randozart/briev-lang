;===----------------------------------------------------------------------===;
; SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
;===----------------------------------------------------------------------===;
; Private compiler implementation. Strip these source comments from output.
@__briev_region_current = internal thread_local global ptr null
@__briev_region_active = internal thread_local global ptr null
; 2026-11-11: a whole-call proof owns across descendant barriers. Ordinary
; children adopt into this owner, never reclaiming its published payload early.
; An independently closed child becomes the nearest owner until its exit.
; Remove with the closed-region frontend proof; ordinary frame layout and
; suspend/restore behavior stay unchanged.
@__briev_region_closed = internal thread_local global ptr null

define internal void @__briev_region_enter_closed(ptr %frame, ptr %closed) {
entry:
  call void @__briev_region_enter(ptr %frame)
  %previous = load ptr, ptr @__briev_region_closed
  store ptr %previous, ptr %closed
  %owner = getelementptr { ptr, ptr }, ptr %closed, i32 0, i32 1
  store ptr %frame, ptr %owner
  store ptr %closed, ptr @__briev_region_closed
  ret void
}

define internal ptr @__briev_region_owner() {
entry:
  %closed = load ptr, ptr @__briev_region_closed
  %ordinary = icmp eq ptr %closed, null
  br i1 %ordinary, label %current, label %enclosing
current:
  %frame = load ptr, ptr @__briev_region_current
  ret ptr %frame
enclosing:
  %slot = getelementptr { ptr, ptr }, ptr %closed, i32 0, i32 1
  %owner = load ptr, ptr %slot
  ret ptr %owner
}

define internal void @__briev_region_pop_closed(ptr %frame) {
entry:
  %closed = load ptr, ptr @__briev_region_closed
  %empty = icmp eq ptr %closed, null
  br i1 %empty, label %done, label %compare
compare:
  %slot = getelementptr { ptr, ptr }, ptr %closed, i32 0, i32 1
  %owner = load ptr, ptr %slot
  %matches = icmp eq ptr %owner, %frame
  br i1 %matches, label %pop, label %done
pop:
  %previous = load ptr, ptr %closed
  store ptr %previous, ptr @__briev_region_closed
  br label %done
done:
  ret void
}

define internal void @__briev_region_enter(ptr %frame) {
entry:
  %parent = load ptr, ptr @__briev_region_current
  store ptr %parent, ptr %frame
  %head = getelementptr { ptr, ptr }, ptr %frame, i32 0, i32 1
  store ptr null, ptr %head
  %active = load ptr, ptr @__briev_region_active
  %active_slot = getelementptr { ptr, ptr, ptr }, ptr %frame, i32 0, i32 2
  store ptr %active, ptr %active_slot
  store ptr %frame, ptr @__briev_region_active
  store ptr %frame, ptr @__briev_region_current
  ret void
}

define internal ptr @__briev_region_suspend() {
entry:
  %parent = load ptr, ptr @__briev_region_current
  store ptr null, ptr @__briev_region_current
  ret ptr %parent
}

define internal void @__briev_region_restore(ptr %parent) {
entry:
  store ptr %parent, ptr @__briev_region_current
  ret void
}

define internal ptr @__briev_region_malloc(i64 %size) {
entry:
  %data = call ptr @malloc(i64 %size)
  %owned = call ptr @__briev_region_adopt(ptr %data)
  ret ptr %owned
}

define internal ptr @__briev_region_adopt(ptr %data) {
entry:
  %frame = call ptr @__briev_region_owner()
  %inactive = icmp eq ptr %frame, null
  %failed = icmp eq ptr %data, null
  %skip = or i1 %inactive, %failed
  br i1 %skip, label %done, label %track
track:
  %record = call ptr @malloc(i64 16)
  %record_failed = icmp eq ptr %record, null
  br i1 %record_failed, label %fail, label %link
fail:
  call void @free(ptr %data)
  ret ptr null
link:
  %head = getelementptr { ptr, ptr }, ptr %frame, i32 0, i32 1
  %previous = load ptr, ptr %head
  store ptr %previous, ptr %record
  %value = getelementptr { ptr, ptr }, ptr %record, i32 0, i32 1
  store ptr %data, ptr %value
  store ptr %record, ptr %head
  br label %done
done:
  ret ptr %data
}

define internal void @__briev_region_free(ptr %data) {
entry:
  %initial = load ptr, ptr @__briev_region_active
  br label %frames
frames:
  %frame = phi ptr [ %initial, %entry ], [ %parent, %nextframe ]
  %no_frame = icmp eq ptr %frame, null
  br i1 %no_frame, label %release, label %head
head:
  %head_slot = getelementptr { ptr, ptr }, ptr %frame, i32 0, i32 1
  br label %records
records:
  %slot = phi ptr [ %head_slot, %head ], [ %record, %advance ]
  %record = load ptr, ptr %slot
  %no_record = icmp eq ptr %record, null
  br i1 %no_record, label %nextframe, label %compare
compare:
  %value_slot = getelementptr { ptr, ptr }, ptr %record, i32 0, i32 1
  %value = load ptr, ptr %value_slot
  %found = icmp eq ptr %value, %data
  br i1 %found, label %unlink, label %advance
advance:
  br label %records
unlink:
  %next = load ptr, ptr %record
  store ptr %next, ptr %slot
  call void @free(ptr %record)
  br label %release
nextframe:
  %parent_slot = getelementptr { ptr, ptr, ptr }, ptr %frame, i32 0, i32 2
  %parent = load ptr, ptr %parent_slot
  br label %frames
release:
  call void @free(ptr %data)
  ret void
}

; 2026-12-04 (#221): a transfer region returns a fresh owned pointer. Before
; leaving, it re-homes that pointer's record into its parent's frame, so the
; caller's region owns (and frees) it — the value survives the producer's
; teardown. With no parent (the caller has no region) the record is dropped and
; the value is returned untracked. A no-op when the value was never adopted.
define internal void @__briev_region_transfer(ptr %data) {
entry:
  %current = load ptr, ptr @__briev_region_current
  %no_current = icmp eq ptr %current, null
  br i1 %no_current, label %done, label %scan
scan:
  %initial = load ptr, ptr @__briev_region_active
  br label %frames
frames:
  %frame = phi ptr [ %initial, %scan ], [ %parent, %nextframe ]
  %no_frame = icmp eq ptr %frame, null
  br i1 %no_frame, label %done, label %head
head:
  %head_slot = getelementptr { ptr, ptr }, ptr %frame, i32 0, i32 1
  br label %records
records:
  %slot = phi ptr [ %head_slot, %head ], [ %record, %advance ]
  %record = load ptr, ptr %slot
  %no_record = icmp eq ptr %record, null
  br i1 %no_record, label %nextframe, label %compare
compare:
  %value_slot = getelementptr { ptr, ptr }, ptr %record, i32 0, i32 1
  %value = load ptr, ptr %value_slot
  %found = icmp eq ptr %value, %data
  br i1 %found, label %move, label %advance
advance:
  br label %records
move:
  %next = load ptr, ptr %record
  store ptr %next, ptr %slot
  %target = load ptr, ptr %current
  %no_target = icmp eq ptr %target, null
  br i1 %no_target, label %drop, label %link
drop:
  call void @free(ptr %record)
  br label %done
link:
  %target_head = getelementptr { ptr, ptr }, ptr %target, i32 0, i32 1
  %previous = load ptr, ptr %target_head
  store ptr %previous, ptr %record
  store ptr %record, ptr %target_head
  br label %done
nextframe:
  %parent_slot = getelementptr { ptr, ptr, ptr }, ptr %frame, i32 0, i32 2
  %parent = load ptr, ptr %parent_slot
  br label %frames
done:
  ret void
}

; 2026-12-06 (escape partitioning): a value stored into incoming/global
; storage (a receiver field, a state slot, a module global) outlives every
; frame on the current chain. Unlink its record from any frame that holds it
; (freeing only the record), so no frame teardown frees storage the receiver
; still references. The value itself stays live and untracked — the receiver
; owns it until it is overwritten or explicitly freed. A no-op when the value
; was never adopted (static, borrowed, or already exported). This is what lets
; a publisher stop being a suspend barrier: its callers keep their region
; frames for everything else while the published storage is partitioned out.
define internal void @__briev_region_export(ptr %data) {
entry:
  %no_data = icmp eq ptr %data, null
  br i1 %no_data, label %done, label %scan
scan:
  %initial = load ptr, ptr @__briev_region_active
  br label %frames
frames:
  %frame = phi ptr [ %initial, %scan ], [ %parent, %nextframe ]
  %no_frame = icmp eq ptr %frame, null
  br i1 %no_frame, label %done, label %head
head:
  %head_slot = getelementptr { ptr, ptr }, ptr %frame, i32 0, i32 1
  br label %records
records:
  %slot = phi ptr [ %head_slot, %head ], [ %record, %advance ]
  %record = load ptr, ptr %slot
  %no_record = icmp eq ptr %record, null
  br i1 %no_record, label %nextframe, label %compare
compare:
  %value_slot = getelementptr { ptr, ptr }, ptr %record, i32 0, i32 1
  %value = load ptr, ptr %value_slot
  %found = icmp eq ptr %value, %data
  br i1 %found, label %unlink, label %advance
advance:
  br label %records
unlink:
  %next = load ptr, ptr %record
  store ptr %next, ptr %slot
  call void @free(ptr %record)
  br label %done
nextframe:
  %parent_slot = getelementptr { ptr, ptr, ptr }, ptr %frame, i32 0, i32 2
  %parent = load ptr, ptr %parent_slot
  br label %frames
done:
  ret void
}

define internal ptr @__briev_region_realloc(ptr %data, i64 %size) {entry:
  ; 2026-11-11: release zero-sized resizes through the tracked free path so the
  ; result never depends on libc's implementation-defined realloc(p, 0).
  %zero_size = icmp eq i64 %size, 0
  br i1 %zero_size, label %release_zero, label %nonzero
release_zero:
  call void @__briev_region_free(ptr %data)
  ret ptr null
nonzero:
  %empty = icmp eq ptr %data, null
  br i1 %empty, label %allocate, label %resize
allocate:
  %fresh = call ptr @__briev_region_malloc(i64 %size)
  ret ptr %fresh
resize:
  %resized = call ptr @realloc(ptr %data, i64 %size)
  %failed = icmp eq ptr %resized, null
  %zero = icmp eq i64 %size, 0
  %retain = xor i1 %zero, true
  %keep_old = and i1 %failed, %retain
  br i1 %keep_old, label %done, label %start
start:
  %initial = load ptr, ptr @__briev_region_active
  br label %frames
frames:
  %frame = phi ptr [ %initial, %start ], [ %parent, %nextframe ]
  %no_frame = icmp eq ptr %frame, null
  br i1 %no_frame, label %done, label %head
head:
  %head_slot = getelementptr { ptr, ptr }, ptr %frame, i32 0, i32 1
  br label %records
records:
  %slot = phi ptr [ %head_slot, %head ], [ %record, %advance ]
  %record = load ptr, ptr %slot
  %no_record = icmp eq ptr %record, null
  br i1 %no_record, label %nextframe, label %compare
compare:
  %value_slot = getelementptr { ptr, ptr }, ptr %record, i32 0, i32 1
  %value = load ptr, ptr %value_slot
  %found = icmp eq ptr %value, %data
  br i1 %found, label %update, label %advance
advance:
  br label %records
update:
  store ptr %resized, ptr %value_slot
  br label %done
nextframe:
  %parent_slot = getelementptr { ptr, ptr, ptr }, ptr %frame, i32 0, i32 2
  %parent = load ptr, ptr %parent_slot
  br label %frames
done:
  ret ptr %resized
}

define internal void @__briev_region_leave(ptr %frame) {
entry:
  call void @__briev_region_pop_closed(ptr %frame)
  %head = getelementptr { ptr, ptr }, ptr %frame, i32 0, i32 1
  %initial = load ptr, ptr %head
  br label %records
records:
  %record = phi ptr [ %initial, %entry ], [ %next, %release ]
  %empty = icmp eq ptr %record, null
  br i1 %empty, label %done, label %release
release:
  %next = load ptr, ptr %record
  %value_slot = getelementptr { ptr, ptr }, ptr %record, i32 0, i32 1
  %value = load ptr, ptr %value_slot
  call void @free(ptr %value)
  call void @free(ptr %record)
  br label %records
done:
  %parent = load ptr, ptr %frame
  store ptr %parent, ptr @__briev_region_current
  %active_slot = getelementptr { ptr, ptr, ptr }, ptr %frame, i32 0, i32 2
  %active = load ptr, ptr %active_slot
  store ptr %active, ptr @__briev_region_active
  ret void
}

define internal void @__briev_region_finish() {
entry:
  br label %frames
frames:
  %frame = load ptr, ptr @__briev_region_active
  %empty = icmp eq ptr %frame, null
  br i1 %empty, label %done, label %release
release:
  call void @__briev_region_leave(ptr %frame)
  br label %frames
done:
  ret void
}

; #232: retire the previous generation only on positive evidence that the
; sole output now points at this batch's fresh storage. A borrowed, static,
; interior, or unchanged handle conservatively keeps both batches.
define internal void @__briev_region_replace(ptr %kept, ptr %batch, ptr %published) {
entry:
  %slot = getelementptr { ptr, ptr }, ptr %batch, i32 0, i32 1
  %first = load ptr, ptr %slot
  br label %scan
scan:
  %record = phi ptr [ %first, %entry ], [ %next, %advance ]
  %empty = icmp eq ptr %record, null
  br i1 %empty, label %preserve, label %compare
compare:
  %data_slot = getelementptr { ptr, ptr }, ptr %record, i32 0, i32 1
  %data = load ptr, ptr %data_slot
  %found = icmp eq ptr %data, %published
  br i1 %found, label %swap, label %advance
advance:
  %next = load ptr, ptr %record
  br label %scan
preserve:
  call void @__briev_region_commit(ptr %batch)
  ret void
swap:
  %kept_slot = getelementptr { ptr, ptr }, ptr %kept, i32 0, i32 1
  %batch_slot = getelementptr { ptr, ptr }, ptr %batch, i32 0, i32 1
  %old = load ptr, ptr %kept_slot
  %new = load ptr, ptr %batch_slot
  store ptr %new, ptr %kept_slot
  store ptr %old, ptr %batch_slot
  call void @__briev_region_leave(ptr %batch)
  ret void
}

; Commit the surviving generation back into the proven enclosing entry frame.
define internal void @__briev_region_commit(ptr %frame) {
entry:
  %head = getelementptr { ptr, ptr }, ptr %frame, i32 0, i32 1
  %first = load ptr, ptr %head
  %empty = icmp eq ptr %first, null
  br i1 %empty, label %finish, label %walk
walk:
  %record = phi ptr [ %first, %entry ], [ %next, %walk ]
  %next = load ptr, ptr %record
  %last = icmp eq ptr %next, null
  br i1 %last, label %attach, label %walk
attach:
  %parent = load ptr, ptr %frame
  %parent_head = getelementptr { ptr, ptr }, ptr %parent, i32 0, i32 1
  %previous = load ptr, ptr %parent_head
  store ptr %previous, ptr %record
  store ptr %first, ptr %parent_head
  store ptr null, ptr %head
  br label %finish
finish:
  call void @__briev_region_leave(ptr %frame)
  ret void
}
