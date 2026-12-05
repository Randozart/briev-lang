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

/// 2026-12-04: the 2-arg `Alloc#(need, Malloc)` form is a pool selector, not
/// a lifetime question. Before the fix the walker's `unsupported()` call made
/// every callable using the 2-arg form an escape barrier, so the region was
/// suspended on entry and each call leaked the allocation it had just made.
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

/// 2026-12-04: `into_string` is the consuming builder form (to_string +
/// builder_free). Under the native region model the builder's Malloc block
/// is reclaimed with the owning region even without the call; the explicit
/// release matters for escape-barrier callables, where it is the only
/// release point. This loop pins that the build-and-convert shape stays
/// RSS-flat and that Malloc# blocks remain region-tracked.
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

/// 2026-12-04: `coll_resize` abandoned the old backing on every growth —
/// the new block was allocated and the old one never released. The owns
/// check mirrors `coll_destroy`: Malloc-owned backings are freed, arena-
/// owned blocks are retired until the arena resets.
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

/// 2026-12-04: printing is a synchronous write sink — the callee borrows its
/// argument and never retains it. Modelling the printed argument as escaping
/// made every printing function an escape barrier, so its frame was suspended
/// on entry and each call leaked the string it had just built (#218). The
/// fixture samples its own RSS across 50k build-and-print iterations and fails
/// when the region's frame is not reclaimed.
#[test]
fn printing_a_locally_built_string_stays_a_reclaimable_region() {
    let (_directory, binary) = build_native_fixture("reclamation_print_loop");
    let result = Command::new("timeout")
        .arg("120")
        .arg(&binary)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success(),
        "print-loop RSS probe failed ({:?}):\n{}",
        result.status,
        stdout
    );
    assert!(
        stdout.ends_with("print_regions_ok\n"),
        "unexpected tail: {:?}",
        &stdout[stdout.len().saturating_sub(64)..]
    );
}

fn assert_memcheck_if_available(binary: &std::path::Path) {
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
