// PE-5 C3: a private scalar slot narrowed from HIR range proof must keep the
// exact signed value through the trunc/sext seams. Linked at -O0 so the slot
// layout in the emitted IR is what the runtime exercises.

mod common;

use std::process::Command;

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");

#[test]
fn narrowed_negative_slot_executes_with_wide_semantics() {
    let name = "pe5_c3_narrow_negative";
    let out_dir = common::scratch_root("briev_pe5_c3").join(name);
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).unwrap();
    let src = r#"
defn narrowed() -> Int {
    let x: Int = -1;
    x = x - 2;
    term x;
};
let done: Int = 0;
node n [done == 0][done == 1] {
    done = 1;
    endprogram Print#(narrowed());
};
"#;
    let bv = out_dir.join(format!("{name}.bv"));
    std::fs::write(&bv, src).unwrap();

    let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args([
            "build",
            &bv.to_string_lossy(),
            "--llvm",
            "--out",
            &out_dir.to_string_lossy(),
        ])
        .output()
        .expect("spawn brievc build");
    assert!(
        build.status.success(),
        "build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let ll = out_dir.join(format!("{name}.ll"));
    let ir = std::fs::read_to_string(&ll).expect("read emitted IR");
    assert!(ir.contains("alloca i8"), "slot did not narrow:\n{ir}");
    assert!(ir.contains("sext i8"), "load seam missing:\n{ir}");

    let exe = out_dir.join(name);
    let link = Command::new("clang")
        .args([
            "-O0",
            "-fdata-sections",
            "-ffunction-sections",
            &ll.to_string_lossy(),
            &format!("{PROJECT_ROOT}/lib/runtime/briev_rt.c"),
            "-o",
            &exe.to_string_lossy(),
        ])
        .output()
        .expect("spawn clang link");
    assert!(
        link.status.success(),
        "link failed:\n{}",
        String::from_utf8_lossy(&link.stderr)
    );

    let run = Command::new(&exe).output().expect("run narrowed program");
    assert!(
        run.status.success(),
        "program exited {:?}\nstderr:\n{}",
        run.status.code(),
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "-3",
        "narrowed slot changed the signed value"
    );
}
