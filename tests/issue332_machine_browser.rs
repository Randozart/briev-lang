//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

use std::path::Path;
use std::process::Command;

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

/// Compiler regression for #332: a nested aggregate `Result` unwrapped during
/// RBV boot must survive wasm32 lowering. The probe also keeps the capability,
/// zero-frame, valid-write and out-of-range checks from the hosted-machine
/// report, independent of the AssemBLOCK consumer's address-width workaround.
const MACHINE_FIXTURE: &str = r#"import { unwrap, is_err } from "std/result";

struct Framebuffer {
    pixels: List<Int>;
};
struct Capability {
    id: String;
    status: String;
};
struct MachineSession {
    seed: Int;
    framebuffer: Framebuffer;
};
struct MachineOpen {
    capabilities: List<Capability>;
    session: MachineSession;
};

defn openMachine(seed: Int) -> Result<MachineOpen, String> {
    let pixels: List<Int> = [0, 0, 0, 0];
    let capabilities: List<Capability> = [
        Capability { id: "framebuffer", status: "ready" },
        Capability { id: "input", status: "ready" }
    ];
    let session: MachineSession = MachineSession {
        seed: seed,
        framebuffer: Framebuffer { pixels: pixels }
    };
    term Ok(MachineOpen { capabilities: capabilities, session: session });
};

defn writeFrame(session: MachineSession, offset: Int, value: Int) -> Result<MachineSession, String> {
    when offset < 0 || offset >= session.framebuffer.pixels::Length {
        term Err("device-offset-out-of-range");
    };
    let pixels: List<Int> = [];
    foreach i in 0..session.framebuffer.pixels::Length {
        when i == offset { pixels <- value; };
        when i != offset { pixels <- session.framebuffer.pixels[i]; };
    };
    term Ok(MachineSession {
        seed: session.seed,
        framebuffer: Framebuffer { pixels: pixels }
    });
};

defn machineStatus(opened: MachineOpen) -> Int {
    let caps: List<Capability> = opened.capabilities;
    when caps::Length != 2 { term 101; };
    when caps[0].id != "framebuffer" || caps[0].status != "ready" { term 102; };
    when caps[1].id != "input" || caps[1].status != "ready" { term 103; };

    let session: MachineSession = opened.session;
    when session.framebuffer.pixels[0] != 0 { term 104; };
    let written: MachineSession = unwrap(writeFrame(session, 1, 77));
    when written.framebuffer.pixels[1] != 77 { term 105; };
    when written.framebuffer.pixels[0] != 0 { term 106; };
    when !is_err(writeFrame(session, 99, 1)) { term 107; };
    term session.seed;
};

let bootResult: Result<MachineOpen, String> = openMachine(1);
let booted: MachineOpen = unwrap(bootResult);
let actual: Int = 0;

txn probe [true][actual >= 0] {
    actual = machineStatus(booted);
    term;
};

hold true { reside; };
<view>
<button b-on:click="probe">Probe</button>
<span b-text="actual"></span>
</view>
"#;

fn has(cmd: &str) -> bool {
    Command::new(cmd).arg("--version").output().is_ok()
}

#[test]
fn issue332_machine_boot_browser_regression() {
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let temp = tempfile::tempdir().expect("create tempdir");
    let source = temp.path().join("machine_boot.rbv");
    let out = temp.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(&source, MACHINE_FIXTURE).unwrap();

    let build = Command::new(brievc)
        .current_dir(ROOT)
        .env("BRIEV_HOME", ROOT)
        .arg("build")
        .arg(&source)
        .arg("--out")
        .arg(&out)
        .arg("--stdlib-path")
        .arg("lib")
        .output()
        .expect("spawn brievc");
    assert!(
        build.status.success(),
        "fixture build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let html = out.join("machine_boot.html");
    assert!(html.is_file(), "missing built page: {}", html.display());

    if !has("node") {
        eprintln!("SKIP: node unavailable for browser assertions");
        return;
    }

    let harness = Path::new(ROOT).join("tests/issue332_machine_browser.mjs");
    let run = Command::new("node")
        .arg(&harness)
        .arg(&html)
        .output()
        .expect("spawn headless browser harness");
    assert!(
        run.status.code() != Some(1),
        "headless browser regression failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    if run.status.code() == Some(3) {
        eprintln!(
            "SKIP: browser assertions unavailable ({}):\n{}",
            harness.display(),
            String::from_utf8_lossy(&run.stdout)
        );
    } else {
        assert!(
            run.status.success(),
            "browser harness exited unexpectedly:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
    }
}
