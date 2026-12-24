//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! PE-0 proof-deficit census integration tests.
//!
//! The census is a diagnostic (`BRIEV_PROOF_CENSUS`): it must record real
//! emitted sites, report authoritative positive floors, distinguish
//! semantic `proven_unconsumed` gaps, and never change emitted IR.

mod common;

use briev_compiler::proof_census::{SiteKind, SiteRecord, SiteSource, Status};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn scratch(name: &str) -> PathBuf {
    let dir = common::scratch_root("proof_census").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create proof_census scratch dir");
    dir
}

fn compile_fixture(src: &Path, out_dir: &Path, envs: &[(&str, &str)]) -> Output {
    std::fs::create_dir_all(out_dir).expect("create out dir");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_brievc"));
    cmd.arg("build")
        .arg(src)
        .arg("--llvm")
        .arg("--out")
        .arg(out_dir)
        .arg("--stdlib-path")
        .arg(root().join("lib/std"));
    // Never inherit a caller's census settings: each test controls them.
    cmd.env_remove("BRIEV_PROOF_CENSUS");
    cmd.env_remove("BRIEV_PROOF_CENSUS_OUT");
    for (key, value) in envs {
        cmd.env(key, value);
    }
    cmd.output().expect("spawn brievc")
}

fn parse_records(path: &Path) -> Vec<SiteRecord> {
    let text = std::fs::read_to_string(path).expect("read census JSONL");
    let records: Vec<SiteRecord> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("valid census SiteRecord JSONL"))
        .collect();
    assert!(
        !records.is_empty(),
        "a compile with census enabled must record a positive floor; got empty {}",
        path.display()
    );
    records
}

fn sum_kind(records: &[SiteRecord], kind: SiteKind) -> u64 {
    records
        .iter()
        .filter(|record| record.kind == kind)
        .map(|record| record.count)
        .sum()
}

fn sum_obligation(records: &[SiteRecord], obligation: &str) -> u64 {
    records
        .iter()
        .filter(|record| record.obligation == obligation)
        .map(|record| record.count)
        .sum()
}

fn extract_function<'a>(ir: &'a str, name: &str) -> &'a str {
    let needle = format!("define void @{name}(");
    let start = ir
        .find(&needle)
        .unwrap_or_else(|| panic!("missing function {name}"));
    let rest = &ir[start..];
    let end = rest.find("\n}\n").expect("function end") + 3;
    &rest[..end]
}

const GUARDED: &str = r#"
let x: Int = 0;
let j: Int = 0;

node n [j < 2][j == 2] {
    when j == 0 {
        x = 1;
    };
    j = j + 1;
    when j == 2 {
        endprogram 0;
    };
    term;
};
"#;

const UNGUARDED: &str = r#"
let j: Int = 0;

node n [j < 2][j == 2] {
    j = j + 1;
    term;
};
"#;

fn census_env<'a>(jsonl: &'a Path) -> [(&'a str, &'a str); 2] {
    [
        ("BRIEV_PROOF_CENSUS", "jsonl"),
        (
            "BRIEV_PROOF_CENSUS_OUT",
            jsonl.to_str().expect("utf-8 path"),
        ),
    ]
}

#[test]
fn guarded_fixture_records_sites_keeps_ir_identical_and_has_floors() {
    let dir = scratch("guarded");
    let src = dir.join("guarded.bv");
    std::fs::write(&src, GUARDED).expect("write guarded fixture");

    let off_dir = dir.join("off");
    let off = compile_fixture(&src, &off_dir, &[]);
    let off_stderr = String::from_utf8_lossy(&off.stderr).to_string();
    assert!(
        off.status.success(),
        "census-off build failed:\n{off_stderr}"
    );
    assert!(
        !off_stderr.contains("PROOF_CENSUS"),
        "census-off build must not emit census diagnostics:\n{off_stderr}"
    );

    let on_dir = dir.join("on");
    let jsonl = dir.join("guarded.jsonl");
    let on = compile_fixture(&src, &on_dir, &census_env(&jsonl));
    let on_stderr = String::from_utf8_lossy(&on.stderr).to_string();
    assert!(on.status.success(), "census-on build failed:\n{on_stderr}");

    let off_ir = std::fs::read(off_dir.join("guarded.ll")).expect("read off IR");
    let on_ir = std::fs::read(on_dir.join("guarded.ll")).expect("read on IR");
    assert_eq!(
        off_ir, on_ir,
        "the proof census is diagnostic only and must not change emitted IR"
    );

    let records = parse_records(&jsonl);
    assert!(
        sum_kind(&records, SiteKind::GuardBranch) >= 1,
        "guarded fixture must record at least one guard_branch site: {records:?}"
    );
    assert!(
        sum_obligation(&records, "ir.functions") >= 1,
        "scanner floor ir.functions must be positive: {records:?}"
    );
    assert!(
        sum_obligation(&records, "ir.lines") >= 1,
        "scanner floor ir.lines must be positive: {records:?}"
    );
    assert_eq!(
        sum_obligation(&records, "census.complete"),
        1,
        "exactly one completion marker per compile: {records:?}"
    );
    assert!(
        sum_kind(&records, SiteKind::Load) >= 1,
        "scanner must report emitted loads: {records:?}"
    );
    assert!(
        !records
            .iter()
            .any(|record| matches!(record.kind, SiteKind::AccelGate | SiteKind::AccelInvalidate)),
        "a non-accel fixture must not record accel sites: {records:?}"
    );
    assert!(
        records
            .iter()
            .any(|record| record.kind == SiteKind::ModuleSummary
                && record.obligation == "census.complete"
                && record.source == SiteSource::Structural),
        "completion marker is a structural module_summary: {records:?}"
    );
}

#[test]
fn unguarded_control_has_no_guard_branch_records() {
    let dir = scratch("unguarded");
    let src = dir.join("unguarded.bv");
    std::fs::write(&src, UNGUARDED).expect("write unguarded fixture");
    let out_dir = dir.join("out");
    let jsonl = dir.join("unguarded.jsonl");
    let run = compile_fixture(&src, &out_dir, &census_env(&jsonl));
    let stderr = String::from_utf8_lossy(&run.stderr).to_string();
    assert!(run.status.success(), "unguarded build failed:\n{stderr}");

    let records = parse_records(&jsonl);
    assert_eq!(
        sum_kind(&records, SiteKind::GuardBranch),
        0,
        "the guard_branch hook must not fire on a program with no when-guard: {records:?}"
    );
    // The floor and completion markers are still present, so the zero above
    // is a real zero rather than an absent census.
    assert!(sum_obligation(&records, "ir.functions") >= 1);
    assert_eq!(sum_obligation(&records, "census.complete"), 1);
}

#[test]
fn accel_cpu_lane_consumes_loop_fact_and_batches_the_map() {
    let dir = scratch("accel");
    let src = root().join("benchmarks/nbody_newton_accel.bv");
    let out_dir = dir.join("accel-out");
    let jsonl = dir.join("accel.jsonl");
    let run = compile_fixture(&src, &out_dir, &census_env(&jsonl));
    let stderr = String::from_utf8_lossy(&run.stderr).to_string();
    assert!(run.status.success(), "accel build failed:\n{stderr}");

    let records = parse_records(&jsonl);
    assert!(
        records
            .iter()
            .any(|record| record.kind == SiteKind::AccelGate),
        "accel wrapper must record its verdict/probe gate: {records:?}"
    );
    let invalidates: u64 = records
        .iter()
        .filter(|record| record.kind == SiteKind::AccelInvalidate)
        .map(|record| record.count)
        .sum();
    assert_eq!(
        invalidates, 2,
        "one resident invalidation per accel CPU lane: {records:?}"
    );

    let gpu_claims: Vec<_> = records
        .iter()
        .filter(|record| record.obligation == "accel.work_item_map.gpu_dispatch")
        .collect();
    assert_eq!(gpu_claims.len(), 2, "two GPU dispatch claims");
    assert!(gpu_claims.iter().all(|record| {
        record.status == Status::Consumed
            && record.fact.as_deref() == Some("accel.work_item_map")
            && record.obligation.contains("gpu")
    }));

    let cpu_claims: Vec<_> = records
        .iter()
        .filter(|record| record.obligation == "accel.work_item_map.cpu_counted_loop")
        .collect();
    assert_eq!(cpu_claims.len(), 2, "two CPU counted-loop claims");
    assert!(cpu_claims.iter().all(|record| {
        record.status == Status::Consumed
            && record
                .fact
                .as_deref()
                .is_some_and(|fact| fact.starts_with("loop/callable/"))
            && record.consumer.as_deref() == Some("llvm.accel_cpu_counted_batch")
            && record.obligation.contains("cpu")
    }));
    assert!(
        !records.iter().any(|record| {
            record.obligation == "accel.work_item_map.cpu_counted_loop"
                && record.status == Status::ProvenUnconsumed
        }),
        "CPU work-item map must be consumed, not proven-unconsumed: {records:?}"
    );

    let ll_path = out_dir.join("nbody_newton_accel.ll");
    let ir = std::fs::read_to_string(&ll_path).expect("read emitted IR");
    for name in ["init_bodies", "step_bodies"] {
        let wrapper = extract_function(&ir, &format!("txn_{name}"));
        let (_, after_gpu_label) = wrapper
            .split_once("\naccel_gpu:\n")
            .expect("wrapper must contain the GPU lane");
        let (gpu_lane, cpu_part) = after_gpu_label
            .split_once("\naccel_cpu:\n")
            .expect("wrapper must contain the CPU lane");
        let cpu_lane = cpu_part.split("\n}\n").next().expect("cpu lane body");
        assert_eq!(
            gpu_lane.matches("briev_accel_launch").count(),
            1,
            "GPU lane must dispatch once for {name}: {gpu_lane}"
        );
        assert!(
            !gpu_lane.contains("accel_cpu.cond"),
            "GPU claim must stay GPU-only for {name}: {gpu_lane}"
        );
        assert_eq!(
            cpu_lane
                .matches(&format!("call void @txn_{name}_cpu(ptr %state)"))
                .count(),
            1,
            "CPU loop body must call the single-item body for {name}: {cpu_lane}"
        );
        assert!(
            cpu_lane.contains("accel_cpu.cond:"),
            "CPU lane must emit its counted loop for {name}: {cpu_lane}"
        );
        assert_eq!(
            cpu_lane
                .matches("call void @briev_accel_invalidate_resident()")
                .count(),
            1,
            "CPU batch must invalidate once after the batch for {name}: {cpu_lane}"
        );
    }

    // Negative control: a non-accel build records no accel sites.
    let guarded_src = dir.join("guarded.bv");
    std::fs::write(&guarded_src, GUARDED).expect("write guarded control");
    let control_out = dir.join("guarded-out");
    let control_jsonl = dir.join("guarded.jsonl");
    let control = compile_fixture(&guarded_src, &control_out, &census_env(&control_jsonl));
    assert!(
        control.status.success(),
        "guarded control build failed:\n{}",
        String::from_utf8_lossy(&control.stderr)
    );
    let control_records = parse_records(&control_jsonl);
    assert!(
        !control_records
            .iter()
            .any(|record| matches!(record.kind, SiteKind::AccelGate | SiteKind::AccelInvalidate)),
        "non-accel program must not record accel sites: {control_records:?}"
    );
}

#[test]
fn countdown_eligibility_consumes_the_canonical_loop_fact() {
    let dir = scratch("countdown-descriptor");
    let src = dir.join("countdown.bv");
    std::fs::write(
        &src,
        r#"let count: Int = 0;
node tick [count < 10][count == 10] {
    count = count + 1;
    when count % 5 == 0 {
        println!(count);
    };
    term;
};
"#,
    )
    .expect("write countdown fixture");
    let out_dir = dir.join("out");
    let jsonl = dir.join("countdown.jsonl");
    let run = compile_fixture(&src, &out_dir, &census_env(&jsonl));
    let stderr = String::from_utf8_lossy(&run.stderr).to_string();
    assert!(run.status.success(), "countdown build failed:\n{stderr}");

    let records = parse_records(&jsonl);
    let claim = records
        .iter()
        .find(|record| record.obligation == "loop.countdown.eligibility")
        .unwrap_or_else(|| panic!("missing countdown descriptor claim: {records:?}"));
    assert_eq!(claim.status, Status::Consumed);
    assert!(
        claim
            .fact
            .as_deref()
            .is_some_and(|fact| fact.starts_with("loop/callable/")),
        "countdown must consume a canonical FactId: {claim:?}"
    );
    assert_eq!(
        claim.consumer.as_deref(),
        Some("llvm.countdown_eligibility")
    );
    assert!(
        records.iter().any(|record| {
            record.obligation == "loop.countdown" && record.source == SiteSource::Structural
        }),
        "positive floor: the countdown lowering itself must be observed: {records:?}"
    );
}

#[test]
fn defeated_loop_fact_keeps_single_item_accel_cpu_lane() {
    let dir = scratch("accel-defeated");
    let src = dir.join("fallback.bv");
    std::fs::write(
        &src,
        r#"let bound: Int = 4;
let i: Int = 0;
let a: Int[8];

async accel node fill [i < bound][i == bound] {
    a[i] = i;
    when i == 999 {
        bound = bound + 1;
    };
    i = i + 1;
    term;
};

async node done [i == bound][true] {
    endprogram 0;
};
"#,
    )
    .expect("write defeated fallback fixture");
    let out_dir = dir.join("out");
    let jsonl = dir.join("accel-defeated.jsonl");
    let run = compile_fixture(&src, &out_dir, &census_env(&jsonl));
    let stderr = String::from_utf8_lossy(&run.stderr).to_string();
    assert!(
        run.status.success(),
        "defeated accel build failed:\n{stderr}"
    );

    let records = parse_records(&jsonl);
    let claim = records
        .iter()
        .find(|record| record.obligation == "accel.work_item_map.cpu_counted_loop")
        .unwrap_or_else(|| panic!("missing CPU loop claim: {records:?}"));
    assert_eq!(claim.status, Status::MissingFact);
    assert!(
        claim
            .defeated_term
            .as_deref()
            .is_some_and(|term| term.contains("loop-bound-written")),
        "defeated term must name the loop-bound write: {claim:?}"
    );

    let ir = std::fs::read_to_string(out_dir.join("fallback.ll")).expect("read fallback IR");
    let wrapper = extract_function(&ir, "txn_fill");
    let (_, after_gpu_label) = wrapper
        .split_once("\naccel_gpu:\n")
        .expect("GPU lane label");
    let (gpu_lane, cpu_part) = after_gpu_label
        .split_once("\naccel_cpu:\n")
        .expect("CPU lane label");
    let cpu_lane = cpu_part.split("\n}\n").next().expect("CPU body");
    assert_eq!(
        gpu_lane.matches("briev_accel_launch").count(),
        1,
        "GPU gate must not be weakened by a defeated loop fact: {gpu_lane}"
    );
    assert_eq!(
        cpu_lane
            .matches("call void @txn_fill_cpu(ptr %state)")
            .count(),
        1,
        "defeated loop fact must keep the single-item CPU call: {cpu_lane}"
    );
    assert!(
        !cpu_lane.contains("accel_cpu.cond:"),
        "defeated loop fact must not emit a counted CPU loop: {cpu_lane}"
    );
}

#[test]
fn summary_mode_prints_totals_and_completion_without_jsonl() {
    let dir = scratch("summary");
    let src = dir.join("guarded.bv");
    std::fs::write(&src, GUARDED).expect("write guarded fixture");
    let out_dir = dir.join("out");
    let run = compile_fixture(&src, &out_dir, &[("BRIEV_PROOF_CENSUS", "summary")]);
    let stderr = String::from_utf8_lossy(&run.stderr).to_string();
    assert!(run.status.success(), "summary build failed:\n{stderr}");
    assert!(
        stderr.contains("PROOF_CENSUS schema=1 "),
        "summary must include schema and totals:\n{stderr}"
    );
    assert!(
        stderr.contains("obligations="),
        "summary must include obligation totals:\n{stderr}"
    );
    assert!(
        stderr.contains("PROOF_CENSUS kind=guard_branch "),
        "summary must break out observed kinds:\n{stderr}"
    );
    assert!(
        stderr.contains("PROOF_CENSUS status=complete"),
        "summary must include the completion marker:\n{stderr}"
    );
    assert!(
        !stderr.contains("PROOF_CENSUS_JSONL"),
        "summary mode must not print JSONL lines:\n{stderr}"
    );
}

#[test]
fn jsonl_is_deterministic_across_runs() {
    let dir = scratch("determinism");
    let src = dir.join("guarded.bv");
    std::fs::write(&src, GUARDED).expect("write guarded fixture");

    let first_dir = dir.join("first");
    let first_jsonl = dir.join("first.jsonl");
    let first = compile_fixture(&src, &first_dir, &census_env(&first_jsonl));
    assert!(
        first.status.success(),
        "first determinism build failed:\n{}",
        String::from_utf8_lossy(&first.stderr)
    );

    let second_dir = dir.join("second");
    let second_jsonl = dir.join("second.jsonl");
    let second = compile_fixture(&src, &second_dir, &census_env(&second_jsonl));
    assert!(
        second.status.success(),
        "second determinism build failed:\n{}",
        String::from_utf8_lossy(&second.stderr)
    );

    let first_bytes = std::fs::read(&first_jsonl).expect("read first JSONL");
    let second_bytes = std::fs::read(&second_jsonl).expect("read second JSONL");
    assert!(!first_bytes.is_empty());
    assert_eq!(
        first_bytes, second_bytes,
        "census JSONL must be byte-identical for identical compiles"
    );
}

#[test]
fn unwritable_output_is_a_warning_not_a_compile_failure() {
    let dir = scratch("unwritable");
    let src = dir.join("guarded.bv");
    std::fs::write(&src, GUARDED).expect("write guarded fixture");
    let out_dir = dir.join("out");
    let bad_out = dir.join("not-a-file");
    std::fs::create_dir_all(&bad_out).expect("create directory to use as OUT path");
    let bad_out_str = bad_out.to_str().expect("utf-8 path");
    let run = compile_fixture(
        &src,
        &out_dir,
        &[
            ("BRIEV_PROOF_CENSUS", "jsonl"),
            ("BRIEV_PROOF_CENSUS_OUT", bad_out_str),
        ],
    );
    let stderr = String::from_utf8_lossy(&run.stderr).to_string();
    assert!(
        run.status.success(),
        "an unwritable census OUT path must not fail the compile:\n{stderr}"
    );
    assert!(
        stderr.contains("PROOF_CENSUS warning:"),
        "an unwritable census OUT path must be diagnosed:\n{stderr}"
    );
}

#[test]
fn pe2_memory_attr_consumes_readonly_fact_and_reports_defeated_control() {
    let dir = scratch("pe2-memory-attr");
    let src = dir.join("pe2_memory_attr.bv");
    std::fs::write(
        &src,
        r#"
let g: Int = 0;
defn pure_add(a: Int, b: Int) -> Int { term a + b; };
defn vol_reader() -> Int { vol let x: Int = 1; term x; };
node run [beginprogram][true] {
    let p: Int = pure_add(1, 2);
    let q: Int = vol_reader();
    g = p + q;
    endprogram 0;
};
"#,
    )
    .expect("write PE-2 census fixture");
    let out_dir = dir.join("out");
    let jsonl = dir.join("pe2.jsonl");
    let output = compile_fixture(&src, &out_dir, &census_env(&jsonl));
    assert!(
        output.status.success(),
        "PE-2 census build failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let records = parse_records(&jsonl);
    let consumed: Vec<_> = records
        .iter()
        .filter(|r| {
            r.obligation == "llvm.memory_attr.argmem_read"
                && r.status == Status::Consumed
                && r.consumer.as_deref() == Some("llvm.defn.memory_attr")
        })
        .collect();
    assert!(
        consumed.len() >= 1,
        "the read-only defn must record one consumed effect fact: {records:#?}"
    );
    assert!(
        consumed.iter().all(|r| {
            r.fact
                .as_deref()
                .is_some_and(|fact| fact.contains("effects/callable/"))
        }),
        "the census token must be the canonical revision-bound FactId: {consumed:#?}"
    );
    let defeated: Vec<_> = records
        .iter()
        .filter(|r| {
            r.obligation == "llvm.memory_attr.argmem_read"
                && r.status == Status::MissingFact
                && r.defeated_term.as_deref().is_some_and(|term| {
                    term.contains("unknown-effect") || term.contains("observable-effect")
                })
        })
        .collect();
    assert!(
        defeated.len() >= 1,
        "the volatile control must report its defeated premise: {records:#?}"
    );
}
