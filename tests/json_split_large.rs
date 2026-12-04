// O(n) string building end-to-end (upstream issue #216).
//
// The defect: json_encode_text built its result with repeated `encoded + …`,
// so JSON-encoding an n-byte string allocated O(n²) memory (96 KB → ~8.5 GB
// RSS, then SIGSEGV in _int_malloc), and split_lines recursed once per byte
// (stack overflow on a 200 KB file). These tests compile+link+run the fixed
// stdlib fixtures inside a bounded address space and a wall-clock timeout:
// a regression to an O(n²) build or per-byte recursion fails here (the
// pre-fix 200 KB encode needs ~40 GB) instead of in the harness.
//
// The link command matches the benchmark/daily-use harness exactly
// (-O3 -flto is the real pipeline).

use std::path::Path;
use std::process::Command;

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");
/// Address-space cap for the generated program. The new builder stays in the
/// low tens of MB; the pre-fix O(n²) encode needs ~40 GB for 200 KB.
const MEMORY_LIMIT_KB: u64 = 2_097_152; // 2 GiB

fn has(cmd: &str) -> bool {
    Command::new(cmd).arg("--version").output().is_ok()
}

/// Build (`--llvm`), link (harness-exact clang), then run a tier1 fixture
/// under `ulimit -v` + `timeout`. Returns stdout; panics on any failed stage.
fn build_link_run_bounded(name: &str) -> String {
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let out_dir = Path::new(PROJECT_ROOT)
        .join("target/briev_json_split_large")
        .join(name);
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).unwrap();

    let fixture = Path::new(PROJECT_ROOT)
        .join("tests/tier1")
        .join(format!("{name}.bv"));
    let build = Command::new(brievc)
        .args([
            "build",
            &fixture.to_string_lossy(),
            "--llvm",
            "--out",
            &out_dir.to_string_lossy(),
            "--stdlib-path",
            &format!("{PROJECT_ROOT}/lib/std"),
        ])
        .output()
        .unwrap_or_else(|e| panic!("{name}: failed to spawn brievc build: {e}"));
    assert!(
        build.status.success(),
        "{name}: build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let ll = out_dir.join(format!("{name}.ll"));
    let exe = out_dir.join(name);
    let link = Command::new("clang")
        .args([
            "-O3",
            "-flto",
            "-march=native",
            "-ffast-math",
            "-fdata-sections",
            "-ffunction-sections",
            "-Wl,--gc-sections",
            &ll.to_string_lossy(),
            &format!("{PROJECT_ROOT}/lib/runtime/briev_rt.c"),
            "-o",
            &exe.to_string_lossy(),
        ])
        .output()
        .unwrap_or_else(|e| panic!("{name}: failed to spawn clang: {e}"));
    assert!(
        link.status.success(),
        "{name}: link failed:\n{}",
        String::from_utf8_lossy(&link.stderr)
    );

    // `bash -c '<script>' _ <exe>`: $@ is the exe. The soft `ulimit -v` caps
    // the address space so an O(n²) regression dies instead of thrashing;
    // `timeout` caps wall-clock so a stall fails the suite.
    let run = Command::new("bash")
        .arg("-c")
        .arg(format!(
            "ulimit -v {MEMORY_LIMIT_KB} 2>/dev/null; exec timeout 120 \"$@\""
        ))
        .arg("_")
        .arg(&exe)
        .output()
        .unwrap_or_else(|e| panic!("{name}: failed to spawn bounded run: {e}"));
    assert!(
        run.status.success(),
        "{name}: bounded run failed ({}):\nstdout: {}\nstderr: {}",
        run.status,
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    String::from_utf8_lossy(&run.stdout).to_string()
}

/// 200 KB string → json_stringify(StrVal(...)): must complete in bounded
/// memory and round-trip through json_parse.
#[test]
fn json_encode_large_string_is_linear_and_bounded() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run_bounded("json_encode_large");
    assert_eq!(
        out, "json_encode_large input_len=200000 encoded_len=200002 roundtrip=true\n",
        "large JSON encode must stay O(n): {out:?}"
    );
}

/// A 20 000-line input → split_lines: must have flat stack use and the right
/// line count.
#[test]
fn split_lines_large_input_is_flat_and_bounded() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run_bounded("split_lines_large");
    assert_eq!(
        out, "split_lines_large count=20000 count_lines=20000 first=line-\n",
        "large split_lines must have flat stack use: {out:?}"
    );
}
