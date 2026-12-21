# Native fixture reuse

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
