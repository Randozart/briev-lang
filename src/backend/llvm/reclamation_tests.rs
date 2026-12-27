//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
use super::*;

#[test]
fn post_init_frame_is_balanced_on_initializer_and_body_exits() {
    let module = r#"declare ptr @malloc(i64)
define i32 @main(i1 %skip) {
entry:
  %global = call ptr @malloc(i64 16)
  br i1 %skip, label %early, label %body
early:
  ret i32 1
body:
  ; briev.global_init_complete
  %temporary = call ptr @malloc(i64 32)
  ret i32 0
}
"#;
    let plan = ReclamationPlan {
        post_init_entry_region: true,
        ..Default::default()
    };
    let ir = lower(module.into(), &plan, &BTreeSet::new());
    let main = ir.split_once("\n}").unwrap().0;
    let suspend = main.find("call ptr @__briev_region_suspend()").unwrap();
    let global = main.find("%global = call").unwrap();
    let resume = main
        .find("call void @__briev_region_restore(ptr %briev.region.frame)")
        .unwrap();
    let temporary = main.find("%temporary = call").unwrap();
    assert!(suspend < global && global < resume && resume < temporary);
    assert_eq!(main.matches("call void @__briev_region_leave(").count(), 2);
}

#[test]
fn closed_proof_adds_an_owner_without_removing_helper_barriers() {
    let module = "declare ptr @malloc(i64)\ndefine void @outer() {\nentry:\n  call void @publish()\n  ret void\n}\ndefine void @publish() {\nentry:\n  %value = call ptr @malloc(i64 32)\n  ret void\n}\n";
    let mut plan = ReclamationPlan::default();
    plan.regions.insert("outer".into());
    plan.closed_regions.insert("outer".into());
    plan.barriers.insert("publish".into());
    let ir = lower(module.into(), &plan, &BTreeSet::new());
    assert!(ir.contains(
        "call void @__briev_region_enter_closed(ptr %briev.region.frame, ptr %briev.region.closed)"
    ));
    assert!(ir.contains("%briev.region.saved = call ptr @__briev_region_suspend()"));
    assert!(ir.contains("call void @__briev_region_restore(ptr %briev.region.saved)"));
    assert!(ir.contains("define void @outer() noinline"));
}

#[test]
fn multiline_signature_preserves_the_aggregate_return_and_starts_tracking_in_the_body() {
    let module = "declare ptr @malloc(i64)\ndefine { i64, i64 } @owned(\ni64 %arg) {\nentry:\n  %value = call ptr @malloc(i64 %arg)\n  ret { i64, i64 } zeroinitializer\n}\n";
    let mut plan = ReclamationPlan::default();
    plan.regions.insert("owned".into());
    let ir = lower(module.into(), &plan, &BTreeSet::new());
    assert!(ir.contains(
        "define { i64, i64 } @owned(\ni64 %arg) noinline {\nentry:\n  %briev.region.frame = alloca"
    ));
}

#[test]
fn undefined_attribute_references_cannot_collide_with_new_groups() {
    let module = r#"declare ptr @malloc(i64)
define void @owned() #1 {
entry:
  %value = call ptr @malloc(i64 8)
  ret void
}
attributes #0 = { norecurse }
"#;
    let mut plan = ReclamationPlan::default();
    plan.known.insert("owned".into());
    plan.regions.insert("owned".into());
    let lowered = lower(module.into(), &plan, &BTreeSet::new());
    assert!(lowered.contains("define void @owned() #5"));
    assert!(lowered.contains("attributes #1 = { }"));
    assert!(lowered.contains("attributes #5 = { noinline }"));
    assert!(!lowered.contains("attributes #5 = { norecurse"));
}
#[test]
fn pure_attributes_and_quoted_values_survive_scoped_cloning() {
    let module = "declare ptr @malloc(i64)\ndefine i64 @pure() #0 {\nentry:\n  ret i64 1\n}\ndefine void @owned() #0 {\nentry:\n  %value = call ptr @malloc(i64 8)\n  ret void\n}\nattributes #0 = { alwaysinline nounwind memory(none) \"custom\"=\"#1 nofree\" }\n";
    let mut plan = ReclamationPlan::default();
    plan.known.extend(["pure".into(), "owned".into()]);
    plan.regions.insert("owned".into());
    let lowered = lower(module.into(), &plan, &BTreeSet::new());
    assert!(lowered.contains("define i64 @pure() #0"));
    assert!(lowered.contains("attributes #0 = { alwaysinline nounwind memory(none)"));
    assert!(lowered.contains("define void @owned() #2"));
    assert!(lowered.contains("attributes #2 = { noinline"));
    assert_eq!(lowered.matches("\"custom\"=\"#1 nofree\"").count(), 3);
}

#[test]
fn a_proven_empty_region_elides_its_frame_and_keeps_conservative_without_the_fact() {
    // PE-4 W1: a frame with no allocation that can adopt into it is dead
    // scaffolding. With the fact present the pass must not create a frame or
    // append the region runtime; without it the historical conservative frame
    // returns (forced negative control).
    let module = "declare ptr @malloc(i64)\ndefine void @empty() {\nentry:\n  %value = call ptr @malloc(i64 8)\n  ret void\n}\n";
    let mut plan = ReclamationPlan::default();
    plan.known.insert("empty".into());
    plan.regions.insert("empty".into());
    plan.frame_elided.insert("empty".into());
    let elided = lower(module.into(), &plan, &BTreeSet::new());
    assert!(!elided.contains("%briev.region.frame"), "{elided}");
    assert!(!elided.contains("__briev_region_enter"), "{elided}");
    assert!(!elided.contains("__briev_region_leave"), "{elided}");

    plan.frame_elided.clear();
    let conservative = lower(module.into(), &plan, &BTreeSet::new());
    assert!(
        conservative.contains("%briev.region.frame = alloca"),
        "{conservative}"
    );
    assert!(
        conservative.contains("call void @__briev_region_enter(ptr %briev.region.frame)"),
        "{conservative}"
    );
}

#[test]
fn allocator_text_alone_does_not_enable_regions() {
    let module = "@message = constant [17 x i8] c\"call ptr @malloc(\"\n";
    let mut plan = ReclamationPlan::default();
    plan.regions.insert("owned".into());
    assert_eq!(lower(module.into(), &plan, &BTreeSet::new()), module);
}
#[test]
fn an_unlowered_iteration_region_keeps_the_recursive_refusal() {
    // 2026-12-05 (#223): the iteration frame is only safe when the loop
    // lowering ran. A frontend iteration region the backend did not lower
    // must fall back to INHERIT (no activation-scoped frame: an alloca on
    // a recursive callable blocks LLVM TCE).
    let module = "declare ptr @malloc(i64)\ndefine i64 @iter(i64 %i) {\nentry:\n  %value = call ptr @malloc(i64 8)\n  %r = call i64 @iter(i64 %i)\n  ret i64 %r\n}\n";
    let mut plan = ReclamationPlan::default();
    plan.known.insert("iter".into());
    plan.regions.insert("iter".into());
    plan.closed_regions.insert("iter".into());
    plan.iteration_regions.insert("iter".into());
    let unlowered = lower(module.into(), &plan, &BTreeSet::new());
    let unlowered_body = unlowered
        .split("define i64 @iter")
        .nth(1)
        .and_then(|rest| rest.split("\n}").next())
        .expect("iter body");
    assert!(
        !unlowered_body.contains("__briev_region_enter"),
        "{unlowered}"
    );
    assert!(
        !unlowered_body.contains("__briev_region_leave"),
        "{unlowered}"
    );
    assert!(
        !unlowered_body.contains("%briev.region.frame"),
        "{unlowered}"
    );
}

#[test]
fn a_non_iteration_loop_lowering_gets_no_frame() {
    // 2026-12-05 (#223): owned-carrying / carrier loop lowerings keep
    // their own per-backedge destruction and are NOT iteration regions.
    // The textual pass must not enter a frame for them (no alloca exists,
    // and the enter would be undefined).
    let module = "declare ptr @malloc(i64)\ndefine i64 @iter(i64 %i) {\nentry:\n  %tpsl0 = alloca i64, align 8\n  br label %.tail_header_0\n.tail_header_0:\n  %v = load i64, ptr %tpsl0\n  br label %base\nbase:\n  ret i64 %v\n}\n";
    let mut plan = ReclamationPlan::default();
    plan.known.insert("iter".into());
    let lowered = lower(module.into(), &plan, &BTreeSet::new());
    let body = lowered
        .split("define i64 @iter")
        .nth(1)
        .and_then(|rest| rest.split("\n}").next())
        .expect("iter body");
    assert!(!body.contains("__briev_region_enter"), "{body}");
    assert!(!body.contains("__briev_region_leave"), "{body}");
}

#[test]
fn a_loop_lowered_iteration_region_enters_at_the_header_and_leaves_at_the_backedge() {
    // 2026-12-05 (#223): the frame allocas sit in the loop's entry block,
    // the enter runs after the tail-loop header label, and the backedge
    // and base-case return both leave. Emission lives in this pass so a
    // skipped pass (library mode / custom encoding / bad bootstrap) never
    // leaves region calls undefined.
    let module = "declare ptr @malloc(i64)\ndefine i64 @iter(i64 %i) {\nentry:\n  %tpsl0 = alloca i64, align 8\n  br label %.tail_header_0\n.tail_header_0:\n  %v = load i64, ptr %tpsl0\n  %c = icmp sge i64 %v, %i\n  br i1 %c, label %base, label %body\nbase:\n  ret i64 %v\nbody:\n  %value = call ptr @malloc(i64 8)\n  store i64 %i, ptr %tpsl0\n  br label %.tail_header_0\n}\n";
    let mut plan = ReclamationPlan::default();
    plan.known.insert("iter".into());
    plan.regions.insert("iter".into());
    plan.closed_regions.insert("iter".into());
    plan.iteration_regions.insert("iter".into());
    let lowered_set: BTreeSet<String> = ["iter".to_string()].into_iter().collect();
    let lowered = lower(module.into(), &plan, &lowered_set);
    let body = lowered
        .split("define i64 @iter")
        .nth(1)
        .and_then(|rest| rest.split("\n}").next())
        .expect("iter body");
    let header = body.find(".tail_header_0:").expect("header label");
    assert!(!body[..header].contains("__briev_region_enter"), "{body}");
    assert!(
        !body[..header].contains("__briev_region_leave"),
        "the prologue branch must not leave:\n{body}"
    );
    assert!(
        body[..header].contains("%briev.region.frame = alloca"),
        "the frame allocas belong to the loop entry block:\n{body}"
    );
    assert!(
            body[header..]
                .contains("call void @__briev_region_enter_closed(ptr %briev.region.frame, ptr %briev.region.closed)"),
            "the closed enter runs at the header:\n{body}"
        );
    assert!(
        body.contains(
            "call void @__briev_region_leave(ptr %briev.region.frame)\n  br label %.tail_header_0"
        ),
        "the backedge leaves before branching:\n{body}"
    );
    assert!(
        body.contains("call void @__briev_region_leave(ptr %briev.region.frame)\n  ret i64 %v"),
        "the base-case return leaves:\n{body}"
    );
}

#[test]
fn rewriting_allocator_calls_preserves_constants_and_inline_assembly() {
    assert_eq!(
        rewrite_allocator_call_for("  %value = call ptr @malloc(i64 32)", &BTreeSet::new()),
        "  %value = call ptr @__briev_region_malloc(i64 32)"
    );
    let assembly = "  call void asm sideeffect \"call ptr @malloc(\", \"\"()";
    assert_eq!(
        rewrite_allocator_call_for(assembly, &BTreeSet::new()),
        assembly
    );
    let constant = "@message = constant [17 x i8] c\"call ptr @malloc(\"";
    assert_eq!(
        rewrite_allocator_call_for(constant, &BTreeSet::new()),
        constant
    );
}

#[test]
fn allocator_effects_preserve_target_and_inlining_attributes() {
    let group = "attributes #2 = { nofree nosync nounwind alwaysinline memory(argmem: read) \"target-cpu\"=\"x86-64\" }";
    let rewritten = strip_effect_attributes(group);
    assert!(!rewritten.contains("nofree"));
    assert!(!rewritten.contains("memory("));
    assert!(rewritten.contains("nounwind alwaysinline"));
    assert!(rewritten.contains("\"target-cpu\"=\"x86-64\""));
}

#[test]
fn a_publisher_export_unlinks_its_parameter_at_entry() {
    // 2026-12-06 (escape partitioning): `set_request(v) { st.request = v }`
    // stores its own parameter into its receiver. The entry export unlinks
    // the value's record from the caller's frame, so the receiver (state)
    // keeps it and the caller's frame frees only its own transients.
    let module = "declare ptr @malloc(i64)\ndefine void @publish(ptr noundef dereferenceable(25) align 8 %st, ptr %v) {\nentry:\n  %slot = getelementptr i8, ptr %st, i64 8\n  store ptr %v, ptr %slot\n  ret void\n}\n";
    let mut plan = ReclamationPlan::default();
    plan.known.insert("publish".into());
    plan.publish_exports
        .entry("publish".into())
        .or_default()
        .insert(1);
    let ir = lower(module.into(), &plan, &BTreeSet::new());
    let body = ir
        .split("define void @publish")
        .nth(1)
        .expect("publish body");
    assert!(
        body.contains("call void @__briev_region_export(ptr %v)"),
        "{ir}"
    );
}

#[test]
fn an_integer_parameter_export_converts_before_unlinking() {
    // An i64 handle is the box/collection pointer; the runtime record holds
    // the raw allocation pointer, so the export sees the same bits.
    let module =
        "declare ptr @malloc(i64)\ndefine void @publish(i64 %h) {\nentry:\n  ret void\n}\n";
    let mut plan = ReclamationPlan::default();
    plan.known.insert("publish".into());
    plan.publish_exports
        .entry("publish".into())
        .or_default()
        .insert(0);
    let ir = lower(module.into(), &plan, &BTreeSet::new());
    let body = ir
        .split("define void @publish")
        .nth(1)
        .expect("publish body");
    let convert = body.find("inttoptr i64 %h to ptr").expect("inttoptr");
    let export = body
        .find("call void @__briev_region_export(ptr %briev.export.")
        .expect("export");
    assert!(convert < export, "{ir}");
}

#[test]
fn a_module_global_pointer_store_exports_the_value_first() {
    // A value stored into module-global storage outlives every frame.
    let module = "declare ptr @malloc(i64)\n@held = global ptr null\ndefine void @keep() {\nentry:\n  %v = call ptr @malloc(i64 8)\n  store ptr %v, ptr @held\n  ret void\n}\n";
    let mut plan = ReclamationPlan::default();
    plan.known.insert("keep".into());
    plan.regions.insert("keep".into());
    let ir = lower(module.into(), &plan, &BTreeSet::new());
    let body = ir.split("define void @keep").nth(1).expect("keep body");
    let export = body
        .find("call void @__briev_region_export(ptr %v)")
        .expect("global store export");
    let store = body.find("store ptr %v, ptr @held").expect("global store");
    assert!(export < store, "the export must precede the store:\n{ir}");
}

#[test]
fn parameter_registers_handle_multiline_aggregate_signatures() {
    let header = "define { i64, i64 } @f(\nptr noundef align 8 %a,\ni64 %b) {";
    let params = parameter_registers(header);
    assert_eq!(params.len(), 2);
    assert_eq!(params[0].0, "%a");
    assert_eq!(params[1].0, "%b");
    assert_eq!(params[1].1, "i64");
}

#[test]
fn explicit_free_marker_leaves_the_malloc_untracked() {
    let module = "declare ptr @malloc(i64)\ndefine void @f() {\nentry:\n  %p = call ptr @malloc(i64 16) ; briev.alloc_site=7\n  ret void\n}\n";
    let lifetimes = AllocationLifetimePlan::from_sites([7]);
    let plan = ReclamationPlan {
        entry_region: true,
        ..Default::default()
    };
    let ir = lower_with_allocations(module.into(), &plan, &BTreeSet::new(), &lifetimes);
    assert!(ir.contains("%p = call ptr @malloc(i64 16)\n"), "{ir}");
    assert!(!ir.contains("%p = call ptr @__briev_region_malloc"), "{ir}");
    assert!(!ir.contains("briev.alloc_site"), "{ir}");
}

#[test]
fn an_unproven_marked_site_still_rewrites_and_drops_the_marker() {
    let module = "declare ptr @malloc(i64)\ndefine void @f() {\nentry:\n  %p = call ptr @malloc(i64 16) ; briev.alloc_site=7\n  ret void\n}\n";
    let lifetimes = AllocationLifetimePlan::from_sites([8]);
    let plan = ReclamationPlan {
        entry_region: true,
        ..Default::default()
    };
    let ir = lower_with_allocations(module.into(), &plan, &BTreeSet::new(), &lifetimes);
    assert!(
        ir.contains("%p = call ptr @__briev_region_malloc(i64 16)\n"),
        "{ir}"
    );
    assert!(!ir.contains("briev.alloc_site"), "{ir}");
}

#[test]
fn alloc_site_text_outside_a_malloc_call_is_not_stripped() {
    let line = "  call void asm sideeffect \"; briev.alloc_site=7\", \"\"()";
    assert_eq!(strip_alloc_site_markers(line.to_string()), line);
}

#[test]
fn return_transfers_require_the_returning_functions_own_frame() {
    let module = r#"declare ptr @malloc(i64)
define ptr @producer() {
entry:
  %fresh = call ptr @malloc(i64 16)
  ret ptr %fresh
}
define ptr @relay() {
entry:
  %result = call ptr @producer()
  ret ptr %result
}
"#;
    let mut plan = ReclamationPlan::default();
    plan.known.extend(["producer".into(), "relay".into()]);
    plan.regions = plan.known.clone();
    plan.transfer_returns = plan.known.clone();
    for elide in [false, true] {
        if elide {
            plan.frame_elided.insert("relay".into());
        }
        let ir = lower(module.into(), &plan, &BTreeSet::new());
        let transfer = "call void @__briev_region_transfer(ptr ";
        assert_eq!(ir.matches(&format!("{transfer}%fresh)")).count(), 1);
        let relay = ir
            .split_once("define ptr @relay")
            .unwrap()
            .1
            .split_once("\n}")
            .unwrap()
            .0;
        assert_eq!(relay.contains("call void @__briev_region_enter("), !elide);
        assert_eq!(relay.contains(transfer), !elide, "{relay}");
    }
}
