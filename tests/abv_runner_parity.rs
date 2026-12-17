// ===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// ===----------------------------------------------------------------------===//

use std::path::Path;
use std::process::{Command, Output};

fn run_in(dir: &Path, args: &[&str]) -> Output {
    Command::new("timeout")
        .arg("45")
        .arg(env!("CARGO_BIN_EXE_brievc"))
        .args(args)
        .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
        .current_dir(dir)
        .output()
        .expect("run brievc")
}

fn staged_program(dir: &Path) {
    std::fs::write(
        dir.join("guarded.abv"),
        include_bytes!("fixtures/abv_guarded_dispatch.abv"),
    )
    .expect("stage GPU program");
}

fn successful(result: Output) -> String {
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).expect("UTF-8 output")
}

fn cuda_candidate(runner: &str) -> &str {
    runner
        .split_once("cuda_replay_candidate[] = {\n")
        .and_then(|(_, tail)| tail.split_once("};"))
        .expect("emitted CUDA recording candidate")
        .0
}

#[test]
fn native_element_atomic_reports_checked_addressing_requirement() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    std::fs::write(
        dir.join("element-atomic.bv"),
        r#"
let cells: Int[3];
async node start [beginprogram][true] {
    let old = AtomicAddAt#(cells, 1, 7);
    Print#(old);
    endprogram;
}
"#,
    )
    .unwrap();
    let output = run_in(dir, &["build", "element-atomic.bv", "--out", "."]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("AtomicAddAt#"), "{stderr}");
    assert!(stderr.contains("checked element addressing is unavailable"), "{stderr}");
    assert!(!dir.join("element-atomic.ll").exists());
}

#[test]
fn vulkan_byte_array_reports_missing_lane_support_before_emission() {
    let project = tempfile::tempdir().unwrap();
    let source = r#"
type UInt8: Int { spec Bits: 8; };
let i: Int = 0;
let input: UInt8[33];
let output: UInt8[33];
async node transfer [i < 33][i == 33] {
    output[i] = input[i];
    i = i + 1;
    term;
}
"#;
    let dir = project.path();
    std::fs::write(dir.join("byte-copy.abv"), source).unwrap();
    let output = run_in(dir, &["build", "byte-copy.abv", "--backend", "spirv"]);
    assert!(!output.status.success(), "byte copy reported success");
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("Vulkan SPIR-V") && error.contains("8-bit"), "{error}");
    assert!(error.contains("Widen device values to 32 or 64 bits"), "{error}");
    assert!(!dir.join("byte-copy.spv").exists());
    assert!(!dir.join("byte-copy_runner.c").exists());
}

#[test]
fn colliding_writers_report_the_kernel_eligibility_reason() {
    let project = tempfile::tempdir().unwrap();
    let source = r#"
let i: Int = 0;
let y: Int[64];
async node colliding_writes [i < 8][i == 8] {
    y[i] = 1;
    y[i + 1] = 2;
    i = i + 1;
    term;
}
"#;
    let other_kernel = r#"
let j: Int = 0;
let z: Int[64];
async node write_columns [j < 64][j == 64] {
    z[j] = j + 1;
    j = j + 1;
    term;
}
"#;
    for program in [source.to_owned(), format!("{source}{other_kernel}")] {
        std::fs::write(project.path().join("rejected.abv"), program).unwrap();
        let output = run_in(
            project.path(),
            &["build", "rejected.abv", "--backend", "spirv"],
        );
        assert!(!output.status.success());
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        assert!(
            diagnostic.contains("node 'colliding_writes' is not GPU-eligible"),
            "{diagnostic}"
        );
        assert!(
            diagnostic.contains("cross-work-item array write: 'y[i]'"),
            "{diagnostic}"
        );
        assert!(
            diagnostic.contains("can alias across work items"),
            "{diagnostic}"
        );
        assert!(
            !diagnostic.contains("cannot express this host statement"),
            "{diagnostic}"
        );
    }
}

#[test]
fn guarded_projection_is_gpu_eligible_and_validates() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    let source = r#"
let i: Int = 0;
let x: Float[1024];
let y: Float[32];
async node write_rows [i < 1024][i == 1024] {
    let row: Int = i >> 5;
    let lane: Int = i & 31;
    when lane == 0 { y[row] = x[i]; }
    i = i + 1;
    term;
}
"#;
    std::fs::write(dir.join("guarded.abv"), source).unwrap();
    successful(run_in(dir, &["build", "guarded.abv", "--backend", "spirv"]));
    let image = dir.join("guarded.spv");
    assert!(image.is_file(), "guarded projection must emit SPIR-V");
    if let Ok(validation) = Command::new("spirv-val")
        .args(["--target-env", "vulkan1.3"])
        .arg(&image)
        .output()
    {
        successful(validation);
    }
    successful(run_in(
        dir,
        &["build", "guarded.abv", "--backend", "ptx", "--out", "ptx"],
    ));
    assert!(
        dir.join("ptx/guarded.ptx").metadata().unwrap().len() > 0,
        "guarded projection must also emit a PTX image"
    );
}

#[test]
fn cuda_candidate_uses_reactor_order_and_constant_extents() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    std::fs::write(
        dir.join("frames.abv"),
        include_str!("../examples/gpu/streaming/frames.abv"),
    )
    .unwrap();
    successful(run_in(dir, &["build", "frames.abv"]));
    let runner = std::fs::read_to_string(dir.join("frames_runner.c")).unwrap();
    assert_eq!(
        cuda_candidate(&runner),
        "    { 1, 256ULL },\n    { 0, 16ULL },\n    { 0, 0 },\n"
    );
}

#[test]
#[ignore = "requires an NVIDIA CUDA device"]
fn eager_cuda_replays_matching_commands_and_recovers_from_guard_mismatch() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    let gpu = include_str!("fixtures/abv_guarded_dispatch.abv");
    let host = r#"
import gpu: "./guarded.abv";
let input: Int[32];
let left: Int[32];
let right: Int[32];
foreach k in 0..32 { input[k] = 3 * k; };
let session = gpu.prepare();
when session <= 0 { endprogram 1; };
EXECUTIONS
when gpu.close(session) != 0 { endprogram 7; };
endprogram 0;
"#;
    let step = r#"
when gpu.upload_input(session, &input) != 0 { endprogram 2; };
when gpu.execute(session) != 0 { endprogram 3; };
when gpu.read_left(session, &left) != 0 { endprogram 4; };
when gpu.read_right(session, &right) != 0 { endprogram 5; };
foreach k in 0..32 {
    when left[k] != 4 * k + TURN + 1 || right[k] != EXPECTED { endprogram 6; };
};
"#;
    let executions = step.replace("TURN", "0")
        + "foreach k in 0..32 { input[k] = 3 * k + 1; };\n"
        + &step.replace("TURN", "1");
    let host = host.replace("EXECUTIONS", &executions);
    for (guard, expected, replays) in [("mode == 0", "100 + k", 2), ("mode == 1", "0", 0)] {
        std::fs::write(
            dir.join("guarded.abv"),
            gpu.replace("mode == 1", guard),
        )
        .unwrap();
        std::fs::write(dir.join("host.bv"), host.replace("EXPECTED", expected)).unwrap();
        let result = Command::new("timeout")
            .args(["45", env!("CARGO_BIN_EXE_brievc"), "run", "host.bv", "--out", "native"])
            .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
            .env("BRIEV_ACCEL_DEVICE", "cuda")
            .env("BRIEV_ABV_EAGER_REPLAY", "1")
            .env("BRIEV_ABV_TRACE_WAITS", "1")
            .current_dir(dir)
            .output()
            .unwrap();
        let trace = String::from_utf8_lossy(&result.stderr);
        let record = trace.find("recorded eager CUDA batch commands=2").expect(&trace);
        let seed = trace.find("completion initial projection").expect(&trace);
        assert!(record < seed, "{trace}");
        assert_eq!(trace.matches("replaying eager CUDA recording").count(), replays, "{trace}");
        assert_eq!(trace.contains("eager CUDA recording discarded"), replays == 0, "{trace}");
        successful(result);
    }
}

#[test]
fn abv_build_creates_output_and_preserves_both_guards() {
    let project = tempfile::tempdir().expect("create project");
    staged_program(project.path());
    successful(run_in(
        project.path(),
        &["build", "guarded.abv", "--out", "new/nested"],
    ));
    let out = project.path().join("new/nested");
    let runner = std::fs::read_to_string(out.join("guarded_runner.c")).expect("emitted runner");
    assert!(runner.contains("kernel node 'choose_left'"));
    assert!(runner.contains("kernel node 'choose_right'"));
    for index in [0, 1] {
        let prefix = format!("static const uint32_t kp{index}_len = ");
        let size = runner
            .lines()
            .find_map(|line| line.strip_prefix(&prefix))
            .and_then(|size| size.strip_suffix("u;"))
            .and_then(|size| size.parse::<u32>().ok());
        assert!(
            size.is_some_and(|size| size > 0),
            "missing PTX for kernel {index}"
        );
    }
    let left_table = runner
        .split_once("static BrievField k0_fields[] = {")
        .and_then(|(_, tail)| tail.split_once("};"))
        .expect("choose_left field table")
        .0;
    for (name, write_flag) in [("input", "0"), ("left", "1"), ("i", "0")] {
        let row = left_table
            .lines()
            .find(|line| line.contains(&format!("\"{name}\"")))
            .expect("touched field");
        assert_eq!(row.split(',').nth(5).map(str::trim), Some(write_flag));
    }
    for name in ["choose_left", "choose_right"] {
        let path = out.join(format!("guarded_{name}.spv"));
        assert!(std::fs::metadata(path).expect("emitted kernel").len() > 20);
    }
}

#[test]
fn link_builds_a_reusable_runner_without_dispatching() {
    let project = tempfile::tempdir().expect("create project");
    staged_program(project.path());
    let folder = "nested output/gpu";
    successful(run_in(
        project.path(),
        &["build", "guarded.abv", "--out", folder],
    ));
    let binary = project.path().join(folder).join("guarded_runner");
    assert!(!binary.exists());
    let linked = successful(run_in(
        project.path(),
        &["link", "nested output/gpu/guarded_runner.c"],
    ));
    assert!(binary.is_file(), "link wrote no executable");
    assert!(linked.starts_with("wrote "));
    assert!(!linked.contains("[run]"));
}

#[test]
fn link_reports_a_missing_runner() {
    let project = tempfile::tempdir().expect("create project");
    let result = run_in(project.path(), &["link", "missing_runner.c"]);
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr)
            .contains("cannot locate GPU runner 'missing_runner.c'")
    );
}

#[test]
fn gpu_targets_route_bad_only_to_the_compatible_image() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    let source = include_str!("../examples/gpu/bad_override.abv");
    std::fs::write(dir.join("authored.abv"), source).unwrap();
    let stdout = successful(run_in(
        dir,
        &["build", "authored.abv", "--backend", "ptx", "--out", "nvidia"],
    ));
    assert!(stdout.contains("CUDA image overridden"), "{stdout}");
    let runner = std::fs::read_to_string(dir.join("nvidia/authored_runner.c")).unwrap();
    assert!(runner.contains("k0_len = 0u"));
    assert!(!runner.contains("kp0_len = 0u"));
    assert!(!runner.contains("k0_cuda_scalars"));
    assert_eq!(cuda_candidate(&runner), "    { 0, 0 },\n");

    // Preserve a source-level error in the authored variant. Only a target
    // that includes CUDA should lower or validate the PTX body.
    let incompatible = source.replace("rdctaid r2", "missing_opcode r2");
    std::fs::write(dir.join("authored.abv"), incompatible).unwrap();
    let stdout = successful(run_in(
        dir,
        &["build", "authored.abv", "--backend", "vulkan", "--out", "portable"],
    ));
    assert!(!stdout.contains("CUDA image overridden"));
    let runner = std::fs::read_to_string(dir.join("portable/authored_runner.c")).unwrap();
    assert!(runner.contains("kp0_len = 0u"));
    assert!(runner.contains("ko0_len = 0u"));
    assert!(!runner.contains("k0_len = 0u"));
    let result = run_in(dir, &["build", "authored.abv", "--backend", "ptx"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("missing_opcode"));

    let unsupported = source.replace("bad<ptx> scale", "bad<amdgpu> scale");
    std::fs::write(dir.join("authored.abv"), unsupported).unwrap();
    let result = run_in(dir, &["build", "authored.abv"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("unsupported BAD target 'amdgpu'"));
}

#[test]
fn portable_package_drops_an_incomplete_cuda_lane() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    let mut source = include_str!("fixtures/abv_guarded_dispatch.abv")
        .replace("input[i] + i + 1", "input[i] / 3");
    source.push_str("\nbad<ptx> choose_right(state: Ptr) -> Int [true] {\nentry:\n    ret\n};\n");
    std::fs::write(dir.join("guarded.abv"), source).unwrap();
    let output = run_in(dir, &["build", "guarded.abv"]);
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("CUDA package omitted"));
    let runner = std::fs::read_to_string(dir.join("guarded_runner.c")).unwrap();
    assert!(runner.contains("kp0_len = 0u"));
    assert!(runner.contains("kp1_len = 0u"));
}

#[test]
#[ignore = "requires an NVIDIA CUDA device"]
fn prepared_cuda_orders_projection_uploads_before_dispatch() {
    let project = tempfile::tempdir().expect("create project");
    let dir = project.path();
    let gpu = r#"
const N: Int = 4096;
let i: Int = 0;
let a: Float[4096];
let b: Float[4096];
async node map [i < N][i == N] {
    b[i] = a[i] * 2.0 + 1.0;
    i = i + 1;
    term;
};
"#;
    let host = r#"
import gpu: "./map.abv";
let a: Float32[4096];
let b: Float32[4096];
let c: Float32[4096];
foreach k in 0..4096 { a[k] = (k as Float32) * 0.1 as Float32; };
let session = gpu.prepare();
when session <= 0 { endprogram 1; };
when gpu.upload_a(session, &a) != 0 { endprogram 2; };
when gpu.execute(session) != 0 { endprogram 3; };
when gpu.read_b(session, &b) != 0 { endprogram 4; };
when gpu.close(session) != 0 { endprogram 5; };
let bad: Int = 0;
foreach k in 0..4096 {
    c[k] = a[k] * 2.0 as Float32 + 1.0 as Float32;
    when b[k] != c[k] { bad = bad + 1; };
};
endprogram println!("A4_BAD={}", bad);
"#;
    std::fs::write(dir.join("map.abv"), gpu).unwrap();
    std::fs::write(dir.join("host.bv"), host).unwrap();
    successful(run_in(dir, &["build", "host.bv", "--out", "native"]));
    for run in 0..12 {
        let result = Command::new("timeout")
            .args(["45", "native/host"])
            .env("BRIEV_ACCEL_DEVICE", "cuda")
            .env("BRIEV_ACCEL_VERBOSE", "1")
            .env("BRIEV_ABV_TRACE_WAITS", "1")
            .current_dir(dir)
            .output()
            .expect("run prepared CUDA host");
        let trace = String::from_utf8_lossy(&result.stderr);
        assert!(trace.contains("kernel 'map' compiled on 'cuda'"), "{trace}");
        assert!(result.status.success(), "run {run}: {:?}\n{trace}", result.status);
        assert!(trace.contains("completion synchronous execute commands=2\n"), "{trace}");
        assert_eq!(successful(result).trim(), "A4_BAD=0", "run {run}");
    }
}

#[test]
fn prepared_cuda_scalar_table_tracks_loads_from_its_image() {
    let project = tempfile::tempdir().expect("create project");
    let dir = project.path();
    let source = include_str!("fixtures/abv_scalar_reads.abv");
    for (body, copies) in [("input[i] + i", 0), ("input[i] + bias", 1)] {
        std::fs::write(
            dir.join("scalar.abv"),
            source.replace("input[i] + bias", body),
        )
        .unwrap();
        successful(run_in(dir, &["build", "scalar.abv"]));
        let runner = std::fs::read_to_string(dir.join("scalar_runner.c")).unwrap();
        let table = runner
            .split_once("k0_cuda_scalars[] = {").unwrap().1
            .split_once("};").unwrap().0;
        assert!(!table.contains("\"i\""), "{table}");
        assert_eq!(table.contains("\"bias\""), copies == 1, "{table}");
        assert!(runner.contains(&format!("{{ k0_cuda_scalars, {copies} }}")));
        if copies > 0 {
            assert_eq!(cuda_candidate(&runner), "    { 0, 0 },\n");
        }
    }
}

#[test]
#[ignore = "requires NVIDIA CUDA and Vulkan devices"]
fn prepared_cuda_restores_a_real_scalar_read() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    let gpu = include_str!("fixtures/abv_scalar_reads.abv");
    let host = r#"
import gpu: "./scalar.abv";
let input: Int[32];
let result: Int[32];
foreach k in 0..32 { input[k] = 100 + k; };
let session = gpu.prepare();
when session <= 0 { endprogram 1; };
when gpu.upload_input(session, &input) != 0 { endprogram 2; };
when gpu.execute(session) != 0 { endprogram 3; };
when gpu.read_result(session, &result) != 0 { endprogram 4; };
foreach k in 0..32 { when result[k] != EXPECTED { endprogram 5; }; };
when gpu.close(session) != 0 { endprogram 6; };
endprogram 0;
"#;
    for (body, expected, commands) in [
        ("input[i] + i", "100 + 2 * k", 1),
        ("input[i] + bias", "107 + k", 2),
    ] {
        std::fs::write(dir.join("scalar.abv"), gpu.replace("input[i] + bias", body)).unwrap();
        std::fs::write(dir.join("host.bv"), host.replace("EXPECTED", expected)).unwrap();
        check_prepared_scalar_host(dir, "cuda", Some(commands));
        check_prepared_scalar_host(dir, "vulkan", None);
    }
}

fn check_prepared_scalar_host(dir: &std::path::Path, driver: &str, commands: Option<u32>) {
    let result = Command::new("timeout")
        .args(["45", env!("CARGO_BIN_EXE_brievc"), "run", "host.bv", "--out", "native"])
        .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
        .env("BRIEV_ACCEL_DEVICE", driver)
        .env("BRIEV_ACCEL_VERBOSE", "1")
        .env("BRIEV_ABV_TRACE_WAITS", "1")
        .current_dir(dir)
        .output()
        .unwrap();
    let trace = String::from_utf8_lossy(&result.stderr);
    assert!(
        trace.contains(&format!("kernel 'add' compiled on '{driver}'")),
        "{trace}"
    );
    if let Some(commands) = commands {
        assert!(
            trace.contains(&format!("completion synchronous execute commands={commands}\n")),
            "{trace}"
        );
    }
    successful(result);
}

#[test]
fn ptx_affine_reads_and_signed_shifts_require_static_bounds() {
    let project = tempfile::tempdir().expect("create project");
    let source = r#"
let i: Int = 0;
let input: Int[32];
let output: Int[8];
async node copy [i < 8][i == 8] {
    output[i] = input[31 - 4 * i] >> 63;
    i = i + 1;
    term;
};
"#;
    let dir = project.path();
    let path = dir.join("affine.abv");
    std::fs::write(&path, source).unwrap();
    let _ = successful(run_in(dir, &["build", "affine.abv", "--backend", "ptx"]));
    for (expr, diagnostic) in [
        ("input[4 * i + 4]", "outside its 32 elements"),
        ("input[4 * i - 1]", "outside its 32 elements"),
        ("input[i * i]", "needs a static affine read index"),
        ("output[7 - i]", "index writable array 'output' directly"),
        ("input[i] >> 64", "valid counts are 0..64"),
        ("input[i] >> i", "constant count from 0 through 63"),
    ] {
        std::fs::write(&path, source.replace("input[31 - 4 * i] >> 63", expr)).unwrap();
        let result = run_in(dir, &["build", "affine.abv", "--backend", "ptx"]);
        assert!(!result.status.success(), "{expr}");
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains(diagnostic), "{expr}: {stderr}");
    }
}

#[test]
fn explicit_ptx_build_rejects_unsupported_local_initializers() {
    let source = r#"
let i: Int = 0;
let input: Float[32];
let output: Float[128];
async node stripes [i < 128][i == 128] {
    let lane{annotation} = {lane};
    output[i] = input[lane];
    i = i + 1;
    term;
}
"#;
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    for (annotation, diagnostic) in [
        (": Int", "index arithmetic Mod"),
        ("", "binary op Mod"),
    ] {
        let rejected = source
            .replace("{annotation}", annotation)
            .replace("{lane}", "i % 32");
        std::fs::write(dir.join("stripes.abv"), rejected).unwrap();
        let result = run_in(dir, &["build", "stripes.abv", "--backend", "ptx", "--out", "."]);
        assert!(!result.status.success(), "unsupported local reported success");
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains(diagnostic), "{stderr}");
        assert!(!dir.join("stripes.ptx").exists());
    }
    let supported = source
        .replace("{annotation}", ": Int")
        .replace("{lane}", "i - (i / 32) * 32");
    std::fs::write(dir.join("stripes.abv"), supported).unwrap();
    successful(run_in(
        dir,
        &["build", "stripes.abv", "--backend", "ptx", "--out", "."],
    ));
    assert!(dir.join("stripes.ptx").metadata().unwrap().len() > 0);
}

#[test]
fn explicit_ptx_build_rejects_unqualified_integer_division() {
    let project = tempfile::tempdir().expect("create project");
    let source = include_str!("fixtures/abv_guarded_dispatch.abv")
        .replace("input[i] + i + 1", "input[i] / 3");
    std::fs::write(project.path().join("guarded.abv"), source).expect("stage division fixture");
    let result = run_in(
        project.path(),
        &["build", "guarded.abv", "--backend", "ptx"],
    );
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains("node 'choose_left' accesses array 'input'"),
        "{stderr}"
    );
    assert!(stderr.contains("Use the Vulkan backend"), "{stderr}");
    assert!(stderr.contains("wrapping +, -, * arithmetic"), "{stderr}");
}

#[test]
#[ignore = "requires CUDA or Vulkan"]
fn mixed_graph_preserves_numeric_work_item_values() {
    let project = tempfile::tempdir().expect("create project");
    let source = include_str!("fixtures/abv_guarded_dispatch.abv")
        .replace("right: Int", "right: Float")
        .replace("mode == 1", "mode == 0")
        .replace("j + 100", "(j as Float) * 0.5");
    std::fs::write(project.path().join("mixed.abv"), source).expect("stage mixed fixture");
    let stdout = successful(run_in(project.path(), &["run", "mixed.abv"]));
    for line in [
        "i = 32",
        "j = 32",
        "[run]   left[0] = 1 | left[31] = 32",
        "[run]   right[0] = 0.0000 | right[31] = 15.5000",
    ] {
        assert!(stdout.lines().any(|actual| actual == line), "{stdout}");
    }
}

#[test]
#[ignore = "requires CUDA or Vulkan and a native linker"]
fn native_host_calls_the_generated_reactor() {
    native_host_oracle(false);
    native_host_oracle(true);
}

fn native_host_oracle(float: bool) {
    let project = tempfile::tempdir().expect("create project");
    let mut source = include_str!("fixtures/abv_guarded_dispatch.abv").to_string();
    if float {
        source = source
            .replace("Int[32]", "Float[32]")
            .replace("input[i] + i + 1", "input[i] + (i as Float) + 1.0")
            .replace("j + 100", "(j as Float) + 100.0");
    }
    std::fs::write(project.path().join("guarded.abv"), source).expect("stage GPU program");
    successful(run_in(
        project.path(),
        &["build", "guarded.abv", "--out", "native"],
    ));
    let dir = project.path().join("native");
    std::fs::write(
        dir.join("host.c"),
        include_bytes!("fixtures/abv_host_call.c"),
    )
    .expect("stage native host");
    let mut cc = Command::new("cc");
    cc.current_dir(&dir);
    if float {
        cc.arg("-DHOST_F32");
    }
    successful(
        cc.args([
            "-O2",
            "-DBRIEV_ABV_LIBRARY",
            "host.c",
            "guarded_runner.c",
            "libbriev_accel_rt.a",
            "libbriev_gpu_rt.a",
            "-Wl,--wrap=briev_accel_init",
            "-Wl,--wrap=briev_accel_download",
            "-ldl",
            "-lpthread",
            "-lm",
            "-o",
            "host",
        ])
        .output()
        .expect("link native host"),
    );
    let output = successful(
        Command::new("timeout")
            .args(["45", "./host"])
            .current_dir(&dir)
            .output()
            .expect("exercise native host"),
    );
    assert_eq!(
        output.lines().collect::<Vec<_>>(),
        [
            "PASS validation before device initialization",
            "PASS full outputs, fresh calls, and recovery after failed readback",
        ]
    );
}

#[test]
#[ignore = "requires a GPU driver and Vulkan SPIR-V validation tools"]
fn gpu_cli_and_packaged_runner_match() {
    let project = tempfile::tempdir().expect("create project");
    staged_program(project.path());
    let cli = successful(run_in(
        project.path(),
        &["run", "guarded.abv", "--out", "cli"],
    ));
    successful(run_in(
        project.path(),
        &["build", "guarded.abv", "--out", "build"],
    ));
    let out = project.path().join("build");
    successful(run_in(project.path(), &["link", "build/guarded_runner.c"]));
    let standalone = successful(
        Command::new("timeout")
            .args(["45", "./guarded_runner"])
            .current_dir(&out)
            .output()
            .expect("execute standalone runner"),
    );
    for line in [
        "i = 32",
        "j = 0",
        "[run]   left[0] = 1 | left[31] = 32",
        "[run]   right[0] = 0 | right[31] = 0",
    ] {
        assert!(cli.lines().any(|actual| actual == line), "{cli}");
        assert!(
            standalone.lines().any(|actual| actual == line),
            "{standalone}"
        );
    }
    for name in ["choose_left", "choose_right"] {
        let image = format!("guarded_{name}.spv");
        let read = |dir: &str| {
            std::fs::read(project.path().join(dir).join(&image)).expect("read emitted GPU image")
        };
        assert_eq!(read("cli"), read("build"), "{image}");
        successful(
            Command::new("spirv-val")
                .args(["--target-env", "vulkan1.3"])
                .arg(out.join(&image))
                .output()
                .expect("validate Vulkan shader"),
        );
    }
}

const ABV_IMPORT_HOST: &str = include_str!("fixtures/abv_native_import.bv");
const ABV_IMPORT_GPU: &str = include_str!("fixtures/abv_guarded_dispatch.abv");

fn stage_import(dir: &Path, host: &str, gpu: &str) {
    std::fs::write(dir.join("host.bv"), host).expect("stage Briev caller");
    std::fs::write(dir.join("abv_guarded_dispatch.abv"), gpu).expect("stage accelerator module");
}

fn import_rejected(dir: &Path, operation: &str, file: &str, expected: &str) {
    let result = run_in(dir, &[operation, file]);
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success(), "accepted {file} with {operation}");
    assert!(
        error.contains(expected),
        "{operation} {file}: expected {expected:?}, got {error}"
    );
}

#[test]
fn native_abv_import_checks_fixed_buffers_without_a_device() {
    let project = tempfile::tempdir().expect("create project");
    let dir = project.path();
    stage_import(dir, ABV_IMPORT_HOST, ABV_IMPORT_GPU);
    successful(run_in(dir, &["check", "host.bv"]));
    assert!(!dir.join("host.ll").exists());
    assert!(!dir.join("abv_guarded_dispatch_runner.c").exists());
    successful(run_in(dir, &["build", "host.bv", "--out", "nested output"]));
    assert!(dir.join("nested output/host").is_file());

    let (declarations, _) = ABV_IMPORT_HOST
        .split_once("node calculate")
        .expect("host node");
    for (name, ty, expected) in [
        ("count", "Int[31]", "Ptr<Int[32]>"),
        ("element", "Int32[32]", "Ptr<Int[32]>"),
    ] {
        let host = declarations.replace("let left: Int[32];", &format!("let left: {ty};"));
        let file = format!("{name}.bv");
        std::fs::write(
            dir.join(&file),
            format!("{host} defn call() -> Int {{ term gpu.run(&input, &left, &right); }};"),
        )
        .expect("stage rejected caller");
        import_rejected(dir, "check", &file, expected);
        import_rejected(dir, "build", &file, expected);
    }
}

#[test]
fn native_abv_import_survives_selective_import_of_a_briev_wrapper() {
    let project = tempfile::tempdir().expect("create project");
    let dir = project.path();
    let host = ABV_IMPORT_HOST
        .replace(
            r#"import gpu: "./abv_guarded_dispatch.abv";"#,
            r#"import { run_gpu } from "./bridge.bv";"#,
        )
        .replace("gpu.run(", "run_gpu(");
    stage_import(dir, &host, ABV_IMPORT_GPU);
    std::fs::write(
        dir.join("bridge.bv"),
        r#"import gpu: "./abv_guarded_dispatch.abv";
export defn run_gpu(input: Ptr<Int[32]>, left: Ptr<Int[32]>, right: Ptr<Int[32]>) -> Int {
    term gpu.run(input, left, right);
};"#,
    )
    .expect("stage selectively imported wrapper");
    successful(run_in(dir, &["check", "host.bv"]));
    successful(run_in(dir, &["build", "host.bv", "--out", "native"]));
    assert!(dir.join("native/host").is_file());
}

#[test]
fn native_abv_import_limits_the_projected_scope() {
    let project = tempfile::tempdir().expect("create project");
    let dir = project.path();
    stage_import(dir, ABV_IMPORT_HOST, ABV_IMPORT_GPU);
    std::fs::write(
        dir.join("bare.bv"),
        "import \"./abv_guarded_dispatch.abv\";",
    )
    .expect("stage import without alias");
    import_rejected(dir, "check", "bare.bv", "requires a module alias");
    std::fs::write(
        dir.join("web.rbv"),
        "import gpu: \"./abv_guarded_dispatch.abv\";",
    )
    .expect("stage browser import");
    import_rejected(dir, "check", "web.rbv", "require a native x86-64 Linux");
    std::fs::write(dir.join("other.abv"), ABV_IMPORT_GPU).expect("stage another reactor");
    std::fs::write(
        dir.join("two.bv"),
        format!("{ABV_IMPORT_HOST}\nimport other: \"./other.abv\";"),
    )
    .expect("stage multiple imports");
    import_rejected(dir, "check", "two.bv", "can link one accelerated module");
    std::fs::write(
        dir.join("raw.bv"),
        "import gpu: \"./abv_guarded_dispatch.abv\"; defn call() -> Int { term briev_abv_import_run(0, 0, 0); };",
    ).expect("stage private bridge call");
    import_rejected(dir, "check", "raw.bv", "is not defined in this program");
    std::fs::write(
        dir.join("private.bv"),
        "import gpu: \"./abv_guarded_dispatch.abv\"; defn read() -> Int { term mode; };",
    )
    .expect("stage private module state reference");
    import_rejected(dir, "check", "private.bv", "undefined variable 'mode'");
    stage_import(
        dir,
        ABV_IMPORT_HOST,
        include_str!("../examples/gpu/bad_override.abv"),
    );
    import_rejected(
        dir,
        "check",
        "host.bv",
        "schedule that cannot be called from a host",
    );
}

#[test]
#[ignore = "requires CUDA or Vulkan and a native linker"]
fn native_abv_import_runs_both_representations() {
    let project = tempfile::tempdir().expect("create project");
    let dir = project.path();
    stage_import(dir, ABV_IMPORT_HOST, ABV_IMPORT_GPU);
    let output = successful(run_in(dir, &["run", "host.bv", "--out", "int"]));
    assert_eq!(output.lines().last(), Some("101 132"), "{output}");

    let gpu = ABV_IMPORT_GPU
        .replace("Int[32]", "Float[32]")
        .replace("input[i] + i + 1", "input[i] + (i as Float) + 1.0")
        .replace("j + 100", "(j as Float) + 100.0");
    let host = ABV_IMPORT_HOST
        .replace("Int[32]", "Float32[32]")
        .replace("input[k] = base", "input[k] = base as Float32")
        .replace(" = -1;", " = -1.0 as Float32;")
        .replace("input[k] != base", "input[k] != (base as Float32)")
        .replace(
            "left[k] != base + k + 1",
            "left[k] != ((base + k + 1) as Float32)",
        )
        .replace("right[k] != 0", "right[k] != (0.0 as Float32)")
        .replace("left[k] != 101 + k", "left[k] != ((101 + k) as Float32)")
        .replace("Print#(left[0])", "Print#(left[0] as Int)")
        .replace("Print#(left[31])", "Print#(left[31] as Int)");
    stage_import(dir, &host, &gpu);
    let output = successful(run_in(dir, &["run", "host.bv", "--out", "float"]));
    assert_eq!(output.lines().last(), Some("101 132"), "{output}");
}

const PREPARED_HOST: &str = include_str!("../examples/gpu/prepared/host.bv");
const PREPARED_GPU: &str = include_str!("../examples/gpu/prepared/reduce.abv");

#[test]
fn prepared_ports_use_the_imported_buffer_types() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    std::fs::write(dir.join("reduce.abv"), PREPARED_GPU).unwrap();
    std::fs::write(dir.join("host.bv"), PREPARED_HOST).unwrap();
    successful(run_in(dir, &["check", "host.bv"]));
    std::fs::write(dir.join("host.bv"), PREPARED_HOST.replace("weights: Float32[32]", "weights: Float32[31]")).unwrap();
    import_rejected(dir, "check", "host.bv", "Ptr<Float[32]>");
}

#[test]
#[ignore = "requires a resident Vulkan or CUDA device"]
fn prepared_derived_batch_publishes_the_complete_chain() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    std::fs::write(dir.join("reduce.abv"), PREPARED_GPU).unwrap();
    std::fs::write(dir.join("host.bv"), PREPARED_HOST).unwrap();
    let output = successful(run_in(dir, &["run", "host.bv", "--out", "native"]));
    assert_eq!(output.lines().last(), Some("2048"));
}

#[test]
#[ignore = "requires a resident Vulkan or CUDA device"]
fn prepared_replay_uses_new_array_contents_and_releases_the_session() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    std::fs::write(dir.join("reduce.abv"), PREPARED_GPU).unwrap();
    let host = PREPARED_HOST.replace(
        "when gpu.close(session)",
        r#"
when gpu.execute(session) != 0 { endprogram 8; };
foreach k in 0..32 { weights[k] = 2.0 as Float32; };
when gpu.upload_weights(session, &weights) != 0 { endprogram 9; };
when gpu.execute(session) != 0 { endprogram 10; };
when gpu.read_result(session, &result) != 0 { endprogram 11; };
when result[0] != (4096 as Float32) || result[1] != (8192 as Float32) { endprogram 12; };
when gpu.close(session) != 0 { endprogram 13; };
let next = gpu.prepare();
when next <= 0 { endprogram 14; };
when gpu.upload_data(next, &data) != 0 { endprogram 15; };
when gpu.upload_weights(next, &weights) != 0 { endprogram 16; };
when gpu.execute(next) != 0 { endprogram 17; };
when gpu.execute(next) != 0 { endprogram 18; };
when gpu.read_result(next, &result) != 0 { endprogram 19; };
when result[0] != (4096 as Float32) || result[1] != (8192 as Float32) { endprogram 20; };
when gpu.close(next)"#,
    );
    std::fs::write(dir.join("host.bv"), host).unwrap();
    let output = successful(run_in(dir, &["run", "host.bv", "--out", "native"]));
    assert_eq!(output.lines().last(), Some("8192"));
}

#[test]
#[ignore = "requires a resident Vulkan or CUDA device"]
fn prepared_stdlib_chain_reuses_buffers_and_rejects_expired_sessions() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    // The second node observes a first-stage output from its host guard.
    let gpu = PREPARED_GPU.replace("i == 64 && j < 2", "i == 64 && partial[0] > 0.0 && j < 2");
    std::fs::write(dir.join("reduce.abv"), gpu).unwrap();
    let host = PREPARED_HOST.replace("when gpu.close(session)", r#"
        when gpu.prepare() >= 0 { endprogram 8; };
        foreach k in 0..32 { weights[k] = 2.0 as Float32; };
        when gpu.upload_weights(session, &weights) != 0 { endprogram 9; };
        when gpu.read_result(session, &result) != 1 { endprogram 10; };
        when gpu.execute(session) != 0 { endprogram 11; };
        when gpu.read_result(session, &result) != 0 { endprogram 12; };
        when result[0] != (4096 as Float32) { endprogram 13; };
        when result[1] != (8192 as Float32) { endprogram 14; };
        when gpu.close(session) != 0 { endprogram 15; };
        let next = gpu.prepare();
        when next <= 0 { endprogram 16; };
        when gpu.execute(session) != 1 { endprogram 17; };
        when gpu.close(session) != 1 { endprogram 18; };
        when gpu.read_result(next, &result) != 1 { endprogram 19; };
        when gpu.close(next)"#);
    std::fs::write(dir.join("host.bv"), host).unwrap();
    let output = successful(run_in(dir, &["run", "host.bv", "--out", "native"]));
    assert_eq!(output.lines().last(), Some("8192"));
}

// 2026-12-14 (#248): a .bv file also loads callable stdlib transactions.
// They cannot fire independently. Keep the actual host node in the runner.
#[test]
fn ptx_program_with_prelude_builds_both_artifacts() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    let source = r#"
const N: Int = 64;
let i: Int = 0;
let a: Int[64];
let b: Int[64];

async accel node k [beginprogram && i < N][i == N] {
    b[i] = a[i] * 2;
    i = i + 1;
    term;
};

async node r [i == N][true] { endprogram; };
"#;
    std::fs::write(dir.join("kernel.bv"), source).unwrap();
    successful(run_in(
        dir,
        &["build", "kernel.bv", "--backend", "ptx", "--accel=force", "--out", "."],
    ));
    assert!(dir.join("kernel.ptx").metadata().unwrap().len() > 0);
    let runner = std::fs::read_to_string(dir.join("kernel_runner.c")).unwrap();
    assert!(runner.contains("kernel node 'k'"));
    assert!(runner.contains("host node 'r'"));
}
