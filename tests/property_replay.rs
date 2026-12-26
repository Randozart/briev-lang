// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// 2026-12-26 (blood-adoption P4): seeded property tests + shrink + replay
// tokens (SPEC §8.11 dated revision). End-to-end through `brievc test`:
//
// * seeded blocks draw deterministically from `--seed` (same seed, same
//   verdict across runs);
// * a failing seeded block shrinks its draws and prints a `b1v_` token (the
//   shrunk Pick# draw is 0 — the smallest value that still fails);
// * `--replay TOKEN` PASSES on the same test and FAILS when the test changed
//   (now passes) — a token that does not reproduce is a failure;
// * `--regress FILE` runs every token in the file and fails if any drifts;
// * a malformed token fails with the fix named;
// * `tape` is unavailable outside a seeded block (typechecker refuses it).

use std::path::PathBuf;
use std::process::Command;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("property_replay.bv")
}

/// Run `brievc test` on `source` with the given extra args.
fn run_test(source: &std::path::Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("test")
        .arg(source)
        .args(args)
        .output()
        .expect("spawn brievc test");
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    (out.status.success(), text)
}

/// Find the first `b1v_…` token in `text`.
fn token_in(text: &str) -> String {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .find(|w| w.starts_with("b1v_") && w.len() > 8)
        .unwrap_or_else(|| panic!("no b1v_ token in:\n{text}"))
        .to_string()
}

/// Decode a `b1v_` token's hex payload to JSON text (for structure checks).
fn token_json(token: &str) -> String {
    let body = token.strip_prefix("b1v_").expect("token prefix");
    let bytes: Vec<u8> = (0..body.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&body[i..i + 2], 16).expect("hex byte"))
        .collect();
    String::from_utf8(bytes).expect("token json utf8")
}

/// 2026-12-26 (blood-adoption P4): the passing seeded domain is stable across
/// runs for a given seed, and a different seed is accepted (seed is an input,
/// not a constant).
#[test]
fn seeded_blocks_are_deterministic_for_a_seed() {
    let fixture = fixture();
    for seed in ["0", "7"] {
        let (ok, text) = run_test(
            &fixture,
            &["--tests-only", "--domain", "stable_span", "--seed", seed],
        );
        assert!(ok, "seed {seed} should pass:\n{text}");
        assert!(
            text.contains("TEST stable_span#1 PASS"),
            "label in output:\n{text}"
        );
    }
}

/// 2026-12-26 (blood-adoption P4): a failing seeded block shrinks its draw to
/// the smallest failing value (0 for Pick#(1000000) with `expect x < 0`) and
/// prints the replay token plus the regression keep-line.
#[test]
fn failing_seed_shrinks_and_mints_token() {
    let (ok, text) = run_test(&fixture(), &["--tests-only", "--domain", "failing_pick"]);
    assert!(!ok, "the always-failing block must fail the run:\n{text}");
    assert!(
        text.contains("expectation failed: `expect x < 0`"),
        "the failure names the expect:\n{text}"
    );
    let token = token_in(&text);
    let json = token_json(&token);
    assert!(
        json.contains("\"m\":\"pick\"")
            && json.contains("\"n\":1000000")
            && json.contains("\"v\":0"),
        "the shrunk draw must be pick n=1000000 v=0; token json: {json}"
    );
    assert!(
        json.contains("\"label\":\"failing_pick#1\""),
        "token names the block: {json}"
    );
    assert!(
        text.contains("keep as regression: "),
        "token keep-line printed:\n{text}"
    );
}

/// 2026-12-26 (blood-adoption P4): `--replay TOKEN` passes on the unchanged
/// test, and fails with a named reason once the expectation changes so the
/// recorded failure no longer reproduces.
#[test]
fn replay_reproduces_and_detects_drift() {
    let (_, text) = run_test(&fixture(), &["--tests-only", "--domain", "failing_pick"]);
    let token = token_in(&text);
    let (ok, replay_text) = run_test(&fixture(), &["--replay", &token]);
    assert!(
        ok,
        "replay on the unchanged test must reproduce:\n{replay_text}"
    );
    assert!(
        replay_text.contains("TEST failing_pick#1 PASS"),
        "replay reports the block:\n{replay_text}"
    );

    // Drift: copy the fixture with the failing expectation made true.
    let dir = tempfile::tempdir().unwrap();
    let drifted = dir.path().join("drifted.bv");
    let source = std::fs::read_to_string(fixture()).unwrap();
    std::fs::write(&drifted, source.replace("expect x < 0;", "expect x >= 0;")).unwrap();
    let (ok, drift_text) = run_test(&drifted, &["--replay", &token]);
    assert!(
        !ok,
        "replay against a changed test must FAIL:\n{drift_text}"
    );
    assert!(
        drift_text.contains("does not reproduce") && drift_text.contains("now passes"),
        "the drift failure explains itself:\n{drift_text}"
    );
}

/// 2026-12-26 (blood-adoption P4): `--regress FILE` runs every token in the
/// file — all pass here; a regression file with no tokens fails (a gate that
/// succeeds on an empty file is a false green).
#[test]
fn regress_file_runs_every_token() {
    let (_, text) = run_test(&fixture(), &["--tests-only", "--domain", "failing_pick"]);
    let token = token_in(&text);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("regress.txt");
    std::fs::write(&file, format!("# kept regressions\n{token}\n")).unwrap();
    let (ok, regress_text) = run_test(&fixture(), &["--regress", &file.to_string_lossy()]);
    assert!(ok, "the kept token must still reproduce:\n{regress_text}");
    assert!(
        regress_text.contains("REGRESS token ok (line 1)"),
        "line reported:\n{regress_text}"
    );

    let empty = dir.path().join("empty.txt");
    std::fs::write(&empty, "# nothing kept yet\n").unwrap();
    let (ok, empty_text) = run_test(&fixture(), &["--regress", &empty.to_string_lossy()]);
    assert!(!ok, "an empty --regress file must fail:\n{empty_text}");
    assert!(
        empty_text.contains("holds no b1v_"),
        "names the problem:\n{empty_text}"
    );
}

/// 2026-12-26 (blood-adoption P4): a malformed token fails naming the fix.
#[test]
fn malformed_token_names_the_fix() {
    let (ok, text) = run_test(&fixture(), &["--replay", "not-a-token"]);
    assert!(!ok, "a malformed token must fail:\n{text}");
    assert!(
        text.contains("a replay token starts with `b1v_`"),
        "names the fix:\n{text}"
    );
}

/// 2026-12-26 (blood-adoption P4): `tape` exists only inside a seeded block —
/// an unseeded test using it is a compile error, not a silent empty draw.
#[test]
fn tape_is_refused_outside_seeded_blocks() {
    let source = r#"
test plain {
    let x: Int = tape.Pick#(10);
    expect x >= 0;
};

node entry [beginprogram][true] {
    endprogram;
};
"#;
    let result = briev_compiler::test_engine::run_tests("unseeded.bv", source, None);
    assert!(
        result.is_err(),
        "an unseeded test naming tape must fail to compile, got: {result:?}"
    );
    let message = result.unwrap_err();
    assert!(
        message.contains("tape") || message.contains("UndefinedVariable"),
        "the error names tape:\n{message}"
    );
}
