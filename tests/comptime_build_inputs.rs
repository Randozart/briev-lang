// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

use std::process::Command;

#[test]
fn composite_consumes_build_inputs_before_runtime() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("build_inputs.bv");
    std::fs::write(&source, include_str!("fixtures/comptime_build_inputs.bv")).unwrap();
    let build = |prompt: &str, allow: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_brievc"));
        command
            .arg("build")
            .arg(&source)
            .arg("--out")
            .arg(dir.path())
            .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
            .env("BRIEV_TEST_BUILD_PROMPT", prompt);
        if allow {
            command.arg("--allow-sys-query");
        }
        command.output().unwrap()
    };
    let denied = build("first build", false);
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("requires capability 'SysQuery'"));

    for prompt in ["first build", "second build"] {
        let compiled = build(prompt, true);
        assert!(
            compiled.status.success(),
            "{}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        let result = Command::new(dir.path().join("build_inputs"))
            .env("BRIEV_TEST_BUILD_PROMPT", "runtime value")
            .output()
            .unwrap();
        assert!(result.status.success());
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            format!("{prompt}\n20\n10\n30\nwork step\n")
        );
    }
}

#[test]
fn q18_inputs_are_build_time_and_recompiled() {
    const SOURCE: &str = r#"// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

import "std/meta.bv";

$const prompt_input = EnvGet$("Q18_PROMPT");
$const max_tokens_input = EnvGet$("Q18_MAXTOK");
$const seed_input = EnvGet$("Q18_SEED");
$const temperature_input = EnvGet$("Q18_TEMP_PCT");

const Prompt = prompt_input;
const MaxTokens = max_tokens_input;
const Seed = seed_input;
const Temperature = temperature_input;

$defn configured(prompt: Expr, tokens: Expr, seed: Expr, temperature: Expr, ...steps: Expr) {
    println!(prompt);
    println!(tokens);
    println!(seed);
    println!(temperature);
    foreach step in steps { step; };
};

defn report() {
    configured!(Prompt, MaxTokens, Seed, Temperature, println!("done"));
};

node entry [beginprogram][true] {
    report();
    endprogram;
};
"#;
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("q18_inputs.bv");
    std::fs::write(&source, SOURCE).unwrap();
    let vars = ["Q18_PROMPT", "Q18_MAXTOK", "Q18_SEED", "Q18_TEMP_PCT"];
    let build = |allow: bool, vals: Option<[&str; 4]>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_brievc"));
        command
            .arg("build")
            .arg(&source)
            .arg("--out")
            .arg(dir.path())
            .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"));
        for &var in &vars {
            command.env_remove(var);
        }
        if let Some(vals) = vals {
            for i in 0..vars.len() {
                command.env(vars[i], vals[i]);
            }
        }
        if allow {
            command.arg("--allow-sys-query");
        }
        command.output().unwrap()
    };
    let run = |vals: [&str; 4]| {
        let mut command = Command::new(dir.path().join("q18_inputs"));
        for &var in &vars {
            command.env_remove(var);
        }
        for i in 0..vars.len() {
            command.env(vars[i], vals[i]);
        }
        command.output().unwrap()
    };

    let denied = build(false, Some(["prompt", "20", "10", "30"]));
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("requires capability 'SysQuery'"));

    let missing = build(true, None);
    assert!(
        missing.status.success(),
        "{}",
        String::from_utf8_lossy(&missing.stderr)
    );
    let result = run(["runtime prompt", "99", "88", "77"]);
    assert!(result.status.success());
    assert_eq!(String::from_utf8(result.stdout).unwrap(), "\n\n\n\ndone\n");

    let first = build(true, Some(["first build", "20", "10", "30"]));
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let result = run(["changed prompt", "99", "88", "77"]);
    assert!(result.status.success());
    assert_eq!(
        String::from_utf8(result.stdout).unwrap(),
        "first build\n20\n10\n30\ndone\n"
    );

    let second = build(true, Some(["second build", "21", "11", "31"]));
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    let result = run(["changed again", "98", "87", "76"]);
    assert!(result.status.success());
    assert_eq!(
        String::from_utf8(result.stdout).unwrap(),
        "second build\n21\n11\n31\ndone\n"
    );
}
