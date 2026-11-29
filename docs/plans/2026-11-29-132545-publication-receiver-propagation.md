# Publication through receiver arguments

Created 2026-11-29T13:25:45+01:00 (Europe/Amsterdam), baseline 80c06ca27.
Family 1 loses 9 bytes with seed 1. The emitted make calls region_malloc,
publish inherits, and exercise suspends. The propagation walk treats *any*
forwarded parameter as an escaping receiver, even a scalar size used only
as a producer argument. Record receiver positions and propagate through
those positions, across call order and recursive call edges. Keep the
projection and escaping-receiver barriers and check multi-receiver calls.
Update both graph builders with shared effect resolution. Verify actual
detector output, graph parity, project gates and downstream consumers.
Reject the change if protected projection cases lose their barriers.

The original control with constant arguments and a recursive producer already
ran clean. The generated program failed even with depth zero because exercise
suspended the region. After the repair both emitters produce 9 and Memcheck
reports zero errors and zero definite losses. The eight families each passed a
one-case, seed-one development-host run with ASan O0/O1 and Valgrind O1.
Seventy-three reclamation tests passed, as did the HIR parity and published
storage integration suites. The dedicated candidate workflow requires family
1 alongside the other seven. The historical nightly tolerance was removed.
