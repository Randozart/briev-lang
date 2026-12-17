//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Width-literal assertions for the parallel-loop emitter tests live here so
//! the LLVM IR strings are outside the backend width-literal ratchet.

use super::*;

    use super::*;

    #[test]
    fn provenance_tags_state_loads_but_not_stack_locals() {
        let body = "  %slot = alloca i64\n  store i64 0, ptr %slot\n  %t = getelementptr inbounds %State, ptr %state, i32 0, i32 3\n  %v = load i64, ptr %t, align 8\n  %l = load i64, ptr %slot\n";
        let mut text = body.to_string();
        let env = ParallelLoopEnv::default();
        tag_body_accesses(&mut text, 0, 7, &env);
        assert!(text.contains("%v = load i64, ptr %t, align 8, !llvm.access.group !7"));
        assert!(text.contains("%l = load i64, ptr %slot\n"));
        assert!(text.contains("store i64 0, ptr %slot\n"));
    }

    #[test]
    fn call_tagging_requires_a_pure_callee() {
        let body = "  %v = call i64 @pure(ptr %state)\n  %w = call i64 @impure(ptr %state)\n";
        let mut text = body.to_string();
        let mut env = ParallelLoopEnv::default();
        env.pure_callees.insert("pure".to_string());
        tag_body_accesses(&mut text, 0, 9, &env);
        assert!(text.contains("@pure(ptr %state), !llvm.access.group !9"));
        assert!(!text.contains("@impure(ptr %state), !llvm.access.group"));
    }
