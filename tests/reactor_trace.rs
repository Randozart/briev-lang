// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! #278: native reactor trace and stall diagnostics.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const TRACE_SOURCE: &str = r#"
let phase: Int = 0;
let body_only: Int = 0;
node step [phase == 0][phase == 1] {
    body_only = 1;
    phase = 1;
    term;
};
node done [phase == 1][true] {
    endprogram 0;
};
"#;

const ORDERED_SOURCE: &str = r#"
let phase: Int = 0;
let flag1: Int = 0;
let flag2: Int = 0;
async on thread 1 node work1 [phase == 0 && flag1 == 0][flag1 == 1] {
    flag1 = 1;
    term;
};
async on thread 2 node work2 [phase == 0 && flag2 == 0][flag2 == 1] {
    flag2 = 1;
    term;
};
async node adv [phase == 0 && flag1 == 1 && flag2 == 1][true] {
    phase = 1;
    endprogram 0;
};
"#;

fn brievc() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_brievc"))
}

fn scratch(tag: &str) -> PathBuf {
    let dir = common::scratch_root("reactor_trace").join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn write_source(dir: &Path, source: &str) -> PathBuf {
    let path = dir.join("program.bv");
    std::fs::write(&path, source).expect("write source");
    path
}

fn run_brievc(args: &[&str], cache: &Path) -> Output {
    Command::new(brievc())
        .args(args)
        .env("XDG_CACHE_HOME", cache)
        .output()
        .expect("spawn brievc")
}

fn build(dir: &Path, source: &str, extra: &[&str]) -> PathBuf {
    let source_path = write_source(dir, source);
    let out_dir = dir.join("out");
    std::fs::create_dir_all(&out_dir).expect("create out dir");
    let mut args = vec![
        "build",
        source_path.to_str().expect("source path"),
        "--out",
        out_dir.to_str().expect("out path"),
    ];
    args.extend_from_slice(extra);
    let output = run_brievc(&args, &dir.join("cache"));
    assert!(
        output.status.success(),
        "build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    out_dir.join("program")
}

fn run_with_timeout(binary: &Path) -> Output {
    Command::new("timeout")
        .args(["-k", "2", "10"])
        .arg(binary)
        .output()
        .expect("spawn traced program")
}

#[test]
fn trace_reactor_prints_each_node_and_operand_on_stderr() {
    let dir = scratch("basic");
    let binary = build(&dir, TRACE_SOURCE, &["--trace-reactor"]);
    let run = run_with_timeout(&binary);
    assert_eq!(
        run.status.code(),
        Some(0),
        "traced program failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(
        run.stdout.is_empty(),
        "trace must not leak into stdout: {}",
        String::from_utf8_lossy(&run.stdout)
    );
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("tick=1 node=step fire=true phase=0 body_only=0"),
        "{stderr}"
    );
    assert!(
        stderr.contains("tick=1 node=done fire=true phase=1"),
        "{stderr}"
    );
}

#[test]
fn trace_reactor_stays_a_no_op_in_default_ir() {
    let dir = scratch("default-ir");
    let source_path = write_source(&dir, TRACE_SOURCE);
    let normal_out = dir.join("normal");
    let traced_out = dir.join("traced");
    std::fs::create_dir_all(&normal_out).expect("normal out");
    std::fs::create_dir_all(&traced_out).expect("traced out");

    let normal = run_brievc(
        &[
            "build",
            source_path.to_str().expect("source"),
            "--llvm",
            "--out",
            normal_out.to_str().expect("normal out"),
        ],
        &dir.join("cache"),
    );
    assert!(
        normal.status.success(),
        "{}",
        String::from_utf8_lossy(&normal.stderr)
    );
    let normal_ir = std::fs::read_to_string(normal_out.join("program.ll")).expect("normal IR");
    assert!(!normal_ir.contains("briev_reactor_trace"));
    assert!(!normal_ir.contains("briev.rtrace"));

    let traced = run_brievc(
        &[
            "build",
            source_path.to_str().expect("source"),
            "--llvm",
            "--trace-reactor",
            "--out",
            traced_out.to_str().expect("traced out"),
        ],
        &dir.join("cache"),
    );
    assert!(
        traced.status.success(),
        "{}",
        String::from_utf8_lossy(&traced.stderr)
    );
    let traced_ir = std::fs::read_to_string(traced_out.join("program.ll")).expect("traced IR");
    assert!(traced_ir.contains("declare void @briev_reactor_trace_begin"));
    assert!(traced_ir.contains("@briev.rtrace.str.0"));
}

#[test]
fn ordered_worker_trace_is_sampled_before_release() {
    let dir = scratch("ordered");
    let binary = build(&dir, ORDERED_SOURCE, &["--trace-reactor"]);
    let run = run_with_timeout(&binary);
    assert_eq!(
        run.status.code(),
        Some(0),
        "ordered traced program failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("tick=1 node=work1 fire=true phase=0 flag1=0"),
        "{stderr}"
    );
    assert!(
        stderr.contains("tick=1 node=adv fire=false phase=0 flag1=0 flag2=0"),
        "{stderr}"
    );
    assert!(
        stderr.contains("tick=2 node=adv fire=true phase=0 flag1=1 flag2=1"),
        "{stderr}"
    );

    let source_path = dir.join("program.bv");
    let ir_dir = dir.join("ir");
    std::fs::create_dir_all(&ir_dir).expect("ir dir");
    let ir = run_brievc(
        &[
            "build",
            source_path.to_str().expect("source"),
            "--llvm",
            "--trace-reactor",
            "--out",
            ir_dir.to_str().expect("ir dir"),
        ],
        &dir.join("cache"),
    );
    assert!(
        ir.status.success(),
        "{}",
        String::from_utf8_lossy(&ir.stderr)
    );
    let ll = std::fs::read_to_string(ir_dir.join("program.ll")).expect("IR");
    let sampler_start = ll
        .find("define internal void @__briev_sample_worker_guards")
        .expect("ordered sampler");
    let sampler = &ll[sampler_start..];
    let sampler_end = sampler.find("\ndefine ").unwrap_or(sampler.len());
    assert!(
        sampler[..sampler_end].contains("call void @briev_reactor_trace_begin"),
        "ordered guards must be traced in the pre-release sampler"
    );
}

#[test]
fn stall_dump_continues_and_abort_exits_nonzero() {
    let dir = scratch("stall-continue");
    let continue_source = r#"
let start: Int = ClockMonotonicNs#();
async node stalled_until_clock [ClockMonotonicNs#() - start > 200000000][true] {
    endprogram 0;
};
"#;
    let binary = build(&dir, continue_source, &["--reactor-stall-ms=30"]);
    let run = run_with_timeout(&binary);
    assert_eq!(
        run.status.code(),
        Some(0),
        "stall-continuing program failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(stderr.contains("reactor idle: no node fired"), "{stderr}");
    assert!(
        stderr.contains("worker=0 tick=") && stderr.contains("node=stalled_until_clock fire=false"),
        "{stderr}"
    );

    let abort_dir = scratch("stall-abort");
    let abort_source = r#"
let flag: Int = 0;
async node stuck [flag == 1][true] {
    term;
};
"#;
    let binary = build(
        &abort_dir,
        abort_source,
        &["--reactor-stall-ms=20", "--reactor-stall-abort"],
    );
    let run = run_with_timeout(&binary);
    assert_eq!(run.status.code(), Some(1), "stall abort must exit nonzero");
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(stderr.contains("reactor idle: no node fired"), "{stderr}");
    assert!(stderr.contains("worker=0 tick="), "{stderr}");
    assert!(stderr.contains("node=stuck fire=false flag=0"), "{stderr}");
}

#[test]
fn worker_that_enters_a_node_and_never_completes_is_reported_as_a_stall() {
    let dir = scratch("worker-stall");
    let source = r#"
let ready: Int = 0;
frgn pause() -> Int from #System;
async on thread 1 node hang [ready == 0][true] {
    let rc: Int = pause();
    term;
};
async node idle [ready == 1][true] {
    endprogram 0;
};
"#;
    let binary = build(
        &dir,
        source,
        &["--reactor-stall-ms=30", "--reactor-stall-abort"],
    );
    let run = run_with_timeout(&binary);
    assert_eq!(
        run.status.code(),
        Some(1),
        "worker stall abort must exit nonzero: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(stderr.contains("reactor stall: worker=1"), "{stderr}");
    assert!(
        stderr.contains("node=hang fire=true") && stderr.contains("worker=1 tick="),
        "stall dump must identify the entered node and worker: {stderr}"
    );
}

#[test]
fn test_mode_forwards_trace_stderr_without_touching_golden_stdout() {
    let dir = scratch("test-mode");
    let fixture_dir = dir.join("fixture");
    std::fs::create_dir_all(&fixture_dir).expect("fixture dir");
    let fixture = fixture_dir.join("program.bv");
    std::fs::write(&fixture, TRACE_SOURCE).expect("write fixture");
    std::fs::write(fixture_dir.join("program.golden"), "").expect("write golden");

    let output = run_brievc(
        &[
            "test",
            "--trace-reactor",
            "--out",
            dir.join("test-out").to_str().expect("test out path"),
            fixture.to_str().expect("fixture path"),
        ],
        &dir.join("cache"),
    );
    assert!(
        output.status.success(),
        "test mode failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("tick=1 node=step fire=true phase=0"),
        "{stderr}"
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("PASS"));
}

#[test]
fn invalid_trace_flags_are_diagnosed() {
    let dir = scratch("invalid-flags");
    let source_path = write_source(&dir, TRACE_SOURCE);
    let cache = dir.join("cache");
    let source = source_path.to_str().expect("source");

    let abort_without_ms = run_brievc(&["build", "--reactor-stall-abort", source], &cache);
    assert!(!abort_without_ms.status.success());
    assert!(
        String::from_utf8_lossy(&abort_without_ms.stderr)
            .contains("--reactor-stall-abort requires --reactor-stall-ms=N")
    );

    let zero = run_brievc(&["build", "--reactor-stall-ms=0", source], &cache);
    assert!(!zero.status.success());
    assert!(
        String::from_utf8_lossy(&zero.stderr).contains("--reactor-stall-ms must be a positive")
    );

    let wrong_backend = run_brievc(
        &["build", "--trace-reactor", "--backend", "webstack", source],
        &cache,
    );
    assert!(!wrong_backend.status.success());
    assert!(
        String::from_utf8_lossy(&wrong_backend.stderr).contains("require the native LLVM backend")
    );
}

#[test]
fn trace_reactor_formats_unsigned_integers_without_sign_extension() {
    let dir = scratch("unsigned");
    let source = r#"
let small: UInt8 = 200;
let wide: UInt32 = 3000000000;
node look [small == 200 && wide == 3000000000][true] {
    endprogram 0;
};
"#;
    let binary = build(&dir, source, &["--trace-reactor"]);
    let run = run_with_timeout(&binary);
    assert_eq!(
        run.status.code(),
        Some(0),
        "unsigned trace program failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("node=look fire=true small=200 wide=3000000000"),
        "{stderr}"
    );
    assert!(
        !stderr.contains("small=-56"),
        "signed rendering leaked: {stderr}"
    );
}

#[test]
fn parallel_reactor_trace_reports_each_node_and_tick() {
    let dir = scratch("parallel-async");
    let source = r#"
let i: Int = 0;
let j: Int = 0;
let bound: Int = 1 + 2;
async node a [i < bound][i == bound] {
    i = i + 1;
    term;
};
async node b [j < bound][j == bound] {
    j = j + 1;
    term;
};
"#;
    let binary = build(&dir, source, &["--trace-reactor"]);
    let run = run_with_timeout(&binary);
    assert_eq!(
        run.status.code(),
        Some(0),
        "parallel traced program failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let stderr = String::from_utf8_lossy(&run.stderr);
    for tick in 1..=3 {
        assert!(
            stderr.contains(&format!("tick={tick} node=a fire=true i={}", tick - 1)),
            "missing node a tick {tick}: {stderr}"
        );
        assert!(
            stderr.contains(&format!("tick={tick} node=b fire=true j={}", tick - 1)),
            "missing node b tick {tick}: {stderr}"
        );
    }
}

#[test]
fn run_subcommand_forwards_trace_stderr() {
    let dir = scratch("run-mode");
    let source_path = write_source(&dir, TRACE_SOURCE);
    let out_dir = dir.join("out");
    let output = run_brievc(
        &[
            "run",
            source_path.to_str().expect("source"),
            "--out",
            out_dir.to_str().expect("out"),
            "--trace-reactor",
        ],
        &dir.join("cache"),
    );
    assert!(
        output.status.success(),
        "brievc run failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains("tick="),
        "trace must not leak into stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("tick=1 node=step fire=true phase=0"),
        "{stderr}"
    );
}
