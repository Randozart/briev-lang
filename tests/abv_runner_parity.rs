// ===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// ===----------------------------------------------------------------------===//

use std::path::Path;
use std::process::{Command, Output};

fn run_in(dir: &Path, args: &[&str]) -> Output {
    run_in_with_env(dir, args, &[])
}

#[test]
fn standalone_and_host_device_upload_contract() {
    let dir = tempfile::tempdir().expect("tempdir");
    let device = r#"let keys: UInt8[64];
let weights: Float32[64];
let output: Float32[32];
let i: Int = 0;
async node compute [i < 32][i == 32] {
    let acc: Float32 = 0.0;
    foreach j in 0..2 {
        foreach k in 0..2 {
            let at: Int = match k { 0 => i, _ => match k { 1 => (i + 32), _ => i } };
            let idx: Int = keys[at] as Int;
            acc = acc + weights[idx];
        };
    };
    output[i] = acc;
    i = i + 1;
    term;
};"#;
    let host = r#"import device: "./select.abv";
let keys: Byte[64];
let weights: Float32[64];
let output: Float32[32];
foreach k in 0..64 {
    keys[k] = k as Byte;
    weights[k] = k as Float32;
};
let session: Int = device.prepare();
when device.upload_keys(session, &keys) != 0 { endprogram 2; };
when device.upload_weights(session, &weights) != 0 { endprogram 3; };
when device.execute(session) != 0 { endprogram 4; };
when device.read_output(session, &output) != 0 { endprogram 5; };
when device.close(session) != 0 { endprogram 6; };
foreach k in 0..32 {
    when output[k] != ((4*k+64) as Float32) { endprogram 7; };
};
endprogram 0;"#;
    std::fs::write(dir.path().join("select.abv"), device).expect("write select");
    std::fs::write(dir.path().join("host.bv"), host).expect("write host");

    successful(run_in(
        dir.path(),
        &["build", "select.abv", "--out", "standalone"],
    ));
    successful(run_in(
        dir.path(),
        &["build", "select.abv", "--backend", "ptx", "--out", "ptx"],
    ));
    assert!(dir.path().join("ptx/select.ptx").metadata().unwrap().len() > 0);
    successful(run_in(dir.path(), &["check", "host.bv"]));

    let runner = std::fs::read_to_string(dir.path().join("standalone/select_runner.c")).unwrap();
    for field in ["keys", "weights"] {
        assert!(
            runner
                .lines()
                .any(|line| line.contains(&format!("\"{field}\", BRIEV_ABV_"))
                    && line.contains(", 1, 0 }")),
            "missing input {field}"
        );
    }
    let invalid = host.replace("upload_keys", "upload_output");
    std::fs::write(dir.path().join("invalid_host.bv"), invalid).expect("write invalid host");
    import_rejected(dir.path(), "check", "invalid_host.bv", "upload_output");

    for overflow in [
        device.replace("0 => i, _", "4294967296 => i, _"),
        device.replace("match k { 0 => i, _", "match 4294967296 { 0 => i, _"),
    ] {
        std::fs::write(dir.path().join("overflow.abv"), overflow).expect("write overflow");
        let overflowed = run_in(
            dir.path(),
            &[
                "build",
                "overflow.abv",
                "--backend",
                "ptx",
                "--out",
                "overflow",
            ],
        );
        assert!(
            !overflowed.status.success(),
            "out-of-u32 literal reported success"
        );
        let stderr = String::from_utf8_lossy(&overflowed.stderr);
        assert!(stderr.contains("4294967295"), "{stderr}");
        assert!(!dir.path().join("overflow/overflow.ptx").exists());
    }

    let unsupported = device.replace("0 => i, _", "0 => i, 1 => i + 32, _");
    std::fs::write(dir.path().join("select.abv"), unsupported).unwrap();
    import_rejected(dir.path(), "check", "host.bv", "kernel-local accumulator");
}

fn run_in_with_env(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut command = Command::new("timeout");
    command
        .arg("45")
        .arg(env!("CARGO_BIN_EXE_brievc"))
        .args(args)
        .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
        .current_dir(dir);
    for (key, value) in envs {
        command.env(key, value);
    }
    command.output().expect("run brievc")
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
    assert!(
        stderr.contains("checked element addressing is unavailable"),
        "{stderr}"
    );
    assert!(!dir.join("element-atomic.ll").exists());
}

#[test]
fn vulkan_byte_array_copy_emits_storage_only_module() {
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
    assert!(
        output.status.success(),
        "byte copy failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let image = dir.join("byte-copy.spv");
    assert!(image.is_file(), "byte copy must emit SPIR-V");
    validate_spirv_if_available(&image);
    if let Ok(dis) = Command::new("spirv-dis").arg(&image).output() {
        assert!(dis.status.success(), "spirv-dis failed");
        let text = String::from_utf8_lossy(&dis.stdout);
        assert!(
            text.contains("OpCapability StorageBuffer8BitAccess"),
            "{text}"
        );
        assert!(
            !text.contains("OpCapability Int8"),
            "a plain byte copy must not require shaderInt8: {text}"
        );
        assert!(
            text.contains("ArrayStride 1"),
            "byte stride missing: {text}"
        );
    }
    let runner = std::fs::read_to_string(dir.join("byte-copy_runner.c")).unwrap();
    assert!(runner.contains("{ \"input\", BRIEV_ABV_U8, 33,"));
    assert!(runner.contains("{ \"output\", BRIEV_ABV_U8, 33,"));
    let byte_rows: Vec<&str> = runner
        .lines()
        .filter(|line| line.contains("BRIEV_ABV_U8, 33,"))
        .collect();
    assert_eq!(
        byte_rows.len(),
        2,
        "both byte ports must use one-byte elements"
    );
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
        std::fs::write(dir.join("guarded.abv"), gpu.replace("mode == 1", guard)).unwrap();
        std::fs::write(dir.join("host.bv"), host.replace("EXPECTED", expected)).unwrap();
        let result = Command::new("timeout")
            .args([
                "45",
                env!("CARGO_BIN_EXE_brievc"),
                "run",
                "host.bv",
                "--out",
                "native",
            ])
            .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
            .env("BRIEV_ACCEL_DEVICE", "cuda")
            .env("BRIEV_ABV_EAGER_REPLAY", "1")
            .env("BRIEV_ABV_TRACE_WAITS", "1")
            .current_dir(dir)
            .output()
            .unwrap();
        let trace = String::from_utf8_lossy(&result.stderr);
        let record = trace
            .find("recorded eager CUDA batch commands=2")
            .expect(&trace);
        let seed = trace.find("completion initial projection").expect(&trace);
        assert!(record < seed, "{trace}");
        assert_eq!(
            trace.matches("replaying eager CUDA recording").count(),
            replays,
            "{trace}"
        );
        assert_eq!(
            trace.contains("eager CUDA recording discarded"),
            replays == 0,
            "{trace}"
        );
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
        &[
            "build",
            "authored.abv",
            "--backend",
            "ptx",
            "--out",
            "nvidia",
        ],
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
        &[
            "build",
            "authored.abv",
            "--backend",
            "vulkan",
            "--out",
            "portable",
        ],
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
        assert!(
            result.status.success(),
            "run {run}: {:?}\n{trace}",
            result.status
        );
        assert!(
            trace.contains("completion synchronous execute commands=2\n"),
            "{trace}"
        );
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
            .split_once("k0_cuda_scalars[] = {")
            .unwrap()
            .1
            .split_once("};")
            .unwrap()
            .0;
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
        .args([
            "45",
            env!("CARGO_BIN_EXE_brievc"),
            "run",
            "host.bv",
            "--out",
            "native",
        ])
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
            trace.contains(&format!(
                "completion synchronous execute commands={commands}\n"
            )),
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
    for (annotation, diagnostic) in [(": Int", "index arithmetic Mod"), ("", "binary op Mod")] {
        let rejected = source
            .replace("{annotation}", annotation)
            .replace("{lane}", "i % 32");
        std::fs::write(dir.join("stripes.abv"), rejected).unwrap();
        let result = run_in(
            dir,
            &["build", "stripes.abv", "--backend", "ptx", "--out", "."],
        );
        assert!(
            !result.status.success(),
            "unsupported local reported success"
        );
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
fn native_abv_import_accepts_non_gpu_alias_and_user_gpu_binding() {
    let project = tempfile::tempdir().expect("create project");
    let dir = project.path();
    let host = ABV_IMPORT_HOST
        .replace(
            r#"import gpu: "./abv_guarded_dispatch.abv";"#,
            r#"import accelerator: "./abv_guarded_dispatch.abv";"#,
        )
        .replace("gpu.run(", "accelerator.run(")
        + r#"
obj HostGpu {
    spec Bits: 0;
    spec Alignment: 1;
    defn marker() -> Int { term 7; };
};
let gpu: HostGpu = HostGpu {};
defn read_user_gpu() -> Int { term gpu.marker(); };
"#;
    stage_import(dir, &host, ABV_IMPORT_GPU);
    successful(run_in(dir, &["check", "host.bv"]));
    successful(run_in(dir, &["build", "host.bv", "--out", "native"]));
    assert!(dir.join("native/host").is_file());
}

#[test]
fn native_abv_import_keeps_foreign_bridges_private() {
    let project = tempfile::tempdir().expect("create project");
    let dir = project.path();
    std::fs::write(dir.join("abv_guarded_dispatch.abv"), ABV_IMPORT_GPU)
        .expect("stage accelerated module");
    for (file, symbol) in [
        ("run-bridge.bv", "briev_abv_import_run"),
        ("prepared-bridge.bv", "briev_abv_import_prepared"),
    ] {
        std::fs::write(
            dir.join(file),
            format!(
                r#"import gpu: "./abv_guarded_dispatch.abv"; defn call() -> Int {{ term {symbol}(0, 0, 0); }};"#
            ),
        )
        .expect("stage raw bridge call");
        import_rejected(dir, "check", file, "is not defined in this program");
    }
}

#[test]
fn prepared_projection_checks_enqueue_wait_direction_and_types() {
    let project = tempfile::tempdir().expect("create project");
    let dir = project.path();
    std::fs::write(dir.join("reduce.abv"), PREPARED_GPU).expect("stage prepared accelerator");
    let host = r#"
import gpu: "./reduce.abv";

let data: Float32[2048];
let weights: Float32[32];
let result: Float32[2];
foreach k in 0..2048 { data[k] = (1 + k / 1024) as Float32; };
foreach k in 0..32 { weights[k] = 1.0 as Float32; };
let session = gpu.prepare();
when session <= 0 { endprogram 1; };
when gpu.upload_data(session, &data) != 0 { endprogram 2; };
when gpu.upload_weights(session, &weights) != 0 { endprogram 3; };
when gpu.enqueue(session) != 0 { endprogram 4; };
when gpu.wait(session) != 0 { endprogram 5; };
when gpu.read_result(session, &result) != 0 { endprogram 6; };
when gpu.close(session) != 0 { endprogram 7; };
endprogram 0;
"#;
    std::fs::write(dir.join("host.bv"), host).expect("stage prepared host");
    successful(run_in(dir, &["check", "host.bv"]));
    successful(run_in(dir, &["build", "host.bv", "--out", "native"]));

    let wrong_read = host.replace(
        "gpu.upload_data(session, &data)",
        "gpu.read_data(session, &data)",
    );
    std::fs::write(dir.join("wrong-read.bv"), wrong_read).expect("stage wrong direction");
    import_rejected(dir, "check", "wrong-read.bv", "read_data");

    let wrong_upload = host.replace(
        "gpu.read_result(session, &result)",
        "gpu.upload_result(session, &result)",
    );
    std::fs::write(dir.join("wrong-upload.bv"), wrong_upload).expect("stage wrong direction");
    import_rejected(dir, "check", "wrong-upload.bv", "upload_result");

    let mixed_input = host.replace(
        "gpu.upload_data(session, &data)",
        "gpu.upload_data(session, &weights)",
    );
    std::fs::write(dir.join("mixed-input.bv"), mixed_input).expect("stage mixed type");
    import_rejected(dir, "check", "mixed-input.bv", "Ptr<Float[2048]>");

    let mixed_output = host.replace(
        "gpu.read_result(session, &result)",
        "gpu.read_result(session, &data)",
    );
    std::fs::write(dir.join("mixed-output.bv"), mixed_output).expect("stage mixed type");
    import_rejected(dir, "check", "mixed-output.bv", "Ptr<Float[2]>");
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

// 2026-12-18 (#281): 8-bit device ports are first-class across the native
// import, generated runner and both image families. The host spelling is
// `Byte` for unsigned 8-bit elements and `Int8` for signed ones; exact element
// counts are still enforced at the type boundary.
const BYTE_COPY_ABV: &str = r#"
let i: Int = 0;
let input: UInt8[33];
let output: UInt8[33];
async node transfer [i < 33][i == 33] {
    output[i] = input[i];
    i = i + 1;
    term;
}
"#;

fn validate_spirv_if_available(path: &Path) {
    match Command::new("spirv-val")
        .args(["--target-env", "vulkan1.3"])
        .arg(path)
        .output()
    {
        Ok(output) => {
            assert!(
                output.status.success(),
                "spirv-val rejected {}: {}",
                path.display(),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("run spirv-val: {error}"),
    }
}

#[test]
fn byte_ports_use_byte_host_buffers_and_exact_lengths() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    std::fs::write(dir.join("byte-copy.abv"), BYTE_COPY_ABV).unwrap();
    let host = r#"
import gpu: "./byte-copy.abv";

let input: Byte[33];
let output: Byte[33];
foreach k in 0..33 { input[k] = k as Byte; };
let status: Int = gpu.run(&input, &output);
when status != 0 { endprogram status; };
endprogram 0;
"#;
    std::fs::write(dir.join("host.bv"), host).unwrap();
    successful(run_in(dir, &["check", "host.bv"]));
    successful(run_in(dir, &["build", "host.bv", "--out", "native"]));
    let bridge = std::fs::read_dir(dir.join("native"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.to_string_lossy().ends_with(".abv-import.c"))
        .expect("generated accelerated bridge");
    let source = std::fs::read_to_string(bridge).unwrap();
    assert!(source.contains("BRIEV_ABV_U8"), "byte port type missing");
    assert!(
        source.contains("{ \"input\", BRIEV_ABV_U8, 33,"),
        "exact byte length missing from bridge"
    );
    let host_ir = std::fs::read_to_string(dir.join("native/host.ll")).unwrap();
    assert!(
        host_ir.contains("[33 x i8]"),
        "the host Byte[33] buffers must be one byte per element, not Int-sized storage"
    );
    let wrong_name = r#"
import gpu: "./byte-copy.abv";
let input: Byte[32];
let output: Byte[33];
let status: Int = gpu.run(&input, &output);
when status != 0 { endprogram status; };
endprogram 0;
"#;
    std::fs::write(dir.join("wrong-length.bv"), wrong_name).unwrap();
    import_rejected(dir, "check", "wrong-length.bv", "Ptr<Byte[33]>");
    let wrong_type = r#"
import gpu: "./byte-copy.abv";
let input: UInt8[33];
let output: Byte[33];
let status: Int = gpu.run(&input, &output);
when status != 0 { endprogram status; };
endprogram 0;
"#;
    std::fs::write(dir.join("wrong-type.bv"), wrong_type).unwrap();
    import_rejected(dir, "check", "wrong-type.bv", "Ptr<Byte[33]>");
}

#[test]
fn signed_byte_ports_use_int8_host_buffers() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    let gpu = BYTE_COPY_ABV.replace("UInt8", "Int8");
    std::fs::write(dir.join("signed-copy.abv"), gpu).unwrap();
    let host = r#"
import gpu: "./signed-copy.abv";

let input: Int8[33];
let output: Int8[33];
foreach k in 0..33 { input[k] = (k - 16) as Int8; };
let status: Int = gpu.run(&input, &output);
when status != 0 { endprogram status; };
endprogram 0;
"#;
    std::fs::write(dir.join("host.bv"), host).unwrap();
    successful(run_in(dir, &["check", "host.bv"]));
    successful(run_in(dir, &["build", "host.bv", "--out", "native"]));
    let bridge = std::fs::read_dir(dir.join("native"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.to_string_lossy().ends_with(".abv-import.c"))
        .expect("generated accelerated bridge");
    let source = std::fs::read_to_string(bridge).unwrap();
    assert!(
        source.contains("BRIEV_ABV_I8"),
        "signed byte port type missing"
    );
    assert!(
        source.contains("{ \"input\", BRIEV_ABV_I8, 33,"),
        "signed byte length missing from bridge"
    );
}

#[test]
fn bit8_ports_parse_validate_and_copy_without_padding() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    let gpu = r#"
let i: Int = 0;
let input: Bit<8>[33];
let output: Bit<8>[33];
async node transfer [i < 33][i == 33] {
    output[i] = input[i];
    i = i + 1;
    term;
}
"#;
    std::fs::write(dir.join("bit8-copy.abv"), gpu).unwrap();
    let host = r#"
import gpu: "./bit8-copy.abv";

let input: Byte[33];
let output: Byte[33];
foreach k in 0..33 { input[k] = (k * 3) as Byte; };
let status: Int = gpu.run(&input, &output);
when status != 0 { endprogram status; };
endprogram 0;
"#;
    std::fs::write(dir.join("host.bv"), host).unwrap();
    successful(run_in(
        dir,
        &[
            "build",
            "bit8-copy.abv",
            "--backend",
            "spirv",
            "--out",
            "spv",
        ],
    ));
    validate_spirv_if_available(&dir.join("spv/bit8-copy.spv"));
    successful(run_in(
        dir,
        &["build", "bit8-copy.abv", "--backend", "ptx", "--out", "ptx"],
    ));
    assert!(dir.join("ptx/bit8-copy.ptx").is_file());
    successful(run_in(dir, &["check", "host.bv"]));
    successful(run_in(dir, &["build", "host.bv", "--out", "native"]));
    let bridge = std::fs::read_dir(dir.join("native"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.to_string_lossy().ends_with(".abv-import.c"))
        .expect("generated accelerated bridge");
    assert!(
        std::fs::read_to_string(bridge)
            .unwrap()
            .contains("BRIEV_ABV_U8")
    );
}

// 2026-12-18 (#281): byte arithmetic must keep its declared width and
// signedness in both backends. The unsigned snippet exercises wrapping and
// the signed one exercises arithmetic shift plus a negative guard; both
// images must validate (no 8-bit constant-width or stray-Int8-capability
// error, and a fixed signed comparison rather than u32 ordering).
#[test]
fn byte_arithmetic_wraps_and_validates_in_both_backends() {
    for element in ["UInt8", "Int8"] {
        let project = tempfile::tempdir().unwrap();
        let dir = project.path();
        let gpu = format!(
            r#"
let i: Int = 0;
let input: {element}[33];
let output: {element}[33];
async node transfer [i < 33][i == 33] {{
    let v: {element} = input[i];
    let wrapped: {element} = v + 1;
    let folded: {element} = (wrapped << 1) ^ (v & 7);
    output[i] = (((v + 1) as Int) as {element}) + folded;
    i = i + 1;
    term;
}}
"#
        );
        let stem = format!("byte-arith-{element}");
        std::fs::write(dir.join(format!("{stem}.abv")), gpu).unwrap();
        successful(run_in(
            dir,
            &[
                "build",
                &format!("{stem}.abv"),
                "--backend",
                "spirv",
                "--out",
                "spv",
            ],
        ));
        let image = dir.join(format!("spv/{stem}.spv"));
        validate_spirv_if_available(&image);
        if let Ok(dis) = Command::new("spirv-dis").arg(&image).output() {
            if dis.status.success() {
                let text = String::from_utf8_lossy(&dis.stdout);
                assert!(
                    text.contains("OpCapability StorageBuffer8BitAccess"),
                    "{element}: byte storage capability missing: {text}"
                );
                assert!(
                    text.contains("OpCapability Int8"),
                    "{element}: byte arithmetic must request Int8: {text}"
                );
                assert_eq!(
                    text.matches("OpCapability Int8").count(),
                    1,
                    "{element}: capability must be declared once: {text}"
                );
            }
        }
        successful(run_in(
            dir,
            &[
                "build",
                &format!("{stem}.abv"),
                "--backend",
                "ptx",
                "--out",
                "ptx",
            ],
        ));
        assert!(
            dir.join(format!("ptx/{stem}.ptx"))
                .metadata()
                .unwrap()
                .len()
                > 0
        );
    }
}

#[test]
fn byte_signedness_recasts_emit_valid_spirv() {
    for (source, target) in [("Int8", "UInt8"), ("UInt8", "Int8")] {
        let project = tempfile::tempdir().unwrap();
        let dir = project.path();
        let gpu = format!(
            r#"
let i: Int = 0;
let input: {source}[33];
let output: {target}[33];
async node recast [i < 33][i == 33] {{
    output[i] = input[i] as {target};
    i = i + 1;
    term;
}}
"#
        );
        let stem = format!("recast-{source}-to-{target}");
        std::fs::write(dir.join(format!("{stem}.abv")), gpu).unwrap();
        successful(run_in(
            dir,
            &[
                "build",
                &format!("{stem}.abv"),
                "--backend",
                "spirv",
                "--out",
                "spv",
            ],
        ));
        validate_spirv_if_available(&dir.join(format!("spv/{stem}.spv")));
    }
}

#[test]
fn byte_kernel_keeps_four_coalesced_lane_loads() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    let gpu = r#"
const M: Int = 16;
const K: Int = 128;
let i: Int = 0;
let weights: UInt8[2048];
let x: Float[128];
let partial: Float[512];

async node qgemv [i < M * 32][i == M * 32] {
    let row: Int = i / 32;
    let lane: Int = i - row * 32;
    let acc: Float = 0.0;
    foreach t in 0..4 {
        let byte_index: Int = row * K + t * 32 + lane;
        acc = acc + (weights[byte_index] as Float) * x[t * 32 + lane];
    };
    partial[i] = acc;
    i = i + 1;
    term;
}
"#;
    std::fs::write(dir.join("qlane.abv"), gpu).unwrap();
    let spirv = run_in(
        dir,
        &["build", "qlane.abv", "--backend", "spirv", "--out", "spv"],
    );
    assert!(
        spirv.status.success(),
        "{}",
        String::from_utf8_lossy(&spirv.stderr)
    );
    assert!(
        !String::from_utf8_lossy(&spirv.stderr).contains("cross-thread stride"),
        "coalesced byte probe must not report a stride warning: {}",
        String::from_utf8_lossy(&spirv.stderr)
    );
    validate_spirv_if_available(&dir.join("spv/qlane.spv"));
    let ptx = run_in(
        dir,
        &["build", "qlane.abv", "--backend", "ptx", "--out", "ptx"],
    );
    assert!(
        ptx.status.success(),
        "{}",
        String::from_utf8_lossy(&ptx.stderr)
    );
    assert!(dir.join("ptx/qlane.ptx").metadata().unwrap().len() > 0);
    let runner = std::fs::read_to_string(dir.join("spv/qlane_runner.c")).unwrap();
    assert!(
        runner.contains("{ \"weights\", BRIEV_ABV_U8, 2048,"),
        "byte weight port must keep the exact 2048-byte length"
    );
}

const PREPARED_REUSE_HOST: &str = r#"
import gpu: "./reduce.abv";

let data: Float32[2048];
let weights: Float32[32];
let result: Float32[2];

foreach k in 0..2048 { data[k] = (1 + k / 1024) as Float32; };
foreach k in 0..32 { weights[k] = 1.0 as Float32; };

let session = gpu.prepare();
when session <= 0 { endprogram 1; };
when gpu.upload_data(session, &data) != 0 { endprogram 2; };
when gpu.upload_weights(session, &weights) != 0 { endprogram 3; };

let bad: Int = 0;
foreach round in 0..8 {
    when gpu.execute(session) != 0 { endprogram 4; };
    when gpu.read_result(session, &result) != 0 { endprogram 5; };
    when result[0] != (1024 as Float32) || result[1] != (2048 as Float32) { bad = bad + 1; };
};
when bad != 0 { endprogram 6; };

foreach k in 0..2048 { data[k] = 0.0 as Float32; };
foreach k in 0..32 { weights[k] = 2.0 as Float32; };

let t0: Int = ClockMonotonicNs#();
foreach round in 0..100 {
    when gpu.execute(session) != 0 { endprogram 7; };
};
let t1: Int = ClockMonotonicNs#();
when t1 < t0 { endprogram 8; };
when gpu.read_result(session, &result) != 0 { endprogram 9; };
when result[0] != (1024 as Float32) || result[1] != (2048 as Float32) { endprogram 10; };
when gpu.close(session) != 0 { endprogram 11; };
endprogram Print#(result[1] as Int);
"#;

#[test]
fn prepared_reuse_host_compiles_with_explicit_wall_timing() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    std::fs::write(dir.join("reduce.abv"), PREPARED_GPU).unwrap();
    std::fs::write(dir.join("host.bv"), PREPARED_REUSE_HOST).unwrap();
    successful(run_in(dir, &["check", "host.bv"]));
    successful(run_in(dir, &["build", "host.bv", "--out", "native"]));
    assert!(dir.join("native/host").is_file());
}

#[test]
#[ignore = "requires a resident Vulkan or CUDA device"]
fn prepared_reuse_reseeds_once_and_rearms_one_hundred_launches() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    std::fs::write(dir.join("reduce.abv"), PREPARED_GPU).unwrap();
    std::fs::write(dir.join("host.bv"), PREPARED_REUSE_HOST).unwrap();
    let output = run_in_with_env(
        dir,
        &["run", "host.bv", "--out", "native"],
        &[("BRIEV_ABV_TRACE_WAITS", "1")],
    );
    let text = String::from_utf8_lossy(&output.stderr).into_owned();
    let stdout = successful(output);
    assert_eq!(stdout.lines().last(), Some("2048"));
    assert_eq!(
        text.matches("completion initial projection commands=0")
            .count(),
        1,
        "prepared session must seed the projection once: {text}"
    );
    assert!(
        !text.contains("completion synchronous upload"),
        "100 re-armed launches must not upload arrays again: {text}"
    );
}

#[test]
fn prepared_ports_use_the_imported_buffer_types() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    std::fs::write(dir.join("reduce.abv"), PREPARED_GPU).unwrap();
    std::fs::write(dir.join("host.bv"), PREPARED_HOST).unwrap();
    successful(run_in(dir, &["check", "host.bv"]));
    std::fs::write(
        dir.join("host.bv"),
        PREPARED_HOST.replace("weights: Float32[32]", "weights: Float32[31]"),
    )
    .unwrap();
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
    let host = PREPARED_HOST.replace(
        "when gpu.close(session)",
        r#"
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
        when gpu.close(next)"#,
    );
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
        &[
            "build",
            "kernel.bv",
            "--backend",
            "ptx",
            "--accel=force",
            "--out",
            ".",
        ],
    ));
    assert!(dir.join("kernel.ptx").metadata().unwrap().len() > 0);
    let runner = std::fs::read_to_string(dir.join("kernel_runner.c")).unwrap();
    assert!(runner.contains("kernel node 'k'"));
    assert!(runner.contains("host node 'r'"));
}

#[test]
fn matrix_ports_preserve_rectangular_extents_and_element_type() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    let device = r#"import { Matrix } from "std/types/tensor.bv";
let source: Matrix<Float32, 2, 3>;
let result: Matrix<Float32, 2, 3>;
let i: Int = 0;
async node copy_cells [i < 6][i == 6] {
    result[i] = source[i] * 2.0;
    i = i + 1;
    term;
};"#;
    let host = r#"import gpu: "./cells.abv";
let source: Float32[6];
let result: Float32[6];
let session: Int = gpu.prepare();
when gpu.upload_source(session, &source) != 0 { endprogram 2; };
when gpu.execute(session) != 0 { endprogram 3; };
when gpu.read_result(session, &result) != 0 { endprogram 4; };
endprogram gpu.close(session);"#;
    std::fs::write(dir.join("cells.abv"), device).unwrap();
    std::fs::write(dir.join("host.bv"), host).unwrap();
    successful(run_in(dir, &["check", "host.bv"]));
    successful(run_in(dir, &["build", "cells.abv", "--out", "vk"]));
    validate_spirv_if_available(&dir.join("vk/cells.spv"));
    successful(run_in(
        dir,
        &["build", "cells.abv", "--backend", "ptx", "--out", "cuda"],
    ));
    for wrong in [
        host.replace("source: Float32[6]", "source: Float32[3]"),
        host.replace("result: Float32[6]", "result: Int[6]"),
    ] {
        std::fs::write(dir.join("bad.bv"), wrong).unwrap();
        import_rejected(dir, "check", "bad.bv", "Ptr<Float[6]>");
    }
}

#[test]
#[ignore = "requires a resident Vulkan or CUDA device"]
fn matrix_position_transform_runs_on_device() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    std::fs::write(
        dir.join("transform.abv"),
        include_str!("../examples/gpu/transform/transform.abv"),
    )
    .unwrap();
    std::fs::write(
        dir.join("host.bv"),
        include_str!("../examples/gpu/transform/host.bv"),
    )
    .unwrap();
    let output = successful(run_in(dir, &["run", "host.bv", "--out", "native"]));
    assert_eq!(output.lines().last(), Some("16"));
}

#[test]
fn matrix_extents_must_fit_the_device_projection() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    // Exercise a user-defined shape, including depth and byte-size overflow.
    let device = r#"type Grid<T, R, C, D> { spec Rows: R; spec Cols: C; spec Depth: D; };
let input: Grid<Float32, 2, 3, 4>;
let result: Float32[24];
let i: Int = 0;
async node copy_grid [i < 24][i == 24] {
    result[i] = input[i] * 2.0;
    i = i + 1;
    term;
};"#;
    std::fs::write(dir.join("grid.abv"), device).unwrap();
    successful(run_in(dir, &["build", "grid.abv", "--out", "vk"]));
    validate_spirv_if_available(&dir.join("vk/grid.spv"));
    let runner = std::fs::read_to_string(dir.join("vk/grid_runner.c")).unwrap();
    assert!(runner.contains("\"input\", BRIEV_ABV_F32, 24,"));
    for dims in ["0, 3, 4", "65536, 65536, 1", "32768, 32768, 1"] {
        std::fs::write(dir.join("grid.abv"), device.replace("2, 3, 4", dims)).unwrap();
        import_rejected(dir, "build", "grid.abv", "invalid GPU buffer dimensions");
    }
}

const VECTOR_PRODUCT: &str = include_str!("../examples/gpu/vector_product/product.abv");
const VECTOR_HOST: &str = include_str!("../examples/gpu/vector_product/host.bv");
const MATRIX_PRODUCT: &str = r#"
import { Matrix } from "std/types/tensor.bv";
let a: Matrix<Float32, 2, 3>;
let b: Matrix<Float32, 3, 2>;
let y: Matrix<Float32, 2, 2>;
let i: Int = 0;
const Count: Int = 2 * 2;
async node product [i < Count][i == Count] {
    y = a * b;
    i = i + 1;
    term;
};
"#;
const MATRIX_HOST: &str = r#"
import gpu: "./product.abv";
let a: Float32[6] = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
let b: Float32[6] = [7.0, 8.0, 9.0, 10.0, 11.0, 12.0];
let y: Float32[4];
let session: Int = gpu.prepare();
when gpu.upload_a(session, &a) != 0 { endprogram 2; };
when gpu.upload_b(session, &b) != 0 { endprogram 3; };
when gpu.execute(session) != 0 { endprogram 4; };
when gpu.read_y(session, &y) != 0 { endprogram 5; };
when gpu.close(session) != 0 { endprogram 6; };
when y[0] != 58.0 || y[1] != 64.0 || y[2] != 139.0 || y[3] != 154.0 { endprogram 7; };
endprogram Print#(4);
"#;

fn product_project(device: &str, host: &str) -> tempfile::TempDir {
    let project = tempfile::tempdir().unwrap();
    std::fs::write(project.path().join("product.abv"), device).unwrap();
    std::fs::write(project.path().join("host.bv"), host).unwrap();
    project
}

#[test]
fn tensor_product_builds_for_spirv_and_ptx() {
    for (device, host) in [(VECTOR_PRODUCT, VECTOR_HOST), (MATRIX_PRODUCT, MATRIX_HOST)] {
        let project = product_project(device, host);
        let dir = project.path();
        successful(run_in(dir, &["check", "host.bv"]));
        for backend in ["vulkan", "ptx"] {
            successful(run_in(
                dir,
                &[
                    "build",
                    "product.abv",
                    "--backend",
                    backend,
                    "--out",
                    backend,
                ],
            ));
        }
        validate_spirv_if_available(&dir.join("vulkan/product.spv"));
        assert!(dir.join("ptx/product.ptx").metadata().unwrap().len() > 0);
    }
}

#[test]
#[ignore = "requires a resident Vulkan or CUDA device"]
fn tensor_product_runs_on_device() {
    for (device, host, count) in [
        (VECTOR_PRODUCT, VECTOR_HOST, "6"),
        (MATRIX_PRODUCT, MATRIX_HOST, "4"),
    ] {
        let project = product_project(device, host);
        let output = successful(run_in(
            project.path(),
            &["run", "host.bv", "--out", "native"],
        ));
        assert_eq!(output.lines().last(), Some(count));
    }
}

#[test]
fn tensor_product_rejects_bad_dimensions_aliases_and_partial_dispatch() {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    for (old, new, diagnostic) in [
        ("Vector<Float32, 4>", "Vector<Float32, 3>", "cannot produce"),
        ("Vector<Float32, 3>", "Vector<Float32, 4>", "cannot produce"),
        (
            "Vector<Float32, 4>",
            "Vector<Int, 4>",
            "element types must agree",
        ),
        ("result = matrix", "position = matrix", "in-place"),
        ("i < 3", "i < 2", "expected 3 work items"),
        ("i == 3", "i == 2", "completion guard"),
        ("i: Int = 0", "i: Int = 1", "start at zero"),
        ("i = i + 1", "i = i + 2", "follow the assignment"),
        ("i: Int = 0", "i: Int8 = 0", "type Int"),
        ("i < 3", "i < i", "expected 3 work items"),
    ] {
        let source = VECTOR_PRODUCT.replace(old, new);
        assert_ne!(source, VECTOR_PRODUCT);
        std::fs::write(dir.join("bad.abv"), source).unwrap();
        import_rejected(dir, "check", "bad.abv", diagnostic);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn native_dispatch_requires_runtime_at_link_time_only() {
    use std::os::unix::fs::symlink;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    for resource in ["config", "plugins", "glue", "std", "spec"] {
        if root.join(resource).exists() {
            symlink(root.join(resource), home.join(resource)).unwrap();
        }
    }
    std::fs::create_dir_all(home.join("lib/runtime")).unwrap();
    for entry in std::fs::read_dir(root.join("lib")).unwrap().flatten() {
        if entry.file_name() != "runtime" {
            symlink(entry.path(), home.join("lib").join(entry.file_name())).unwrap();
        }
    }
    for entry in std::fs::read_dir(root.join("lib/runtime"))
        .unwrap()
        .flatten()
    {
        if entry.path().extension().is_none_or(|ext| ext != "a") {
            symlink(
                entry.path(),
                home.join("lib/runtime").join(entry.file_name()),
            )
            .unwrap();
        }
    }
    let file = root.join("benchmarks/nbody_newton_accel.bv");
    let build = |flags: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_brievc"))
            .arg("build")
            .arg(&file)
            .arg("--out")
            .arg(home)
            .args(["--optimize-budget", "2048"])
            .args(flags)
            .env("BRIEV_HOME", home)
            .current_dir(home)
            .output()
            .unwrap()
    };
    let ir = build(&["--llvm"]);
    assert!(
        ir.status.success(),
        "{}",
        String::from_utf8_lossy(&ir.stderr)
    );
    let missing = build(&[]);
    let error = String::from_utf8_lossy(&missing.stderr);
    assert!(
        !missing.status.success() && error.contains("missing GPU runtime"),
        "{error}"
    );
    for name in ["libbriev_accel_rt.a", "libbriev_gpu_rt.a"] {
        symlink(
            root.join("target/compiler-in-briv").join(name),
            home.join("lib/runtime").join(name),
        )
        .unwrap();
    }
    let linked = build(&[]);
    assert!(
        linked.status.success(),
        "{}",
        String::from_utf8_lossy(&linked.stderr)
    );
    assert!(home.join("nbody_newton_accel").is_file());
}
