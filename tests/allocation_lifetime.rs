// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! PE-4: explicit-free allocation sites omit only the adoption record; the
//! conditional, escaping, and linked-list controls keep the proof honest.

use std::path::Path;
use std::process::Command;

fn compile_ir(source: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("probe.bv");
    std::fs::write(&path, source).unwrap();
    let out = dir.path().join("out");
    let result = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args(["build", "--llvm", "--out"])
        .arg(&out)
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
    std::fs::read_to_string(out.join("probe.ll")).unwrap()
}

fn function_body<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("@{name}(");
    let start = ir.find(&marker).unwrap_or_else(|| panic!("missing {name}"));
    let define = ir[..start].rfind("define ").expect("function header");
    let end = ir[start..].find("\n}").expect("function end") + start + 2;
    &ir[define..end]
}

#[test]
fn explicit_free_leaves_the_allocation_untracked() {
    let ir = compile_ir(
        "defn work() -> Void {\n\
         let p: Ptr = Malloc#(16);\n\
         Free#(p);\n\
         term;\n\
         };\n\
         node start [beginprogram][true] { work(); endprogram 0; };\n",
    );
    let body = function_body(&ir, "work");
    assert_eq!(body.matches("call ptr @malloc(").count(), 1, "{body}");
    assert!(!body.contains("@__briev_region_malloc"), "{body}");
    assert!(body.contains("@__briev_region_free"), "{body}");
    assert!(!ir.contains("briev.alloc_site"), "{ir}");
}

#[test]
fn a_conditional_free_keeps_the_adoption_record() {
    let ir = compile_ir(
        "defn maybe(flag: Bool) -> Void {\n\
         let p: Ptr = Malloc#(16);\n\
         when flag { Free#(p); };\n\
         term;\n\
         };\n\
         node start [beginprogram][true] { maybe(true); endprogram 0; };\n",
    );
    let body = function_body(&ir, "maybe");
    assert!(body.contains("@__briev_region_malloc(i64"), "{body}");
}

#[test]
fn publishing_a_pointer_keeps_the_adoption_record() {
    let ir = compile_ir(
        "let slot: Int = 0;\n\
         defn work() -> Void {\n\
         let p: Ptr = Malloc#(16);\n\
         slot = p as Int;\n\
         Free#(p);\n\
         term;\n\
         };\n\
         node start [beginprogram][true] { work(); endprogram 0; };\n",
    );
    let body = function_body(&ir, "work");
    assert!(body.contains("@__briev_region_malloc(i64"), "{body}");
}

#[test]
fn linked_list_nodes_use_one_malloc_and_still_release() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let result = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args(["build", "--llvm", "--out"])
        .arg(&out)
        .arg(root.join("benchmarks/linked_list.bv"))
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let ir = std::fs::read_to_string(out.join("linked_list.ll")).unwrap();
    let build = function_body(&ir, "build_nodes");
    assert_eq!(build.matches("call ptr @malloc(").count(), 1, "{build}");
    assert!(!build.contains("@__briev_region_malloc"), "{build}");
    let release = function_body(&ir, "release_nodes");
    assert!(release.contains("@__briev_region_free"), "{release}");
}

#[test]
fn matching_a_pointer_keeps_records_for_unselected_allocations() {
    let ir = compile_ir(
        "defn choose(flag: Bool) -> Void {
            let a: Ptr = Malloc#(4096);
            let b: Ptr = Malloc#(4096);
            let selected: Ptr = match flag { true => a, _ => b, };
            Free#(selected);
            term;
         };
         node start [beginprogram][true] {
            choose(get_env_int!(\"BOUND\") == 0); endprogram;
         };",
    );
    let body = function_body(&ir, "choose");
    assert_eq!(
        body.matches("call ptr @__briev_region_malloc(").count(),
        2,
        "{body}"
    );
    assert_eq!(
        body.matches("call void @__briev_region_free(").count(),
        1,
        "{body}"
    );
}

#[test]
fn freeing_the_last_loop_instance_keeps_the_allocation_record() {
    let ir = compile_ir(
        "defn work(n: Int) -> Void {
            let selected: Ptr = 0 as Ptr;
            foreach i in 0..n { selected = Malloc#(4096); };
            Free#(selected);
            term;
         };
         node start [beginprogram][true] {
            work(get_env_int!(\"BOUND\")); endprogram;
         };",
    );
    let body = function_body(&ir, "work");
    assert_eq!(
        body.matches("call ptr @__briev_region_malloc(").count(),
        1,
        "{body}"
    );
    assert_eq!(
        body.matches("call void @__briev_region_free(").count(),
        1,
        "{body}"
    );
}

#[test]
fn dynamic_child_publication_keeps_only_the_child_record() {
    let ir = compile_ir(
        "let sink: Int = 0;
         defn work(i: Int) -> Void {
             let owner: Ptr<Int> = Malloc#(16) as Ptr<Int>;
             let child: Ptr = Malloc#(16);
             owner[0] = child as Int;
             owner[1] = 0;
             sink = owner[i];
             Free#(child);
             Free#(owner as Ptr);
             term;
         };
         node start [beginprogram][true] { work(0); endprogram 0; };",
    );
    let body = function_body(&ir, "work");
    assert_eq!(body.matches("call ptr @malloc(").count(), 1, "{body}");
    assert_eq!(
        body.matches("call ptr @__briev_region_malloc(").count(),
        1,
        "{body}"
    );
}

#[test]
fn publishing_an_offset_address_keeps_the_adoption_record() {
    for value in ["(p as Int) + 1", "PtrAdd#(p, 1) as Int"] {
        let ir = compile_ir(&format!(
            "let sink: Int = 0;
            defn work() -> Void {{
                let p: Ptr = Malloc#(16);
                sink = {value};
                Free#(p);
                term;
            }};
            node start [beginprogram][true] {{ work(); endprogram sink; }};"
        ));
        let body = function_body(&ir, "work");
        assert_eq!(
            body.matches("call ptr @__briev_region_malloc(").count(),
            1,
            "{value}: {body}"
        );
    }
}
