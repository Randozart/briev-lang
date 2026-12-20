# Frontend phase timings

Set `BRIEV_PHASE_TIMINGS=1` to print one `frontend_timings` line to stderr after the frontend reaches the typing boundary:

```sh
BRIEV_PHASE_TIMINGS=1 brievc check tests/tier1/arena_smoke.bv --stdlib-path "$PWD/lib"
```

The line reports `setup`, `parse`, `resolve_imports`, `resolved_plugins`, and `typing` in microseconds. Timing is opt-in and only emitted after successful typing; errors keep their normal diagnostics. Measurements are wall-clock durations for those frontend preparation stages only and can round sub-microsecond stages to zero.
