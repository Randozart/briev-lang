// Daily-use E2E gate — compile+link+run for the everyday-features corpus.
//
// 2026-10-12 (Increment 1, docs/plans/2026-10-12-daily-driver-quick-wins.md):
// the conformance sweep (src/conformance.rs) is parse+check only — nothing
// compiled AND ran tests/tier1/*.bv in CI (the fixtures were orphaned; two
// still carried pre-`when` syntax that never parsed). This is the missing
// day-one net (plan 2026-09-28 step 1): every fixture must either
//   (a) PROGRAM surface  — build (--llvm) + harness-exact clang link + run
//       to exit 0, or
//   (b) LIBRARY surface  — `export defn` and no node/txn entry: build via
//       `brievc lib` (the export surface, e.g. strexp/strexp2).
// The flagship (daily_use_smoke.bv) additionally pins golden stdout.
//
// Link command matches the benchmark harness exactly (the LTO lesson —
// -O3 -flto is the real pipeline; -O0 stays the IR-validity companion in
// backend unit tests, not here).

#[path = "common/bounded.rs"]
mod bounded;

use std::path::{Path, PathBuf};
use std::process::Command;

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");

/// Root of this PROCESS's scratch tree under `target/`.
///
/// 2026-12-13 (plan 2026-12-13-scratch-isolation): every build output and every
/// synthetic fixture directory used to be a fixed constant, so two gate runs on
/// the same checkout deleted each other's files mid-sweep — a worker then
/// panicked reading a vanished fixture and the sweep reported `ran == 1` with
/// "thread panicked" instead of naming it. A scratch path is a fact about ONE
/// run: the pid makes it unique across processes, the timestamp guards against
/// pid reuse. `OnceLock` so the builder and the artifact-inspection assertions
/// resolve the SAME root — that coupling is why this cannot be a per-call temp
/// directory.
///
/// It must stay under `target/` (inside the project root): the compiler
/// resolves `lib/std` from the fixture's project root, so a `/tmp` fixture finds
/// no project root.
fn scratch_root() -> &'static Path {
    use std::sync::OnceLock;
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        Path::new(PROJECT_ROOT).join(format!(
            "target/briev-test-{}-{}",
            std::process::id(),
            nanos
        ))
    })
}

/// This process's scratch directory for `role` (e.g. `foo__corpus`, `dirs/drift`).
fn scratch_dir(role: &str) -> PathBuf {
    scratch_root().join(role)
}

/// The build-output scope of a fixture directory, as a path segment.
///
/// Two sweeps can run at the same time IN ONE PROCESS (Cargo runs tests in
/// threads, while nextest runs tests in processes, and the corpus sweep itself
/// uses bounded worker threads, originally one thread per fixture): a path keyed
/// only by `name__slot` then collides with itself, which a first version of this
/// fix did — `two_concurrent_sweeps_both_see_every_fixture` caught it with
/// "zz_two: worker panicked" (two threads `remove_dir_all`-ing one directory).
/// The scope makes the output path a function of WHICH corpus is being swept, so
/// distinct corpora are distinct directories by construction.
///
/// The real corpus is `tests/tier1` → `tests-tier1`, which is what the
/// artifact-inspection assertions name.
fn scope_of(fixture_dir: &Path) -> String {
    let rel = fixture_dir
        .strip_prefix(PROJECT_ROOT)
        .unwrap_or(fixture_dir);
    let joined = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("-");
    if joined.is_empty() {
        "root".to_string()
    } else {
        joined
    }
}

fn has(cmd: &str) -> bool {
    Command::new(cmd).arg("--version").output().is_ok()
}

/// Text of the function containing `sig` (from its `define` to the closing
/// brace). Used to scope IR assertions (e.g. no @free in the arena-owning
/// function) without rejecting legitimate frees in the print helpers.
fn function_text<'a>(ir: &'a str, sig: &str) -> &'a str {
    let start = ir
        .find(sig)
        .and_then(|p| ir[..p].rfind("define "))
        .unwrap_or(0);
    let rest = &ir[start..];
    let end = rest.find("\n}").map(|e| e + 2).unwrap_or(rest.len());
    &rest[..end]
}

/// Program surface = the fixture declares a `node`/`txn` entry (comment
/// lines stripped so a mention in prose does not misclassify).
fn is_library_surface(src: &str) -> bool {
    let code: String = src
        .lines()
        .map(|l| match l.find("//") {
            Some(i) => &l[..i],
            None => l,
        })
        .collect::<Vec<_>>()
        .join("\n");
    code.contains("export defn") && !code.contains("node ") && !code.contains("txn ")
}

const HARNESS_FLAGS: &[&str] = &[
    "-O3",
    "-flto",
    "-march=native",
    "-ffast-math",
    "-fdata-sections",
    "-ffunction-sections",
];

// 2026-12-22: one immutable LTO object per sweep. Retain the C input
// for single-fixture and sanitizer profiles. The temporary file outlives
// every worker and cannot be reused across invocations or flag changes.
fn sweep_runtime() -> Result<tempfile::TempPath, String> {
    let path = tempfile::Builder::new()
        .suffix(".o")
        .tempfile()
        .map_err(|e| format!("runtime scratch file: {e}"))?
        .into_temp_path();
    let output = Command::new("clang")
        .args(HARNESS_FLAGS)
        .arg("-c")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/lib/runtime/briev_rt.c"
        ))
        .arg("-o")
        .arg(&path)
        .output()
        .map_err(|e| format!("compiling runtime: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "runtime compilation failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(path)
}

#[derive(Clone, Copy)]
enum LinkProfile<'a> {
    Sweep(&'a Path),
    Harness,
    Asan,
    /// ASan with inlining disabled: exposes stack-image use-after-return that
    /// -O1 inlining can mask (the escaping image is otherwise hoisted into a
    /// longer-lived frame and survives by accident).
    AsanNoInline,
}

/// Build + link + run one program-surface fixture. Returns stdout and asserts
/// every stage; `env` pairs are set on the run (not the build). `slot` makes
/// the out dir unique per caller — cargo runs tests in parallel, and two
/// callers sharing one exe path race (one hits "Text file busy").
fn build_link_run(name: &str, slot: &str, env: &[(&str, &str)]) -> String {
    build_link_run_profile(name, slot, env, LinkProfile::Harness)
}

/// Harness-profile non-panicking build + link + run over the tier1 corpus
///
/// 2026-12-10: this corpus RUNS every program it builds, so it is for
/// EXECUTABLE programs only. A fixture whose emitted code cannot run in a
/// hosted process belongs in `tests/fixtures/` and is verified by inspecting its
/// IR (see `tests/test_device_register_file.rs`). An MMIO program is the
/// canonical case: `device uart @ 0x40010000` emits a deliberate volatile access
/// to an unmapped address, so running it SIGSEGVs — `device_register_file` sat
/// in `tests/tier1/` and kept this gate red for one commit (2baf857ef).
/// The assertion below is what catches that class: a build-and-run corpus turns
/// "this program is not runnable" into a failure instead of a silent skip.
/// (the one the corpus sweep uses to collect failures instead of aborting at
/// the first).
fn try_build_link_run(name: &str, slot: &str, env: &[(&str, &str)]) -> Result<String, String> {
    try_build_link_run_in(
        &Path::new(PROJECT_ROOT).join("tests/tier1"),
        name,
        slot,
        env,
    )
}

/// Fixture-dir-parameterized non-panicking build + link + run: the sweep and
/// the collect-failures test run over their own dirs.
fn try_build_link_run_in(
    fixture_dir: &Path,
    name: &str,
    slot: &str,
    env: &[(&str, &str)],
) -> Result<String, String> {
    try_build_link_run_profile_in(fixture_dir, name, slot, env, LinkProfile::Harness)
}

fn build_link_run_profile(
    name: &str,
    slot: &str,
    env: &[(&str, &str)],
    profile: LinkProfile<'_>,
) -> String {
    try_build_link_run_profile_in(
        &Path::new(PROJECT_ROOT).join("tests/tier1"),
        name,
        slot,
        env,
        profile,
    )
    .unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn compile_command(fixture: &Path, out: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_brievc"));
    cmd.arg("build")
        .arg(fixture)
        .arg("--llvm")
        .arg("--out")
        .arg(out)
        .arg("--stdlib-path")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/lib/std"));
    cmd
}

fn emit_fixture(mut cmd: Command) -> Result<(), String> {
    let build = cmd
        .output()
        .map_err(|e| format!("failed to spawn brievc build: {e}"))?;
    if !build.status.success() {
        return Err(format!(
            "build failed:\n{}",
            String::from_utf8_lossy(&build.stderr)
        ));
    }
    Ok(())
}

// 2026-12-22: nextest runs each test in a separate process. Share only
// verified IR within one gate, under an OS lock released on worker exit.
// Every consumer gets a private copy and still links and runs independently.
fn compile_fixture(fixture: &Path, out: &Path, shared: Option<&Path>) -> Result<bool, String> {
    let Some(root) = shared else {
        return emit_fixture(compile_command(fixture, out)).map(|_| false);
    };
    let stem = fixture.file_stem().ok_or("missing fixture name")?;
    let entry = root.join(stem);
    std::fs::create_dir_all(&entry).map_err(|e| format!("IR directory: {e}"))?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(entry.join("lock"))
        .map_err(|e| format!("IR lock: {e}"))?;
    lock.lock().map_err(|e| format!("locking IR: {e}"))?;
    let mut cmd = compile_command(fixture, &entry);
    cmd.env(briev_compiler::test_cache::REQUEST, &entry);
    let Some(cache) = briev_compiler::test_cache::Cache::llvm(&cmd, &entry, fixture) else {
        return emit_fixture(compile_command(fixture, out)).map(|_| false);
    };
    let hit = cache.hit();
    if !hit {
        cache
            .invalidate_llvm()
            .map_err(|e| format!("clearing IR: {e}"))?;
        emit_fixture(cmd)?;
        cache.publish();
    }
    let file = fixture.with_extension("ll");
    let file = file.file_name().ok_or("missing IR name")?;
    std::fs::copy(entry.join(file), out.join(file)).map_err(|e| format!("copying IR: {e}"))?;
    Ok(hit)
}

// 2026-12-22: two separate test consumers must each link and execute with
// their own environment. The compiler should run once for the same source.
#[test]
fn gate_ir_reuse_isolated_consumers() {
    let dir = tempfile::tempdir_in(PROJECT_ROOT).unwrap();
    let fixture = Path::new(PROJECT_ROOT).join("tests/tier1/daily_use_smoke.bv");
    let build = |slot: &str| {
        let out = dir.path().join(slot);
        std::fs::create_dir(&out).unwrap();
        let hit = compile_fixture(&fixture, &out, Some(dir.path())).unwrap();
        let ir = out.join("daily_use_smoke.ll");
        (hit, ir)
    };
    let (a, b) = std::thread::scope(|scope| {
        let worker = scope.spawn(|| build("a"));
        (build("b"), worker.join().unwrap())
    });
    assert_ne!(a.0, b.0, "exactly one worker must compile");
    let bytes = std::fs::read(&a.1).unwrap();
    assert!(bytes.len() > 100 && bytes == std::fs::read(&b.1).unwrap());
    std::fs::write(&a.1, "damaged private output").unwrap();
    let (hit, third) = build("third");
    assert!(hit);
    assert_eq!(std::fs::read(third).unwrap(), bytes);
    assert_eq!(std::fs::read(b.1).unwrap(), bytes);
    std::fs::write(
        dir.path().join("daily_use_smoke/daily_use_smoke.ll"),
        "damaged shared output",
    )
    .unwrap();
    let (hit, fourth) = build("fourth");
    assert!(!hit);
    assert_eq!(std::fs::read(fourth).unwrap(), bytes);

    // A failed rebuild must never make the preceding IR reusable.
    let local = dir.path().join("local.v1.bv");
    let out = dir.path().join("a");
    let compile = || compile_fixture(&local, &out, Some(dir.path()));
    let source = "let x: Int = 7; endprogram x;";
    std::fs::write(&local, source).unwrap();
    assert_eq!(compile(), Ok(false));
    assert_eq!(compile(), Ok(true));
    std::fs::write(&local, "let x: Int = ;").unwrap();
    assert!(compile().is_err());
    std::fs::write(&local, source).unwrap();
    assert_eq!(compile(), Ok(false));
}

#[test]
fn gate_ir_never_substitutes_for_persistent_writes() {
    let dir = tempfile::tempdir_in(PROJECT_ROOT).unwrap();
    let fixture = dir.path().join("writes.bv");
    let artifact = dir.path().join("published");
    let source = format!(
        r#"$(Parsed) {{ FileWrite$("{}", "ok", true); }}; let x: Int = 7; endprogram x;"#,
        artifact.display().to_string().replace('\\', "/")
    );
    std::fs::write(&fixture, source).unwrap();
    let mut cmd = compile_command(&fixture, dir.path());
    cmd.arg("--allow-write")
        .env(briev_compiler::test_cache::REQUEST, dir.path());
    let cache = briev_compiler::test_cache::Cache::llvm(&cmd, dir.path(), &fixture).unwrap();
    emit_fixture(cmd).unwrap();
    assert_eq!(std::fs::read_to_string(artifact).unwrap(), "ok");
    assert!(dir.path().join("writes.ll").is_file());
    cache.publish();
    assert!(!cache.hit(), "a cache hit would skip artifact publication");
}

/// Non-panicking core: build + link + run one fixture, returning stdout or a
/// single error string naming the failed stage. The tier1 corpus sweep uses
/// this to collect EVERY failing fixture and report them together (2026-12-07
/// BUGS #2: a fail-fast sweep hides every alphabetically-later fixture behind
/// one broken one, so new breakage can land green-looking).
fn try_build_link_run_profile_in(
    fixture_dir: &Path,
    name: &str,
    slot: &str,
    env: &[(&str, &str)],
    profile: LinkProfile<'_>,
) -> Result<String, String> {
    let out_dir = scratch_dir(&format!("{}/{name}__{slot}", scope_of(fixture_dir)));
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).unwrap();

    let fixture = fixture_dir.join(format!("{name}.bv"));
    let shared = std::env::var_os("BRIEV_SMOKE_IR_DIR")
        .map(PathBuf::from)
        .filter(|_| {
            fixture_dir == Path::new(PROJECT_ROOT).join("tests/tier1")
                && matches!(profile, LinkProfile::Harness | LinkProfile::Sweep(_))
        });
    let compile_start = std::time::Instant::now();
    let reused = compile_fixture(&fixture, &out_dir, shared.as_deref())?;
    let compile_us = compile_start.elapsed().as_micros() as u64;
    let ll = out_dir.join(format!("{name}.ll"));
    let exe = out_dir.join(name);
    let link_start = std::time::Instant::now();
    let mut link = Command::new("clang");
    match profile {
        LinkProfile::Harness | LinkProfile::Sweep(_) => {
            link.args(HARNESS_FLAGS).arg("-Wl,--gc-sections");
        }
        LinkProfile::Asan => {
            link.args([
                "-O1",
                "-g",
                "-fsanitize=address",
                "-fno-omit-frame-pointer",
                "-march=native",
            ]);
        }
        LinkProfile::AsanNoInline => {
            link.args([
                "-O0",
                "-g",
                "-fsanitize=address",
                "-fno-omit-frame-pointer",
                "-fno-inline",
                "-march=native",
            ]);
        }
    }
    let runtime = match profile {
        LinkProfile::Sweep(object) => object,
        _ => Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/lib/runtime/briev_rt.c"
        )),
    };
    let link = link
        .arg(&ll)
        .arg(runtime)
        // 2026-12-05: libm, so this harness matches what `brievc build` links
        // (src/compile.rs adds -lm -ldl for every non-freestanding target) and
        // what benchmarks/build_and_bench.sh already passes. Without it a
        // fixture using a libm-calling intrinsic (Tanh#/Atan2#, and any
        // llvm.pow lowering) fails HERE while the product links fine — a gate
        // that rejects correct programs is worse than no gate.
        .arg("-lm")
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap_or_else(|e| panic!("{name}: failed to spawn clang: {e}"));
    let link_us = link_start.elapsed().as_micros() as u64;
    if !link.status.success() {
        return Err(format!(
            "link failed:\n{}",
            String::from_utf8_lossy(&link.stderr)
        ));
    }

    if let Some(dir) = std::env::var_os("BRIEV_BUILD_METRICS_DIR") {
        let profile_name = match profile {
            LinkProfile::Harness | LinkProfile::Sweep(_) => "harness",
            LinkProfile::Asan => "asan",
            LinkProfile::AsanNoInline => "asan_no_inline",
        };
        write_build_metrics(
            Path::new(&dir),
            &fixture,
            profile_name,
            slot,
            (compile_us, link_us, reused),
            &ll,
        );
    }

    let mut run = Command::new(&exe);
    for (k, v) in env {
        run.env(k, v);
    }
    let run = run
        .output()
        .unwrap_or_else(|e| panic!("{name}: failed to run: {e}"));
    if !run.status.success() {
        return Err(format!(
            "run failed ({}): {}",
            run.status,
            String::from_utf8_lossy(&run.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&run.stdout).to_string())
}

fn write_build_metrics(
    dir: &Path,
    fixture: &Path,
    profile: &str,
    slot: &str,
    timings: (u64, u64, bool),
    ll: &Path,
) {
    std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("metrics dir: {e}"));
    let ir = std::fs::read(ll).unwrap_or_else(|e| panic!("metrics IR: {e}"));
    let metrics = serde_json::json!({
        "fixture": fixture.display().to_string(),
        "profile": profile,
        "slot": slot,
        "compile_us": timings.0,
        "link_us": timings.1,
        "ir_reused": timings.2,
        "llvm_ir_blake3": blake3::hash(&ir).to_hex().to_string(),
    });
    let mut tmp = tempfile::Builder::new()
        .prefix("build-metrics-")
        .tempfile_in(dir)
        .unwrap_or_else(|e| panic!("metrics tempfile: {e}"));
    let target = tmp.path().with_extension("json");
    serde_json::to_writer(&mut tmp, &metrics).unwrap_or_else(|e| panic!("metrics write: {e}"));
    tmp.persist_noclobber(target)
        .unwrap_or_else(|e| panic!("metrics persist: {e}"));
}

#[test]
fn build_metrics_emit_one_json_file() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = dir.path().join("sample.bv");
    let ll = dir.path().join("sample.ll");
    let ir = b"define void @f() { ret void }\n";
    std::fs::write(&ll, ir).unwrap();
    write_build_metrics(
        dir.path(),
        &fixture,
        "harness",
        "slot-a",
        (12, 34, false),
        &ll,
    );
    let json_files: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    assert_eq!(json_files.len(), 1);
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&json_files[0]).unwrap()).unwrap();
    assert_eq!(value["fixture"], fixture.display().to_string());
    assert_eq!(value["profile"], "harness");
    assert_eq!(value["slot"], "slot-a");
    assert_eq!(value["compile_us"], 12);
    assert_eq!(value["link_us"], 34);
    assert_eq!(
        value["llvm_ir_blake3"],
        blake3::hash(ir).to_hex().to_string()
    );
}

/// Library-surface fixture: `brievc lib` must produce the archive.
fn build_library(name: &str) {
    try_build_library_in(&Path::new(PROJECT_ROOT).join("tests/tier1"), name)
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Non-panicking core of `build_library` (same rationale as
/// `try_build_link_run_profile_in`): the tier1 corpus sweep collects
/// failures instead of aborting at the first one.
fn try_build_library(name: &str) -> Result<(), String> {
    try_build_library_in(&Path::new(PROJECT_ROOT).join("tests/tier1"), name)
}

fn try_build_library_in(fixture_dir: &Path, name: &str) -> Result<(), String> {
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let out_dir = scratch_dir(&format!("{}/{name}_lib", scope_of(fixture_dir)));
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).unwrap();
    let fixture = fixture_dir.join(format!("{name}.bv"));
    let build = Command::new(brievc)
        .current_dir(&out_dir)
        .args(["lib", &fixture.to_string_lossy()])
        .output()
        .unwrap_or_else(|e| panic!("{name}: failed to spawn brievc lib: {e}"));
    if !build.status.success() {
        return Err(format!(
            "library build failed:\n{}",
            String::from_utf8_lossy(&build.stderr)
        ));
    }
    if !out_dir.join(format!("lib{name}.a")).exists() {
        return Err("library archive not produced".to_string());
    }
    Ok(())
}

/// 2026-11-17 (BUGS.md 2026-11-15, Data→Float width mismatch): REGRESSION GATE.
/// `(0x40490FDB as Data) as Float` is a byte-pattern reinterpretation, not a
/// value conversion, and it used to emit `bitcast i64 %v to float` — invalid IR
/// that LLVM rejected, so the program did not compile. The printed value
/// discriminates the three possible lowerings: correct = `3.14159274`, a
/// `sitofp` value-conversion = `1078530011`, and a missing narrowing would not
/// have built at all.
#[test]
fn float_bit_reinterpret_reinterprets_not_converts() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("float_bit_reinterpret", "bitcast", &[]);
    assert_eq!(
        out, "3.14159274\n",
        "Data→Float must reinterpret the 32-bit pattern: {out:?}"
    );
    let out_dir = scratch_dir("tests-tier1/float_bit_reinterpret__bitcast");
    let ir =
        std::fs::read_to_string(out_dir.join("float_bit_reinterpret.ll")).expect("read emitted IR");
    assert!(
        !ir.contains("bitcast i64") || ir.contains("trunc i64"),
        "the Data→Float route must narrow before the float bitcast:\n{ir}"
    );
    assert!(
        !ir.lines()
            .any(|l| l.contains("bitcast i64") && l.trim_end().ends_with("to float")),
        "an unequal-width bitcast is invalid IR and must never be emitted"
    );
}

/// 2026-11-16 (M2 tail-loop owned destruction): a self-tail recursion whose
/// carried String is handed over at EVERY call site must be lowered to a real
/// loop that frees the previous iteration's value, and must no longer recurse.
/// Before this gate the value was dropped at each backedge and leaked
/// quadratically (16k-character input → 128 MB RSS; now flat). The fixture runs
/// to completion, so a double free or a free of the caller's value shows up as
/// a crash here as well as in the RSS probe.
#[test]
fn owned_tail_transfer_frees_at_every_backedge() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("owned_tail_transfer", "ownedtail", &[]);
    assert_eq!(out, "0\n", "peel must reduce to an empty string: {out:?}");
    let out_dir = scratch_dir("tests-tier1/owned_tail_transfer__ownedtail");
    let ir =
        std::fs::read_to_string(out_dir.join("owned_tail_transfer.ll")).expect("read emitted IR");
    let peel = function_text(&ir, "@peel(");
    assert!(
        peel.contains(".tail_header_"),
        "owned-carrying recursion must be lowered to a loop:\n{peel}"
    );
    assert!(
        !peel.contains("call ptr @peel"),
        "the lowered loop must not recurse:\n{peel}"
    );
    assert!(
        peel.contains("region_free") || peel.contains("call void @free"),
        "the loop must destroy the carried value it overwrites:\n{peel}"
    );
}

/// 2026-11-19 (PR #145 pin): a defn on a recursion cycle must NOT claim
/// `willreturn` — an accept loop may legitimately never return, and LLVM
/// treats a willreturn call that doesn't as UB (at -O3 LTO the whole
/// callgraph below main was deleted: exit 0, empty output, no listener —
/// the routing_service failure). The divergent_loop_attrs fixture has the
/// cycle shape (loop2 tail-calls itself; serve wraps it); this test builds
/// it and asserts the cycle defns land in a willreturn-free attribute
/// group (#15) while a plain defn keeps its group.
#[test]
fn divergent_cycle_defns_lack_willreturn() {
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let out_dir = scratch_dir("tests-tier1/divergent_loop_attrs");
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).unwrap();
    let fixture = Path::new(PROJECT_ROOT).join("tests/tier1/divergent_loop_attrs.bv");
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
        .expect("failed to spawn brievc build");
    assert!(
        build.status.success(),
        "build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let ll = std::fs::read_to_string(out_dir.join("divergent_loop_attrs.ll")).unwrap();
    // Find the attribute group each cycle defn lands in, then assert that
    // group carries no willreturn. A plain (non-cyclic) defn must still
    // carry one — the optimization is narrowed, not removed.
    let group_of = |defn: &str| -> String {
        let line = ll
            .lines()
            .find(|l| l.starts_with(defn))
            .unwrap_or_else(|| panic!("{defn} not found in the emitted IR"));
        let hash = line.rfind('#').expect("attr group marker missing");
        let tail = &line[hash + 1..];
        let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
        assert!(!digits.is_empty(), "attr group number missing in: {line}");
        digits
    };
    let loop2_group = group_of("define void @loop2");
    let serve_group = group_of("define void @serve");
    // Both cycle defns may share one willreturn-free group (identically
    // attributed defns group together); the pin is the ABSENCE of
    // willreturn on each.
    let plain_group = group_of("define i64 @plain");
    // Attribute groups are multi-line ({ body }): scan until the closing
    // brace so the willreturn check sees the whole body.
    let group_lines = |group: &str| -> String {
        let start = ll
            .lines()
            .position(|l| l.starts_with(&format!("attributes #{group} =")))
            .unwrap_or_else(|| panic!("attributes #{group} missing"));
        let mut body = String::new();
        for line in ll.lines().skip(start) {
            body.push_str(line);
            // One-line groups (`attributes #15 = { ... }`) close on their
            // own line; multi-line groups close on a bare `}`. Checking only
            // for the bare brace let a one-line group swallow the following
            // group's body, so an unrelated `willreturn` appeared to belong
            // to the recursion-cycle defn.
            if line.trim_end().ends_with('}') {
                break;
            }
        }
        body
    };
    let plain_attrs = group_lines(&plain_group);
    for (defn, group) in [("loop2", &loop2_group), ("serve", &serve_group)] {
        let attrs = group_lines(group);
        assert!(
            !attrs.contains("willreturn"),
            "{defn} is on a recursion cycle and must not claim willreturn \
             (attrs #{group}: {attrs})"
        );
    }
    assert!(
        plain_attrs.contains("willreturn"),
        "a defn with a terminal term must KEEP willreturn (the optimization \
         is narrowed, not removed): {plain_attrs}"
    );
}

/// 2026-11-19 (issue #137): Float32 storage width — the reference engine
/// must store plain `Float`/`Float32` values as binary32 (the universe's
/// bits=32 row, the same fact codegen reads), so the raw-word door
/// reproduces the native binary32 pattern. The test-block file asserts the
/// round trips on the interpreter; the tier1 fixture
/// `float32_storage_width.bv` pins the native side against the same oracle
/// values via its `.golden`.
#[test]
fn float32_storage_width_interpreter_matches_native() {
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let fixture = Path::new(PROJECT_ROOT).join("tests/tier1/float32_storage_width_tests.bv");
    let run = Command::new(brievc)
        .arg("test")
        .arg(fixture.to_string_lossy().as_ref())
        .output()
        .expect("failed to spawn brievc test");
    assert!(
        run.status.success(),
        "float32 storage width: interpreter test-blocks failed:\n{}\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}

/// 2026-12-23: Float width defaults and literal-context propagation — the
/// reference engine's test blocks and the native golden must agree on
/// binary32 default, binary64 Double/Float64, binary16 Half/Float16, and
/// direct-literal width propagation at calls, returns, assignments and casts.
#[test]
fn float_width_contexts_interpreter_matches_native() {
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let fixture = Path::new(PROJECT_ROOT).join("tests/tier1/float_width_contexts.bv");
    let run = Command::new(brievc)
        .arg("test")
        .arg(fixture.to_string_lossy().as_ref())
        .output()
        .expect("failed to spawn brievc test");
    assert!(
        run.status.success(),
        "float width contexts: interpreter/native test failed:\n{}\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}

/// 2026-11-19 (wave-4 E1): SPEC §12.2 spawn/await — the interpreter's
/// segment execution (spawn captures, await drives round-robin, parameters
/// carry) must agree with native on the pinned values. The test-block file
/// asserts interpreter-side; the corpus fixture pins native-side.
#[test]
fn spawn_await_interpreter_matches_native() {
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let fixture = Path::new(PROJECT_ROOT).join("tests/tier1/spawn_await_segments_tests.bv");
    let run = Command::new(brievc)
        .arg("test")
        .arg(fixture.to_string_lossy().as_ref())
        .output()
        .expect("failed to spawn brievc test");
    assert!(
        run.status.success(),
        "spawn/await: interpreter test-blocks failed:\n{}\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn sweep_runtime_failure_is_named_and_does_not_skip_programs() {
    let runtime = std::sync::OnceLock::from(Err("runtime compilation failed".to_owned()));
    let dir = Path::new(PROJECT_ROOT).join("tests/tier1");
    for name in ["arena_smoke", "daily_use_smoke"] {
        let result = sweep_one_fixture(&dir, name, &runtime);
        assert_eq!(
            result.error,
            Some(format!("{name}: runtime compilation failed"))
        );
        assert_eq!(result.pinned, 0);
    }
}

#[test]
fn tier1_corpus_compiles_links_and_runs() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let dir = Path::new(PROJECT_ROOT).join("tests/tier1");
    let mut fixtures: Vec<String> = std::fs::read_dir(&dir)
        .expect("tests/tier1 must exist")
        .filter_map(|e| {
            let p = e.ok()?.path();
            if p.extension()? == "bv" {
                p.file_stem()?.to_str().map(|s| s.to_string())
            } else {
                None
            }
        })
        .collect();
    fixtures.sort();
    assert!(
        fixtures.len() >= 12,
        "tier1 corpus shrank unexpectedly: {fixtures:?}"
    );

    let sweep = sweep_fixtures(&dir, &fixtures);
    assert!(
        sweep.failures.is_empty(),
        "tier1 corpus: {} failing fixture(s):\n{}",
        sweep.failures.len(),
        sweep.failures.join("\n")
    );
    // 2026-12-08 (G1 + Stage 1): the pinned-stdout floor. The corpus is the
    // oracle: any fixture with a .golden sidecar must print exactly that
    // stdout, so a miscompile that changes a printed value (not just the
    // exit code) fails the sweep. The floor keeps the gate from passing by
    // inspecting nothing: 147 pinned as of this commit — a deletion that
    // drops it below 130 is a gate regression, not a corpus cleanup.
    //
    // NO-PIN manifest (Stage 1, 2026-12-08): the 2 fixtures without a
    // .golden sidecar are library-surface fixtures (export defn only, no
    // node/txn entry) — they are built but not run, so they cannot have a
    // stdout golden. They are: strexp, strexp2. Any new fixture that is
    // program-surface (has a node/txn entry) MUST get a .golden sidecar;
    // the floor ratchet enforces this.
    assert!(
        sweep.pinned >= 130,
        "tier1 golden-pinned floor: {} < 130 — the stdout-differential gate is inspecting nothing",
        sweep.pinned
    );
    eprintln!(
        "tier1 E2E: {} program fixtures ran, {} library fixtures built, {} golden-pinned",
        sweep.ran, sweep.lib, sweep.pinned
    );
}

/// 2026-12-08 (G1): a fixture whose stdout drifted from its .golden sidecar
/// must fail the sweep. The synthetic dir puts the broken fixture FIRST
/// alphabetically; the sweep must report the drift (and still run the later
/// good fixture — no fail-fast).
#[test]
fn tier1_corpus_reports_stdout_drift() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let dir = scratch_dir("dirs/drift");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // The broken fixture prints "wrong" but its golden pins "right".
    let src =
        std::fs::read_to_string(Path::new(PROJECT_ROOT).join("tests/tier1/daily_use_smoke.bv"))
            .unwrap();
    let patched = src.replace("world", "right");
    std::fs::write(dir.join("00_drift.bv"), patched).unwrap();
    std::fs::write(dir.join("00_drift.golden"), "worldready\n").unwrap();
    std::fs::write(dir.join("zz_good.bv"), src).unwrap();
    let fixtures: Vec<String> = vec!["00_drift".to_string(), "zz_good".to_string()];
    let sweep = sweep_fixtures(&dir, &fixtures);
    assert!(
        sweep.failures.iter().any(|f| f.starts_with("00_drift")),
        "the drifted fixture must be reported: {}",
        sweep.failures.join("\n")
    );
    assert_eq!(
        sweep.ran, 2,
        "the good fixture must still run (no fail-fast)"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// One build+link+run pass over a sorted fixture list, collecting every
/// failure instead of stopping at the first (2026-12-07 BUGS #2).
struct Sweep {
    ran: usize,
    lib: usize,
    pinned: usize,
    failures: Vec<String>,
}

/// Result of building/linking/running one fixture in the parallel sweep.
/// `ran` is 1 for program-surface fixtures, 0 for library-surface.
/// `lib` is 1 for library-surface fixtures, 0 for program-surface.
/// `pinned` is 1 if a golden sidecar was checked, 0 otherwise.
/// Result of building/linking/running one fixture in the parallel sweep.
/// `ran` is 1 for program-surface fixtures that ran (regardless of golden drift),
/// 0 for library-surface or failed fixtures.
/// `lib` is 1 for library-surface fixtures, 0 for program-surface.
/// `pinned` is 1 if a golden sidecar was checked, 0 otherwise.
/// `error` is Some if the fixture failed (build/link/run/golden drift).
struct FixtureResult {
    ran: usize,
    lib: usize,
    pinned: usize,
    error: Option<String>,
}

/// Build + link + run one fixture, returning the result.
fn sweep_one_fixture(
    dir: &Path,
    name: &str,
    runtime: &std::sync::OnceLock<Result<tempfile::TempPath, String>>,
) -> FixtureResult {
    // 2026-12-13 (plan 2026-12-13-scratch-isolation): an unreadable fixture must
    // be a NAMED failure, not a panic. When this was `.unwrap()` a vanished file
    // (another run's cleanup, or a corpus deleted under a slow worker) panicked
    // the thread and `sweep_fixtures` could only report "thread panicked" — the
    // fixture's identity, which is the only actionable part, was lost.
    let src = match std::fs::read_to_string(dir.join(format!("{name}.bv"))) {
        Ok(src) => src,
        Err(e) => {
            return FixtureResult {
                ran: 0,
                lib: 0,
                pinned: 0,
                error: Some(format!("{name}: cannot read fixture: {e}")),
            };
        }
    };
    if is_library_surface(&src) {
        match try_build_library_in(dir, name) {
            Ok(_) => FixtureResult {
                ran: 0,
                lib: 1,
                pinned: 0,
                error: None,
            },
            Err(e) => FixtureResult {
                ran: 0,
                lib: 1,
                pinned: 0,
                error: Some(format!("{name}: {e}")),
            },
        }
    } else {
        // BOUND exercises the env lane (get_env_int!) where used.
        let output = runtime
            .get_or_init(sweep_runtime)
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|object| {
                try_build_link_run_profile_in(
                    dir,
                    name,
                    "corpus",
                    &[("BOUND", "5")],
                    LinkProfile::Sweep(object),
                )
            });
        match output {
            Ok(out) => {
                // F3 golden convention (2026-11-19): a fixture with a sidecar
                // <name>.golden must print exactly that stdout. The same
                // convention already exists in load_prerequisites/tier2;
                // this wires it into the daily-use tier1 harness so "must
                // not crash" can be upgraded to "must print this" by adding
                // one file.
                let golden = dir.join(format!("{name}.golden"));
                if let Ok(expect) = std::fs::read_to_string(&golden) {
                    // 2026-12-08 (G1): normalize exactly one trailing newline
                    // on BOTH sides. The sidecars were captured from the raw
                    // run stdout (which the fixture printed with a final
                    // newline), and `out` is the same raw stdout. Stripping
                    // the trailing newline from both sides makes the comparison
                    // robust to whether the fixture ends with a newline. A
                    // mid-stream newline difference still fails.
                    let expect = expect.strip_suffix('\n').unwrap_or(&expect).to_string();
                    let out = out.strip_suffix('\n').unwrap_or(&out).to_string();
                    if out != expect {
                        FixtureResult {
                            ran: 1,
                            lib: 0,
                            pinned: 1,
                            error: Some(format!(
                                "{name}: stdout drifted from {} (got {:?})",
                                golden.display(),
                                out
                            )),
                        }
                    } else {
                        FixtureResult {
                            ran: 1,
                            lib: 0,
                            pinned: 1,
                            error: None,
                        }
                    }
                } else {
                    FixtureResult {
                        ran: 1,
                        lib: 0,
                        pinned: 0,
                        error: None,
                    }
                }
            }
            Err(e) => FixtureResult {
                ran: 0,
                lib: 0,
                pinned: 0,
                error: Some(format!("{name}: {e}")),
            },
        }
    }
}

/// One build+link+run pass over a sorted fixture list, collecting every
/// failure instead of stopping at the first (2026-12-07 BUGS #2).
/// 2026-12-13: parallelized with std::thread::scope for ~5x speedup on 8 CPUs;
/// now bounded to `BRIEV_SWEEP_JOBS` workers (default 4, capped at available
/// parallelism) instead of spawning one thread per fixture.
fn sweep_fixtures(dir: &std::path::Path, fixtures: &[String]) -> Sweep {
    let mut ran = 0;
    let mut lib = 0;
    let mut pinned = 0;
    let mut failures: Vec<String> = Vec::new();
    let jobs = bounded::configured_jobs("BRIEV_SWEEP_JOBS", 4);
    let runtime = std::sync::OnceLock::new();
    let results = bounded::ordered_map(fixtures, jobs, |name| {
        sweep_one_fixture(dir, name.as_str(), &runtime)
    });

    for (name, result) in fixtures.iter().zip(results) {
        match result {
            Ok(result) => {
                ran += result.ran;
                lib += result.lib;
                pinned += result.pinned;
                if let Some(e) = result.error {
                    failures.push(e);
                }
            }
            Err(()) => failures.push(format!("{name}: worker panicked")),
        }
    }

    Sweep {
        ran,
        lib,
        pinned,
        failures,
    }
}

/// `resolve_jobs` applies defaults and caps parsed values.
#[test]
fn resolve_jobs_applies_defaults_and_cap() {
    assert_eq!(bounded::resolve_jobs(None, 4, 8), 4);
    assert_eq!(bounded::resolve_jobs(None, 4, 2), 2);
    assert_eq!(bounded::resolve_jobs(Some(""), 4, 8), 4);
    assert_eq!(bounded::resolve_jobs(Some("nope"), 4, 8), 4);
    assert_eq!(bounded::resolve_jobs(Some("0"), 4, 8), 4);
    assert_eq!(bounded::resolve_jobs(Some(" 3 "), 4, 8), 3);
    assert_eq!(bounded::resolve_jobs(Some("64"), 1, 8), 8);
    assert_eq!(bounded::resolve_jobs(Some("2"), 4, 0), 1);
}

/// A bounded parallel sweep must cap concurrent work, preserve input order,
/// and report a panicking item by name while keeping every other result.
#[test]
fn bounded_sweep_preserves_order_and_names_panics() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let names = ["first", "panics", "third", "fourth", "fifth"];
    let active = AtomicUsize::new(0);
    let peak = AtomicUsize::new(0);
    let results = bounded::ordered_map(&names, 2, |name| {
        let now = active.fetch_add(1, Ordering::SeqCst) + 1;
        peak.fetch_max(now, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(20));
        active.fetch_sub(1, Ordering::SeqCst);
        if *name == "panics" {
            panic!("synthetic worker panic");
        }
        (*name).to_string()
    });

    assert!(
        peak.load(Ordering::SeqCst) <= 2,
        "worker count exceeded the bound: {}",
        peak.load(Ordering::SeqCst)
    );
    assert_eq!(results.len(), names.len());
    let mut successes = Vec::new();
    let mut failures = Vec::new();
    for (name, result) in names.iter().zip(results) {
        match result {
            Ok(value) => successes.push((*name, value)),
            Err(()) => failures.push(format!("{}: worker panicked", *name)),
        }
    }
    assert_eq!(
        successes,
        vec![
            ("first", "first".to_string()),
            ("third", "third".to_string()),
            ("fourth", "fourth".to_string()),
            ("fifth", "fifth".to_string())
        ]
    );
    assert_eq!(failures, vec!["panics: worker panicked".to_string()]);
}

/// 2026-12-07 (BUGS #2): the sweep must report EVERY failing fixture, not
/// stop at the first. A synthetic dir with one broken fixture placed
/// BEFORE a good one alphabetically proves it: under the old fail-fast
/// harness the good fixture never ran and only the first failure surfaced.
#[test]
fn tier1_corpus_reports_all_failures() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    // Under the repo target/ so the fixture's stdlib imports resolve the
    // same way as the real corpus (a /tmp fixture finds no project root).
    let dir = scratch_dir("dirs/collect");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // "00_broken" sorts first; an unparseable line fails the build.
    std::fs::write(dir.join("00_broken.bv"), "this is not Briev syntax @@@\n").unwrap();
    // "zz_good" sorts last; a minimal passing program.
    let good =
        std::fs::read_to_string(Path::new(PROJECT_ROOT).join("tests/tier1/daily_use_smoke.bv"))
            .unwrap();
    std::fs::write(dir.join("zz_good.bv"), good).unwrap();
    let fixtures: Vec<String> = vec!["00_broken".to_string(), "zz_good".to_string()];
    let sweep = sweep_fixtures(&dir, &fixtures);
    assert_eq!(
        sweep.failures.len(),
        1,
        "exactly the broken fixture must be reported, good one still ran: {}",
        sweep.failures.join("\n")
    );
    assert!(
        sweep.failures[0].starts_with("00_broken"),
        "the early failure must be the one reported: {}",
        sweep.failures[0]
    );
    assert_eq!(
        sweep.ran, 1,
        "the later fixture must still run (no fail-fast)"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 2026-12-13 (plan 2026-12-13-scratch-isolation, invariant 1): the scratch root
/// is a fact about THIS process.
///
/// The gate exists because the root used to be a constant
/// (`target/briev_daily_use_smoke`), so two gate runs on one checkout deleted
/// each other's artefacts mid-sweep. What is checkable from inside one process is
/// the shape of the path: it names the pid and it lives under `target/` (the
/// compiler resolves `lib/std` from the fixture's project root, so it cannot
/// escape the repo). The cross-process half of the property is pinned by
/// `tests/scratch_path_isolation.rs`, which fails if a fixed literal reappears
/// anywhere in `tests/`.
#[test]
fn scratch_root_is_private_to_this_process() {
    let root = scratch_root();
    let root_str = root.to_string_lossy().to_string();
    assert!(
        root_str.contains(&std::process::id().to_string()),
        "the scratch root must name the process id, got {root_str}"
    );
    assert!(
        root.starts_with(Path::new(PROJECT_ROOT).join("target")),
        "the scratch root must stay under target/ (stdlib resolution), got {root_str}"
    );
    // Two roles under one root are distinct siblings — this is what lets the
    // builder and the artifact-inspection assertions agree on a path without two
    // fixtures sharing one directory.
    assert_ne!(scratch_dir("a"), scratch_dir("b"));
    assert_eq!(scratch_dir("a").parent(), Some(root));
}

/// 2026-12-13 (invariant 3): a fixture that vanishes between listing and sweep is
/// reported BY NAME, and its neighbour still runs.
///
/// Before this change `sweep_one_fixture` unwrapped the read: the worker panicked
/// and `sweep_fixtures` recorded the anonymous "thread panicked", losing the one
/// piece of information that identifies the problem. The positive floor matters:
/// the surviving fixture must still run, so the test cannot pass by the sweep
/// having done nothing.
#[test]
fn missing_fixture_is_reported_by_name() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let dir = scratch_dir("dirs/missing");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let good =
        std::fs::read_to_string(Path::new(PROJECT_ROOT).join("tests/tier1/daily_use_smoke.bv"))
            .unwrap();
    std::fs::write(dir.join("zz_good.bv"), &good).unwrap();
    // Listed but never written: the reader must report it, not panic.
    let fixtures: Vec<String> = vec!["00_vanished".to_string(), "zz_good".to_string()];
    let sweep = sweep_fixtures(&dir, &fixtures);
    assert_eq!(sweep.failures.len(), 1, "{}", sweep.failures.join("\n"));
    assert!(
        sweep.failures[0].contains("00_vanished"),
        "the failure must name the vanished fixture: {}",
        sweep.failures[0]
    );
    assert!(
        !sweep.failures[0].contains("thread panicked"),
        "a missing file is a failure, not a panic: {}",
        sweep.failures[0]
    );
    assert_eq!(sweep.ran, 1, "the surviving fixture must still run");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 2026-12-13 (invariant 2): two sweeps running at the same time in two distinct
/// roots both see every fixture.
///
/// This is the concurrency shape the gate now relies on: the corpus sweep uses a
/// bounded worker pool (originally one thread per fixture), and a gate run may
/// overlap another gate run. Distinct roots
/// per process make the two independent; this test proves the worker/join path
/// itself has no shared state that a second concurrent sweep would corrupt.
#[test]
fn two_concurrent_sweeps_both_see_every_fixture() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let good =
        std::fs::read_to_string(Path::new(PROJECT_ROOT).join("tests/tier1/daily_use_smoke.bv"))
            .unwrap();
    let mut dirs = Vec::new();
    for role in ["dirs/conc-a", "dirs/conc-b"] {
        let dir = scratch_dir(role);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("aa_one.bv"), &good).unwrap();
        std::fs::write(dir.join("zz_two.bv"), &good).unwrap();
        dirs.push(dir);
    }
    let fixtures: Vec<String> = vec!["aa_one".to_string(), "zz_two".to_string()];
    let results: Vec<Sweep> = std::thread::scope(|scope| {
        let (a, b) = (&dirs[0], &dirs[1]);
        let (fx, fy) = (fixtures.clone(), fixtures.clone());
        let ha = scope.spawn(move || sweep_fixtures(a, &fx));
        let hb = scope.spawn(move || sweep_fixtures(b, &fy));
        vec![ha.join().expect("sweep a"), hb.join().expect("sweep b")]
    });
    for (i, sweep) in results.iter().enumerate() {
        assert_eq!(
            sweep.ran, 2,
            "sweep {i} must see both fixtures, failures: {:?}",
            sweep.failures
        );
        assert!(sweep.failures.is_empty(), "sweep {i}: {:?}", sweep.failures);
    }
    for dir in &dirs {
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn daily_use_smoke_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    // __print_str("world") (no newline) + println!("ready") — the flagship
    // exercises string ops, Stack inserts, env, arithmetic, when+println.
    let out = build_link_run("daily_use_smoke", "golden", &[("BOUND", "5")]);
    assert_eq!(
        out, "worldready\n",
        "flagship golden stdout drifted: {out:?}"
    );
}

/// 2026-10-13 (trait-system branch, SPEC §8.6): static trait-constrained
/// generics, end to end through the monomorphizing backend. The fixture runs
/// all three resolution forms — a `<T: Counter>` generic, a trait default
/// called as a method, and the same default called as a free function — each
/// a tally of `bump_twice(_, 5)` = 10, summed = 30. Pins the printed result so
/// a codegen regression in trait-generic monomorphization is caught in CI.
/// 2026-10-19 (PR #23 pin): a module-level `const Name: String = "lit";`
/// was emitted as `@Name = constant ptr null` — every read dereferenced null
/// and segfaulted. The fix interns the literal into the @str.N table. The
/// fixture concats two const Strings and compares one against a literal, so
/// the golden output proves both reads dereference real storage.
#[test]
fn const_string_global_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    // NOTE: this pin covers #23's const-global READ path only. String CONCAT
    // at -O2 is a separate, pre-existing miscompile (BUGS.md 2026-10-20) —
    // exercising it here would mask #23's verdict behind that bug.
    let out = build_link_run("const_string_global", "golden", &[]);
    assert_eq!(
        out, "hello worldhello!",
        "const String global stdout drifted: {out:?}"
    );
}

/// 2026-10-20 (BUGS.md "string concat miscompiles at -O2/-O3"): REGRESSION
/// GATE for the fixed bug. Any String concat was EMPTY under the pipeline
/// flags (-O2/-O3; -O0 correct): defns reaching a syscall through a callee
/// (`print_str` -> `write_all` -> `SysCall#`) were emitted argmemonly, so
/// LLVM deleted the buffer-filling stores. Fixed by making
/// `definition_touches_raw_memory` transitive (ctx.defn_touches_raw_memory).
#[test]
fn string_concat_at_o2_is_correct() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("string_concat_probe", "concat", &[]);
    assert_eq!(out, "abcd|abcd", "string concat at -O2: {out:?}");
}

/// 2026-10-20 (PR #26 reconciliation): canonical net-stack answers through
/// the compiled pipeline — Base64, the RFC 6455 accept key (SHA-1 + Base64),
/// incremental HTTP parse, and the websocket conveniences over the unified
/// codec. Base64 is compiled-path only (interpreter callable-txn gap).
/// 2026-10-20 (workstream C): pooled object globals — runtime initializer
/// seeding, per-instance pool rows, and boxed argument passing.
#[test]
fn obj_globals_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("obj_globals", "golden", &[]);
    assert_eq!(out, "3|8|9|1|4", "pooled object globals drifted: {out:?}");
}

#[test]
fn nested_enum_payload_match_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("nested_enum_payload_match", "golden", &[]);
    assert_eq!(out, "1|2|8", "nested enum payload layout drifted: {out:?}");
}

#[test]
fn string_match_cleanup_phi_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("string_match_cleanup_phi", "golden", &[]);
    assert_eq!(out, "x|", "match cleanup phi drifted: {out:?}");
}

#[test]
fn json_empty_object_lookup_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("json_empty_object_lookup", "golden", &[]);
    assert_eq!(out, "missing|", "empty-object lookup drifted: {out:?}");
}

#[test]
fn net_stack_helpers_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("net_stack_helpers", "golden", &[]);
    assert_eq!(
        out, "aGVsbG8=|s3pPLMBiTxaQ9kYGzzhZRbK+xOo=|OK",
        "net-stack helper golden drifted: {out:?}"
    );
}

/// P0 regression: an object literal field aliases its parent's lifetime.
/// `HttpRequest` is nested in a returned `HttpParse`; D5b must not place the
/// child in a function-frame image after the parent crosses the return edge.
#[test]
fn net_stack_helpers_asan_stack_lifetime() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run_profile(
        "net_stack_helpers",
        "asan",
        &[("ASAN_OPTIONS", "detect_stack_use_after_return=1")],
        LinkProfile::Asan,
    );
    assert_eq!(
        out, "aGVsbG8=|s3pPLMBiTxaQ9kYGzzhZRbK+xOo=|OK",
        "net-stack ASan lifetime run drifted: {out:?}"
    );
}

/// Proof 3 condition 2 (2026-11-03): a tuple element that is an enum is stored
/// as a handle in the heap tuple image. The tuple escapes into a list and later
/// firings read it, so the element must own its image; otherwise the handle
/// points at the producing frame. `churn` reuses that stack region. Without the
/// owning fix this SEGVs at -O0 -fno-inline under ASan.
#[test]
fn enum_tuple_escape_asan_no_inline() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run_profile(
        "enum_tuple_escape",
        "asan_noinline",
        &[("ASAN_OPTIONS", "detect_stack_use_after_return=1")],
        LinkProfile::AsanNoInline,
    );
    assert_eq!(
        out, "tuple_enum=true\n",
        "tuple-enum escape drifted: {out:?}"
    );
}

/// Arena enablement (2026-11-03): a folded loop with `Alloc#` must select the
/// bump arena (not @malloc) and sum correctly. Guards the two-pass id
/// clobbering, the inlined-main arena lifecycle (lazy init), and mmap-aware
/// teardown (no @free on the mmap mapping, and no brk — issue #221).
#[test]
fn arena_folded_loop_uses_arena() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("arena_folded_loop", "arena", &[]);
    assert_eq!(out, "499500\n", "arena sum drifted: {out:?}");
    let out_dir = scratch_dir("tests-tier1/arena_folded_loop__arena");
    let ir =
        std::fs::read_to_string(out_dir.join("arena_folded_loop.ll")).expect("read emitted IR");
    assert!(
        ir.contains("aacheck_"),
        "default Alloc# did not select the bump arena"
    );
    let main = function_text(&ir, "@main(");
    assert!(
        !main.contains("call void @free"),
        "mmap-backed arena must not be @free'd in the arena-owning function:\n{main}"
    );
    assert!(
        !ir.contains("(i64 12, i64"),
        "hosted arena must not move the program break with brk (issue #221):\n{ir}"
    );
}

/// Arena scope-lifetime reset (2026-11-03): the safe body resets the arena at
/// the iteration boundary (`emit_arena_reset` → `arbp` register); the
/// live-across-iteration body must NOT (the pointer escapes to an outer
/// state variable), and must still produce the correct sum via the
/// grow-preserving path.
#[test]
fn arena_scope_reset_gate() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let b = [("BOUND", "5000001")];
    let safe_out = build_link_run("arena_scope_reset", "safe", &b);
    assert_eq!(
        safe_out, "12499997500000\n",
        "safe arena sum drifted: {safe_out:?}"
    );
    let rejected_out = build_link_run("arena_scope_reset_rejected", "rejected", &b);
    assert_eq!(
        rejected_out, "12499997500000\n",
        "rejected-path sum drifted: {rejected_out:?}"
    );
    // The builder writes under the corpus SCOPE (`tests-tier1`), so the reader
    // must name the same scope — the two are one path expression, split in two.
    let dir = |name: &str, slot: &str| {
        scratch_dir(&format!("tests-tier1/{name}__{slot}")).join(format!("{name}.ll"))
    };
    let safe_ir = std::fs::read_to_string(dir("arena_scope_reset", "safe")).expect("safe ir");
    assert!(
        safe_ir.contains("arbp"),
        "safe loop must emit an arena scope reset"
    );
    let rej_ir =
        std::fs::read_to_string(dir("arena_scope_reset_rejected", "rejected")).expect("rej ir");
    assert!(
        !rej_ir.contains("arbp"),
        "escaping allocation must NOT get an arena scope reset"
    );
}

/// Arena Free# through a cast (2026-11-03): `Free#(a as Ptr<T>)` on an arena-
/// backed Alloc# must be a no-op (no @free on a brk pointer). The cast emits a
/// new register, so the allocation strategy must be propagated through it.
#[test]
fn arena_free_through_cast_is_noop() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("arena_free_cast", "freecast", &[]);
    assert_eq!(out, "7", "arena_free_cast output drifted: {out:?}");
    let out_dir = scratch_dir("tests-tier1/arena_free_cast__freecast");
    let ir = std::fs::read_to_string(out_dir.join("arena_free_cast.ll")).expect("read emitted IR");
    let main = function_text(&ir, "@main(");
    assert!(
        !main.contains("call void @free"),
        "Free# on an arena allocation must not emit @free in the arena function:\n{main}"
    );
}

/// P0 regression: generated/macro-expanded foreach bindings must keep their
/// alloca in the loop preheader, never in a conditional body. The fixture's
/// HashMap probe previously produced invalid dominance IR here.
#[test]
fn generated_foreach_binding_keeps_entry_slot() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("test_hashmap_rehash", "foreach-dominance", &[]);
    assert!(
        out.contains("10") && out.contains("80"),
        "hashmap rehash output missing expected values: {out:?}"
    );
}

/// P3 regression: a tuple element aliases the tuple lifetime. The object
/// child must stay heap-backed across the return edge.
#[test]
fn tuple_object_alias_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("tuple_object_alias", "golden", &[]);
    assert_eq!(out, "41\n42\n", "tuple object lifetime drifted: {out:?}");
}

/// 2026-10-20 (pointer provenance): a raw `Ptr<T>` read in one defn and a/// 2026-10-20 (pointer provenance): a raw `Ptr<T>` read in one defn and a
/// write in a sibling defn must not be reordered by LTO. The first iteration
/// reads the zero slot; every later iteration reads the previous store. This
/// pins the behavioral side of the #13 effect-summary fix; #8 on either defn
/// is exactly the attribute lie that lets LTO hoist the read.
/// 2026-10-20 (Fixture 4, stdlib campaign): the TCP-subset FSM exercises
/// closed enums, exhaustive nested matches, and Result-returning illegal
/// edges. The integer-code boundary keeps the fixture on the stable import
/// surface; the enum/match machinery lives in `lib/std/fsm.bv`.
/// 2026-10-20 (Fixture 3, stdlib campaign): Arena is an obj so the bump
/// offset survives the call. Pins reference semantics, 8-byte bump deltas,
/// 16-byte alignment padding, and reset.
/// 2026-10-20 (Fixture 2, stdlib campaign): SPSC ring with monotonic indices,
/// power-of-two masking, release/acquire atomics. The reactor is
/// single-threaded here, so this pins the atomic lowering and ring discipline,
/// not a cross-thread race.
/// 2026-10-20 (P1-1): an obj Ptr-typed field must round-trip the handle
/// through the ptr slot. This is the Arena shape, restored to an honest
/// `Ptr<Bit<8>>` field instead of `Int`.
/// 2026-10-20 (P1-2): a `plain let` Ptr global stores/loads the i64 handle,
/// then the raw index path recovers the pointer. Previously the global was
/// declared `ptr` and loaded `ptr` into i64 consumers.
#[test]
fn plain_ptr_smoke_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("plain_ptr_smoke", "golden", &[]);
    assert_eq!(out, "7", "plain Ptr global round-trip drifted: {out:?}");
}

#[test]
fn ptr_field_smoke_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("ptr_field_smoke", "golden", &[]);
    assert_eq!(out, "7", "obj Ptr-field round-trip drifted: {out:?}");
}

#[test]
fn spsc_smoke_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("spsc_smoke", "golden", &[]);
    assert_eq!(out, "7|21|7|0|1", "SPSC ring golden drifted: {out:?}");
}

#[test]
fn arena_smoke_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("arena_smoke", "golden", &[]);
    assert_eq!(
        out, "16|8|24|16|0",
        "arena bump/alignment/reset golden drifted: {out:?}"
    );
}

/// 2026-10-20 (P1-3): a named import of an enum type plus a qualified
/// payload constructor (`Result.Ok(7)`) must lower to the constructor call.
#[test]
fn local_enum_smoke_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("local_enum_smoke", "golden", &[]);
    assert_eq!(out, "42\n", "local enum constructor/match drifted: {out:?}");
}

#[test]
fn enum_import_smoke_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("enum_import_smoke", "golden", &[]);
    assert_eq!(out, "7", "named enum import/constructor drifted: {out:?}");
}

#[test]
fn fsm_smoke_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("fsm_smoke", "golden", &[]);
    assert_eq!(
        out, "0|1|3|4|5|6|10|1",
        "FSM transition golden drifted: {out:?}"
    );
}

#[test]
fn ptr_crossdefn_probe_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("ptr_crossdefn_probe", "golden", &[("BOUND", "8")]);
    assert_eq!(
        out, "7\n",
        "cross-defn raw-pointer read/write drifted: {out:?}"
    );
}

#[test]
fn trait_generics_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("trait_generics_smoke", "golden", &[]);
    assert_eq!(out, "30", "trait-generics golden stdout drifted: {out:?}");
}

/// 2026-10-15 (fullstack-webapp net stack, design D): the ByteSink trait end
/// to end. lib/std/net/bytes.bv shares its derived network-byte-order writers
/// (put_u16_be/put_cstr) as trait DEFAULTS over required primitives (put_u8/
/// put_bytes), implemented by a FIXED ByteBuf and a GROWING GrowBuf. A single
/// `write_tagged<S: ByteSink>` writes a u16-BE tag 0x1234 (18, 52) then a
/// NUL-terminated "Hi" (72, 105, 0) into BOTH sinks and reads the bytes back —
/// the GrowBuf starting at cap 2 so the 5-byte frame forces a mid-write
/// realloc. Both sinks yield identical bytes, so the digit-by-digit print is
/// "18527210501852721050". Pins that trait-default monomorphization onto a
/// stateful growing buffer (reached through a generic) stays correct — a codegen
/// regression in the member liveness or type-dependent needs-state paths is
/// caught in CI.
#[test]
fn rating_population_gate_golden_output() {
    let out = build_link_run("rating_population_gate", "golden", &[]);
    assert_eq!(
        out, "rating_population=true\n",
        "rating population golden drifted: {out:?}"
    );
}

#[test]
fn pg_buffer_gate_golden_output() {
    let out = build_link_run("pg_buffer_gate", "golden", &[]);
    assert_eq!(
        out, "pg_received_prefix=true\n",
        "PG receive-buffer golden drifted: {out:?}"
    );
}

#[test]
fn enum_aggregate_lifetime_golden_output() {
    let out = build_link_run("enum_aggregate_lifetime", "golden", &[]);
    assert_eq!(
        out, "aggregate_result_lifetime=true\n",
        "aggregate lifetime golden drifted: {out:?}"
    );
}

#[test]
fn enum_local_return_golden_output() {
    let out = build_link_run("enum_local_return", "golden", &[]);
    assert_eq!(
        out, "local_result_lifetime=true\n",
        "local enum lifetime golden drifted: {out:?}"
    );
}

#[test]
fn result_object_gate_golden_output() {
    let out = build_link_run("result_object_gate", "golden", &[]);
    assert_eq!(
        out, "object_unwraps=true\n",
        "Result object unwrap golden drifted: {out:?}"
    );
}

/// 2026-11-02 (stability Phase 2): the deferred generic-callable-txn gate.
/// Two distinct object lists concatenate through `iter_chain<T>`, whose
/// callable txn `iter_chain_loop<T>` must keep each list's element type.
/// A partial specialization port previously made `Count#` see Int; this
/// concrete multi-struct gate pins the working path.
#[test]
fn iter_chain_multi_struct_golden_output() {
    let out = build_link_run("iter_chain_multi", "iter_chain_multi", &[]);
    assert_eq!(out, "4\n2\n", "multi-struct iter_chain output");
}

#[test]
fn collection_rebind_gate_golden_output() {
    let out = build_link_run("collection_rebind_gate", "golden", &[]);
    assert_eq!(
        out, "collection_rebind_and_explicit_push=true\n",
        "collection rebind golden drifted: {out:?}"
    );
}

#[test]
fn json_parse_gate_golden_output() {
    let out = build_link_run("json_parse_gate", "golden", &[]);
    assert_eq!(
        out, "json_literals=true containers=true strings=true numbers=true progress=true\n",
        "strict JSON parse golden drifted: {out:?}"
    );
}

#[test]
fn json_stringify_gate_golden_output() {
    let out = build_link_run("json_stringify_gate", "golden", &[]);
    assert_eq!(
        out, "json_encode_all_variants=true unicode_control_roundtrip=true\n",
        "JSON stringify golden drifted: {out:?}"
    );
}

#[test]
fn matrix_primitives_golden_output() {
    let out = build_link_run("matrix_primitives_smoke", "golden", &[]);
    assert_eq!(
        out, "matrix_vector_intvec=true\n",
        "matrix primitive golden drifted: {out:?}"
    );
}

#[test]
fn byte_sink_trait_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("byte_sink_trait_smoke", "golden", &[]);
    assert_eq!(
        out, "18527210501852721050",
        "ByteSink trait golden stdout drifted: {out:?}"
    );
}

/// 2026-10-18 (fullstack-webapp net stack, L2): the pure-Briev TCP transport
/// (lib/std/net/socket.bv — raw syscalls, no libc) end to end over loopback:
/// bind+listen (SO_REUSEADDR) → connect → accept → send one byte through the
/// MSG_NOSIGNAL partial-transfer loop → recv → close. Golden = five ok-flags
/// (bind_listen, connect, accept, send, recv), the received byte (65 = 'A'),
/// then the whole-trip verdict: "11111651". Pins the client AND server paths
/// the Postgres client (L3) and HTTP server (L4) will sit on; a codegen
/// regression in the syscall wrapper, the sockaddr_in byte layout, or the
/// send/recv loops is caught in CI instead of as a hung connection.
#[test]
fn socket_loopback_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("socket_loopback_smoke", "golden", &[]);
    assert_eq!(
        out, "11111651",
        "socket loopback golden stdout drifted: {out:?}"
    );
}

/// 2026-11-10 (kiosk native program W1): Unix-domain sockets
/// (sock_unix / sock_bind_listen_unix / sock_connect_unix + stale-path unlink)
/// end to end in one process. Golden matches the TCP loopback: five ok-flags,
/// the received byte, and the whole-trip verdict ("11111651").
/// 2026-11-10 (kiosk S1): an expression-bodied defn returning a String from
/// a match must return the merged arm value, not null. Regression for the
/// backend fallthrough that hardcoded `ret ptr null`.
#[test]
fn expr_body_match_string_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("expr_body_match_string", "golden", &[]);
    assert_eq!(
        out, "{\"a\":1}{\"b\":1}",
        "expression-body match String golden drifted: {out:?}"
    );
}

/// 2026-11-10 (kiosk W1): contains() must find a match before the end.
/// Golden: 1 1 1 0 0 1.
#[test]
fn contains_match_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("contains_match_smoke", "golden", &[]);
    assert_eq!(out, "111001", "contains match golden drifted: {out:?}");
}

/// 2026-11-10 (kiosk W1): byte/char consistency in search + case fold over a
/// UTF-8 string. Golden: length, contains, find index, contains, starts, ends
/// -> "118111".
#[test]
fn unicode_search_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("unicode_search_smoke", "golden", &[]);
    assert_eq!(out, "118111", "unicode search golden drifted: {out:?}");
}

#[test]
fn unix_socket_loopback_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("unix_socket_loopback_smoke", "golden", &[]);
    assert_eq!(
        out, "11111651",
        "unix socket loopback golden stdout drifted: {out:?}"
    );
}

/// 2026-11-13 (stdlib constants): the shared named-constants module must keep
/// its values through the compiled pipeline. Each limit is asserted against
/// the literal it names in the fixture; golden stdout pins the mismatch count
/// at 0. The fixture's defn contracts name U8_MAX, so the run also proves the
/// proof engine folds imported constants.
#[test]
fn constants_gate_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("constants_gate", "golden", &[]);
    assert_eq!(out, "0", "constants gate reported mismatches: {out:?}");
}

/// 2026-11-17 (accel-surface survey): REGRESSION GATE for the silent CPU lane.
///
/// An `accel` keyword is a declaration that the work belongs on the device. The
/// compiler used to drop such a body onto the CPU lane with no diagnostic
/// whenever the analyser declined it — seven corpus programs sat in that state,
/// six of them the Intel G0 gate fixtures (whose gate masked it by passing
/// `--accel=force`), so their "GPU" numbers were CPU numbers. The invariant this
/// test pins is *never silent*: either the kernel is emitted, or the author is
/// told which node was not delivered and why, and `--deny-accel-cpu-fallback`
/// refuses to build.
#[test]
fn accel_declaration_is_never_dropped_silently() {
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let out_dir = scratch_dir("tests-tier1/accel_lane_report__gate");
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).unwrap();
    let fixture = Path::new(PROJECT_ROOT).join("tests/tier1/accel_lane_report.bv");

    let build = |deny: bool| {
        let mut cmd = Command::new(brievc);
        cmd.args([
            "build",
            &fixture.to_string_lossy(),
            "--stdlib-path",
            &format!("{PROJECT_ROOT}/lib/std"),
            "--out",
            &out_dir.to_string_lossy(),
        ]);
        if deny {
            cmd.arg("--deny-accel-cpu-fallback");
        }
        cmd.output().expect("spawn brievc build")
    };

    // Default: the build succeeds and names the undelivered node.
    let ok = build(false);
    let err = String::from_utf8_lossy(&ok.stderr).to_string();
    let kernel_emitted = std::fs::read_dir(&out_dir)
        .map(|d| {
            d.filter_map(|e| e.ok())
                .any(|e| e.path().extension().map(|x| x == "ll").unwrap_or(false))
        })
        .unwrap_or(false);
    if kernel_emitted && err.contains("@briev_kernel_rowsum = private constant [0 x i8]") {
        panic!("a zero-length kernel blob must never be reported as delivered");
    }
    let reported = err.contains("accel node 'rowsum'")
        && err.contains("will run on the CPU lane")
        && err.contains("why:")
        && err.contains("fix:");
    let delivered = err.contains("kernel 'rowsum' compiled");
    assert!(
        reported || delivered,
        "the accel declaration was dropped in silence (no diagnostic, no device report):\n{err}"
    );

    // Deny: an undelivered declaration is a hard error, an error code, not prose.
    if reported {
        let denied = build(true);
        assert!(
            !denied.status.success(),
            "--deny-accel-cpu-fallback must fail when a declared accel node is undelivered"
        );
        let derr = String::from_utf8_lossy(&denied.stderr).to_string();
        assert!(
            derr.contains("error: accel node 'rowsum'"),
            "the denial must name the node with error severity:\n{derr}"
        );
    }
}

/// 2026-11-17 (BUGS.md f16 store): REGRESSION GATE — a `Float16` store narrows.
///
/// `a[i] = 1.0 as Float16` emitted `store half %t, ptr %p` with `%t` a `float`
/// register, so the module did not link at all; and a carried `Float16` emitted
/// `add half 0, %v` (an integer zero in floating arithmetic). Both came from
/// NAME-testing float types instead of width-testing them: the cast emitter's
/// width branch listed only `float`/`double`, and four backedge copy sites
/// hard-coded `add {ty} 0, %v`. The fixture prints 150 and 15 through the float
/// protocol (`1.5` is exact in binary16), so a wrong narrowing shows as a
/// different integer rather than as silence.
#[test]
fn float16_stores_narrow_instead_of_aliasing() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("float16_roundtrip", "f16", &[]);
    assert_eq!(
        out, "15015",
        "Float16 must round-trip 1.5 exactly (150 then 15): {out:?}"
    );
    let ir = std::fs::read_to_string(
        scratch_dir("tests-tier1/float16_roundtrip__f16").join("float16_roundtrip.ll"),
    )
    .expect("read emitted IR");
    assert!(
        ir.contains("fptrunc float") && ir.contains("to half"),
        "the Float→Float16 cast must narrow with fptrunc:\n{ir}"
    );
    assert!(
        !ir.contains(" add half 0,"),
        "an integer zero is not a half — the carried-copy must be fadd half <zero>:\n{ir}"
    );
}

/// 2026-11-18 (BUGS.md loop-carried Float): REGRESSION GATE — a composite's
/// `Float` local keeps its declared type through the loop-carried lowering.
///
/// The countable-body `Statement::Let` arm registered a local's type from its
/// INITIALISER, so `let acc_: Float = 0;` became an `i64` slot: every iteration
/// round-tripped the accumulator through an integer (`sitofp` → `fadd` → `fptosi`,
/// losing the fraction) and the loop backedge read an i64 into `fadd float` —
/// invalid IR that stopped this example from linking at all.
///
/// The gate builds the REAL reproducer (`examples/syntax/meta/defn-composite.bv`),
/// not a bespoke fixture: a smaller twin written during the investigation passed
/// both with and without the fix, so it would have been decoration.
#[test]
fn composite_float_accumulator_keeps_its_declared_type() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let out_dir = scratch_dir("tests-tier1/defn_composite__facc");
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).unwrap();
    let fixture = Path::new(PROJECT_ROOT).join("examples/syntax/meta/defn-composite.bv");

    // `--llvm` alone used to return 0 on this program; the verifier now rejects it.
    let build = Command::new(brievc)
        .args([
            "build",
            &fixture.to_string_lossy(),
            "--llvm",
            "--out",
            &out_dir.to_string_lossy(),
            "--stdlib-path",
            &format!("{PROJECT_ROOT}/lib/std"),
            "--config-dir",
            &format!("{PROJECT_ROOT}/config"),
        ])
        .env("BRIEV_HOME", PROJECT_ROOT)
        .output()
        .expect("spawn brievc build");
    assert!(
        build.status.success(),
        "defn-composite must produce valid IR:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let ir = std::fs::read_to_string(out_dir.join("defn-composite.ll")).expect("read emitted IR");
    // 2026-12-05 (C-intrinsic tier): match the CONVERSION INSTRUCTION, not the
    // substring — `declare i64 @llvm.fptosi.sat.i64.f32(float)` is a declaration
    // for a different intrinsic and does not truncate anything. The original
    // assertion passed only because no saturating declaration existed yet.
    assert!(
        !ir.contains(" = fptosi "),
        "the accumulator must not be truncated back to an integer every iteration:\n{ir}"
    );
    assert!(
        ir.contains("alloca float"),
        "the accumulator's slot must be float, not i64:\n{ir}"
    );
}

/// The `net/server_loop` lifecycle, end to end (2026-11-18, dogfooding
/// Knooppunt on Briev).
///
/// Boots `serve_listen` on a loopback port, drives ONE exchange from a client
/// socket in the same process (the accepted connection waits in the backlog, so
/// no threads are needed), and pins the fingerprint:
///   listener-ok, connect-ok, accept-ok, send-ok,
///   parse-status(1 = COMPLETE), method=="POST", path=="/v1/probe",
///   response-sent, client-saw-200, status digits "200"
/// → "1111111111200".
///
/// The second half of the same fixture is covered by running it twice: the
/// second run must rebind over TIME_WAIT (SO_REUSEADDR inside `serve_listen`),
/// so a regression in the socket setup shows up as a bind failure, not flakiness.
#[test]
fn server_loop_golden_output() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("server_loop_smoke", "golden", &[]);
    // 2026-11-20 (G12b close): the fixture grew an A/B section — the same
    // wire bytes read by the byte-at-a-time reader and by the chunked reader
    // over two live connections. The trailing `11true11111111200` is that
    // block: two connects, two accepts, two sends, then the seven field
    // comparisons (the last three comparing fast against slow) and the
    // response status digits.
    assert_eq!(
        out, "11111111111true11true11111111200",
        "server lifecycle golden drifted: {out:?}"
    );
}

/// 2026-11-19 (literal coercion ABI): a Decimal literal at a Float parameter.
///
/// The typechecker deliberately admits this (`try_coerce_via_parse` — the
/// same acceptance `let d: Float64 = -3.25` relies on), so the emitter must
/// keep the promise and convert: `sitofp i64 %lit to float` before the call.
/// Without the conversion the module carried `call float @f(i64 %lit)`
/// against `define float @f(float)` — the emitted-module check rejected it,
/// so programs using the accepted form could not run at all. The VALUE
/// assertion (7, not a bit-reinterpreted float) distinguishes a real
/// conversion from passing the integer bits through a float register.
#[test]
fn literal_int_at_float_param_converts_and_keeps_the_value() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("literal_float_coercion", "value", &[]);
    assert_eq!(
        out, "7",
        "fround(7) must convert to 7.0 and print 7: {out:?}"
    );
}

/// 2026-11-19 (bare term in a value-returning defn): the native path emitted
/// `ret void` inside `define i64 @probe` when a `when` guard ended in bare
/// `term;` — LLVM's own verifier rejected the module, so the program could not
/// build, while the interpreter ran it fine (TermReturn(None): the caller
/// receives an empty value and keeps running). The native path now returns the
/// typed zero, the convention the Rollback arm already established, so both
/// engines agree: probe(0) yields 0, probe(5) yields 5.
#[test]
fn bare_term_in_guard_of_value_defn_matches_the_interpreter() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let out = build_link_run("bare_term_value_defn", "parity", &[]);
    assert_eq!(
        out, "0,5",
        "guard `term;` returns empty, the other path returns 5: {out:?}"
    );
}
