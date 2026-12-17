// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
use std::process::Command;

#[test]
fn thread_explanation_preserves_the_build_verdict() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("phases.bv");
    let ordered = include_str!("fixtures/thread_pin_phases.bv");
    let coactive = ordered.replace(
        "node finish [phase == 2]",
        "node finish [phase >= 1 && phase <= 2]",
    );

    for (program, expected_success) in [(ordered, true), (&coactive, false)] {
        std::fs::write(&source, program).unwrap();
        let build = |flags: &[&str]| {
            Command::new(env!("CARGO_BIN_EXE_brievc"))
                .args(["build", "--llvm", "--out"])
                .arg(dir.path())
                .arg(&source)
                .args(flags)
                .output()
                .unwrap()
        };
        let plain = build(&[]);
        let explained = build(&["--explain=thread"]);
        let stderr = String::from_utf8_lossy(&explained.stderr);
        assert_eq!(plain.status, explained.status, "{stderr}");
        assert_eq!(plain.stdout, explained.stdout, "{stderr}");
        assert_eq!(explained.status.success(), expected_success, "{stderr}");
        let plain_stderr = String::from_utf8_lossy(&plain.stderr);
        assert!(!plain_stderr.contains("thread: node"));
        assert!(
            stderr.contains("thread: node 'finish' worker 1"),
            "{stderr}"
        );
        if expected_success {
            assert!(stderr.contains("sampled before worker release"), "{stderr}");
        } else {
            assert!(
                stderr.contains("thread: worker gate rejected the program"),
                "{stderr}"
            );
            let (_, conflict) = plain_stderr.split_once("error: thread gate:\n").unwrap();
            assert!(stderr.ends_with(conflict), "{stderr}");
        }
    }
}
