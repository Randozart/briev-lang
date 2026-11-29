# Reference cast parity

Created 2026-11-29T13:08:23+01:00 (Europe/Amsterdam). Baseline 8b8ebf95b.
The reference evaluator fails the conversion of "0" to Int while str_to_int
returns zero. The formatter uses this conversion to strip fractional zeros.
Exercise the interpreter with the real prelude. Use its declared decimal
conversion for inline String values, preserving raw Data addresses, integer
bit-width casts and the no-prelude fallback. Check negative prefixes, zero,
float formatting and existing bit/byte programs. Native syntax is unchanged.
