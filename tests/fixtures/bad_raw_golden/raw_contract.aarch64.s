.section .text
.global _start
_start:
// [r10 preserved] proven: entry value reaches the return
str x10, [sp, #-16]!
ldr x10, =1
add x10, x10, #2
ldr x10, [sp], #16
ret
