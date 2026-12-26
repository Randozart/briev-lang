# Native fixture reuse

## Cache-key soundness audit (2026-12-26, blood-adoption P3)

The fingerprint layer was audited against the Blood key-soundness checklist
(full digests, length-framed/variant-tagged fields, order preservation,
no zero-digest confusion, absence-as-input, versioned domains). Verdicts:

| Rule | State |
| --- | --- |
| Full 256-bit digests, never truncated | Pass — BLAKE3, hex-stamped |
| Length-framed, variant-tagged fields | Pass — every field goes in via `serde_json::to_vec`; variant tags `tree`/`absent`/`present`/`cycle`/`symlink` |
| Order preserved unless order-independence proved | Pass — `files`/`absent` sorted + deduped; tree entries `sort_by_key(file_name)` |
| No zero-digest confusion (empty ≠ missing) | Pass — missing file = hard error; missing directory = explicit `b"absent"` tag vs `b"present"` |
| Negative lookups are inputs | Pass — `absent` hashed into the key and re-verified still-absent at check |
| Key on earlier outputs, not re-derived inputs | Pass — `fingerprint()` extends the base `key` builder instead of re-reading compiler/args/env |
| Versioned key domain | **Finding, fixed 2026-12-26** — the native base key had no version tag (only the LLVM smoke path tagged itself `smoke-llvm-v1`); a structural edit to the fingerprint logic shipped with an unchanged compiler image would not invalidate old stamps. Now tagged `test-fingerprint-v1` (`KEY_VERSION`, `Cache::new`); a v2 bump invalidates every stamp. Pinned by `variant_keys_never_collide`. |

The cache resolves inputs relative to the runner's working directory. When
a child command specifies a different working directory, the runner builds
the fixture fresh. Hashing only the child's path would still leave relative
dependencies resolved against the parent.

`brievc test` keeps one successful native build per fixture stem under `target/briev_test` (or `--out`). Use a trusted output directory. Delete the fixture directory to force a rebuild, for example after changing an external system toolchain or C headers. A lock beside the directory serializes builds and runs that share a stem. Different source paths sharing a stem replace rather than reuse each other's artifacts.

The build child reports resolved modules, other resolution inputs (board tables and Cargo manifests), native file inputs and every earlier missing candidate for code, data, `.bad` and `target` imports in `.test-inputs.json`. The parent writes `.test-fingerprint` only after a successful build. It checks BLAKE3 content hashes of the compiler, source, dependencies, configuration, runtime/board resources, current-directory macro lock and executable, plus build arguments, file-valued build options, working directory, child environment overrides, compile-time environment constants and directory presence. Directory hashing follows symlinks with cycle protection; file symlinks include their target contents. Missing or invalid metadata and damaged executables cause a fresh build. Accelerator imports bypass reuse because their external artifacts are not fully tracked.

For named `#Link` libraries on Linux, the test build captures GNU ld's verbose file-open trace from the actual Clang link. It fingerprints the selected archives, shared objects, linker scripts and their opened inputs, and checks that earlier unsuccessful search candidates are still absent. A newly installed higher-priority library therefore invalidates reuse. Unrecognized traces, missing evidence for a requested library and other platforms leave the fixture runnable but uncached. Ordinary builds do not request tracing.

Only compilation is skipped. Runtime environment, timeout, exit status, stdout and golden checks apply to every execution. A failed runtime assertion does not invalidate a successful build. `EXPECT-ERROR` always checks fresh compiler diagnostics. Interpreter test blocks still execute independently of the native cache.

Directory links in resource trees contribute their link destination as
well as the files reached through them. Retargeting a directory link to a
second copy with identical bytes invalidates reuse. The traversal still
stops when it encounters a directory already on its current path.
