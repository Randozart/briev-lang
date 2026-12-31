# Java native conversion and ownership cost attribution

Created 2026-12-31T18:24:27+01:00 Europe/Amsterdam on a9846673b. Related
[wide reads](2026-12-31-142237-initializer-cost.md) and [#342](https://github.com/Randozart/briev-lang/issues/342).

Reproduce CStr and Bool failures with a private JDK, inspect actual library
ABI and fix the Java descriptor. Prefer generic conversion and cleanup
slots over host-specific Rust dispatch. Test borrowed results, partial
acquisition and Boolean values with real Java. Preserve rationale and
update GLUE architecture, BUGS and roadmap. Check other native hosts,
build warnings, Praetor, quick, complementary conformance, full and links.
No change to the language or runtime performance strategy.

Separately measure raw, field, copy and write work on both pinned Codebender
roots in a disposable release compiler. Compare check results to prior
controls. Reject a priority if measured time and page traffic disagree.
Reuse the preceding runtime tables as context only. No optimization
implementation in this measurement pass. External logs in briev-jni-1824.

## 18:26 CET · Shared descriptor failure

Corretto 21.0.13.1 reproduced #342. The generated library exports ptr for
CStr and i8 for Bool. Lua independently failed on the same input. Missing
return templates inject Python unconditionally. Require explicit conversions
and test missing rows without a host toolchain. Supply matching Lua and Node
Boolean conversions and pointer types across native hosts. Preserve existing
per-host conversion behavior. Exercise Java, Lua, Node and Python.

18:29 CET. The Lua descriptor preferred 5.4 headers over installed default
5.5 headers. A real require rejected the resulting binary. Select headers
matching the default interpreter version before falling back to unversioned
headers. Keep standalone tool layouts discoverable.

## 18:31 CET · Implementation and controls

Three DeepSeek Flash briefs proposed conversion lifecycle, Java tests
and operation timing. Rejected speculative Result parsing. Keep host rules
in descriptors. Mandatory native conversions have no fallback from another
language. Direct signatures use zero-based temporary names. Reverse release
labels let the failure of argument N skip its own release and run only
earlier releases, even when other argument types intervene. Convert a
possibly aliased return before releasing the arguments. Inputs use JNI
modified UTF-8. No transfer or return deallocator is inferred.

The old C compiler rejected Echo, Greet and Join and saw a duplicate
return in Negate. The Java test now executes both Boolean results, 512
alias calls across empty, accented, embedded-NUL and supplementary inputs,
and recovery after a null second argument under -Xcheck:jni.
The real Java, Lua, Node/Python and Python tests all ran without skips.
An independent Node call passed both negations and echo/join. Header
discovery also built the Java extension with JAVA_HOME unset.
The library test intentionally removes six required rows individually
and requires the missing key in each error. The four-host render control
does not require a JDK. GLUE Praetor findings fell from 21 to 18.

## Ownership methodology

Compile a clean archive at a9846673b in release mode. Keep a control
binary. Instrument Graph::propagate_once immediately around each invoked
apply after the unchanged-input check, splitting Load, FieldLoad, Store,
FieldStore, CopyMemory, Copy and remaining transfers. Snapshot compiler_work
per invocation and sum read_pages and unions.pages separately. These are
logical page visits, not physical bandwidth. Compare repeated brievc check
runs with the identical library path and BRIEV_HOME on Codebender
de20a8687bdf979c533e05f7238f3d354fc62aae, src/client.bv and src/codebender.bv.
Order per root is control, probe, probe, control. Instrumentation and
shared machine load preclude speed claims. No solver changes ship.

## Results · 2026-12-31 18:33 CET

### client · mean solve 9.464 seconds

Wall times in run order were 11.416, 10.707, 10.752, 10.807 seconds.

| Transfer | Calls | Mean seconds | Solve share | Bulk pages | Pairwise pages |
|---|---:|---:|---:|---:|---:|
| Raw load | 3,474 | 0.453 | 4.8% | 126,690,212 | 357,344 |
| Field load | 21,090 | 7.219 | 76.3% | 1,247,580,912 | 7,635,470 |
| Raw store | 1,015 | 0.155 | 1.6% | 0 | 21,889,081 |
| Field store | 3,978 | 0.578 | 6.1% | 0 | 42,014,348 |
| Memory copy | 1,584 | 0.989 | 10.5% | 116,278,712 | 107,905,632 |
| Value copy | 52,270 | 0.037 | 0.4% | 0 | 1,883,814 |
| Other | 2,688 | 0.002 | 0.0% | 0 | 128,444 |

### codebender · mean solve 18.792 seconds

Wall times in run order were 20.897, 21.750, 20.185, 22.317 seconds.

| Transfer | Calls | Mean seconds | Solve share | Bulk pages | Pairwise pages |
|---|---:|---:|---:|---:|---:|
| Raw load | 4,414 | 1.075 | 5.7% | 261,152,618 | 596,934 |
| Field load | 25,038 | 14.151 | 75.3% | 2,247,958,157 | 13,661,617 |
| Raw store | 1,150 | 0.305 | 1.6% | 0 | 38,901,689 |
| Field store | 4,529 | 0.909 | 4.8% | 0 | 69,584,347 |
| Memory copy | 1,809 | 2.255 | 12.0% | 231,027,311 | 219,227,615 |
| Value copy | 66,197 | 0.055 | 0.3% | 0 | 2,986,392 |
| Other | 2,832 | 0.003 | 0.0% | 0 | 166,830 |

All eight checks succeeded. All four probes reported successful ownership
proofs without errors. Transfer counts and page visits agreed exactly
between repeats for each root. Named field reads dominate both solves.
The timer covers the entire transfer, so it cannot distinguish scanning
raw storage from scanning matching fields or merging the result. Split
these costs next and count pages contributing new facts. Reject any
reuse scheme that loses writes through raw aliases, changes proof outcomes
or diagnostic order, or fails to reduce end-to-end checking time.

The Java, Lua, Node and Python driver checks passed with host tools present.
The JDK 21 run used checked JNI calls and also built via PATH with JAVA_HOME
unset. These checks cover borrowed strings and Boolean conversion. They
do not establish support for arbitrary binary data or owned return buffers.
