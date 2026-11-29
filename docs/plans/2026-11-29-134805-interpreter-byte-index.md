# Interpreter scalar byte indexing

Created 2026-11-29T13:48:05+01:00 (Europe/Amsterdam), baseline 6aa4b0909.
The full interpreter_data_cast integration test caught a JSON round-trip
failure after decimal String parsing was corrected. Native scalar indexing
returns the zero-extended byte; the interpreter returned a one-byte buffer.
Represent the scalar as an integer; preserve slices and masks as byte buffers.
Verify JSON, decimal text versus indexed digits, UTF-8 bytes and the native
and reference release gates. Rebuild and qualify the changed candidate.

Both interpreter_data_cast integration tests and the digit/slice control
passed. The quick gate executed 4,187 tests with zero failures.
