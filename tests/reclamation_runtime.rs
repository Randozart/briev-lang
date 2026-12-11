//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Native region bookkeeping, including explicit release across a barrier.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::{fs, process::Command};

#[test]
fn region_records_follow_explicit_free_growth_and_suspension() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("regions.ll");
    let runtime =
        include_str!("../src/backend/llvm/reclamation.ll").replace("define internal ", "define ");
    fs::write(&source, format!("declare ptr @malloc(i64)\ndeclare void @free(ptr)\ndeclare ptr @realloc(ptr, i64)\n{runtime}")).unwrap();
    let harness = directory.path().join("probe.c");
    fs::write(
        &harness,
        include_str!("fixtures/load/reclamation_runtime.c"),
    )
    .unwrap();
    for optimization in ["-O0", "-O3"] {
        let binary = directory.path().join("probe");
        let build = Command::new("clang")
            .arg(optimization)
            .arg("-flto")
            .arg(&source)
            .arg(&harness)
            .args(["-Wl,--wrap=malloc", "-Wl,--wrap=free", "-Wl,--wrap=realloc"])
            .arg("-o")
            .arg(&binary)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new(&binary).output().unwrap();
        assert!(
            run.status.success(),
            "region allocation counts: {:?}",
            run.status
        );
        assert_memcheck_if_available(&binary);
    }
}

#[test]
fn native_aliases_borrowed_payloads_and_nested_returns_are_memory_safe() {
    let (_directory, binary) = build_native_fixture("reclamation_aliases");
    assert_native_output(&binary, b"reclamation_ok\n");
    assert_memcheck_if_available(&binary);
}

/// #232: global initialization builds a list, then the entry node repeatedly
/// publishes one selected JSON string and drops the rest of the parse tree.
#[test]
fn allocating_global_preserves_entry_reclamation() {
    let (_directory, binary) = build_native_fixture("reclamation_global_entry");
    // A process frame alone clears Memcheck at exit but retains about 48 MiB
    // at 10,000 updates. Enforce the live bound while the program is running.
    let result = Command::new("timeout")
        .args(["30", "prlimit", "--as=33554432", "--"])
        .arg(&binary)
        .arg("50000")
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(result.stdout, b"done\n");
    assert_memcheck_args_if_available(&binary, &["500"]);
}

#[test]
fn repeated_scopes_preserve_bounded_tail_execution() {
    let (_directory, binary) = build_native_fixture("reclamation_bounded");
    assert_native_output(&binary, b"bounded_regions_ok\n");
}

#[test]
fn nested_incoming_storage_survives_the_publishing_call() {
    let (_directory, binary) = build_native_fixture("reclamation_incoming_storage");
    assert_native_output(&binary, b"incoming_storage_ok\n");
    assert_memcheck_if_available(&binary);
}

/// 2026-11-12: reading a scalar element out of a grown collection and using it
/// must not make the collection's storage look like it escaped. Before the fix
/// the container's owner became an escape barrier, suspending its frame so the
/// list header and backing store leaked (24 + 128 bytes here).
#[test]
fn collection_element_reads_do_not_escape_their_container() {
    let (_directory, binary) = build_native_fixture("reclamation_collection_element");
    assert_native_output(&binary, b"7\n");
    assert_memcheck_if_available(&binary);
}

/// 2026-12-04 (#218): a callable that builds a String and prints it must lower
/// as a reclaimable region. Print# is a write-only sink and write(2) borrows
/// synchronously, so neither retains the payload. While either was recorded as
/// an escape, `step` became a barrier and every iteration's allocation went
/// through untracked malloc, so resident memory grew linearly with the print
/// count.
#[test]
fn printed_allocations_are_reclaimed() {
    let (_directory, binary) = build_native_fixture("reclamation_printed_allocation");
    let result = Command::new("timeout")
        .arg("60")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "printed allocations grew without bound: {:?}: {}",
        result.status,
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(
        result.stdout.ends_with(b"printed_regions_ok\n"),
        "missing completion marker; output tail: {}",
        String::from_utf8_lossy(&result.stdout)
    );
}

/// 2026-12-05 (#220 R3): the 2-arg `Alloc#` form (pool selector) is not a
/// lifetime — it must not be an escape barrier. The arena-pool fixture
/// allocates through the 2-arg form in a loop and pins that RSS stays flat.
#[test]
fn two_arg_alloc_is_not_an_escape_barrier() {
    let (_directory, binary) = build_native_fixture("reclamation_arena_pool");
    let result = Command::new("timeout")
        .arg("120")
        .arg(&binary)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success(),
        "arena-pool RSS probe failed ({:?}):\n{}",
        result.status,
        stdout
    );
    assert!(
        stdout.ends_with("arena_regions_ok\n"),
        "unexpected tail: {:?}",
        &stdout[stdout.len().saturating_sub(64)..]
    );
}

/// 2026-12-04 (#220 R4b): `into_string` is the consuming builder form
/// (builder_to_string + builder_free). Under the native region model the
/// builder's Malloc block is reclaimed with the owning region even without
/// the call; the explicit release matters for escape-barrier callables, where
/// it is the only release point. This loop pins that the build-and-convert
/// shape stays RSS-flat and that Malloc# blocks remain region-tracked.
#[test]
fn string_builder_conversions_stay_a_reclaimable_region() {
    let (_directory, binary) = build_native_fixture("reclamation_string_builder");
    let result = Command::new("timeout")
        .arg("120")
        .arg(&binary)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success(),
        "string-builder RSS probe failed ({:?}):\n{}",
        result.status,
        stdout
    );
    assert!(
        stdout.ends_with("string_builder_regions_ok\n"),
        "unexpected tail: {:?}",
        &stdout[stdout.len().saturating_sub(64)..]
    );
}

/// 2026-12-04 (#220 R4a): `coll_resize` must `Free#` the abandoned backing
/// after the `Copy#`, guarded by `coll_arena_owns`. The fixture resizes a
/// collection in a loop and pins that RSS stays flat — the pre-fix shape
/// leaked one old backing per iteration (exit 3, not 0).
#[test]
fn coll_resize_releases_the_abandoned_backing() {
    let (_directory, binary) = build_native_fixture("reclamation_coll_resize");
    let result = Command::new("timeout")
        .arg("120")
        .arg(&binary)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success(),
        "coll-resize RSS probe failed ({:?}):\n{}",
        result.status,
        stdout
    );
    assert!(
        stdout.ends_with("resize_regions_ok\n"),
        "unexpected tail: {:?}",
        &stdout[stdout.len().saturating_sub(64)..]
    );
}

fn assert_memcheck_if_available(binary: &std::path::Path) {
    assert_memcheck_args_if_available(binary, &[]);
}

fn assert_memcheck_args_if_available(binary: &std::path::Path, args: &[&str]) {
    if Command::new("valgrind").arg("--version").output().is_err() {
        return;
    }
    let checked = Command::new("valgrind")
        .args([
            "--leak-check=full",
            "--errors-for-leak-kinds=definite,indirect,possible",
            "--error-exitcode=91",
        ])
        .arg(binary)
        .args(args)
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
}

fn build_native_fixture(name: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let directory = tempfile::tempdir().unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .env("BRIEV_HOME", root)
        .current_dir(root)
        .arg("build")
        .arg(root.join(format!("tests/fixtures/load/{name}.bv")))
        .arg("--stdlib-path")
        .arg(root.join("lib"))
        .arg("--config-dir")
        .arg(root.join("config"))
        .arg("--out")
        .arg(directory.path())
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let binary = directory.path().join(name);
    (directory, binary)
}

fn assert_native_output(binary: &std::path::Path, expected: &[u8]) {
    let result = Command::new("timeout")
        .arg("30")
        .arg(binary)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{:?}: {}",
        result.status,
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(result.stdout, expected);
}
