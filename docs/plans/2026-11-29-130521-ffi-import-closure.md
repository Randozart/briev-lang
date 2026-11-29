# Native FFI import closure

Created 2026-11-29T13:05:21+01:00 (Europe/Amsterdam). Baseline 8b8ebf95b.
The shipped FFI initializer fails to resolve count_char_loop. Preserve the
public encoding functions and contracts, use the canonical string counter,
and remove duplicate definitions. An import alias in the initializer alone
would leave callers combining these libraries exposed. Verify the original
initializer and exercise counting and encoding through the public import.
No syntax or ABI change.
