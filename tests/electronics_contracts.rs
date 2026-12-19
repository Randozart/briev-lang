//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! #290: electronics proof contracts stay bodyless, emit a real board, and
//! refuse missing component definitions instead of succeeding with an empty
//! schematic.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");

fn write_fixture(dir: &Path, name: &str, source: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, source).expect("write electronics fixture");
    path
}

fn build(path: &Path, out_dir: &Path, extra_args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_brievc"));
    cmd.current_dir(PROJECT_ROOT)
        .env("BRIEV_HOME", PROJECT_ROOT)
        .arg("build")
        .arg(path)
        .args(["--stdlib-path", "lib", "--config-dir", "config", "--out"])
        .arg(out_dir);
    cmd.args(extra_args);
    cmd.output().expect("run brievc build")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn bom_rows(csv: &str) -> Vec<&str> {
    csv.lines()
        .skip(1)
        .filter(|line| !line.trim().is_empty())
        .collect()
}

const TWO_RESISTORS: &str = r#"
let r1: Resistor = Resistor { value: "1k"; package: "0603"; spec Resistance: 1kOhm; };
let r2: Resistor = Resistor { value: "1k"; package: "0603"; spec Resistance: 1kOhm; };
txn check
    [r1.a.voltage == 5V && r1.a.voltage == r2.a.voltage
     && r1.b.voltage == 0V && r1.b.voltage == r2.b.voltage]
    [r1.a.current > 0.0];
"#;

#[test]
fn led_bodyless_contract_emits_real_board_without_warning() {
    let work = tempfile::tempdir().unwrap();
    let example = Path::new(PROJECT_ROOT).join("examples/electronics/led_blinker.ebv");
    let out = work.path().join("out");
    let result = build(&example, &out, &[]);
    let err = stderr(&result);
    assert!(
        result.status.success(),
        "LED board must build; stderr:\n{err}"
    );
    assert!(
        !err.contains("never called or fired") && !err.contains("never dispatched"),
        "the bodyless proof contract must not warn as a dead callable:\n{err}"
    );

    let csv_path = out.join("led_blinker.csv");
    let sch_path = out.join("led_blinker.kicad_sch");
    let csv = std::fs::read_to_string(&csv_path).expect("BOM written");
    let sch = std::fs::read_to_string(&sch_path).expect("schematic written");
    let rows = bom_rows(&csv);
    assert_eq!(rows.len(), 3, "exactly three BOM parts:\n{csv}");
    for reference in ["D1", "J1", "R1"] {
        assert!(
            rows.iter()
                .any(|row| row.starts_with(&format!("{reference},"))),
            "missing BOM reference {reference}:\n{csv}"
        );
    }
    assert!(csv.len() > 60, "BOM must not be header-only:\n{csv}");
    assert!(
        sch.contains("(symbol (lib_id \"Led\")") && sch.contains("(symbol (lib_id \"Resistor\")"),
        "schematic must contain the component instances"
    );
}

#[test]
fn bodyless_contract_and_braced_shape_have_identical_connectivity() {
    let work = tempfile::tempdir().unwrap();
    let example_path = Path::new(PROJECT_ROOT).join("examples/electronics/led_blinker.ebv");
    let example = std::fs::read_to_string(example_path).unwrap();
    let braced = example.replace(
        "    [d1.a.current > 0.0 && d1.a.current <= 20mA];\n",
        "    [d1.a.current > 0.0 && d1.a.current <= 20mA]\n{\n}\n",
    );
    assert_ne!(
        braced, example,
        "the braced variant must differ at the body"
    );
    let bodyless_path = write_fixture(work.path(), "bodyless.ebv", &example);
    let braced_path = write_fixture(work.path(), "braced.ebv", &braced);
    let out_a = work.path().join("a");
    let out_b = work.path().join("b");
    let a = build(&bodyless_path, &out_a, &[]);
    let b = build(&braced_path, &out_b, &[]);
    assert!(a.status.success(), "bodyless build failed:\n{}", stderr(&a));
    assert!(b.status.success(), "braced build failed:\n{}", stderr(&b));

    let sch_a = std::fs::read(out_a.join("bodyless.kicad_sch")).unwrap();
    let sch_b = std::fs::read(out_b.join("braced.kicad_sch")).unwrap();
    let csv_a = std::fs::read(out_a.join("bodyless.csv")).unwrap();
    let csv_b = std::fs::read(out_b.join("braced.csv")).unwrap();
    assert_eq!(sch_a, sch_b, "connectivity and placement must match");
    assert_eq!(csv_a, csv_b, "BOM must match");
}

#[test]
fn led_rejects_1ma_upper_bound_at_4_4ma() {
    let work = tempfile::tempdir().unwrap();
    let example_path = Path::new(PROJECT_ROOT).join("examples/electronics/led_blinker.ebv");
    let example = std::fs::read_to_string(example_path).unwrap();
    let impossible = example.replace("d1.a.current <= 20mA", "d1.a.current <= 1mA");
    let path = write_fixture(work.path(), "led_1ma.ebv", &impossible);
    let out = work.path().join("out");
    let result = build(&path, &out, &[]);
    let err = stderr(&result);
    assert!(!result.status.success(), "1 mA must be rejected:\n{err}");
    assert!(
        err.contains("4.4 mA") && err.contains("1.0 mA"),
        "diagnostic must state solved and requested currents:\n{err}"
    );
    assert!(
        err.contains("postcondition upper bound"),
        "diagnostic must identify the failed contract clause:\n{err}"
    );
    assert!(
        !out.join("led_1ma.kicad_sch").exists() && !out.join("led_1ma.csv").exists(),
        "a rejected board must not leave emitted artifacts"
    );
}

#[test]
fn prelude_scopes_std_components_without_imports_or_typedefs() {
    let work = tempfile::tempdir().unwrap();
    let path = write_fixture(work.path(), "two_res.ebv", TWO_RESISTORS);
    let out = work.path().join("out");
    let result = build(&path, &out, &[]);
    let err = stderr(&result);
    assert!(
        result.status.success(),
        "the electronics prelude must supply std components:\n{err}"
    );
    let csv = std::fs::read_to_string(out.join("two_res.csv")).unwrap();
    let sch = std::fs::read_to_string(out.join("two_res.kicad_sch")).unwrap();
    assert_eq!(bom_rows(&csv).len(), 2, "both resistors enter the BOM");
    assert!(sch.len() > 1_000, "the schematic must not be empty");
}

#[test]
fn undeclared_component_type_is_diagnosed_and_no_empty_board_escapes() {
    let work = tempfile::tempdir().unwrap();
    let source = r#"let u1: GhostPart = GhostPart { value: "ghost" };"#;
    let path = write_fixture(work.path(), "ghost.ebv", source);
    let out = work.path().join("out");
    let result = build(&path, &out, &[]);
    let err = stderr(&result);
    assert!(!result.status.success(), "unknown type must fail:\n{err}");
    assert!(
        err.contains("component definitions are missing"),
        "the failure must identify missing definitions:\n{err}"
    );
    assert!(
        err.contains("GhostPart") && err.contains("u1"),
        "the diagnostic must name both type and instance:\n{err}"
    );
    assert!(
        !out.join("ghost.csv").exists() && !out.join("ghost.kicad_sch").exists(),
        "no header-only BOM or empty schematic may be written"
    );
}

#[test]
fn disabled_stdlib_reports_the_missing_resistor_definition() {
    let work = tempfile::tempdir().unwrap();
    let source = r#"let r1: Resistor = Resistor { value: "1k"; package: "0603"; };"#;
    let path = write_fixture(work.path(), "missing_resistor.ebv", source);
    let out = work.path().join("out");
    let result = build(&path, &out, &["--no-std"]);
    let err = stderr(&result);
    assert!(
        !result.status.success(),
        "unknown Resistor must fail:\n{err}"
    );
    assert!(
        err.contains("Resistor") && err.contains("r1"),
        "diagnostic must name the missing standard component:\n{err}"
    );
    assert!(
        !out.join("missing_resistor.csv").exists(),
        "no header-only BOM may be written"
    );
}
