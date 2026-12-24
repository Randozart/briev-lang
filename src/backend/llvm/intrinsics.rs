// ── Intrinsic Call Expression Codegen ─────────────────────────────────
// 2026-07-14: Config-driven operation dispatch. Uses config/llvm-ops.toml
// for generic operations (Add#, Eq#, etc.) and special-case helpers for
// memory/I/O intrinsics (Malloc#, Print#, etc.) that don't fit templates.
// Flat code: max 2 nesting depth.

use crate::ast::{Expr, Type};
use crate::backend::llvm::emit_expr::{ArgsView, ExprView};
use crate::backend::llvm::{
    AllocStrategy, BOXED_WORD, LlvmBackend, TypedRegister as BTypedRegister,
};
use crate::config::AllocConfig;
use crate::hir::owned_storage::StaticClass;
use std::fmt::Write;
use std::sync::LazyLock;

pub(crate) static ALLOC_CONFIG: LazyLock<AllocConfig> = LazyLock::new(|| AllocConfig::load());
// 2026-09-10 (Family F, Asm#): abstract-asm lowering table.
/// 2026-12-06 (typed-asm plan B2): operand-class constraint letters, loaded
/// once (the class a Float operand rides is the target's business).
pub(crate) static ASM_OPERAND_CLASSES: LazyLock<crate::config::AsmOperandClasses> =
    LazyLock::new(crate::config::AsmOperandClasses::load);

pub(crate) static ASM_LOWERING: LazyLock<crate::config::AsmLowering> =
    LazyLock::new(|| crate::config::AsmLowering::load());

/// Per-call analysis provenance consumed by allocation lowering.
///
/// `analysis_id` is the AST allocation-strategy key; `allocation` is the HIR
/// expression id for the PE-4 explicit-free handoff marker.
#[derive(Clone, Copy, Default)]
pub struct IntrinsicSite {
    pub analysis_id: Option<usize>,
    pub allocation: Option<u32>,
}

struct AllocSize<'a> {
    size: &'a str,
    site: Option<u32>,
}

struct MallocRequest<'a> {
    args: &'a [Expr],
    site: Option<u32>,
}

/// Emit an intrinsic call by name. For generic operations (Add#, Eq#, etc.)
/// looks up the IR template from config/llvm-ops.toml using (op, primitive, bytes)
/// of the first argument. For memory/I/O intrinsics, uses special-case helpers.
pub fn emit_intrinsic_call(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    name: &str,
    args: &[Expr],
    site: IntrinsicSite,
    indent: &str,
) -> BTypedRegister {
    // Special-case intrinsics that don't fit the template pattern
    match name {
        "Malloc#" => {
            let request = MallocRequest {
                args,
                site: site.allocation,
            };
            return emit_malloc(backend, out, v, &request, indent);
        }
        // 2026-08-12 (Iterable protocol): the UTF8 CHAR count of a String —
        // the scan (a computed property, so an intrinsic; `::Length` is the
        // stored byte count).
        // 2026-08-12 (Iterable protocol): the UTF8 CHAR count of a String — the
        // scan (a computed property, so an intrinsic; `::Length` is the stored
        // byte count).
        "CharCount#" => return emit_char_count(backend, out, v, args, indent),
        // 2026-12-11: the String data region. One layout site: a String handle is
        // a pointer to [len: i64][bytes], so the region starts at byte 8.
        "StringData#" => return emit_string_data(backend, out, v, args, indent),
        "Alloc#" => return emit_alloc(backend, out, v, args, indent, site),
        "Free#" => return emit_free(backend, out, v, args, indent),
        "Now#" => {
            // 2026-08-01 (D2): `Now#` — monotonic clock in ns for the
            // watchdog `within N ms` deadline compare. Defn present →
            // plain stateful rt_now_ns; else the C-fallback symbol
            // (emit_toplevel declare; core-usable purge, family 4).
            let sym = bridge_symbol(backend, "rt_now_ns", "__briev_now");
            let st = if backend.ctx.defn_takes_state(&sym) {
                "%state"
            } else {
                ""
            };
            writeln!(out, "{}{} = call i64 @{}({})", indent, v, sym, st).ok();
            let narrowed = narrow_int_result(backend, out, v, indent);
            return BTypedRegister {
                name: narrowed,
                ty: Type::int(),
            };
        }
        // 2026-08-27 (Slice C): typed volatile MMIO access — width from the
        // Ptr<T> element type; raw-address access stays with Load#/Store#.
        "VolatileLoad#" => return emit_volatile_load(backend, out, v, args, indent),
        "VolatileStore#" => return emit_volatile_store(backend, out, v, args, indent),
        "Load#" => return emit_load(backend, out, v, args, indent),
        // 2026-08-23 (gpu.bv): workgroup barrier — CPU lowering is a no-op
        // returning true (single thread trivially reaches the barrier).
        // The SPIR-V backend maps this to OpControlBarrier.
        "Barrier#" => {
            writeln!(out, "{}{} = add i64 0, 1", indent, v).ok();
            let narrowed = narrow_int_result(backend, out, v, indent);
            return BTypedRegister {
                name: narrowed,
                ty: Type::int(),
            };
        }
        "Store#" => return emit_store(backend, out, v, args, indent),
        "Copy#" => return emit_copy(backend, out, v, args, indent),
        "Fill#" => return emit_fill(backend, out, v, args, indent),
        // 2026-12-05 (C-intrinsic tier W4): the two memory operations the
        // memcpy/memset pair left out — overlap-safe move and byte compare.
        "MemMove#" => return emit_memmove_call(backend, out, v, args, indent),
        "MemCmp#" => return emit_memcmp(backend, out, v, args, indent),
        // 2026-08-15 (coll plan §3.6): the capacity intrinsics — compiler-owned
        // capacity control on a coll handle (`[data, cap, len]`). "without
        // needing to set a property": the hidden cap slot is read/written
        // through these, never a declared field.
        "Capacity#" => return emit_capacity(backend, out, v, args, indent),
        "Resize#" => return emit_resize(backend, out, v, args, indent),
        "EnsureCap#" => return emit_ensure_cap(backend, out, v, args, indent),
        "TrimCap#" => return emit_trim_cap(backend, out, v, args, indent),

        "GetEnv#" => return emit_get_env(backend, out, v, args, indent),
        "GetEnvInt#" => return emit_get_env_int(backend, out, v, args, indent),
        // 2026-08-23 (process.bv revival), repaired 2026-11-19: commands
        // pass their C byte region; capture returns an owned Briev String
        // block. The retired two-word String ABI must not cross this boundary.
        "Spawn#" => {
            let cmd = backend.emit_expr(out, &args[0], indent);
            let cmd_ptr = backend.string_ptr(out, indent, &cmd);
            let bytes = backend.fun.gen_reg();
            writeln!(
                out,
                "{indent}{bytes} = getelementptr i8, ptr {cmd_ptr}, i64 8"
            )
            .ok();
            let r = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = call i64 @__briev_spawn(ptr {})",
                indent, r, bytes
            )
            .ok();
            return BTypedRegister {
                name: narrow_int_result(backend, out, &r, indent),
                ty: Type::int(),
            };
        }
        "SpawnWithOutput#" => {
            let cmd = backend.emit_expr(out, &args[0], indent);
            let cmd_ptr = backend.string_ptr(out, indent, &cmd);
            let bytes = backend.fun.gen_reg();
            writeln!(
                out,
                "{indent}{bytes} = getelementptr i8, ptr {cmd_ptr}, i64 8"
            )
            .ok();
            let result = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = call ptr @__briev_spawn_output(ptr {})",
                indent, result, bytes
            )
            .ok();
            return BTypedRegister {
                name: result,
                ty: Type::string(),
            };
        }
        "SetEnv#" => {
            let k = backend.emit_expr(out, &args[0], indent);
            let val = backend.emit_expr(out, &args[1], indent);
            let kptr = backend.string_ptr(out, indent, &k);
            let vptr = backend.string_ptr(out, indent, &val);
            let r = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = call i64 @__briev_setenv(ptr {}, ptr {})",
                indent, r, kptr, vptr
            )
            .ok();
            return BTypedRegister {
                name: r,
                ty: Type::int(),
            };
        }
        "ClockMonotonicNs#" => {
            // 2026-11-20 (wave-6 W6-3): CLOCK_MONOTONIC ns via the runtime
            // helper — one symbol, correct on every triple with a libc
            // time source; the syscall-table route stays in the stdlib's
            // os/time lane. Declare-guarded in emit_toplevel (a pure-Briev
            // defn taking the hidden %state pre-empts the C helper).
            //
            // 2026-11-25 (stage B): the C helper returns i64 — a FIXED ABI, so the
            // call keeps saying i64 — but the result is declared `Int`, and on a
            // 32-bit target that is i32. Without the narrowing, the value reached
            // `icmp slt i32 %t21, %t20` as an i64 register (clock_monotonic_smoke).
            let raw = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = call i64 @briev_clock_monotonic_ns()",
                indent, raw
            )
            .ok();
            let narrowed = narrow_int_result(backend, out, &raw, indent);
            return BTypedRegister {
                name: narrowed,
                ty: Type::int(),
            };
        }
        "GetCwd#" => {
            let cstr = backend.fun.gen_reg();
            if backend.ctx.defn_params.contains_key("rt_getcwd") {
                let cwd_i = backend.fun.gen_reg();
                let cwd_state = backend.ctx.state_prefix("rt_getcwd");
                writeln!(
                    out,
                    "{}{} = call i64 @rt_getcwd({cwd_state})",
                    indent, cwd_i
                )
                .ok();
                backend.inttoptr_word(out, indent, &cstr, &cwd_i);
            } else {
                writeln!(out, "{}{} = call ptr @__briev_getcwd()", indent, cstr).ok();
            }
            let is_null = backend.fun.gen_reg();
            writeln!(out, "{}{} = icmp eq ptr {}, null", indent, is_null, cstr).ok();
            let fb = backend.fun.gen_reg();
            writeln!(out, "{}{} = alloca i8, i64 1", indent, fb).ok();
            writeln!(out, "{}store i8 0, ptr {}", indent, fb).ok();
            let safe_ptr = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = select i1 {}, ptr {}, ptr {}",
                indent, safe_ptr, is_null, fb, cstr
            )
            .ok();
            let len = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = call i64 @strlen(ptr {})",
                indent, len, safe_ptr
            )
            .ok();
            let data_raw = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = ptrtoint ptr {} to i64",
                indent, data_raw, safe_ptr
            )
            .ok();
            let data = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = select i1 {}, i64 0, i64 {}",
                indent, data, is_null, data_raw
            )
            .ok();
            let t1 = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = insertvalue {{ i64, i64 }} undef, i64 {}, 0",
                indent, t1, data
            )
            .ok();
            let t2 = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = insertvalue {{ i64, i64 }} %{}, i64 {}, 1",
                indent, t2, t1, len
            )
            .ok();
            return BTypedRegister {
                name: t2,
                ty: Type::string(),
            };
        }
        "ChDir#" => {
            let pth = backend.emit_expr(out, &args[0], indent);
            let pptr = backend.string_ptr(out, indent, &pth);
            let r = backend.fun.gen_reg();
            // 2026-09-10 (Family I): the Briev defn declares the path as
            // Int — ptrtoint so the static arg types match (LTO hazard).
            let pi = backend.fun.gen_reg();
            writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, pi, pptr).ok();
            // 2026-10-15 (family 4): defn present → plain rt_chdir
            // (stateful); else the C-fallback symbol (emit_toplevel
            // declare) — same shape as GetCwd# above.
            let sym = bridge_symbol(backend, "rt_chdir", "__briev_chdir");
            writeln!(
                out,
                "{}{} = call i64 @{}({}i64 {})",
                indent,
                r,
                &sym,
                if backend.ctx.defn_takes_state(&sym) {
                    "ptr %state, "
                } else {
                    ""
                },
                pi
            )
            .ok();
            return BTypedRegister {
                name: r,
                ty: Type::int(),
            };
        }
        // 2026-08-03: call a function-pointer value (host callback).
        "CallPtr#" => return emit_call_ptr(backend, out, v, args, indent),
        // 2026-09-10 (Family F): Asm# - two-mode asm escape hatch.
        "Asm#" => return emit_asm(backend, out, v, args, indent),
        // 2026-12-06 (typed-asm plan B5a): physical register access, resolved
        // through the `.bad` register table (one table, two consumers).
        "ReadPhysReg#" => return emit_physreg_read(backend, out, v, args, indent),
        "WritePhysReg#" => return emit_physreg_write(backend, out, v, args, indent),
        // 2026-09-10 (task machine migration): segment dispatch - threads
        // the machine defn's hidden %state into the C-flat segment fn,
        // whose body may call state-taking runtime defns (Print# etc.).
        // The machine passes i64 addresses; widen to the ptr ABI.
        "TaskCall#" => {
            let seg_r = backend.emit_expr(out, &args[0], indent);
            let argv_r = backend.emit_expr(out, &args[1], indent);
            let outc_r = backend.emit_expr(out, &args[2], indent);
            let seg = backend.pointer_handle_of(out, indent, &seg_r);
            let argv = backend.pointer_handle_of(out, indent, &argv_r);
            let outc = backend.pointer_handle_of(out, indent, &outc_r);
            let seg_p = backend.pointer_from_handle(out, indent, &seg);
            let argv_p = backend.pointer_from_handle(out, indent, &argv);
            let outc_p = backend.pointer_from_handle(out, indent, &outc);
            let hw = format!("i{}", backend.ctx.int_bits);
            writeln!(
                out,
                "{}{} = call {} {}(ptr %state, ptr {}, ptr {})",
                indent, v, hw, seg_p, argv_p, outc_p
            )
            .ok();
            return BTypedRegister {
                name: v.to_string(),
                ty: Type::int(),
            };
        }
        // 2026-08-03: host cancellation flag (process-global atomic).
        "CancelRequested#" => return emit_cancel_requested(backend, out, v, indent),
        "ClearCancel#" => {
            writeln!(
                out,
                "{}store atomic i32 0, ptr @__briev_cancel_flag seq_cst, align 4",
                indent
            )
            .ok();
            return BTypedRegister {
                name: v.to_string(),
                ty: Type::void(),
            };
        }
        // 2026-09-23 (frgn-elimination round 2): `Environ#()` — load the
        // compiler-owned @__briev_environ global (captured by the owned
        // _start) as an Int. Same shape as CancelRequested# reading
        // @__briev_cancel_flag. The pure-Briev env walkers in cast_lanes.bv
        // take this pointer; env.bv threads it through.
        "Environ#" => {
            let env = backend.fun.gen_reg();
            writeln!(out, "{}{} = load ptr, ptr @__briev_environ", indent, env).ok();
            let ptr = backend.fun.gen_reg();
            // 2026-11-25 (stage W): the result is declared `Int`, so it must be
            // emitted at Int's width. It was hardcoded `i64`, which is invisible on
            // x86-64 and wrong on wasm32 — the value then reached
            // `call i32 @briev_getenv_int_impl(i32 %t1, i32 %t7)` with `%t7` an i64
            // register, and the emitted-module check rejected the program. Ask the
            // target once (`int_width`) instead of writing the width down.
            let int_ll = int_width(backend);
            writeln!(
                out,
                "{}{} = ptrtoint ptr {} to {}",
                indent, ptr, env, int_ll
            )
            .ok();
            backend.fun.record_value_width(ptr.clone(), int_ll);
            return BTypedRegister {
                name: ptr.to_string(),
                ty: Type::int(),
            };
        }
        // 2026-10-12 (daily-driver quick wins): `Argc#()` / `Args#()` —
        // load the captured argc/argv globals the backend-owned main
        // stores (@__briev_argc / @__briev_argv, mod.rs globals block).
        // Same global-load shape as Environ# above; cli.bv's pure-Briev
        // walkers (cstr_len + byte compare over the C-string pointer
        // array) compose them into arg_count/arg/has_flag/entry_cmd.
        "Argc#" => {
            let n = backend.fun.gen_reg();
            writeln!(out, "{}{} = load i32, ptr @__briev_argc", indent, n).ok();
            // 2026-11-25 (stage W): same rule as Environ#/Args# — `Argc#` is
            // declared `Int`. Widening to a literal i64 is only correct where Int
            // IS i64; on a 32-bit target the loaded i32 already is the result.
            let int_ll = int_width(backend);
            if int_ll == "i32" {
                return BTypedRegister {
                    name: n.to_string(),
                    ty: Type::int(),
                };
            }
            let z = backend.fun.gen_reg();
            writeln!(out, "{}{} = zext i32 {} to {}", indent, z, n, int_ll).ok();
            backend.fun.record_value_width(z.clone(), int_ll);
            return BTypedRegister {
                name: z.to_string(),
                ty: Type::int(),
            };
        }
        "Args#" => {
            let argv = backend.fun.gen_reg();
            writeln!(out, "{}{} = load ptr, ptr @__briev_argv", indent, argv).ok();
            let ptr = backend.fun.gen_reg();
            let int_ll = int_width(backend);
            writeln!(
                out,
                "{}{} = ptrtoint ptr {} to {}",
                indent, ptr, argv, int_ll
            )
            .ok();
            backend.fun.record_value_width(ptr.clone(), int_ll);
            return BTypedRegister {
                name: ptr.to_string(),
                ty: Type::int(),
            };
        }
        // 2026-10-05 (Phase 0.6, gate-membership<->arm rule): the GPU
        // launch-dimension builtins are DE-LISTED from this lane.
        // GetGlobalSize#/GetLocalId# had NO lowering (the removed arms fell
        // through to `emit_external_call`, emitting calls to undefined
        // `@GetGlobalSize`/`@GetLocalId`); GetGlobalId# HAD an arm but it
        // emitted `@__get_global_id`, a symbol the CPU runtime never
        // defined - every caller died at link. All three now gate-reject
        // (matching their already-rejected siblings GetGroupId#/
        // GetNumGroups#/Barrier#): a launch dimension without a launch is
        // not a CPU semantic, and a silent zero would be a miscompile.
        // GPU builtins completion (which lanes declare which builtins,
        // with real runtime support) is Phase 2; re-admitting a name = a
        // real arm + rt symbol together. (BUGS.md, undefined-symbol
        // class.)
        "AddressOf#" => return emit_address_of(backend, out, v, args, indent),
        "SysCall#" => return emit_syscall(backend, out, v, args, indent),
        "SysConf#" => return emit_sysconf(backend, out, v, args, indent),
        "Len#" | "Length#" => return emit_len(backend, out, v, args, indent),
        // 2026-10-05: Concat# removed from the surface — string
        // concatenation is the `++` OPERATOR (the interpreter's reference
        // path); the intrinsic had no lowering anywhere and plain-called an
        // undefined `@Concat` (BUGS.md, undefined-symbol class). Registry
        // entry removed with it.
        "Length#" => return emit_external_call(backend, out, v, name, args, indent),
        "Get#" => return emit_external_call(backend, out, v, name, args, indent),
        "Insert#" => return emit_external_call(backend, out, v, name, args, indent),
        // 2026-07-15: Atomic operations (LLVM atomic instructions)
        "AtomicLoad#" => return emit_atomic_load(backend, out, v, args, indent),
        "AtomicStore#" => return emit_atomic_store(backend, out, v, args, indent),
        "AtomicCas#" => return emit_atomic_cas(backend, out, v, args, indent),
        "AtomicXchg#" => return emit_atomic_xchg(backend, out, v, args, indent),
        "AtomicAdd#" => return emit_atomic_add(backend, out, v, args, indent),
        // 2026-10-01 (plan 2026-10-01-atomic-element-rmw.md): the
        // element-addressed family — GEP the element, atomicrmw in place.
        "AtomicAddAt#" => return emit_atomic_at(backend, out, v, args, indent, "add"),
        "AtomicSubAt#" => return emit_atomic_at(backend, out, v, args, indent, "sub"),
        "AtomicXchgAt#" => return emit_atomic_at(backend, out, v, args, indent, "xchg"),
        "AtomicCasAt#" => return emit_atomic_cas_at(backend, out, v, args, indent),
        // 2026-09-06 (plan 2026-09-06-cpp-expressiveness.md): RMW family
        "AtomicSub#" => return emit_atomic_rmw(backend, out, v, args, indent, "sub"),
        "AtomicOr#" => return emit_atomic_rmw(backend, out, v, args, indent, "or"),
        "AtomicAnd#" => return emit_atomic_rmw(backend, out, v, args, indent, "and"),
        "AtomicXor#" => return emit_atomic_rmw(backend, out, v, args, indent, "xor"),
        "AtomicLoadN#" => return emit_atomic_load_n(backend, out, v, args, indent),
        "AtomicStoreN#" => return emit_atomic_store_n(backend, out, v, args, indent),
        // 2026-09-06 (plan 2026-09-06-cpp-expressiveness.md): portable SIMD
        "SimdAdd#" => return emit_simd_binary(backend, out, v, args, indent, SimdKind::Add),
        "SimdSub#" => return emit_simd_binary(backend, out, v, args, indent, SimdKind::Sub),
        "SimdMul#" => return emit_simd_binary(backend, out, v, args, indent, SimdKind::Mul),
        "SimdFma#" => return emit_simd_binary(backend, out, v, args, indent, SimdKind::Fma),
        "Fence#" => return emit_fence(backend, out, v, args, indent),
        // 2026-07-15: Dynamic linker intrinsics
        "DlOpen#" => return emit_dl_open(backend, out, v, args, indent),
        "DlSym#" => return emit_dl_sym(backend, out, v, args, indent),
        "DlClose#" => return emit_dl_close(backend, out, v, args, indent),
        // 2026-07-15: Debugging intrinsics. 2026-10-05: Backtrace# de-listed
        // from the LLVM lane — the arm emitted `call @briev_backtrace()` but
        // no runtime defines that symbol since the runtime-elimination work
        // began, so every caller died at link (BUGS.md, undefined-symbol
        // class). The registry entry and the interpreter's check-mode stub
        // remain; a CPU lowering is a Phase 2 runtime decision.
        // 2026-08-01 (audit): one generic `Print#` — dispatch the emission by
        // the argument's protocol category. The four special-cased print
        // intrinsics collapsed into this single type-dispatched intrinsic.
        "Print#" => return emit_intrinsic_print(backend, out, v, args, indent),
        // 2026-07-18: Pointer operations — special-case because they need
        // type-dependent codegen (Deref# needs pointee type, Index# needs
        // element type, Cast# needs target type). Ptr# is a simple inttoptr.
        "Deref#" => return emit_intrinsic_deref(backend, out, v, args, indent),
        "Index#" => return emit_intrinsic_index(backend, out, v, args, indent),
        "Cast#" => return emit_intrinsic_cast(backend, out, v, args, indent),
        "Ptr#" => {
            let a = backend.emit_expr(out, &args[0], indent);
            backend.inttoptr_word(out, indent, &v, &a.name);
            return BTypedRegister {
                name: v.to_string(),
                ty: Type::ptr(Type::int()),
            };
        }
        // 2026-09-06 (plan 2026-09-06-cpp-expressiveness.md): pointer arithmetic
        "PtrAdd#" => return emit_ptr_add(backend, out, v, args, indent),
        "PtrSub#" => return emit_ptr_sub(backend, out, v, args, indent),
        "PtrDiff#" => return emit_ptr_diff(backend, out, v, args, indent),
        "PtrEq#" => return emit_ptr_eq(backend, out, v, args, indent),
        "PtrLt#" => return emit_ptr_lt(backend, out, v, args, indent),
        _ => {}
    }

    // For generic operations, look up template from config
    let arg_regs: Vec<BTypedRegister> = args
        .iter()
        .map(|a| backend.emit_expr(out, a, indent))
        .collect();

    if arg_regs.is_empty() {
        return BTypedRegister {
            name: v.to_string(),
            ty: Type::void(),
        };
    }

    // Determine llvm type and bytes from the first argument's type
    // 2026-07-20: Hashword protocol — reads llvm_type from universe.
    let llvm_ty = backend.llvm_type(&arg_regs[0].ty);
    let bytes = resolve_arg_bytes(backend, &arg_regs[0]).unwrap_or(8);

    let op_name = name.trim_end_matches('#');
    // 2026-07-17: Directly emit float intrinsics (Sqrt#, Sin#, Cos#, etc.)
    // 2026-12-05 (C-intrinsic tier W3, plan §D-A7): rounding. `Ceil#`/`Floor#`
    // already had the lane; these are the three that were missing, and
    // `RoundEven#` is the IEEE default (half-to-even) that
    // lib/std/tensor_util.bv used to hand-roll as a float->int->modulo dance.
    // `Trunc` is float truncation toward zero — it does NOT convert to Int.
    let is_float_unary = matches!(
        op_name,
        "Sqrt"
            | "Sin"
            | "Cos"
            | "Fabs"
            | "Ceil"
            | "Floor"
            | "Exp"
            | "Trunc"
            | "Round"
            | "RoundEven"
            | "Ln"
            | "Log2"
            | "Exp2"
    );
    if is_float_unary {
        // Briev spells the natural logarithm `Ln#` — unambiguous, and `Log#`
        // is already the tamer VM's host-service id (src/backend/vm/mod.rs:394),
        // so one name must not carry two meanings across lanes. LLVM spells the
        // same operation `llvm.log`.
        let llvm_name = if op_name == "Ln" {
            "log".to_string()
        } else {
            op_name.to_lowercase()
        };
        let (float_suffix, float_llvm_ty, ret_ty) = match llvm_ty.as_str() {
            "double" => ("f64", "double", Type::float64()),
            _ => ("f32", "float", Type::float()),
        };
        writeln!(
            out,
            "{}{} = call {} @llvm.{}.{}({} {})",
            indent, v, float_llvm_ty, llvm_name, float_suffix, float_llvm_ty, arg_regs[0].name
        )
        .ok();
        return BTypedRegister {
            name: v.to_string(),
            ty: ret_ty,
        };
    }

    // 2026-12-05 (C-intrinsic tier W0 / plan §D-A11): float-binary math with no
    // integer form. `Pow#` was gate-admitted (`STANDARD_OPS`) with NO lowering
    // arm, so it fell through to `emit_external_call` and emitted
    // `call i64 @Pow(i64, i64)` — an undefined symbol, an integer ABI for a
    // float operation, and an Int result where the registry infers Float
    // (BUGS.md 2026-12-05). This lane is deliberately separate from the
    // Max#/Min# block below: that one carries an INT branch (llvm.smax/smin)
    // and Rule 6 forbids restructuring it.
    let is_float_math_binary = matches!(op_name, "Pow" | "Copysign");
    if is_float_math_binary && arg_regs.len() >= 2 {
        let llvm_name = op_name.to_lowercase();
        let (float_suffix, float_llvm_ty, ret_ty) = match llvm_ty.as_str() {
            "double" => ("f64", "double", Type::float64()),
            _ => ("f32", "float", Type::float()),
        };
        // `Pow#` is polymorphic (the registry keeps `parameters: vec![]` so a
        // Bit<32>/Int32 caller is not rejected by exact type equality), so an
        // integer exponent — `Pow#(2.0, 3)` — must be converted HERE; a
        // mixed-type call is invalid IR, not a diagnostic.
        let a = coerce_float_operand(backend, out, &arg_regs[0], float_llvm_ty, indent);
        let b = coerce_float_operand(backend, out, &arg_regs[1], float_llvm_ty, indent);
        writeln!(
            out,
            "{}{} = call {} @llvm.{}.{}({} {}, {} {})",
            indent, v, float_llvm_ty, llvm_name, float_suffix, float_llvm_ty, a, float_llvm_ty, b
        )
        .ok();
        return BTypedRegister {
            name: v.to_string(),
            ty: ret_ty,
        };
    }

    // 2026-12-05 (C-intrinsic tier W1 / plan §D-A1, D-A2): rotate + byteswap —
    // one hardware op each, with edge semantics that differ from the shift/or
    // idiom they replace:
    //   * llvm.fshl/fshr define the count MODULO the width, so n == 0 and
    //     n >= W are total. The stdlib idiom `(x << n) | (x >> (64 - n))` was
    //     poison at n == 0 (a shift by the width) and wrong for negative x
    //     (`>>` is arithmetic, so it ORs sign bits back in).
    //   * llvm.bswap swaps the operand's OWN width. No endian policy is implied:
    //     this is not `ToBigEndian#` (a policy name would smuggle a target fact
    //     through an identifier).
    // The width comes from the operand's resolved LLVM type (Rule 26), never a
    // literal i64, and the count is adapted to that width rather than assumed
    // i64 — the wasm32 Int is i32 and a mixed-width call is invalid IR.
    let is_rotate = matches!(op_name, "RotateLeft" | "RotateRight");
    let is_byteswap = op_name == "ByteSwap";
    if (is_rotate || is_byteswap) && !arg_regs.is_empty() {
        let int_w = {
            let t = backend.llvm_type(&arg_regs[0].ty);
            if t.starts_with('i') {
                t
            } else {
                format!("i{}", backend.ctx.int_bits)
            }
        };
        if is_byteswap {
            // 8-bit needs no swap; any other non-integer width is a shape the
            // template cannot express, so return the value unchanged rather
            // than falling through to a bogus `@ByteSwap` external call.
            if matches!(int_w.as_str(), "i16" | "i32" | "i64") {
                writeln!(
                    out,
                    "{}{} = call {int_w} @llvm.bswap.{int_w}({int_w} {})",
                    indent, v, arg_regs[0].name
                )
                .ok();
            } else {
                writeln!(out, "{}{} = add {int_w} {}, 0", indent, v, arg_regs[0].name).ok();
            }
            return BTypedRegister {
                name: v.to_string(),
                ty: arg_regs[0].ty.clone(),
            };
        }
        if arg_regs.len() >= 2 {
            let fsh = if op_name == "RotateLeft" {
                "fshl"
            } else {
                "fshr"
            };
            let count_src = backend.llvm_type(&arg_regs[1].ty);
            let count = backend
                .convert_int_width(out, indent, &arg_regs[1].name, &count_src, &int_w)
                .unwrap_or_else(|| arg_regs[1].name.clone());
            writeln!(
                out,
                "{}{} = call {int_w} @llvm.{fsh}.{int_w}({int_w} {}, {int_w} {}, {int_w} {count})",
                indent, v, arg_regs[0].name, arg_regs[0].name
            )
            .ok();
            return BTypedRegister {
                name: v.to_string(),
                ty: arg_regs[0].ty.clone(),
            };
        }
    }

    // 2026-12-05 (C-intrinsic tier W2 / plan §D-A3, D-A4, D-A5): the integer
    // arithmetic tier.
    //
    // MulHigh#/UMulHigh# — the HIGH half of a full-width product. LangRef has no
    // llvm.umulh: the portable form is a 2x-width multiply + shift, and LLVM
    // selects umulh/smulh/mulx from exactly that pattern. This is why it has to
    // be an intrinsic — the language has no i128 to write the pattern in, so the
    // high half is otherwise unreachable (not merely slow).
    let is_mul_high = matches!(op_name, "MulHigh" | "UMulHigh");
    if is_mul_high && arg_regs.len() >= 2 {
        let it = {
            let t = backend.llvm_type(&arg_regs[0].ty);
            if t.starts_with('i') {
                t
            } else {
                format!("i{}", backend.ctx.int_bits)
            }
        };
        if let Some(width) = it.strip_prefix('i').and_then(|d| d.parse::<u32>().ok()) {
            let signed = op_name == "MulHigh";
            let wide = format!("i{}", width.saturating_mul(2));
            let (ext, shift) = if signed {
                ("sext", "ashr")
            } else {
                ("zext", "lshr")
            };
            let a2 = backend.fun.gen_reg();
            let b2 = backend.fun.gen_reg();
            let prod = backend.fun.gen_reg();
            let hi = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{a2} = {ext} {it} {} to {wide}",
                indent, arg_regs[0].name
            )
            .ok();
            writeln!(
                out,
                "{}{b2} = {ext} {it} {} to {wide}",
                indent, arg_regs[1].name
            )
            .ok();
            writeln!(out, "{}{prod} = mul {wide} {a2}, {b2}", indent).ok();
            writeln!(out, "{}{hi} = {shift} {wide} {prod}, {width}", indent).ok();
            writeln!(out, "{}{} = trunc {wide} {hi} to {it}", indent, v).ok();
            return BTypedRegister {
                name: v.to_string(),
                ty: arg_regs[0].ty.clone(),
            };
        }
    }

    // Overflow-checked arithmetic (C23 <stdckdint.h>). The value form takes
    // extractvalue 0, the predicate form extractvalue 1; both come from the SAME
    // `llvm.s*.with.overflow` call — the intrinsic is pure and speculatable, so
    // EarlyCSE merges a paired site into one add + one flag. A tuple return was
    // rejected: Briev tuples are malloc'd images (emit_tuple_materialize), so
    // `(Int, Bool)` would allocate on every arithmetic call.
    let ovf_op = match op_name {
        "AddOverflow" | "AddWouldOverflow" => Some("sadd"),
        "SubOverflow" | "SubWouldOverflow" => Some("ssub"),
        "MulOverflow" | "MulWouldOverflow" => Some("smul"),
        _ => None,
    };
    if let Some(intr) = ovf_op {
        if arg_regs.len() >= 2 {
            let it = {
                let t = backend.llvm_type(&arg_regs[0].ty);
                if t.starts_with('i') {
                    t
                } else {
                    format!("i{}", backend.ctx.int_bits)
                }
            };
            let pair_ty = format!("{{{it}, i1}}");
            let pair = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{pair} = call {pair_ty} @llvm.{intr}.with.overflow.{it}({it} {}, {it} {})",
                indent, arg_regs[0].name, arg_regs[1].name
            )
            .ok();
            if op_name.ends_with("WouldOverflow") {
                let flag = backend.fun.gen_reg();
                writeln!(out, "{}{flag} = extractvalue {pair_ty} {pair}, 1", indent).ok();
                // Bool is the canonical i8 (invariant: an i1 register typed
                // Bool desynchronises every consumer's trunc).
                writeln!(out, "{}{} = zext i1 {flag} to i8", indent, v).ok();
                return BTypedRegister {
                    name: v.to_string(),
                    ty: Type::bool_(),
                };
            }
            writeln!(out, "{}{} = extractvalue {pair_ty} {pair}, 0", indent, v).ok();
            return BTypedRegister {
                name: v.to_string(),
                ty: arg_regs[0].ty.clone(),
            };
        }
    }

    // Saturating float→int (llvm.fptosi.sat / fptoui.sat). Plain `fptosi` is
    // poison for NaN and for out-of-range values, so `as Int` inherited C's UB;
    // this is the total conversion (NaN saturates to 0). Saturation is computed
    // at i64 and narrowed to the target Int width, so one pair of declarations
    // serves every Int width.
    let is_to_int_sat = matches!(op_name, "ToIntSat" | "ToUIntSat");
    if is_to_int_sat && !arg_regs.is_empty() {
        let (suffix, fty) = match backend.llvm_type(&arg_regs[0].ty).as_str() {
            "double" => ("f64", "double"),
            _ => ("f32", "float"),
        };
        let opname = if op_name == "ToIntSat" {
            "fptosi"
        } else {
            "fptoui"
        };
        let wide = backend.fun.gen_reg();
        writeln!(
            out,
            "{}{wide} = call i64 @llvm.{opname}.sat.i64.{suffix}({fty} {})",
            indent, arg_regs[0].name
        )
        .ok();
        let target = format!("i{}", backend.ctx.int_bits);
        let r = backend
            .convert_int_width(out, indent, &wide, "i64", &target)
            .unwrap_or(wide);
        return BTypedRegister {
            name: r,
            ty: Type::int(),
        };
    }

    // 2026-12-05 (C-intrinsic tier W3, plan §D-A8): NaN / infinity predicates
    // through llvm.is.fpclass (one call, exact IEEE classification) instead of
    // `x != x` plus hand-decoded exponent fields (lib/std/float_fmt.bv did the
    // latter to spell "nan"/"inf"). The result is the canonical i8 Bool.
    //
    // The mask is a BIT PER CLASS, bit i = 1 << i (LangRef llvm.is.fpclass):
    // 0 sNaN, 1 qNaN, 2 -inf, 3 -normal, 4 -subnormal, 5 -zero,
    // 6 +zero, 7 +subnormal, 8 +normal, 9 +inf.
    //   NaN    = sNaN|qNaN            = 0x003
    //   Inf    = -inf|+inf            = 0x204
    //   Finite = all but those        = 0x1F8
    // The first draft used 0x102 / 0x0FC (off by one bit position), which made
    // NaN count as Infinity and every POSITIVE normal count as non-finite —
    // tests/tier1/intrinsic_fpclass.bv caught both (100.0 and 1.0 were the
    // discriminator; 0.0 and -1.0 passed, which is exactly the shifted mask).
    let fpclass_mask = match op_name {
        "IsNaN" => Some(0x003u32),
        "IsInf" => Some(0x204u32),
        "IsFinite" => Some(0x1F8u32),
        _ => None,
    };
    if let Some(mask) = fpclass_mask {
        if !arg_regs.is_empty() {
            let (suffix, fty) = match backend.llvm_type(&arg_regs[0].ty).as_str() {
                "double" => ("f64", "double"),
                _ => ("f32", "float"),
            };
            let bit = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{bit} = call i1 @llvm.is.fpclass.{suffix}({fty} {}, i32 {mask})",
                indent, arg_regs[0].name
            )
            .ok();
            writeln!(out, "{}{} = zext i1 {bit} to i8", indent, v).ok();
            return BTypedRegister {
                name: v.to_string(),
                ty: Type::bool_(),
            };
        }
    }

    // 2026-12-05 (C-intrinsic tier W3, plan §D-A11): libm-only float math.
    // LangRef has no llvm.atan2 and no llvm.tanh, so these are FLOAT-ABI calls
    // with their own declarations. They must NOT reach emit_external_call, which
    // formats every argument as i64 and types the result Int — that mistake is
    // exactly the `Pow#` defect (BUGS.md 2026-12-05).
    let libm_unary = matches!(op_name, "Tanh");
    let libm_binary = matches!(op_name, "Atan2");
    if (libm_unary && !arg_regs.is_empty()) || (libm_binary && arg_regs.len() >= 2) {
        let (float_llvm_ty, ret_ty, cname) = match backend.llvm_type(&arg_regs[0].ty).as_str() {
            "double" => ("double", Type::float64(), ""),
            _ => ("float", Type::float(), "f"),
        };
        let sym = format!("{}{}", op_name.to_lowercase(), cname);
        let a = coerce_float_operand(backend, out, &arg_regs[0], float_llvm_ty, indent);
        if libm_unary {
            writeln!(
                out,
                "{}{} = call {float_llvm_ty} @{sym}({float_llvm_ty} {a})",
                indent, v
            )
            .ok();
        } else {
            let b = coerce_float_operand(backend, out, &arg_regs[1], float_llvm_ty, indent);
            writeln!(
                out,
                "{}{} = call {float_llvm_ty} @{sym}({float_llvm_ty} {a}, {float_llvm_ty} {b})",
                indent, v
            )
            .ok();
        }
        return BTypedRegister {
            name: v.to_string(),
            ty: ret_ty,
        };
    }

    // 2026-09-17 (M2a): Max#/Min# — binary intrinsics. Float uses
    // llvm.maxnum/minnum; 2026-11-06 (§12 W3.1): Int operands lower to the
    // signed compare/select pair (llvm smax/smin intrinsics, LLVM 19+) —
    // the fold idiom lane folds Int rows with the same source intrinsic.
    let is_float_binary = matches!(op_name, "Max" | "Min");
    if is_float_binary && arg_regs.len() >= 2 {
        let (llvm_name, int_op) = if op_name == "Max" {
            ("maxnum", "smax")
        } else {
            ("minnum", "smin")
        };
        if llvm_ty.starts_with('i') {
            // llvm.smin/smax are declared intrinsics: call form with the
            // width suffix (i64 here — the Int fundamental).
            writeln!(
                out,
                "{}{} = call i64 @llvm.{}.i64(i64 {}, i64 {})",
                indent, v, int_op, arg_regs[0].name, arg_regs[1].name
            )
            .ok();
            return BTypedRegister {
                name: v.to_string(),
                ty: arg_regs[0].ty.clone(),
            };
        }
        let (float_suffix, float_llvm_ty, ret_ty) = match llvm_ty.as_str() {
            "double" => ("f64", "double", Type::float64()),
            _ => ("f32", "float", Type::float()),
        };
        writeln!(
            out,
            "{}{} = call {} @llvm.{}.{}({} {}, {} {})",
            indent,
            v,
            float_llvm_ty,
            llvm_name,
            float_suffix,
            float_llvm_ty,
            arg_regs[0].name,
            float_llvm_ty,
            arg_regs[1].name
        )
        .ok();
        return BTypedRegister {
            name: v.to_string(),
            ty: ret_ty,
        };
    }

    // 2026-09-17: Fma# — ternary float intrinsic (a*b+c, single rounding).
    let is_float_ternary = matches!(op_name, "Fma");
    if is_float_ternary && arg_regs.len() >= 3 {
        let llvm_name = op_name.to_lowercase();
        let (float_suffix, float_llvm_ty, ret_ty) = match llvm_ty.as_str() {
            "double" => ("f64", "double", Type::float64()),
            _ => ("f32", "float", Type::float()),
        };
        writeln!(
            out,
            "{}{} = call {} @llvm.{}.{}({} {}, {} {}, {} {})",
            indent,
            v,
            float_llvm_ty,
            llvm_name,
            float_suffix,
            float_llvm_ty,
            arg_regs[0].name,
            float_llvm_ty,
            arg_regs[1].name,
            float_llvm_ty,
            arg_regs[2].name
        )
        .ok();
        return BTypedRegister {
            name: v.to_string(),
            ty: ret_ty,
        };
    }

    // 2026-07-20: Simple hardcoded template dispatch for standard ops.
    // Replaces the old TOML config lookup. Phase 3 will replace this with
    // proper hashword category dispatch from op signatures.
    if let Some(template) = template_for_op(op_name, &llvm_ty, bytes, backend.fun.float_licence) {
        let ir = template
            .replace("%v", v)
            .replace(
                "%a",
                &arg_regs.get(0).map(|r| r.name.clone()).unwrap_or_default(),
            )
            .replace(
                "%b",
                &arg_regs.get(1).map(|r| r.name.clone()).unwrap_or_default(),
            )
            .replace(
                "%c",
                &arg_regs.get(2).map(|r| r.name.clone()).unwrap_or_default(),
            );
        writeln!(out, "{}  {}", indent, ir).ok();
        let ret_ty = if arg_regs.len() >= 1 {
            if arg_regs[0].ty == Type::float64() {
                Type::float64()
            } else if arg_regs[0].ty == Type::float() {
                Type::float()
            } else {
                Type::int()
            }
        } else {
            Type::int()
        };
        return BTypedRegister {
            name: v.to_string(),
            ty: ret_ty,
        };
    }

    // Fallback: generative op-identity dispatch (2026-08-14, UOL §6b.2 step 3).
    // `OpName#` for ANY disclosed operation identity → dispatch to the op
    // member on arg[0]. This is how `At#(c, i)`, `Count#(c)`, `InsertAt#(c, x)`,
    // `Iter#(c)`, etc. work uniformly with the arithmetic `Op#` forms. The
    // identity set mirrors `operation_identities` in src/vocab.rs; `String`
    // has no `op Count`, so `Count#` on it routes to the char scan
    // (`CharCount#`). A name in the set but not declared on the receiver
    // reaches emit_method_call, which reports the missing member.
    if is_operation_identity(op_name) {
        if op_name == "Count" && backend.is_string_operand(&arg_regs[0].ty) {
            // `Count#` on a String operand = its CHAR count (the element
            // count of Iterable<Char>), not a declared `op Count`.
            let p = backend.string_ptr(out, indent, &arg_regs[0]);
            let ret = backend.defn_call_ret_ll("briev_char_len");
            writeln!(
                out,
                "{}{} = call {} @briev_char_len({}ptr {})",
                indent,
                v,
                ret,
                if backend.ctx.defn_takes_state("briev_char_len") {
                    "ptr %state, "
                } else {
                    ""
                },
                p
            )
            .ok();
            let narrowed = if ret == "i64" {
                narrow_int_result(backend, out, v, indent)
            } else {
                v.to_string()
            };
            return BTypedRegister {
                name: narrowed,
                ty: Type::int(),
            };
        }
        if !args.is_empty() {
            let recv = &args[0];
            let rest: Vec<Expr> = args.iter().skip(1).cloned().collect();
            let out_tmp = backend.fun.gen_reg();
            return backend.emit_method_call(
                out,
                &out_tmp,
                ExprView::Ast(recv),
                op_name,
                ArgsView::Ast(&rest),
                indent,
            );
        }
    }

    // Fallback: emit as external call
    emit_external_call(backend, out, v, name, args, indent)
}

/// 2026-08-14 (UOL §6b.1): the disclosed operation identities — the intrinsic
/// forms (`OpName#`) of every operation. Mirrors `operation_identities` in
/// `src/vocab.rs`; kept as a runtime const here so codegen needs no vocab
/// dependency. The arithmetic set (`Add`..`Shr`) is covered by registered
/// signatures + `template_for_op`; the collection/cursor set below is what
/// the generative dispatch reaches.
fn is_operation_identity(name: &str) -> bool {
    matches!(
        name,
        "Add"
            | "Sub"
            | "Mul"
            | "Div"
            | "Rem"
            | "Neg"
            | "Abs"
            | "Eq"
            | "Neq"
            | "Lt"
            | "Le"
            | "Gt"
            | "Ge"
            | "And"
            | "Or"
            | "Not"
            | "BitAnd"
            | "BitOr"
            | "BitXor"
            | "BitNot"
            | "Shl"
            | "Shr"
            | "At"
            | "Slice"
            | "InsertAt"
            | "ExtractFrom"
            | "CopyFrom"
            | "Append"
            | "Prepend"
            | "Count"
            | "Iter"
            | "Step"
            | "IsEnd"
            | "Current"
    )
}

/// 2026-07-20: Simple IR template dispatch, replacing the old TOML config lookup.
/// Produces the same IR templates that config/llvm-ops.toml provided, but
/// driven by the type's llvm_type rather than CTD metadata.
/// Phase 3 will replace this with proper hashword category dispatch.
pub(crate) fn template_for_op(
    op_name: &str,
    llvm_ty: &str,
    bytes: u64,
    licence: crate::backend::llvm::context::FloatLicence,
) -> Option<String> {
    let is_float = matches!(llvm_ty, "float" | "double" | "half" | "bfloat" | "fp128");
    // 2026-09-02 (plan fundamental-parent-membership): each float width
    // templates at its own spelling — half folded to float before (invalid
    // IR on half registers); half/bfloat now reach this path since Float16
    // state slots resolve natively. Undo: restore the half/bfloat → float
    // fold.
    let float_llvm = match llvm_ty {
        "half" => "half",
        "bfloat" => "bfloat",
        "float" => "float",
        "double" => "double",
        _ if bytes <= 4 => "float",
        _ => "double",
    };
    // 2026-07-25: Use the passed llvm_ty for integer ops (may be narrowed
    // from value-range inference), falling back to bytes*8 if llvm_ty
    // doesn't look like an integer type (e.g., "ptr", "float").
    let int_llvm = if llvm_ty.starts_with('i') {
        llvm_ty.to_string()
    } else {
        format!("i{}", bytes * 8)
    };

    let ff = licence.flags();
    match (op_name, is_float) {
        ("Add", true) => Some(format!("%v = fadd{} {} %a, %b", ff, float_llvm)),
        ("Sub", true) => Some(format!("%v = fsub{} {} %a, %b", ff, float_llvm)),
        ("Mul", true) => Some(format!("%v = fmul{} {} %a, %b", ff, float_llvm)),
        ("Div", true) => Some(format!("%v = fdiv{} {} %a, %b", ff, float_llvm)),
        ("Rem", true) => Some(format!("%v = frem {} %a, %b", float_llvm)),
        ("Eq", true) => Some(format!("%v = fcmp oeq {} %a, %b", float_llvm)),
        ("Neq", true) => Some(format!("%v = fcmp une {} %a, %b", float_llvm)),
        ("Lt", true) => Some(format!("%v = fcmp olt {} %a, %b", float_llvm)),
        ("Gt", true) => Some(format!("%v = fcmp ogt {} %a, %b", float_llvm)),
        ("Le", true) => Some(format!("%v = fcmp ole {} %a, %b", float_llvm)),
        ("Ge", true) => Some(format!("%v = fcmp oge {} %a, %b", float_llvm)),
        ("Neg", true) => Some(format!("%v = fneg {} %a", float_llvm)),
        ("Abs", true) => Some(format!(
            "%v = call {} @llvm.fabs.{}({} %a)",
            float_llvm, float_llvm, float_llvm
        )),

        // Integer operators wrap. No-wrap flags need a per-operation proof.
        ("Add", false) => Some(format!("%v = add {} %a, %b", int_llvm)),
        ("Sub", false) => Some(format!("%v = sub {} %a, %b", int_llvm)),
        ("Mul", false) => Some(format!("%v = mul {} %a, %b", int_llvm)),
        ("Div", false) => Some(format!("%v = sdiv {} %a, %b", int_llvm)),
        ("Rem", false) => Some(format!("%v = srem {} %a, %b", int_llvm)),
        ("Eq", false) => Some(format!("%v = icmp eq {} %a, %b", int_llvm)),
        ("Neq", false) => Some(format!("%v = icmp ne {} %a, %b", int_llvm)),
        ("Lt", false) => Some(format!("%v = icmp slt {} %a, %b", int_llvm)),
        ("Gt", false) => Some(format!("%v = icmp sgt {} %a, %b", int_llvm)),
        ("Le", false) => Some(format!("%v = icmp sle {} %a, %b", int_llvm)),
        ("Ge", false) => Some(format!("%v = icmp sge {} %a, %b", int_llvm)),
        ("Neg", false) => Some(format!("%v = sub {} 0, %a", int_llvm)),
        ("Abs", false) => Some(format!(
            "%v = call {} @llvm.abs.{}({} %a, i1 false)",
            int_llvm, int_llvm, int_llvm
        )),
        // 2026-08-14 (boundary plan, SPEC §17.3): the four bit intrinsics —
        // declared at emit_toplevel.rs, now dispatched here. All integer
        // unary; ctlz/cttz take the poison-on-zero flag (false = return the
        // bit width for an all-zero input, matching C semantics).
        ("BitReverse", false) => Some(format!(
            "%v = call {} @llvm.bitreverse.{}({} %a)",
            int_llvm, int_llvm, int_llvm
        )),
        ("Popcount", false) => Some(format!(
            "%v = call {} @llvm.ctpop.{}({} %a)",
            int_llvm, int_llvm, int_llvm
        )),
        ("LeadingZeros", false) => Some(format!(
            "%v = call {} @llvm.ctlz.{}({} %a, i1 false)",
            int_llvm, int_llvm, int_llvm
        )),
        ("TrailingZeros", false) => Some(format!(
            "%v = call {} @llvm.cttz.{}({} %a, i1 false)",
            int_llvm, int_llvm, int_llvm
        )),

        ("BitAnd", false) => Some(format!("%v = and {} %a, %b", int_llvm)),
        ("BitOr", false) => Some(format!("%v = or {} %a, %b", int_llvm)),
        ("BitXor", false) => Some(format!("%v = xor {} %a, %b", int_llvm)),
        ("Shl", false) => Some(format!("%v = shl {} %a, %b", int_llvm)),
        ("Shr", false) => Some(format!("%v = ashr {} %a, %b", int_llvm)),

        _ => None,
    }
}

fn resolve_arg_bytes(backend: &LlvmBackend, reg: &BTypedRegister) -> Option<u64> {
    backend
        .ctx
        .type_universe
        .as_ref()
        .and_then(|u| crate::type_universe::resolve_type(u, &reg.ty))
        .map(|rt| rt.bytes)
}

// ── Helper: emit argument expressions and return their register names ──

fn emit_args(
    backend: &mut LlvmBackend,
    out: &mut String,
    args: &[Expr],
    indent: &str,
) -> Vec<String> {
    args.iter()
        .map(|a| backend.emit_expr(out, a, indent).name)
        .collect()
}

fn emit_arg(backend: &mut LlvmBackend, out: &mut String, arg: &Expr, indent: &str) -> String {
    backend.emit_expr(out, arg, indent).name
}

/// Coerce an operand to a float register of `target` LLVM type for the
/// float-math intrinsics (Pow#/Atan2#/Copysign#). The registry keeps
/// `parameters: vec![]` for these so a polymorphic caller is not rejected by
/// exact type equality (`infer_intrinsic_call`), which means the emitter is the
/// last place that can prevent a mixed-type call: an integer exponent becomes
/// `sitofp`, a wrong float width becomes `fpext`/`fptrunc`. Never guesses — a
/// non-numeric operand keeps its register and the call stays as written.
fn coerce_float_operand(
    backend: &mut LlvmBackend,
    out: &mut String,
    reg: &BTypedRegister,
    target: &str,
    indent: &str,
) -> String {
    let src_llvm = backend.llvm_type(&reg.ty);
    let is_float = matches!(
        src_llvm.as_str(),
        "half" | "bfloat" | "float" | "double" | "x86_fp80" | "fp128"
    );
    if is_float && src_llvm == target {
        return reg.name.clone();
    }
    let r = backend.fun.gen_reg();
    if is_float {
        let op = if target == "double" {
            "fpext"
        } else {
            "fptrunc"
        };
        writeln!(
            out,
            "{indent}{r} = {op} {src_llvm} {} to {target}",
            reg.name
        )
        .ok();
        return r;
    }
    let src = if src_llvm.starts_with('i') {
        src_llvm
    } else {
        format!("i{}", backend.ctx.int_bits)
    };
    writeln!(out, "{indent}{r} = sitofp {src} {} to {target}", reg.name).ok();
    r
}

/// Emit an expression and adapt it to the i64 C-runtime ABI slot.
fn emit_arg_i64(backend: &mut LlvmBackend, out: &mut String, arg: &Expr, indent: &str) -> String {
    let reg = backend.emit_expr(out, arg, indent);
    backend.ensure_typed_value(
        out,
        indent,
        "i64",
        &reg.name,
        Some(reg.ty),
        backend.ctx.type_universe.clone().as_ref(),
    )
}

/// 2026-08-10: Truncate an i64-valued Int intrinsic result to the target int
/// width (i{int_bits}). C-runtime intrinsics (Now#, syscall, sysconf, atol)
/// return i64, but an Int-typed register is i{int_bits} (i32 on wasm32) — an
/// i64 value feeding `icmp slt i32` is invalid IR. x86_64 (int_bits=64) emits
/// `trunc i64 to i64`, folded to a no-op by LLVM. NOT for pointer/address
/// results (Malloc/Alloc/custom alloc) — those stay i64.
/// The LLVM spelling of `Int` for the active target (`i32` on wasm32, else `i64`).
///
/// 2026-11-25: three intrinsic arms (Environ#, Argc#, Args#) each wrote the literal
/// `i64` where they meant "an Int". A literal width is invisible on x86-64 and wrong
/// on every 32-bit target, so the question is asked once, here.
fn int_width(backend: &LlvmBackend) -> String {
    format!("i{}", backend.ctx.int_bits)
}

fn narrow_int_result(backend: &mut LlvmBackend, out: &mut String, v: &str, indent: &str) -> String {
    let width = int_width(backend);
    if width == "i64" {
        return v.to_string();
    }
    let r = backend.fun.gen_reg();
    writeln!(out, "{}{} = trunc i64 {} to {}", indent, r, v, width).ok();
    r
}

// ─── Memory intrinsics ────────────────────────────────────────────────

/// 2026-08-12 (Iterable protocol): `CharCount#(s)` — the UTF8 CHAR count of
/// a String (the scan). The arg is the String (a ptr in the bits model; a
/// boxed i64 handle at a call/binding boundary — recover the ptr via
/// string_ptr). Emits `call i64 @briev_char_len(ptr ...)`.
fn emit_char_count(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    if args.is_empty() {
        return BTypedRegister {
            name: v.to_string(),
            ty: Type::int(),
        };
    }
    let reg = backend.emit_expr(out, &args[0], indent);
    let p = backend.string_ptr(out, indent, &reg);
    let ret = backend.defn_call_ret_ll("briev_char_len");
    writeln!(
        out,
        "{}{} = call {} @briev_char_len({}ptr {})",
        indent,
        v,
        ret,
        if backend.ctx.defn_takes_state("briev_char_len") {
            "ptr %state, "
        } else {
            ""
        },
        p
    )
    .ok();
    let narrowed = if ret == "i64" {
        narrow_int_result(backend, out, v, indent)
    } else {
        v.to_string()
    };
    BTypedRegister {
        name: narrowed,
        ty: Type::int(),
    }
}

fn emit_malloc(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    request: &MallocRequest<'_>,
    indent: &str,
) -> BTypedRegister {
    let size = emit_arg(backend, out, &request.args[0], indent);
    // 2026-11-04: Malloc# exposes a target-width Ptr<Int>. Keep the address
    // and remaining length at that width even when the allocator takes i64.
    // Revisit only if the pointer representation or allocation ABI changes.
    if backend.ctx.is_embedded {
        // Freestanding targets take storage from the static bump arena.
        let size64 = widen_to_i64(backend, out, &size, indent);
        let address = backend.emit_arena_alloc(out, indent, &size64);
        let width = backend.ptr_int_ty();
        writeln!(out, "{indent}{v}_p = inttoptr i64 {address} to ptr").ok();
        writeln!(out, "{indent}{v} = ptrtoint ptr {v}_p to {width}").ok();
        // 2026-11-25 (S2): record what was emitted. This handle IS the target word
        // (i32 on wasm32), and every consumer that only has a NAME — the inttoptr
        // sites, above all — needs to know that or it guesses `i64` and emits
        // `inttoptr i64 %t1` over an i32 register (nine invalid programs in the
        // 2026-11-25 cross-target sweep, all rooted at an unrecorded malloc handle).
        backend.fun.record_value_width(v.to_string(), &width);
        backend
            .fun
            .alloc_strategies
            .insert(v.to_string(), AllocStrategy::Arena);
        backend
            .fun
            .fat_ptrs
            .insert(v.to_string(), (v.to_string(), "0".to_string(), size));
    } else {
        let alloc = AllocSize {
            size: &size,
            site: request.site,
        };
        emit_malloc_inline(backend, out, v, &alloc, indent);
    }
    BTypedRegister {
        name: v.to_string(),
        ty: Type::ptr(Type::int()),
    }
}

/// 2026-08-11 (wasm32 obj-member fix): widen an `i{int_bits}` value to i64
/// for a C-ABI intrinsic argument (malloc sizes, etc.). A no-op on x86_64.
fn widen_to_i64(backend: &mut LlvmBackend, out: &mut String, reg: &str, indent: &str) -> String {
    if backend.ctx.int_bits == 64 {
        return reg.to_string();
    }
    let width = format!("i{}", backend.ctx.int_bits);
    let r = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = zext {} {} to {BOXED_WORD}",
        indent, r, width, reg
    )
    .ok();
    r
}

/// 2026-10-06 (wasm32 pointer width): adapt an address/handle register to the
/// target pointer width (`i{int_bits}`) before `inttoptr`/`free` — an i64
/// Data/Alloc handle must narrow on wasm32, a chain-internal i64 must match
/// the declared operand. Returns the (possibly fresh) register name.
/// A no-op when the register's LLVM type already IS the pointer width.
/// 2026-11-12: String-release lane. Unlike adapt_to_ptr_width, this assumes
/// the register holds an ACTUAL pointer when its LLVM type is ptr (String
/// bindings materialize as pointers); a ptr-typed stamp on an integer handle
/// goes through the recorded-width map instead of guessing.
pub(crate) fn adapt_handle_to_ptr_int(
    backend: &mut LlvmBackend,
    out: &mut String,
    reg: &BTypedRegister,
    indent: &str,
) -> String {
    let ity = backend.ptr_int_ty();
    let have = backend.llvm_type(&reg.ty);
    if have == "ptr" {
        let t = backend.fun.gen_reg();
        writeln!(
            out,
            "{}{} = ptrtoint ptr {} to {}",
            indent, t, reg.name, ity
        )
        .ok();
        return t;
    }
    adapt_to_ptr_width(backend, out, reg, indent)
}

pub(crate) fn adapt_to_ptr_width(
    backend: &mut LlvmBackend,
    out: &mut String,
    reg: &BTypedRegister,
    indent: &str,
) -> String {
    let ity = backend.ptr_int_ty();
    let ity_bits = backend.ctx.int_bits as usize;
    let have = backend.llvm_type(&reg.ty);
    // 2026-11-12: two ptr-LLVM-type shapes reach this adapter and they hold
    // DIFFERENT register widths (the wasm32 dashboard IR verify caught both):
    //   - `Type::Ptr(_)`-stamped registers are the documented i64-handle
    //     invariant ("value is i64, type says Ptr") — cast lanes return them;
    //     narrow the handle with trunc.
    //   - `Custom` protocol values (String/Data) materialize as an ACTUAL ptr
    //     register; convert the address with ptrtoint.
    if have == "ptr" {
        // Three ptr-LLVM-type shapes reach this adapter; the stamped Briev
        // type alone cannot distinguish them (the wasm32 dashboard IR verify
        // and the to_c_string Copy# both caught mis-typings here):
        //   1. Cast-step recorder says i64 — an i64 handle (trunc to width).
        //   2. Unmapped `Type::Ptr(_)`-stamped — the historic "value is i64,
        //      type says Ptr" handle population (let-typed allocs, i64→ptr
        //      shortcut): pass through unchanged (pre-2026-11-12 behavior).
        //   3. Unmapped `Custom` protocol value (String/Data materialized by
        //      an identifier load) or a recorded ptr — an ACTUAL pointer
        //      register: ptrtoint to width.
        let recorded = backend.fun.value_llvm_ty.get(&reg.name).cloned();
        if recorded.as_deref() == Some(BOXED_WORD) {
            if ity == BOXED_WORD {
                return reg.name.clone();
            }
            let t = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = trunc {BOXED_WORD} {} to {}",
                indent, t, reg.name, ity
            )
            .ok();
            return t;
        }
        if recorded.as_deref() != Some("ptr") && matches!(reg.ty, crate::ast::Type::Ptr(_)) {
            return reg.name.clone();
        }
        let t = backend.fun.gen_reg();
        writeln!(
            out,
            "{}{} = ptrtoint ptr {} to {}",
            indent, t, reg.name, ity
        )
        .ok();
        return t;
    }
    let have_bits = have.strip_prefix('i').and_then(|n| n.parse::<usize>().ok());
    match have_bits {
        Some(w) if w > ity_bits => {
            let t = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = trunc {} {} to {}",
                indent, t, have, reg.name, ity
            )
            .ok();
            t
        }
        Some(w) if w < ity_bits => {
            let t = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = zext {} {} to {}",
                indent, t, have, reg.name, ity
            )
            .ok();
            t
        }
        _ => reg.name.clone(),
    }
}

// 2026-07-18: Alloc# — compiler-delegated allocation with triple dispatch.
// Args:
//   Alloc#(size)                        — compiler picks (scope-based)
//   Alloc#(size, Arena)                 — PascalCase: intrinsic dispatch
//   Alloc#(size, Malloc)                — PascalCase: intrinsic dispatch
//   Alloc#(size, Alloca)                — PascalCase: intrinsic dispatch
//   Alloc#(size, "pool_serial")         — quoted: config/alloc-strategies.dbvl
//   Alloc#(size, my_custom_alloc_fn)    — identifier: user Briev function
fn emit_alloc(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
    site: IntrinsicSite,
) -> BTypedRegister {
    let size = emit_arg(backend, out, &args[0], indent);

    // 2026-11-03: an explicit strategy argument (`Alloc#(n, Arena)`) must win
    // over the analysis default — the analysis is a heuristic, the argument is
    // the programmer's intent. This check therefore precedes the analysis
    // lookup (it previously followed it, so analysis silently shadowed the
    // override; see BUGS.md "Alloc# never selects the arena").
    if args.len() >= 2 {
        let alloc = AllocSize {
            size: &size,
            site: site.allocation,
        };
        return emit_alloc_with_strategy(backend, out, v, args, indent, &alloc);
    }

    // 2026-07-18: Phase 4 — Check pre-computed strategy from analysis pass.
    // If the analysis determined Malloc (escape detected), use it directly.
    if let Some(aid) = site.analysis_id {
        if let Some(ref strategies) = backend.analysis_alloc_strategies {
            if let Some(strategy) = strategies.get(&aid) {
                return match strategy {
                    AllocStrategy::Malloc => {
                        // TEMP: 2026-07-18: Conservative — always Malloc for now.
                        // Full escape analysis will assign Arena/Alloca when safe.
                        emit_malloc_inline(
                            backend,
                            out,
                            v,
                            &AllocSize {
                                size: &size,
                                site: site.allocation,
                            },
                            indent,
                        )
                    }
                    AllocStrategy::Arena if !backend.fun.stateless_body => {
                        let result = backend.emit_arena_alloc(out, indent, &size);
                        writeln!(out, "{}{} = add i64 0, {}", indent, v, result).ok();
                        backend
                            .fun
                            .alloc_strategies
                            .insert(v.to_string(), AllocStrategy::Arena);
                        BTypedRegister {
                            name: v.to_string(),
                            ty: Type::int(),
                        }
                    }
                    // 2026-09-24 (stateless-defn × arena): analysis chose Arena
                    // but the body is stateless — arena fields live in %State
                    // and this defn has no %state param. Malloc instead, and
                    // bookkeep Malloc so Free# dispatches @free (an Arena
                    // bookkeeping here would leak: arena results are never
                    // explicitly freed).
                    AllocStrategy::Arena => emit_malloc_inline(
                        backend,
                        out,
                        v,
                        &AllocSize {
                            size: &size,
                            site: site.allocation,
                        },
                        indent,
                    ),
                    AllocStrategy::Alloca => {
                        let a = format!("%alloc_{}", backend.fun.txn_counter);
                        backend.fun.txn_counter += 1;
                        writeln!(out, "{}{} = alloca i8, i64 {}", indent, a, size).ok();
                        writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, v, a).ok();
                        backend
                            .fun
                            .alloc_strategies
                            .insert(v.to_string(), AllocStrategy::Alloca);
                        BTypedRegister {
                            name: v.to_string(),
                            ty: Type::int(),
                        }
                    }
                    // 2026-12-04 (#208): Inline is NOT a supported lowering.
                    // The 2026-07-18 design assumed a pass that rewrites every
                    // access into a parent struct's field offset; no such pass
                    // was ever written, so the old body emitted the constant 0
                    // as the base pointer and the first Store#/Load# went to
                    // address 0 (segfault at -O0, glibc abort at -O3).
                    // Analysis no longer selects it. If a named strategy ever
                    // does, allocate for real and say so: a leak beats a
                    // silent miscompile at address zero.
                    AllocStrategy::Inline => {
                        backend.warnings.push(format!(
                            "Alloc# site {} selected the Inline strategy, which has \
                             no lowering (inline storage in a parent struct was \
                             never implemented). Falling back to a heap \
                             allocation; no source change is required.",
                            v
                        ));
                        return emit_malloc_inline(
                            backend,
                            out,
                            v,
                            &AllocSize {
                                size: &size,
                                site: site.allocation,
                            },
                            indent,
                        );
                    }
                    // 2026-07-18: RingBuffer — circular buffer with wrap-around.
                    AllocStrategy::RingBuffer => {
                        return emit_ring_buffer_alloc(backend, out, v, &size, indent);
                    }
                    // 2026-07-18: Config strategy — look up template.
                    AllocStrategy::Config(_) | AllocStrategy::Custom(_) => {
                        backend
                            .fun
                            .alloc_strategies
                            .insert(v.to_string(), strategy.clone());
                        emit_malloc_inline(
                            backend,
                            out,
                            v,
                            &AllocSize {
                                size: &size,
                                site: site.allocation,
                            },
                            indent,
                        )
                    }
                };
            }
        }
    }

    // Default triple dispatch (no strategy arg).
    // Strategy 1: Arena scope active → bump allocate.
    // 2026-07-19: Arena is in %State fields — available in any function that
    // has %state (all txns, callable txns, and their helpers by inheritance).
    // 2026-09-24: stateless bodies are NOT in that set — fall through to the
    // alloca/malloc strategies below (no %state to reach into).
    // 2026-11-16 (thread-lane E3): same gate as `helpers.rs` — a partitioned
    // arena is addressable through `arena_slots()` even though
    // `arena_ptr_idx` is None.
    if backend.arena_slots().is_some() && !backend.fun.stateless_body {
        // 2026-07-19: emit_arena_alloc returns the old bump pointer as i64.
        // The caller receives it directly — no ptrtoint needed.
        let result = backend.emit_arena_alloc(out, indent, &size);
        writeln!(out, "{}{} = add i64 0, {}", indent, v, result).ok();
        backend
            .fun
            .alloc_strategies
            .insert(v.to_string(), AllocStrategy::Arena);
        return BTypedRegister {
            name: v.to_string(),
            ty: Type::int(),
        };
    }
    if backend.is_in_bounded_scope() && !backend.will_escape_current_allocation() {
        // 2026-07-18: Check if size is a compile-time constant.
        let is_constant = matches!(&args[0], Expr::Decimal(_));
        if is_constant {
            let a = format!("%alloc_{}", backend.fun.txn_counter);
            backend.fun.txn_counter += 1;
            writeln!(out, "{}{} = alloca i8, i64 {}", indent, a, size).ok();
            writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, v, a).ok();
            backend
                .fun
                .alloc_strategies
                .insert(v.to_string(), AllocStrategy::Alloca);
            return BTypedRegister {
                name: v.to_string(),
                ty: Type::int(),
            };
        }
        // Runtime fallback: try alloca, fall back to malloc if size > threshold.
        let alloc = AllocSize {
            size: &size,
            site: site.allocation,
        };
        return emit_dynamic_alloc(backend, out, v, &alloc, indent);
    }
    // Strategy 3: Default → @malloc.
    emit_malloc_inline(
        backend,
        out,
        v,
        &AllocSize {
            size: &size,
            site: site.allocation,
        },
        indent,
    )
}

// 2026-07-18: Handle explicit strategy override for Alloc#.
// Strategy can be PascalCase (Arena/Malloc/Alloca), quoted string (config),
// or an identifier (user function).
fn emit_alloc_with_strategy(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
    alloc: &AllocSize<'_>,
) -> BTypedRegister {
    let size = alloc.size;
    let strategy_expr = &args[1];
    match strategy_expr {
        Expr::Identifier(name) => {
            match name.as_str() {
                "Arena" if !backend.fun.stateless_body => {
                    let result = backend.emit_arena_alloc(out, indent, size);
                    // 2026-07-19: emit_arena_alloc returns i64 — route to v.
                    writeln!(out, "{}{} = add i64 0, {}", indent, v, result).ok();
                    backend
                        .fun
                        .alloc_strategies
                        .insert(v.to_string(), AllocStrategy::Arena);
                }
                // 2026-09-24: explicit Arena in a stateless body — %state is
                // unavailable, so honor the intent (heap, not stack) with
                // malloc and bookkeep Malloc for Free# (see emit_alloc).
                "Arena" => {
                    emit_malloc_inline(backend, out, v, alloc, indent);
                }
                "Malloc" => {
                    emit_malloc_inline(backend, out, v, alloc, indent);
                }
                "Alloca" => {
                    writeln!(out, "{}{} = alloca i8, i64 {}", indent, v, size).ok();
                    backend
                        .fun
                        .alloc_strategies
                        .insert(v.to_string(), AllocStrategy::Alloca);
                }
                // Unknown PascalCase — treat as user function name.
                custom_fn => {
                    let fn_reg = emit_arg(backend, out, strategy_expr, indent);
                    writeln!(
                        out,
                        "{}{} = call i64 @{}(i64 {})",
                        indent, v, custom_fn, size
                    )
                    .ok();
                    // Conservative: unknown strategy → Malloc for Free# dispatch.
                    backend
                        .fun
                        .alloc_strategies
                        .insert(v.to_string(), AllocStrategy::Malloc);
                }
            }
        }
        Expr::Quoted(bytes) => {
            let strategy_name = String::from_utf8_lossy(bytes).to_string();
            // Look up in config/alloc-strategies.dbvl.
            let found = emit_alloc_from_config(backend, out, v, &strategy_name, size, indent);
            if !found {
                // Fallback to @malloc with warning.
                let msg = format!(
                    "warning: unknown alloc strategy '{}', falling back to malloc",
                    strategy_name
                );
                backend.warnings.push(msg);
                emit_malloc_inline(backend, out, v, alloc, indent);
            }
        }
        _ => {
            // Unknown expression type — emit as function call.
            let fn_reg = emit_arg(backend, out, strategy_expr, indent);
            writeln!(
                out,
                "{}{} = call i64 @custom_alloc(i64 {}, i64 {})",
                indent, v, size, fn_reg
            )
            .ok();
            backend
                .fun
                .alloc_strategies
                .insert(v.to_string(), AllocStrategy::Malloc);
        }
    }
    BTypedRegister {
        name: v.to_string(),
        ty: Type::ptr(Type::int()),
    }
}

// 2026-07-18: Look up a quoted strategy name in config/alloc-strategies.dbvl
// and emit the corresponding LLVM IR template. Returns true if found.
fn emit_alloc_from_config(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    strategy_name: &str,
    size: &str,
    indent: &str,
) -> bool {
    let config = crate::config::AllocConfig::load();
    let Some(template) = config.lookup(strategy_name) else {
        return false;
    };
    let ir = template
        .replace("{v}", v.trim_start_matches('%'))
        .replace("{size}", size);
    writeln!(out, "{}  {}", indent, ir).ok();
    // AllocConfig entries default to Malloc strategy for Free# dispatch.
    backend
        .fun
        .alloc_strategies
        .insert(v.to_string(), AllocStrategy::Malloc);
    true
}

// 2026-07-18: Runtime fallback — try stack (alloca), fall back to heap
// if the allocation size exceeds the stack threshold. Used for dynamic-size
// allocs where the strategy is Alloca but size is unknown at compile time.
fn emit_dynamic_alloc(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    alloc: &AllocSize<'_>,
    indent: &str,
) -> BTypedRegister {
    let size = alloc.size;
    let counter = backend.fun.txn_counter;
    backend.fun.txn_counter += 1;
    let stack_l = format!(".stack{}", counter);
    let heap_l = format!(".heap{}", counter);
    let done_l = format!(".done{}", counter);

    writeln!(
        out,
        "  %cmp = icmp ule i64 {}, {}",
        size, backend.ctx.stack_threshold
    )
    .ok();
    writeln!(out, "  br i1 %cmp, label %{}, label %{}", stack_l, heap_l).ok();
    writeln!(out, "{}:", stack_l).ok();
    writeln!(out, "  %s = alloca i8, i64 {}", size).ok();
    writeln!(out, "  %sv = ptrtoint ptr %s to i64").ok();
    writeln!(out, "  br label %{}", done_l).ok();
    writeln!(out, "{}:", heap_l).ok();
    let marker = allocation_marker(backend, alloc.site);
    writeln!(out, "  %h = call ptr @malloc(i64 {}){}", size, marker).ok();
    writeln!(out, "  %hv = ptrtoint ptr %h to i64").ok();
    writeln!(out, "  br label %{}", done_l).ok();
    writeln!(out, "{}:", done_l).ok();
    writeln!(
        out,
        "  {} = phi i64 [ %sv, %{} ], [ %hv, %{} ]",
        v, stack_l, heap_l
    )
    .ok();
    backend
        .fun
        .alloc_strategies
        .insert(v.to_string(), AllocStrategy::Alloca);
    BTypedRegister {
        name: v.to_string(),
        ty: Type::int(),
    }
}

// 2026-07-18: RingBuffer — circular buffer alloc via slot-based ring.
// Each allocation advances a head pointer modulo RING_SIZE (power of two).
// Free# is a no-op — old slots are overwritten when head wraps around.
fn emit_ring_buffer_alloc(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    size: &str,
    indent: &str,
) -> BTypedRegister {
    let counter = backend.fun.txn_counter;
    backend.fun.txn_counter += 1;
    // Ring buffer uses a stack-allocated circular buffer per txn scope.
    // For now: emit as alloca and mark as RingBuffer for Free# behavior.
    // Full implementation would use @ring_head global + wrapping GEP.
    let a = format!("%ring_buf{}", counter);
    writeln!(out, "{}{} = alloca i8, i64 {}", indent, a, size).ok();
    writeln!(out, "{}{} = ptrtoint ptr {} to i64", indent, v, a).ok();
    backend
        .fun
        .alloc_strategies
        .insert(v.to_string(), AllocStrategy::RingBuffer);
    BTypedRegister {
        name: v.to_string(),
        ty: Type::int(),
    }
}

fn allocation_marker(backend: &LlvmBackend, site: Option<u32>) -> String {
    site.filter(|site| backend.explicit_free_sites.contains(site))
        .map(|site| format!(" ; briev.alloc_site={site}"))
        .unwrap_or_default()
}

// 2026-07-18: Emit @malloc for a size register, returning the ptrtoint'd
// handle. 2026-10-06 (wasm32): the size is an Int (i{int_bits}) — widen to
// i64 for the C malloc ABI (`declare @malloc(i64)`), and box the resulting
// address at the POINTER width (the handle lives in Int/Data registers,
// which are i{int_bits} on wasm32). No-op on x86_64 (int_bits=64).
fn emit_malloc_inline(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    alloc: &AllocSize<'_>,
    indent: &str,
) -> BTypedRegister {
    let size = alloc.size;
    let name = v.trim_start_matches('%');
    let size64 = widen_to_i64(backend, out, size, indent);
    let ity = backend.ptr_int_ty();
    let allocation_marker = allocation_marker(backend, alloc.site);
    writeln!(
        out,
        "{}%{}_p = call ptr @malloc(i64 {}){}",
        indent, name, size64, allocation_marker
    )
    .ok();
    writeln!(out, "{}{} = ptrtoint ptr %{}_p to {}", indent, v, name, ity).ok();
    // 2026-11-25 (S2): the handle's own width, recorded where it is produced — see
    // the arena branch above for why this record is load-bearing.
    backend.fun.record_value_width(v.to_string(), &ity);
    backend
        .fun
        .alloc_strategies
        .insert(v.to_string(), AllocStrategy::Malloc);
    let remaining_reg = backend.fun.gen_reg();
    writeln!(
        out,
        "{} {} = add {} {}, 0",
        indent, remaining_reg, ity, size
    )
    .ok();
    backend.fun.fat_ptrs.insert(
        v.to_string(),
        (v.to_string(), "0".to_string(), remaining_reg),
    );
    // 2026-07-18: Alloc# returns the ptrtoint'd handle, not ptr.
    BTypedRegister {
        name: v.to_string(),
        ty: Type::int(),
    }
}

// 2026-07-18: Free# — strategy-aware. Looks up the pointer's allocation
// strategy from the alloc_strategies map. Arena/Alloca → no-op (memory
// reclaimed by scope end / arena reset). Malloc/unknown → call @free.
fn emit_free(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    // 2026-11-20 (K3): when the argument expression is a CALL, its callee's
    // provenance class (from the frontend's static-return summary) is the
    // authoritative fact — a strategy lookup for a call result is always
    // empty (call results are never registered), so the lookup must not
    // outrank the provenance fact.
    let callee: Option<String> = match &args[0] {
        Expr::Call(name, _, _) => Some(name.clone()),
        _ => None,
    };
    let ptr_reg = backend.emit_expr(out, &args[0], indent);
    // Look up the allocation strategy for the pointer register.
    // (cloned: the Malloc arm needs `&mut backend` for width adaptation.)
    let strategy = backend.fun.alloc_strategies.get(&ptr_reg.name).cloned();
    // 2026-11-20 (K3): a call-result argument is decided by its callee's
    // provenance class, not by the (always-empty) strategy lookup.
    let call_provenance = callee
        .as_deref()
        .and_then(|c| backend.static_returns.get(c).copied());
    match strategy {
        // 2026-07-18: Inline, RingBuffer, Arena, Alloca — no Free# needed.
        Some(AllocStrategy::Arena)
        | Some(AllocStrategy::Alloca)
        | Some(AllocStrategy::Inline)
        | Some(AllocStrategy::RingBuffer) => {}
        // 2026-07-18: Config strategy — check the free field from config.
        Some(AllocStrategy::Config(name)) => {
            match ALLOC_CONFIG.lookup_free(&name) {
                Some("none") => {} // no-op
                Some(fn_name) => {
                    // custom free function
                    writeln!(
                        out,
                        "{}call void @{}(ptr {})",
                        indent, fn_name, ptr_reg.name
                    )
                    .ok();
                }
                None => {
                    // default → @free
                    writeln!(out, "{}call void @free(ptr {})", indent, ptr_reg.name).ok();
                }
            }
        }
        Some(AllocStrategy::Malloc) | Some(AllocStrategy::Custom(_)) | _ => {
            // 2026-11-20 (K3): the unknown-provenance fallthrough is no longer
            // "assume malloc". For a call-result argument the frontend's
            // static-return summary decides:
            //   Static → compile error (freeing .rodata is UB; the detect_faces
            //             `free(): invalid pointer` crash). The fix is a heap
            //             copy (e.g. fresh_string) or a non-owning append.
            //   Mixed/untracked → conservatively skip the free with a warning,
            //             symmetric to the owned-storage pass refusing to
            //             insert unproven releases (a leak beats a crash).
            // A non-call argument keeps the legacy malloc assumption: a
            // `Free#` on a bare Ptr/Identifier with no strategy is the
            // pre-K3 contract (explicit free of host-passed storage).
            match call_provenance {
                Some(StaticClass::Static) => {
                    // 2026-11-20 (K3): hard diagnostic, surfaced on the
                    // warnings channel (the backend's only diagnostic channel
                    // threaded through emit_expr — a hard error return type
                    // would ripple through every emitter). The `error:` prefix
                    // is the consumer's hard-fail marker.
                    backend.warnings.push(format!(
                        "error: Free# on a possibly-static result of `{}`: the \
                         callee can return a compiler-allocated string (.rodata), \
                         and freeing it is undefined (crash: free(): invalid \
                         pointer). Copy it into owned storage first (e.g. \
                         `let owned: String = fresh_string(<value>);`) or use a \
                         non-owning append that does not free its inputs.",
                        callee.as_deref().unwrap_or("?")
                    ));
                    return BTypedRegister {
                        name: v.to_string(),
                        ty: Type::void(),
                    };
                }
                // 2026-11-20 (K3): Mixed provenance is refused conservatively
                // (symmetric to the owned-storage pass: a leak beats a crash).
                // Owned/untracked falls through to the legacy @free emission.
                Some(StaticClass::Mixed) => {
                    backend.warnings.push(format!(
                        "Free# on an untracked-provenance result of `{}` — no free \
                         emitted (conservative). Prove the value is owned \
                         (e.g. fresh_string) to licence the release.",
                        callee.as_deref().unwrap_or("?")
                    ));
                    return BTypedRegister {
                        name: v.to_string(),
                        ty: Type::void(),
                    };
                }
                Some(StaticClass::Owned) | None => {}
            }
            // Heap-allocated (Malloc) or unknown → emit @free.
            // 2026-08-01 (D2): a Ptr value is stored as an i64 handle (ptrtoint
            // at store); the handle must be inttoptr'd before the @free call.
            // 2026-10-06 (wasm32): adapt the handle to the pointer width first
            // (`inttoptr i64 <i32 reg>` is an operand-type mismatch).
            // 2026-11-28 (RC1): record-aware — an i64-recorded handle (an
            // `add i64` over an arena phi, arena_free_cast) fed the hardcoded
            // i32 spelling. inttoptr_word consults the record and bitcasts
            // ptr records outright.
            let p = backend.fun.gen_reg();
            backend.inttoptr_word(out, indent, &p, &ptr_reg.name);
            writeln!(out, "{}call void @free(ptr {})", indent, p).ok();
        }
    }
    writeln!(out, "{}{} = add i64 0, 0", indent, v).ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::void(),
    }
}

/// 2026-12-11: `StringData#(s)` — the bytes after the length prefix.
///
/// The result is a POINTER (not an Int), so the call site hands it straight to
/// `Load#`/`Copy#`/a `Ptr<T>` parameter without a cast round trip. This is the
/// projection that lets stdlib stop writing `(s as Data) as Int + 8`.
fn emit_string_data(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let handle = backend.emit_expr(out, &args[0], indent);
    // 2026-12-14: the String ABI fixes the byte offset, while the
    // projected pointer follows the target. Keep this width on the value
    // until pointer casts consume typed operands directly.
    let width = backend.ptr_int_ty();
    let gep = backend.fun.gen_reg();
    writeln!(
        out,
        "{indent}{gep} = getelementptr inbounds i8, ptr {}, {width} 8",
        handle.name
    )
    .ok();
    writeln!(out, "{indent}{v} = ptrtoint ptr {gep} to {width}").ok();
    backend.fun.record_value_width(v.to_string(), &width);
    BTypedRegister {
        name: v.to_string(),
        ty: Type::ptr(Type::bits(8)),
    }
}

// 2026-12-14 (#252): use a single constant-sized LLVM access on the
// selected edge. Bytes adjacent to the requested range may be inaccessible.
// The helper ABI carries all eight bytes even when target Int is 32 bits.
const RAW_ACCESS_WORD: &str = BOXED_WORD;

pub(super) fn emit_raw_access_helpers(out: &mut String) {
    emit_raw_access_helper(
        out,
        "__briev_load_bytes",
        RAW_ACCESS_WORD,
        "",
        emit_raw_load_case,
    );
    emit_raw_access_helper(
        out,
        "__briev_store_bytes",
        "void",
        &format!(", {RAW_ACCESS_WORD} %value"),
        emit_raw_store_case,
    );
}

fn emit_raw_access_helper(
    out: &mut String,
    name: &str,
    result: &str,
    value: &str,
    emit_case: fn(&mut String, usize),
) {
    use crate::intrinsic_signatures::RAW_ACCESS_MAX_BYTES;
    if !out.contains(&format!("call {result} @{name}(")) {
        return;
    }
    writeln!(
        out,
        "define internal {result} @{name}(ptr %address, {RAW_ACCESS_WORD} %width{value}) alwaysinline {{"
    )
    .ok();
    writeln!(
        out,
        "entry:\n  switch {RAW_ACCESS_WORD} %width, label %invalid ["
    )
    .ok();
    for bytes in 1..=RAW_ACCESS_MAX_BYTES {
        writeln!(out, "    {RAW_ACCESS_WORD} {bytes}, label %bytes{bytes}").ok();
    }
    writeln!(
        out,
        "  ]\ninvalid:\n  call void @llvm.trap()\n  unreachable"
    )
    .ok();
    for bytes in 1..=RAW_ACCESS_MAX_BYTES {
        writeln!(out, "bytes{bytes}:").ok();
        emit_case(out, bytes as usize * 8);
    }
    writeln!(out, "}}").ok();
}

fn emit_raw_load_case(out: &mut String, bits: usize) {
    writeln!(out, "  %read{bits} = load i{bits}, ptr %address, align 1").ok();
    if bits < 64 {
        writeln!(
            out,
            "  %wide{bits} = zext i{bits} %read{bits} to {RAW_ACCESS_WORD}\n  ret {RAW_ACCESS_WORD} %wide{bits}"
        )
        .ok();
    } else {
        writeln!(out, "  ret {RAW_ACCESS_WORD} %read{bits}").ok();
    }
}

fn emit_raw_store_case(out: &mut String, bits: usize) {
    let stored = if bits < 64 {
        writeln!(
            out,
            "  %narrow{bits} = trunc {RAW_ACCESS_WORD} %value to i{bits}"
        )
        .ok();
        format!("%narrow{bits}")
    } else {
        "%value".to_string()
    };
    writeln!(
        out,
        "  store i{bits} {stored}, ptr %address, align 1\n  ret void"
    )
    .ok();
}

fn raw_width_word(
    backend: &mut LlvmBackend,
    out: &mut String,
    expr: &Expr,
    indent: &str,
) -> String {
    let width = backend.emit_expr(out, expr, indent);
    let source = backend.emitted_operand_width(out, &width);
    backend
        .convert_int_width(out, indent, &width.name, &source, RAW_ACCESS_WORD)
        .unwrap_or(width.name)
}

fn emit_load(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let addr_reg = backend.emit_expr(out, &args[0], indent);
    // 2026-12-18 (#310): smart Load#. A raw Int or explicit-width call falls
    // through to the historic byte-load path below.
    if args.len() == 1 {
        if let Some(loaded) = emit_typed_load(backend, out, v, &addr_reg, indent) {
            return loaded;
        }
    }
    // 2026-10-06 (wasm32 pointer width): adapt the address register to the
    // pointer width before `inttoptr` (an i64 Data/Alloc handle must narrow
    // on wasm32 — `inttoptr i64 <i32 reg>` is an operand-type mismatch).
    // 2026-10-20 (pointer provenance): reuse the canonical ptr for this
    // address SSA value.
    let addr_op = adapt_to_ptr_width(backend, out, &addr_reg, indent);
    let ptr = backend.canonical_ptr(out, indent, &addr_op);
    let bytes = match args.get(1) {
        None => crate::intrinsic_signatures::RAW_ACCESS_MAX_BYTES,
        Some(Expr::Decimal(bytes))
            if (1..=crate::intrinsic_signatures::RAW_ACCESS_MAX_BYTES).contains(bytes) =>
        {
            *bytes
        }
        Some(width) => {
            let width = raw_width_word(backend, out, width, indent);
            writeln!(
                out,
                "{indent}{v} = call {RAW_ACCESS_WORD} @__briev_load_bytes(ptr {ptr}, {RAW_ACCESS_WORD} {width})"
            )
            .ok();
            return BTypedRegister {
                name: narrow_int_result(backend, out, v, indent),
                ty: Type::int(),
            };
        }
    } as usize;
    writeln!(
        out,
        "{}{} = load i{}, ptr {}, align 1",
        indent,
        v,
        bytes * 8,
        ptr
    )
    .ok();
    // 2026-10-06 (wasm32): Load# declares `-> Int`, and Int is i{int_bits}
    // (i32 on wasm32) — but the loaded slot width is ABI-fixed (the String
    // `[len]` header is 8 bytes everywhere). Adapt the loaded value to the
    // Int width: the return signature and every consumer are i{int_bits}.
    // 2026-07-18: without the narrow-load extension, comparisons of loaded
    // bytes fail (operand-type mismatch). On native (int_bits=64) this is
    // the original zext-to-i64 / direct-return behaviour — a no-op diff.
    let load_w = bytes * 8;
    let int_w = backend.ctx.int_bits as usize;
    if load_w < int_w {
        let ext = backend.fun.gen_reg();
        writeln!(
            out,
            "{}{} = zext i{} {} to i{}",
            indent, ext, load_w, v, int_w
        )
        .ok();
        return BTypedRegister {
            name: ext,
            ty: Type::int(),
        };
    }
    if load_w > int_w {
        let tr = backend.fun.gen_reg();
        writeln!(
            out,
            "{}{} = trunc i{} {} to i{}",
            indent, tr, load_w, v, int_w
        )
        .ok();
        return BTypedRegister {
            name: tr,
            ty: Type::int(),
        };
    }
    BTypedRegister {
        name: v.to_string(),
        ty: Type::int(),
    }
}

/// 2026-12-18 (#310): one-argument `Load#` over a typed pointer loads the
/// pointee at the casting-graph-derived width/alignment, matching the
/// typechecker and `VolatileLoad#` (without volatile semantics). Returns
/// `None` for raw-address registers so the caller keeps the byte-load path.
fn emit_typed_load(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    addr_reg: &BTypedRegister,
    indent: &str,
) -> Option<BTypedRegister> {
    let (Type::Ptr(inner) | Type::PtrConst(inner)) = &addr_reg.ty else {
        return None;
    };
    let pointee = (**inner).clone();
    let llvm_ty = backend.llvm_type(&pointee);
    let ptr = backend.canonical_ptr(out, indent, &addr_reg.name);
    let align = backend.align_of(&llvm_ty);
    writeln!(
        out,
        "{indent}{v} = load {llvm_ty}, ptr {ptr}, align {align}"
    )
    .ok();
    Some(BTypedRegister {
        name: v.to_string(),
        ty: pointee,
    })
}

fn emit_store(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let addr_reg = backend.emit_expr(out, &args[0], indent);
    let val = backend.emit_expr(out, &args[1], indent);
    // 2026-10-06 (wasm32): the address is a pointer-sized Int — adapt the
    // register's ACTUAL width before `inttoptr` (mirror emit_load).
    // 2026-10-20 (pointer provenance): reuse the canonical ptr for this
    // address SSA value.
    let addr_op = adapt_to_ptr_width(backend, out, &addr_reg, indent);
    let ptr = backend.canonical_ptr(out, indent, &addr_op);
    let bytes = match args.get(2) {
        None => crate::intrinsic_signatures::RAW_ACCESS_MAX_BYTES,
        Some(Expr::Decimal(bytes))
            if (1..=crate::intrinsic_signatures::RAW_ACCESS_MAX_BYTES).contains(bytes) =>
        {
            *bytes
        }
        Some(width) => {
            let width = raw_width_word(backend, out, width, indent);
            let source = backend.emitted_operand_width(out, &val);
            let value = if source == RAW_ACCESS_WORD {
                val.name
            } else {
                let wide = backend.fun.gen_reg();
                writeln!(
                    out,
                    "{indent}{wide} = sext {source} {} to {RAW_ACCESS_WORD}",
                    val.name
                )
                .ok();
                wide
            };
            writeln!(
                out,
                "{indent}call void @__briev_store_bytes(ptr {ptr}, {RAW_ACCESS_WORD} {width}, {RAW_ACCESS_WORD} {value})"
            )
            .ok();
            writeln!(out, "{indent}{v} = add {RAW_ACCESS_WORD} 0, 0").ok();
            return BTypedRegister {
                name: v.to_string(),
                ty: Type::void(),
            };
        }
    } as usize;
    // 2026-09-09 (Family A): narrow stores must TRUNC the i64 value first —
    // `store i8 <i64 reg>` is invalid IR. (VolatileStore# already
    // width-adapts; plain Store# never hit a sub-word width until the
    // pure-Briev utf8_encode byte stores.) Loads already zext narrow
    // results (emit_load).
    // 2026-10-06 (wasm32): generalize to BOTH directions against the slot
    // width — Int is i32 on wasm32, so an 8-byte slot (the String `[len]`
    // ABI) needs a WIDENING of the Int value, and the source type is the
    // register's actual LLVM type, never a hardcoded i64.
    let val_ty = backend.emitted_operand_width(out, &val);
    let val_w = val_ty
        .strip_prefix('i')
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(backend.ctx.int_bits as usize);
    let slot_w = bytes * 8;
    let stored = if val_w > slot_w {
        let t = backend.fun.gen_reg();
        writeln!(
            out,
            "{}{} = trunc {} {} to i{}",
            indent, t, val_ty, val.name, slot_w
        )
        .ok();
        t
    } else if val_w < slot_w {
        // Int is SIGNED — sext preserves the numeric value into the wider
        // slot; Load# truncates back, so bit patterns round-trip.
        let t = backend.fun.gen_reg();
        writeln!(
            out,
            "{}{} = sext {} {} to i{}",
            indent, t, val_ty, val.name, slot_w
        )
        .ok();
        t
    } else {
        val.name.clone()
    };
    writeln!(
        out,
        "{}store i{} {}, ptr {}, align 1",
        indent, slot_w, stored, ptr
    )
    .ok();
    writeln!(out, "{}{} = add i64 0, 0", indent, v).ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::void(),
    }
}

/// 2026-08-27 (plan 2026-08-27-cbv-foreign-hardware-and-mmio.md Slice C):
/// `VolatileLoad#(p: Ptr<T>) -> T`. Briev's pointer ABI boxes addresses as
/// i64 registers (the atomics' convention): re-materialize via
/// `inttoptr i64 -> ptr` before the access. The DECLARED pointee drives
/// result type + alignment via the casting graph; shape enforcement lives
/// in the TYPECHECKER and a non-Ptr declaration degrades to one-word Int.
fn emit_volatile_load(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let arg = backend.emit_expr(out, &args[0], indent);
    let inner_ty = match &arg.ty {
        Type::Ptr(i) => *i.clone(),
        _ => Type::int(),
    };
    let llvm_ty = backend.llvm_type(&inner_ty);
    let ptr = backend.fun.gen_reg();
    // 2026-11-28 (RC1): record-aware, mirroring emit_volatile_store — the
    // address may already BE a ptr (`inttoptr i32 <ptr>` was the
    // arena_scope_reset failure).
    backend.inttoptr_word(out, indent, &ptr, &arg.name);
    writeln!(
        out,
        "{}{} = load volatile {}, ptr {}, align {}",
        indent,
        v,
        llvm_ty,
        ptr,
        backend.align_of(&llvm_ty)
    )
    .ok();
    BTypedRegister {
        name: v.to_string(),
        ty: inner_ty,
    }
}

/// `VolatileStore#(p: Ptr<T>, val: T) -> Bool`. Value is width-adapted to
/// the pointee so the store text is always valid IR.
fn emit_volatile_store(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let ptr_arg = backend.emit_expr(out, &args[0], indent);
    let addr_ptr = backend.fun.gen_reg();
    // 2026-11-28 (RC1): record-aware — the address may already BE a ptr
    // (an inttoptr'd malloc result flowing into a second store site), and
    // `inttoptr i32 <ptr>` was the arena_scope_reset failure. inttoptr_word
    // bitcasts ptr records and casts at the operand's recorded width.
    backend.inttoptr_word(out, indent, &addr_ptr, &ptr_arg.name);
    let mut val_reg = backend.emit_expr(out, &args[1], indent);
    let inner_ty = match &ptr_arg.ty {
        Type::Ptr(i) => *i.clone(),
        _ => Type::int(),
    };
    let llvm_ty = backend.llvm_type(&inner_ty);
    // Width compare on the EMITTED LLVM types, not the Briev metadata:
    // the cast must be valid between the IR registers this function just
    // materialized, and resolve_arg_bytes under-reports the abstract Int
    // on narrow targets (Int is i64 in IR even on thumbv7m).
    // 2026-09-14 (rv64-finish plan Phase 5): found by the ARM SysTick
    // demo — Ptr<Bit<32>> MMIO store emitted `zext i64 -> i32`, invalid IR.
    let llvm_bits = |t: &str| -> u64 {
        t.strip_prefix("i")
            .and_then(|n| n.parse().ok())
            .unwrap_or(64)
    };
    let val_llvm_ty = backend.llvm_type(&val_reg.ty);
    let target_bits = llvm_bits(&llvm_ty);
    let val_bits = llvm_bits(&val_llvm_ty);
    if val_bits > target_bits {
        let trunc = backend.fun.gen_reg();
        writeln!(
            out,
            "{}{} = trunc {} {} to {}",
            indent, trunc, val_llvm_ty, val_reg.name, llvm_ty
        )
        .ok();
        val_reg.name = trunc;
    } else if val_bits < target_bits {
        let ext = backend.fun.gen_reg();
        writeln!(
            out,
            "{}{} = zext {} {} to {}",
            indent, ext, val_llvm_ty, val_reg.name, llvm_ty
        )
        .ok();
        val_reg.name = ext;
    }
    writeln!(
        out,
        "{}store volatile {} {}, ptr {}, align {}",
        indent,
        llvm_ty,
        val_reg.name,
        addr_ptr,
        backend.align_of(&llvm_ty)
    )
    .ok();
    // 2026-10-15 (bool-width canonicalization): the success result must be
    // the canonical i8 Bool (invariant I1) — the old `add i64 0, 1` produced
    // an i64 register labeled `bool_()`, exactly the And/Or label/width
    // desync class: a consumer's `trunc i8` would hit an i64.
    writeln!(out, "{}{} = add i8 0, 1", indent, v).ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::bool_(),
    }
}

fn emit_copy(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let dst = backend.emit_expr(out, &args[0], indent);
    let src = backend.emit_expr(out, &args[1], indent);
    let len = emit_arg(backend, out, &args[2], indent);
    let ity = backend.ptr_int_ty();
    let dptr = backend.fun.gen_reg();
    let sptr = backend.fun.gen_reg();
    // 2026-10-06 (wasm32): addresses adapt to the pointer width; the memcpy
    // length is the intrinsic's i64 parameter — widen an Int length.
    let d_op = adapt_to_ptr_width(backend, out, &dst, indent);
    let s_op = adapt_to_ptr_width(backend, out, &src, indent);
    writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, dptr, ity, d_op).ok();
    writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, sptr, ity, s_op).ok();
    let len64 = widen_to_i64(backend, out, &len, indent);
    backend.emit_memcpy(out, indent, &dptr, &sptr, &len64);
    writeln!(out, "{}{} = add i64 0, 0", indent, v).ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::void(),
    }
}

fn emit_fill(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let ptr_arg = backend.emit_expr(out, &args[0], indent);
    let val = backend.emit_expr(out, &args[1], indent);
    let len = emit_arg(backend, out, &args[2], indent);
    let ity = backend.ptr_int_ty();
    let p = backend.fun.gen_reg();
    let v8 = backend.fun.gen_reg();
    // 2026-10-06 (wasm32): address → pointer width; the fill value narrows
    // from its OWN LLVM type to i8 (was a hardcoded `trunc i64`, which
    // mismatches an i32 Int on wasm32); length widens to the intrinsic's i64.
    let p_op = adapt_to_ptr_width(backend, out, &ptr_arg, indent);
    writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, p, ity, p_op).ok();
    let val_ty = backend.llvm_type(&val.ty);
    let val_w = val_ty
        .strip_prefix('i')
        .and_then(|n| n.parse::<usize>().ok());
    let val8 = match val_w {
        Some(8) => val.name.clone(),
        Some(w) if w > 8 => {
            let t = backend.fun.gen_reg();
            writeln!(out, "{}{} = trunc {} {} to i8", indent, t, val_ty, val.name).ok();
            t
        }
        Some(w) if w < 8 => {
            let t = backend.fun.gen_reg();
            writeln!(out, "{}{} = zext {} {} to i8", indent, t, val_ty, val.name).ok();
            t
        }
        // Non-integer value: the old contract boxes handles as i64.
        _ => {
            let t = backend.fun.gen_reg();
            writeln!(out, "{}{} = trunc i64 {} to i8", indent, t, val.name).ok();
            t
        }
    };
    let len64 = widen_to_i64(backend, out, &len, indent);
    writeln!(
        out,
        "{}call void @llvm.memset.p0.i64(ptr {}, i8 {}, i64 {}, i1 false)",
        indent, p, val8, len64
    )
    .ok();
    writeln!(out, "{}{} = add i64 0, 0", indent, v).ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::void(),
    }
}

/// 2026-12-05 (C-intrinsic tier W4 / plan §D-A9): `MemMove#(dst, src, len)` —
/// an overlap-safe copy (`llvm.memmove`). `Copy#` is `llvm.memcpy`, whose
/// overlapping behaviour is undefined; Briev's slices produce aliasing views by
/// design, so "shift a range inside the same buffer" is a shape the language
/// must be able to express without UB.
fn emit_memmove_call(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let dst = backend.emit_expr(out, &args[0], indent);
    let src = backend.emit_expr(out, &args[1], indent);
    let len = emit_arg(backend, out, &args[2], indent);
    let ity = backend.ptr_int_ty();
    let dptr = backend.fun.gen_reg();
    let sptr = backend.fun.gen_reg();
    let d_op = adapt_to_ptr_width(backend, out, &dst, indent);
    let s_op = adapt_to_ptr_width(backend, out, &src, indent);
    writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, dptr, ity, d_op).ok();
    writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, sptr, ity, s_op).ok();
    let len64 = widen_to_i64(backend, out, &len, indent);
    // Emitted here rather than through a helper: the shared one mirrored
    // `emit_memcpy`'s six parameters, which the complexity gate rejects for a
    // NEW function (the existing one is baseline debt). Four lines is cheaper
    // than a parameter-struct for one call site.
    writeln!(
        out,
        "{}call void @llvm.memmove.p0.p0.i64(ptr {}, ptr {}, i64 {}, i1 false)",
        indent, dptr, sptr, len64
    )
    .ok();
    writeln!(out, "{}{} = add i64 0, 0", indent, v).ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::void(),
    }
}

/// 2026-12-05 (C-intrinsic tier W4 / plan §D-A10): `MemCmp#(a, b, len)` — the
/// C tri-state (`<0/0/>0`) by unsigned-byte comparison, so it composes with
/// sort/bsearch. There is no `llvm.memcmp`: this is a declared libc call, the
/// same way `printf`/`malloc` enter the module. The i32 result is widened to
/// the target Int width (an i32 `Int` on wasm32 needs no widening).
fn emit_memcmp(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let a = backend.emit_expr(out, &args[0], indent);
    let b = backend.emit_expr(out, &args[1], indent);
    let len = emit_arg(backend, out, &args[2], indent);
    let ity = backend.ptr_int_ty();
    let ap = backend.fun.gen_reg();
    let bp = backend.fun.gen_reg();
    let a_op = adapt_to_ptr_width(backend, out, &a, indent);
    let b_op = adapt_to_ptr_width(backend, out, &b, indent);
    writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, ap, ity, a_op).ok();
    writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, bp, ity, b_op).ok();
    let len64 = widen_to_i64(backend, out, &len, indent);
    let r32 = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{r32} = call i32 @memcmp(ptr {ap}, ptr {bp}, i64 {len64})",
        indent
    )
    .ok();
    // SIGN-extend, not zero-extend: memcmp returns a signed tri-state, and a
    // zext would turn -1 into 4294967295 — which reads as `> 0`, i.e. the
    // WRONG ordering, silently (intrinsic_memmove caught it: `a=[1,2] <
    // b=[1,3]` reported `gt`). `convert_int_width` zexts by design, so this
    // widening is explicit.
    let r = if backend.ctx.int_bits == 32 {
        r32
    } else {
        let wide = backend.fun.gen_reg();
        writeln!(out, "{}{} = sext i32 {r32} to i64", indent, wide).ok();
        wide
    };
    BTypedRegister {
        name: r,
        ty: Type::int(),
    }
}

/// 2026-08-15 (coll plan §3.6): `Capacity#(h)` — read a coll's hidden `cap`
/// slot (offset 8 of the `[data, cap, len]` block). One load.
fn emit_capacity(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    // 2026-08-16 (Phase 3a): a fixed `coll struct` has NO hidden `cap` slot —
    // its capacity IS the compile-time N (SPEC §8.10: Capacity# returns N, a
    // constant). Reading offset 8 (the growable coll's cap slot) would load a
    // neighboring field. A fixed coll struct registered InlineFixed gets the
    // constant.
    let is_fixed = match args.first() {
        Some(Expr::Identifier(n)) => {
            let bound = backend
                .fun
                .let_binding_types
                .get(n)
                .cloned()
                .or_else(|| backend.fun.let_original_types.get(n).cloned());
            bound.map_or(false, |t| {
                let base = match &t {
                    crate::ast::Type::Custom(n) | crate::ast::Type::Applied(n, _) => n.clone(),
                    _ => return false,
                };
                matches!(
                    backend.ctx.coll_storage.get(&base),
                    Some(crate::backend::llvm::coll_scaffold::CollStorage::InlineFixed)
                )
            })
        }
        _ => false,
    };
    if is_fixed {
        let n = backend.coll_fixed_length(&match args.first() {
            Some(Expr::Identifier(name)) => backend
                .fun
                .let_binding_types
                .get(name)
                .or_else(|| backend.fun.let_original_types.get(name))
                .cloned()
                .unwrap_or_else(crate::ast::Type::int),
            _ => crate::ast::Type::int(),
        });
        writeln!(out, "{}{} = add i64 0, {}", indent, v, n).ok();
        return BTypedRegister {
            name: v.to_string(),
            ty: Type::int(),
        };
    }
    let h = emit_arg(backend, out, &args[0], indent);
    let p = backend.fun.gen_reg();
    let gep = backend.fun.gen_reg();
    let load = backend.fun.gen_reg();
    backend.inttoptr_word(out, indent, &p, &h);
    writeln!(
        out,
        "{}{} = getelementptr i8, ptr {}, i64 8",
        indent, gep, p
    )
    .ok();
    writeln!(out, "{}{} = load i64, ptr {}", indent, load, gep).ok();
    writeln!(out, "{}{} = add i64 {}, 0", indent, v, load).ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::int(),
    }
}

/// 2026-08-15 (coll plan §3.6): `Resize#(h, cap)` — set the data buffer to
/// exactly `cap` elements (realloc-or-copy), store the new cap.
///
/// 2026-08-15 (grow-on-full): routes through the runtime `coll_resize`
/// — malloc a fresh buffer of `cap * 8`, copy `min(len, cap)` elements, free
/// the old buffer, store the new data + cap. The previous inline emission
/// malloc'd fresh WITHOUT copying or freeing (data loss + leak); the runtime
/// is the single source of resize truth (EnsureCap#/TrimCap# already route
/// through it) and mutates the `[data, cap, len]` block in place — a grow
/// guard in a member body never needs to reassign the data slot, so no
/// register merge is required across the guard branch.
fn emit_resize(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let hreg = backend.emit_expr(out, &args[0], indent);
    let creg = backend.emit_expr(out, &args[1], indent);
    let h = backend.pointer_handle_of(out, indent, &hreg);
    let hw = format!("i{}", backend.ctx.int_bits);
    let cap = backend.ensure_typed_value(
        out,
        indent,
        &hw,
        &creg.name,
        Some(creg.ty.clone()),
        backend.ctx.type_universe.clone().as_ref(),
    );
    let call = backend.fun.gen_reg();
    let rsym = bridge_symbol(backend, "coll_resize", "__briev_coll_resize");
    let ret = backend.defn_call_ret_ll(&rsym);
    writeln!(
        out,
        "{}{} = call {} @{}({}{} {}, {} {})",
        indent,
        call,
        ret,
        &rsym,
        if backend.ctx.defn_takes_state(&rsym) {
            "ptr %state, "
        } else {
            ""
        },
        hw,
        h,
        hw,
        cap
    )
    .ok();
    let _ = call;
    writeln!(out, "{}{} = add i64 0, 0", indent, v).ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::void(),
    }
}

/// 2026-08-15 (coll plan §3.6): `EnsureCap#(h, n)` — grow the data buffer to
/// at least `n` elements (a no-op when the current cap is already >= n).
fn emit_ensure_cap(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let hreg = backend.emit_expr(out, &args[0], indent);
    let nreg = backend.emit_expr(out, &args[1], indent);
    let h = backend.pointer_handle_of(out, indent, &hreg);
    let hw = format!("i{}", backend.ctx.int_bits);
    let n = backend.ensure_typed_value(
        out,
        indent,
        &hw,
        &nreg.name,
        Some(nreg.ty.clone()),
        backend.ctx.type_universe.clone().as_ref(),
    );
    let p = backend.fun.gen_reg();
    let cap_gep = backend.fun.gen_reg();
    let cur_cap = backend.fun.gen_reg();
    let cmp = backend.fun.gen_reg();
    let grow = backend.fun.gen_reg();
    let after = backend.fun.gen_reg();
    let target = backend.fun.gen_reg();
    let call = backend.fun.gen_reg();
    writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, p, hw, h).ok();
    writeln!(
        out,
        "{}{} = getelementptr i8, ptr {}, i64 8",
        indent, cap_gep, p
    )
    .ok();
    writeln!(out, "{}{} = load {}, ptr {}", indent, cur_cap, hw, cap_gep).ok();
    writeln!(
        out,
        "{}{} = icmp ult {} {}, {}",
        indent, cmp, hw, cur_cap, n
    )
    .ok();
    writeln!(out, "{}{} = add {} 0, 0", indent, grow, hw).ok();
    writeln!(
        out,
        "{}{} = select i1 {}, {} {}, {} {}",
        indent, after, cmp, hw, n, hw, cur_cap
    )
    .ok();
    let rsym = bridge_symbol(backend, "coll_resize", "__briev_coll_resize");
    let ret = backend.defn_call_ret_ll(&rsym);
    writeln!(
        out,
        "{}{} = call {} @{}({}{} {}, {} {})",
        indent,
        target,
        ret,
        &rsym,
        if backend.ctx.defn_takes_state(&rsym) {
            "ptr %state, "
        } else {
            ""
        },
        hw,
        h,
        hw,
        after
    )
    .ok();
    writeln!(out, "{}{} = add i64 {}, 0", indent, call, target).ok();
    let _ = (grow, call);
    writeln!(out, "{}{} = add i64 0, 0", indent, v).ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::void(),
    }
}

/// 2026-08-15 (coll plan §3.6): `TrimCap#(h)` — shrink the data buffer to the
/// current length (shrink-to-fit).
fn emit_trim_cap(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let hreg = backend.emit_expr(out, &args[0], indent);
    let h = backend.pointer_handle_of(out, indent, &hreg);
    let hw = format!("i{}", backend.ctx.int_bits);
    let p = backend.fun.gen_reg();
    let len_gep = backend.fun.gen_reg();
    let len = backend.fun.gen_reg();
    let call = backend.fun.gen_reg();
    writeln!(out, "{}{} = inttoptr {} {} to ptr", indent, p, hw, h).ok();
    writeln!(
        out,
        "{}{} = getelementptr i8, ptr {}, i64 16",
        indent, len_gep, p
    )
    .ok();
    writeln!(out, "{}{} = load {}, ptr {}", indent, len, hw, len_gep).ok();
    let rsym = bridge_symbol(backend, "coll_resize", "__briev_coll_resize");
    let ret = backend.defn_call_ret_ll(&rsym);
    writeln!(
        out,
        "{}{} = call {} @{}({}{} {}, {} {})",
        indent,
        call,
        ret,
        &rsym,
        if backend.ctx.defn_takes_state(&rsym) {
            "ptr %state, "
        } else {
            ""
        },
        hw,
        h,
        hw,
        len
    )
    .ok();
    let _ = call;
    writeln!(out, "{}{} = add i64 0, 0", indent, v).ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::void(),
    }
}

// ─── GetEnv# ──────────────────────────────────────────────────────────

// 2026-07-19: GetEnv# returns the raw env var value as a String.
// Returns empty string {0, 0} if the env var is not found.
fn emit_get_env(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let name_reg = backend.emit_expr(out, &args[0], indent);
    // 2026-08-10: the string operand may be an unboxed ptr (literal's
    // @str.N global) or a boxed i64 handle — string_ptr handles both. The old
    // hardcoded `inttoptr i64` broke on a ptr operand (wasm32 llc: "'%t8'
    // defined with type 'ptr' but expected 'i64'").
    let ptr_reg = backend.string_ptr(out, indent, &name_reg);
    // Call getenv — may return null
    let env_ptr = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = call ptr @getenv(ptr {})",
        indent, env_ptr, ptr_reg
    )
    .ok();
    let is_null = backend.fun.gen_reg();
    writeln!(out, "{}{} = icmp eq ptr {}, null", indent, is_null, env_ptr).ok();
    // Allocate a fallback 1-byte null-terminated buffer for the null case
    let fb = backend.fun.gen_reg();
    writeln!(out, "{}{} = alloca i8, i64 1", indent, fb).ok();
    writeln!(out, "{}store i8 0, ptr {}", indent, fb).ok();
    // Safe pointer: fallback buffer when null, real pointer otherwise
    let safe_ptr = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = select i1 {}, ptr {}, ptr {}",
        indent, safe_ptr, is_null, fb, env_ptr
    )
    .ok();
    // Compute length via strlen on the safe pointer
    let len = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = call i64 @strlen(ptr {})",
        indent, len, safe_ptr
    )
    .ok();
    // Data: 0 when null, ptrtoint(env_ptr) otherwise
    let data_raw = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = ptrtoint ptr {} to i64",
        indent, data_raw, env_ptr
    )
    .ok();
    let data = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = select i1 {}, i64 0, i64 {}",
        indent, data, is_null, data_raw
    )
    .ok();
    // Pack into {i64, i64} SSO string struct
    let t1 = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = insertvalue {{ i64, i64 }} undef, i64 {}, 0",
        indent, t1, data
    )
    .ok();
    let t2 = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = insertvalue {{ i64, i64 }} %{}, i64 {}, 1",
        indent, t2, t1, len
    )
    .ok();
    BTypedRegister {
        name: t2,
        ty: Type::string(),
    }
}

// 2026-07-19: GetEnvInt# returns the env var value parsed as Int.
// Returns 0 if the env var is missing or unparseable (matches atol behavior).
fn emit_get_env_int(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let name_reg = backend.emit_expr(out, &args[0], indent);
    // 2026-08-10: string_ptr handles unboxed-ptr vs boxed-i64 operands (see
    // emit_get_env). The old hardcoded `inttoptr i64` broke on ptr operands.
    let ptr_reg = backend.string_ptr(out, indent, &name_reg);
    // 2026-07-28: Briev strings are stored as [i64 length][data\0] with the
    // handle pointing to the struct start. getenv expects just the data portion.
    // Without this GEP, getenv reads the length field as the string (e.g.,
    // length=5 → binary 0x05 → empty string) → returns NULL → atol(NULL)
    // segfaults. This was the root cause of the popcount binary crash.
    let data_ptr = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = getelementptr i8, ptr {}, i64 8",
        indent, data_ptr, ptr_reg
    )
    .ok();
    let env_ptr = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = call ptr @getenv(ptr {})",
        indent, env_ptr, data_ptr
    )
    .ok();
    let atol_reg = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = call i64 @atol(ptr {})",
        indent, atol_reg, env_ptr
    )
    .ok();
    // 2026-08-10: atol returns i64 but the Int register width is i{int_bits}
    // (i32 wasm32) — narrow so the result matches llvm_type(Int) and feeds
    // i32 comparisons/arithmetic. x86_64 (int_bits=64) returns the value as-is.
    let narrowed = narrow_int_result(backend, out, &atol_reg, indent);
    BTypedRegister {
        name: narrowed,
        ty: Type::int(),
    }
}

// ─── GetGlobalId# ─────────────────────────────────────────────────────

// ─── AddressOf# — compile-time address resolution ─────────────────────

/// 2026-07-15: AddressOf# resolves a named device/entity to a typed pointer.
/// The address is resolved at compile time via the shared address_resolver
/// (which reads config/address-map.dbvl + hardcoded fallbacks).
/// Emits: %v = inttoptr i64 <addr> to ptr
fn emit_address_of(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    // Guard against empty args — address must be provided
    let Some(arg) = args.first() else {
        eprintln!("AddressOf#: warning — no arguments, emitting 0 as address");
        backend.emit_inttoptr(out, indent, &v, &"0");
        return BTypedRegister {
            name: v.to_string(),
            ty: Type::ptr(Type::bits(8)),
        };
    };
    // The argument must be a string literal at compile time
    let id = match arg {
        Expr::Quoted(bytes) => String::from_utf8_lossy(bytes).to_string(),
        _ => {
            // If not a literal, try emitting as expression and warn
            let reg = emit_arg(backend, out, &args[0], indent);
            eprintln!(
                "AddressOf#: warning — argument is not a string literal, using runtime value"
            );
            format!("dynamic_{}", reg)
        }
    };
    let addr = crate::address_resolver::resolve_address(&id);
    let addr_str = addr.to_string();
    backend.emit_inttoptr(out, indent, &v, &addr_str);
    BTypedRegister {
        name: v.to_string(),
        ty: Type::ptr(Type::bits(8)),
    }
}

/// `CancelRequested#()` — load the process-global cancel flag as a Bool.
/// 2026-08-03: the host raises it via `__briev_set_cancel`; Briev loops
/// poll explicitly (no implicit injection).
fn emit_cancel_requested(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    indent: &str,
) -> BTypedRegister {
    let flag = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = load atomic i32, ptr @__briev_cancel_flag seq_cst, align 4",
        indent, flag
    )
    .ok();
    let cmp = backend.fun.gen_reg();
    writeln!(out, "{}{} = icmp ne i32 {}, 0", indent, cmp, flag).ok();
    let zext = backend.fun.gen_reg();
    writeln!(out, "{}{} = zext i1 {} to i8", indent, zext, cmp).ok();
    BTypedRegister {
        name: zext.to_string(),
        ty: Type::bool_(),
    }
}

/// `CallPtr#(cb, args...)` — call a function-pointer value.
///
/// 2026-08-03: `cb` is a `fn(...)` value (an opaque `ptr` under LLVM opaque
/// pointers) that crossed the FFI boundary as a callback. Emits
/// `call <ret> ptr %cb(args...)`. The return type is taken from the fn type
/// (default i64); args are passed as their native LLVM types.
fn emit_call_ptr(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let Some(cb_expr) = args.first() else {
        writeln!(out, "{}{} = add i64 0, 0", indent, v).ok();
        return BTypedRegister {
            name: v.to_string(),
            ty: Type::int(),
        };
    };
    let cb_reg = emit_arg(backend, out, cb_expr, indent);

    // Resolve the fn's return type from the callback's declared type.
    let (ret_ll, ret_briev) = match cb_expr {
        Expr::Identifier(name) => match backend.fun.let_binding_types.get(name) {
            Some(Type::Function(_, ret)) => {
                let ll = backend.llvm_type(ret);
                let briev = match ll.as_str() {
                    "float" | "double" => Type::float(),
                    "ptr" => Type::string(),
                    "void" => Type::void(),
                    _ => Type::int(),
                };
                (ll, briev)
            }
            _ => ("i64".to_string(), Type::int()),
        },
        _ => ("i64".to_string(), Type::int()),
    };

    let mut call_args: Vec<String> = Vec::new();
    for a in &args[1..] {
        let reg = emit_arg(backend, out, a, indent);
        // Int args cross as i64; String as ptr. Resolve identifier types via
        // the binding map, defaulting to i64.
        let ll = match a {
            Expr::Identifier(name) => backend
                .fun
                .let_binding_types
                .get(name)
                .map(|t| backend.llvm_type(t))
                .unwrap_or_else(|| "i64".to_string()),
            _ => "i64".to_string(),
        };
        call_args.push(format!("{} {}", ll, reg));
    }
    // Dispatch through the callable's code slot. A Briev fn value is a
    // [code, env] pair, not a bare code pointer: the C-callback wrapper builds
    // exactly that (word 0 = trampoline, word 1 = host pointer), and the
    // member-call path dispatches with `call %fn(ptr %env, args...)`.
    //
    // 2026-11-14: calling the object address directly (the previous lowering,
    // following the "a fn value is `ptr`" comment in types.rs) jumped to a
    // stack address and segfaulted — `apply` passes the address of its local
    // [code, env] alloca. Reproduced with every released brievc back to v0.1.0;
    // see tests/c_driver_callback.rs.
    let cb_slot = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = inttoptr i64 {} to ptr",
        indent, cb_slot, cb_reg
    )
    .ok();
    let cb_fp = backend.fun.gen_reg();
    writeln!(out, "{}{} = load i64, ptr {}", indent, cb_fp, cb_slot).ok();
    let cb_fn = backend.fun.gen_reg();
    backend.inttoptr_word(out, indent, &cb_fn, &cb_fp);
    let mut full_args: Vec<String> = vec![format!("ptr {}", cb_slot)];
    full_args.extend(call_args);
    writeln!(
        out,
        "{}{} = call {} {}({})",
        indent,
        v,
        ret_ll,
        cb_fn,
        full_args.join(", ")
    )
    .ok();
    BTypedRegister {
        name: v.to_string(),
        ty: ret_briev,
    }
}

// ─── Len# / Length# — load list length from 2-slot header ──────────────

fn emit_len(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let arg_reg = emit_arg(backend, out, &args[0], indent);
    // Check if this argument has fat pointer provenance — if so, read
    // the remaining length directly from the provenance metadata.
    if let Some((_base, _offset, remaining)) = backend.fun.fat_ptrs.get(&arg_reg) {
        return BTypedRegister {
            name: remaining.clone(),
            ty: Type::int(),
        };
    }
    // Fallback: load length from string/list header slot 0.
    let ptr = backend.fun.gen_reg();
    backend.inttoptr_word(out, indent, &ptr, &arg_reg);
    writeln!(out, "{}{} = load i64, ptr {}", indent, v, ptr).ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::int(),
    }
}

// ─── SysCall# — raw OS syscall ───────────────────────────────────────

/// Resolve a PascalCase abstract op name to a syscall number for the target.
///
/// 2026-07-15: Single mapping table for all OS operations.
/// 2026-09-13 (rv64 capability kernel): target-aware — riscv64 numbers
/// differ from x86_64 for the same abstract op.
/// 2026-12-09 (syscall-table-config): the table moved from two hand-written
/// `match` blocks to `config/syscall-table.toml`. This function is now a thin
/// lookup over the loaded table; a new chip is a TOML section + a triple→
/// section mapping, NOT a Rust `match` arm. The `table_matches_headers` gate
/// proves the table matches the target's actual headers (the retirement gate
/// for header-derivation, Rule 24).
pub(crate) fn resolve_syscall_number(op: &str, triple: &str) -> Option<i64> {
    let section = syscall_table_section(triple)?;
    syscall_table_lookup(section, op)
}

/// Map a triple prefix to its syscall-table section name.
///
/// 2026-12-09 (syscall-table-config): the triple→section mapping lives in the
/// `[lookup]` table of `config/syscall-table.toml`. A triple with no mapping
/// (e.g. an unknown target) returns `None` — the caller treats it as an ordinary
/// runtime-value argument, which pairs with the `@briev_syscall` C fallback.
fn syscall_table_section(triple: &str) -> Option<&'static str> {
    static TABLE: std::sync::OnceLock<toml::Value> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        toml::from_str::<toml::Value>(include_str!("../../../config/syscall-table.toml")).unwrap()
    });
    let prefix = triple.split('-').next()?;
    table.get("lookup")?.get(prefix)?.as_str()
}

/// Look up an op name in a syscall-table section.
///
/// 2026-12-09 (syscall-table-config): reads the section's
/// `op = { n = N, hdr = "macro" }` rows and returns `n`. The `hdr` field is
/// the header macro the row mirrors; `table_matches_headers`
/// (tests/stdlib_header_conformance.rs) proves `n` equals `__NR_<hdr>` from the
/// target's own `asm/unistd_64.h`, so the table is authored from the headers
/// and never trusted as a transcription.
///
/// `None` means the op is not in the table for that target (or is x86_64-only
/// and the target is asm-generic). The caller (`emit_syscall`) then emits an
/// ordinary runtime value, and the user-facing fix is to use the portable op
/// name (`Openat`, not `Open`) or add the row here.
fn syscall_table_lookup(section: &str, op: &str) -> Option<i64> {
    static TABLE: std::sync::OnceLock<toml::Value> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        toml::from_str::<toml::Value>(include_str!("../../../config/syscall-table.toml")).unwrap()
    });
    table.get(section)?.get(op)?.get("n")?.as_integer()
}

/// 2026-07-26: Emit SysCall# — first arg is op (Int raw number or PascalCase
/// abstract name), followed by up to 6 Int arguments.
/// On x86_64/aarch64 Linux: emits inline assembly (syscall/svc #0).
/// On other targets: falls back to @briev_syscall from briev_rt.c.
/// 2026-09-10 (Family F, Asm#): the two-mode asm escape hatch.
///
/// Mode 1 (abstract): `Asm#("OpName", ops...)` - the op lowers per target
/// through config/asm-lowering.dbvl. Unknown op or unsupported target =
/// loud compile error with the fix (add a lowering row / gate the call).
///
/// Mode 2 (raw): `Asm#("raw", template, ops...)` - the template is
/// dialect-specific text with `$1..$N` referencing the operands in order;
/// `$0` is the compiler-assigned result register (the i64 return).
/// Structural check: the template's highest operand ref must be covered by
/// the supplied operand count.
///
/// Constraints: result in a compiler-assigned `=r`, every operand in an
/// `r`, memory clobbered. The empty `()` operand tail is REQUIRED (LLVM
/// asm-call syntax).
/// The `.bad` register table, loaded once per process.
///
/// 2026-12-06 (B5a, D5): the physical-register intrinsics resolve spellings
/// through the SAME table `.bad` uses (`config/bad-registers.dbvl`). A second
/// mapping would let the two disagree about which register is caller-saved.
fn register_table() -> &'static crate::backend::bad::registry::BadRegisters {
    // 2026-12-07 (BUGS #3): the shared process-wide table — the typechecker's
    // physreg argument check and this lowering consult the SAME load, so the
    // "known on some family" decision can never drift between the two.
    crate::backend::bad::registry::BadRegisters::shared_table()
}

/// The target family out of a triple (`x86_64-unknown-linux-gnu` → `x86_64`).
fn physreg_family(triple: &str) -> String {
    triple.split('-').next().unwrap_or(triple).to_string()
}

/// The register's spelling as LLVM's constraint wants it (`%rax` → `rax`).
///
/// Return a diagnostic when the name does not exist on this target. An
/// unknown register must never be silently dropped, because the caller would
/// believe it read a value it did not.
fn physreg_spelling(
    name: &str,
    triple: &str,
) -> Result<(String, crate::backend::bad::registry::RegProp), String> {
    let family = physreg_family(triple);
    let table = register_table();
    // 2026-12-07 (BUGS #1): `resolve_real` now resolves both target
    // spellings (`rsp` → portable `sp`) and portable names (`sp`) through
    // one entry point — the alias-first workaround is retired.
    let portable = table
        .resolve_alias(name, &family)
        .map(|(p, _width)| p)
        .unwrap_or_else(|| name.to_string());
    let Some(real) = table.resolve_real(name, &family) else {
        return Err(format!(
            "ReadPhysReg#/WritePhysReg#: `{name}` is not a register on {family} - write \
             the target's own spelling (`rax`, `x0`, `a0`) or a portable one (`r0`, `sp`), \
             or remove ReadPhysReg#/WritePhysReg# on this target"
        ));
    };
    let prop = table
        .property(&portable, &family)
        .unwrap_or(crate::backend::bad::registry::RegProp::None);
    Ok((real.trim_start_matches('%').to_string(), prop))
}

fn resolve_physreg(
    backend: &mut LlvmBackend,
    name: &str,
) -> Option<(String, crate::backend::bad::registry::RegProp)> {
    match physreg_spelling(name, &backend.ctx.target_triple) {
        Ok(resolved) => Some(resolved),
        Err(message) => {
            backend.errors.push(message);
            None
        }
    }
}

/// Emit `ReadPhysReg#("rax")` — an empty template pinned to the register, which
/// yields the register's current value.
///
/// 2026-12-06 (B5a): reading is always legal (even `pc`); the value is an Int
/// because a register holds one machine word.
fn emit_physreg_read(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let Some(Expr::Quoted(bytes)) = args.first() else {
        panic!(
            "ReadPhysReg#: the register name must be a string literal (`ReadPhysReg#(\"rax\")`)"
        );
    };
    let name = String::from_utf8_lossy(bytes).to_string();
    // 2026-12-07 (wasm32 re-baseline): a target without a declared register
    // set (wasm32) is a REFUSAL, not a crash — the program's register use is
    // not expressible there. Record the diagnostic so the CLI refuses before
    // writing output; the emitter itself has no Result channel.
    let Some((spelling, _prop)) = resolve_physreg(backend, &name) else {
        return BTypedRegister {
            name: v.to_string(),
            ty: Type::int(),
        };
    };
    writeln!(
        out,
        "{indent}{v} = call i64 asm sideeffect \"\", \"={{{spelling}}}\" ()"
    )
    .ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::int(),
    }
}

/// Emit `WritePhysReg#("rax", value)` — input and output pinned to the same
/// register, whose new value is the result.
///
/// 2026-12-06 (B5a, D3): a read-only register (`pc`) is rejected. `sp` is
/// rejected here because moving the stack under the caller needs the `frame`
/// balance obligation; without it the write is unchecked, and an unchecked
/// stack pointer write is exactly the trap this boundary exists to prevent.
fn emit_physreg_write(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let Some(Expr::Quoted(bytes)) = args.first() else {
        panic!(
            "WritePhysReg#: the register name must be a string literal (`WritePhysReg#(\"rax\", value)`)"
        );
    };
    let name = String::from_utf8_lossy(bytes).to_string();
    // 2026-12-07 (wasm32 re-baseline): see the read arm above — the target
    // without a register set refuses, never crashes.
    // 2026-12-07 (wasm32 re-baseline): see the read arm above — the target
    // without a register set refuses, never crashes.
    let Some((spelling, prop)) = resolve_physreg(backend, &name) else {
        return BTypedRegister {
            name: v.to_string(),
            ty: Type::int(),
        };
    };
    if matches!(prop, crate::backend::bad::registry::RegProp::ReadOnly) {
        panic!(
            "WritePhysReg#: `{name}` is read-only on this target - writing it is not an \
             operation the hardware supports; read it with ReadPhysReg# instead"
        );
    }
    let Some(value) = args.get(1) else {
        panic!("WritePhysReg#: a value to write is required (`WritePhysReg#(\"{name}\", value)`)");
    };
    let reg = emit_arg(backend, out, value, indent);
    writeln!(
        out,
        "{indent}{v} = call i64 asm sideeffect \"\", \"={{{spelling}}},{{{spelling}}},~{{memory}}\" (i64 {reg})"
    )
    .ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::int(),
    }
}

/// Parse an optional `"clobbers:rax,rcx"` declaration in `Asm#` raw mode.
///
/// 2026-12-06 (plan B4, D2): returns where the operands begin (2 without a
/// declaration, 3 with one) plus the validated register names. A clobber is a
/// promise to the register allocator, so a malformed entry is a compile error
/// naming the spelling: the target's own name, no `%`, comma-separated.
/// The operand CLASS an asm constraint must use, derived from the value's
/// emitted LLVM type (Rule 19: no Briev type-name matching).
///
/// 2026-12-06 (plan B2): only two classes carry letters today — floating point
/// and everything else. Vectors would be a third (`vec128`), and that lands with
/// the wide-class work; until then a vector operand keeps the general letter,
/// which is what it had before.
fn operand_class(backend: &LlvmBackend, ty: &Type) -> &'static str {
    match backend.llvm_type(ty).as_str() {
        "float" | "double" | "half" | "bfloat" | "fp128" => "fp",
        _ => "gpr",
    }
}

fn raw_clobber_decl(arg: Option<&Expr>) -> (usize, Vec<String>) {
    let Some(Expr::Quoted(bytes)) = arg else {
        return (2, Vec::new());
    };
    let text = String::from_utf8_lossy(bytes).to_string();
    let Some(list) = text.strip_prefix("clobbers:") else {
        return (2, Vec::new());
    };
    // 2026-12-07 (BUGS #3): the grammar check is shared with the typechecker
    // (which diagnoses it with a span); the emitter only lowers, and its
    // panic is unreachable for programs that typechecked.
    let Ok(clobbers) = crate::backend::bad::registry::BadRegisters::parse_clobber_list(list) else {
        panic!("Asm# raw: clobber list `{text}` failed the grammar check");
    };
    (3, clobbers)
}

fn emit_asm(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let Some(first) = args.first() else {
        return BTypedRegister {
            name: v.to_string(),
            ty: Type::int(),
        };
    };
    let Expr::Quoted(mode_bytes) = first else {
        return BTypedRegister {
            name: v.to_string(),
            ty: Type::int(),
        };
    };
    let mode = String::from_utf8_lossy(mode_bytes).to_string();
    // 2026-12-06 (plan B4, D2): raw mode may DECLARE clobbers as the third
    // literal, before the operands (`Asm#("raw", template, "clobbers:rax,rcx",
    // ops...)`). The parse lives in `raw_clobber_decl` so this function stays
    // one screen tall.
    let (operand_start, clobbers) = if mode == "raw" {
        raw_clobber_decl(args.get(2))
    } else {
        (1, Vec::new())
    };
    let operand_args: &[Expr] = &args[operand_start.min(args.len())..];
    // 2026-12-06 (plan B2): an operand keeps its TYPE here, because the class
    // decides the constraint letter — a Float in a general-register constraint
    // forced every FP template to move the value first.
    let mut regs: Vec<BTypedRegister> = Vec::new();
    for a in operand_args {
        regs.push(backend.emit_expr(out, a, indent));
    }
    let family = backend
        .ctx
        .target_triple
        .split('-')
        .next()
        .unwrap_or("")
        .to_string();
    // Constraint string: earlyclobber output "=&r", one "r" per operand,
    // memory clobber. The & is load-bearing: without it LLVM may alias an
    // input register with $0 when the template writes $0 BEFORE reading the
    // input (e.g. `ldr $0, =sym; str $0, [$1]`) — the input silently
    // becomes the half-written output register. 2026-09-14 (rv64-finish
    // plan Phase 5): found by the ARM SysTick vector-patch template; the
    // rv64 kernel templates never read an input after writing $0, so the
    // missing & was latent there.
    let mut constraints = String::from("=&r");
    for reg in &regs {
        let letter = ASM_OPERAND_CLASSES
            .letter(operand_class(backend, &reg.ty), &family)
            .unwrap_or("r");
        constraints.push(',');
        constraints.push_str(letter);
    }
    constraints.push_str(",~{memory}");
    // 2026-12-06 (plan B4): a declared clobber is a promise to the register
    // allocator — without it, a template that scribbles a register tells LLVM
    // nothing and a live value in that register is silently destroyed.
    for c in &clobbers {
        constraints.push_str(&format!(",~{{{c}}}"));
    }

    let template: String = if mode == "raw" {
        // Structural check: every $N in the template must have an operand.
        let Some(Expr::Quoted(t)) = args.get(1) else {
            return BTypedRegister {
                name: v.to_string(),
                ty: Type::int(),
            };
        };
        let t_text = String::from_utf8_lossy(t).to_string();
        let mut max_ref: i64 = -1;
        let bytes = t_text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'$' {
                // $$ is an ESCAPED literal dollar (the operand-ref escape is
                // the OTHER direction: $N references operands). Skip it.
                if i + 1 < bytes.len() && bytes[i + 1] == b'$' {
                    i += 2;
                    continue;
                }
                let mut j = i + 1;
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                if j > i + 1 {
                    let n: i64 = t_text[i + 1..j].parse().unwrap_or(0);
                    max_ref = max_ref.max(n);
                }
                i = j;
            } else {
                i += 1;
            }
        }
        let n_ops = operand_args.len() as i64;
        // 2026-09-13 (off-by-one): valid refs are $0 (the result) plus
        // $1..$N (the operands) — a template referencing $N with N operands
        // supplied is exactly valid. The old `>=` rejected it.
        if max_ref > n_ops {
            panic!(
                "Asm# raw: the template references operand ${max_ref} but only \
                 {n_ops} operand(s) were supplied - add operands or fix the template"
            );
        }
        t_text
    } else {
        // Abstract: consult the lowering table for this op on this target.
        let triple = backend.ctx.target_triple.clone();
        let family = triple.split('-').next().unwrap_or(&triple).to_string();
        let Some(template) = ASM_LOWERING.lookup(&mode, &family) else {
            let known = ASM_LOWERING.known_ops().join(", ");
            panic!(
                "Asm#: abstract asm op '{mode}' has no '{family}' lowering - add a row to \
                 config/asm-lowering.dbvl (known ops: {known})"
            );
        };
        let arity = ASM_LOWERING.arity_of(&mode).unwrap_or(0);
        if (arity as usize) != operand_args.len() {
            panic!(
                "Asm#: op '{mode}' takes {arity} operand(s), got {} - fix the call or \
                 the arity column in config/asm-lowering.dbvl",
                operand_args.len()
            );
        }
        template.to_string()
    };

    // Emit the asm call. The result lands in $0 (a compiler-assigned reg);
    // the operands are passed so LLVM allocates/constrains them ($1..$N);
    // the i64 return discards it for no-result ops.
    let mut operand_list = String::new();
    for r in &regs {
        let ty = backend.llvm_type(&r.ty);
        operand_list.push_str(&format!("{} {}, ", ty, r.name));
    }
    let operand_list = operand_list.trim_end_matches(", ");
    writeln!(
        out,
        "{}{} = call i64 asm sideeffect \"{}\", \"{}\" ({})",
        indent, v, template, constraints, operand_list
    )
    .ok();
    // The asm result register IS the i64 value (the add-zero dummy would
    // redefine it).
    BTypedRegister {
        name: v.to_string(),
        ty: Type::int(),
    }
}

/// Resolve a quoted `SysCall#` first argument (`"Exit"`) to the target's raw
/// syscall number. Returns None when the bytes are not a known op name, so the
/// caller keeps ordinary value emission for String-valued wrapper parameters.
fn quoted_syscall_op(bytes: &[u8], triple: &str) -> Option<i64> {
    let op = std::str::from_utf8(bytes).ok()?;
    resolve_syscall_number(op, triple)
}

fn emit_syscall(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    if args.is_empty() {
        writeln!(out, "{}call void @briev_syscall()", indent).ok();
        writeln!(out, "{}{} = add i64 0, 0", indent, v).ok();
        return BTypedRegister {
            name: v.to_string(),
            ty: Type::int(),
        };
    }
    // Resolve the syscall number from the first argument
    let num_reg = match &args[0] {
        Expr::Decimal(n) => format!("{}", n),
        Expr::Identifier(op) => {
            // 2026-10-12 (daily-driver quick wins, os/fs): an Identifier
            // first arg is EITHER an abstract syscall op name (resolved
            // through the target table) OR a plain runtime value — a
            // wrapper parameter (`syscall3(n, a1, a2, a3)` threading its
            // number through). The old fallback hardcoded 0 for unknown
            // names, silently turning every wrapper whose parameter wasn't
            // a recognized op into syscall 0 (read) — the fs_open -EBADF
            // probe lesson. Fall through to the ordinary argument emit.
            match resolve_syscall_number(op, &backend.ctx.target_triple) {
                Some(n) => n.to_string(),
                None => emit_arg_i64(backend, out, &args[0], indent),
            }
        }
        // 2026-12-09 (endprogram segfault): a QUOTED op name is the portable
        // spelling the stdlib uses (`SysCall#("Exit", code, ...)` — SPEC
        // §host/OS family). The String form discloses the special treatment at
        // the call site (SPEC §19.5) and resolves per target, unlike a raw number, which is
        // correct only on the triple it was written for (SysCall#(231) is
        // exit_group on x86_64 but ioctl on aarch64). Before this arm the
        // quoted bytes fell through to emit_arg_i64, which ptrtoint'd the
        // string LITERAL's address into the syscall-number register: every
        // `endprogram` executed a garbage syscall and segfaulted. A quoted
        // first arg that does NOT name a known op keeps the value emission, so
        // a String-valued wrapper parameter still works.
        Expr::Quoted(bytes) => match quoted_syscall_op(bytes, &backend.ctx.target_triple) {
            Some(n) => n.to_string(),
            None => emit_arg_i64(backend, out, &args[0], indent),
        },
        _ => emit_arg_i64(backend, out, &args[0], indent),
    };
    // Emit remaining args as i64, padding to 7 total (num + 6 args)
    let mut all_args = vec![format!("i64 {}", num_reg)];
    for i in 1..args.len() {
        let reg = emit_arg_i64(backend, out, &args[i], indent);
        all_args.push(format!("i64 {}", reg));
    }
    while all_args.len() < 7 {
        all_args.push("i64 0".to_string());
    }
    let triple = &backend.ctx.target_triple;
    if triple.starts_with("x86_64") && triple.contains("linux") {
        // x86_64 Linux: inline syscall instruction
        // syscall clobbers rcx (saves RIP) and r11 (saves RFLAGS).
        // Args in rax, rdi, rsi, rdx, r10, r8, r9. Output in rax.
        // 2026-10-20 (BUGS.md "string concat miscompiles at -O2"): the
        // syscall MUST clobber ~{memory}. The kernel reads/writes user memory
        // through the pointer args (write/read/mmap/...); without the clobber
        // LLVM treats the asm as memory-transparent and DELETES the stores
        // that fill a buffer before write(2) — every concat printed empty at
        // -O2 because its malloc+memcpy were folded away as dead stores.
        writeln!(out, "{}{} = call i64 asm sideeffect \"syscall\", \"={{rax}},{{rax}},{{rdi}},{{rsi}},{{rdx}},{{r10}},{{r8}},{{r9}},~{{rcx}},~{{r11}},~{{memory}}\" ({}",
            indent, v, all_args.join(", ")).ok();
        writeln!(out, "{}  )", indent).ok();
    } else if triple.starts_with("aarch64") && triple.contains("linux") {
        // aarch64 Linux: inline svc #0.
        // 2026-11-20 (wave-5 W5-1): the syscall number goes in REGISTER x8
        // (w8 for the 32-bit encoding) — the previous constraint list had
        // NO x8 at all, so the number stayed in whatever register held it
        // and svc #0 read garbage from x8: aarch64 syscalls could not work
        // (paired with the missing aarch64 table in
        // resolve_syscall_number, now shared asm-generic). Args in x0-x5,
        // output in x0, number in x8. 2026-10-20 (BUGS.md concat -O2): the
        // kernel reads/writes user memory through the pointer args, so the
        // asm must clobber ~{memory} or LLVM deletes the buffer-filling
        // stores before a write(2). x8 is ALSO an input the kernel may
        // clobber (it is not preserved), so it stays a tied input like the
        // x86_64 number-in-rax shape: {x8} appears once as input, and the
        // operand list is number-first (all_args[0]).
        writeln!(out, "{}{} = call i64 asm sideeffect \"svc #0\", \"={{x0}},{{x8}},{{x0}},{{x1}},{{x2}},{{x3}},{{x4}},{{x5}},~{{memory}}\" ({}",
            indent, v, all_args.join(", ")).ok();
        writeln!(out, "{}  )", indent).ok();
    } else if triple.starts_with("riscv64") {
        // 2026-09-13 (rv64 capability kernel): riscv64 Linux syscall ABI.
        // a7 = syscall number, a0-a5 = args, ecall instruction, result in a0.
        // On bare metal (non-linux), ecall traps to M-mode — same instruction,
        // different handler. The constraint string uses a0-a5 + a7 as inputs,
        // a0 as output. Clobbers: memory (kernel may touch any address).
        writeln!(out, "{}{} = call i64 asm sideeffect \"ecall\", \"={{a0}},{{a7}},{{a0}},{{a1}},{{a2}},{{a3}},{{a4}},{{a5}},~{{memory}}\" ({}",
            indent, v, all_args.join(", ")).ok();
        writeln!(out, "{}  )", indent).ok();
    } else {
        // Non-Linux fallback: call briev_syscall via C runtime
        writeln!(
            out,
            "{}{} = call i64 @briev_syscall({})",
            indent,
            v,
            all_args.join(", ")
        )
        .ok();
    }
    // 2026-08-10: the syscall result is a semantic Int (i64 from the kernel /
    // C runtime) — narrow to the target int width (i32 wasm32) so it matches
    // llvm_type(Int) and feeds i32 comparisons.
    let narrowed = narrow_int_result(backend, out, v, indent);
    BTypedRegister {
        name: narrowed,
        ty: Type::int(),
    }
}

// ─── SysConf# — runtime system configuration ──────────────────────────

/// 2026-07-15: Emit SysConf# — resolves POSIX sysconf() values at runtime.
/// First arg is a PascalCase abstract name (e.g., PageSize, CpuCount) or
/// a raw Int constant. Emits call to @briev_sysconf(i64 %name).
fn emit_sysconf(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let name_reg: String = match args.first() {
        Some(Expr::Identifier(name)) => {
            let n: i64 = match name.as_str() {
                "PageSize" => 30,
                "CpuCount" => 83,
                "HostNameMax" => 180,
                "OpenMax" => 4,
                "ArgMax" => 0,
                "ChildMax" => 1,
                "ClkTck" => 2,
                "NGroupsMax" => 3,
                _ => {
                    eprintln!("SysConf#: unknown abstract name '{}', using 0", name);
                    0
                }
            };
            n.to_string()
        }
        Some(Expr::Decimal(n)) => n.to_string(),
        Some(arg) => emit_arg(backend, out, arg, indent),
        None => "0".to_string(),
    };
    writeln!(
        out,
        "{}{} = call i64 @briev_sysconf(i64 {})",
        indent, v, name_reg
    )
    .ok();
    let narrowed = narrow_int_result(backend, out, v, indent);
    BTypedRegister {
        name: narrowed,
        ty: Type::int(),
    }
}

// ─── Atomic operations ───────────────────────────────────────────────
// 2026-07-15: Each maps to a single LLVM atomic instruction.
// 2026-09-06 (plan 2026-09-06-cpp-expressiveness.md): ordering is a
// trailing parameter — `AtomicLoad#(p, relaxed)`, `AtomicStore#(p, v,
// release)`, `AtomicCas#(p, old, new, bartered, relaxed)`,
// `AtomicFence#(acquire)`. Vocabulary: relaxed/acquire/release/bartered
// (= acq_rel)/seq. Default (no trailing arg) is seq_cst — backward
// compatible. The interpreter ignores ordering (single-threaded check
// mode); the vocabulary words are consumed as markers, never emitted.

/// 2026-09-06: extract an ordering keyword from `args[i]` when it is an
/// identifier naming an ordering. Returns None for any other shape —
/// callers keep seq_cst.
fn ordering_arg(args: &[Expr], i: usize) -> Option<&'static str> {
    let word = crate::intrinsic_signatures::atomic_ordering_word(args.get(i)?)?;
    Some(super::emit_expr::ordering_to_llvm(word))
}

fn cas_orderings(args: &[Expr], success_index: usize) -> (&'static str, &'static str) {
    use super::emit_expr::ordering_to_llvm;
    use crate::intrinsic_signatures::{atomic_ordering_word, default_cas_failure_order};

    let success = args
        .get(success_index)
        .and_then(atomic_ordering_word)
        .unwrap_or("seq");
    let failure = ordering_arg(args, success_index + 1)
        .unwrap_or_else(|| ordering_to_llvm(default_cas_failure_order(success)));
    (ordering_to_llvm(success), failure)
}

fn emit_atomic_load(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let ord = ordering_arg(args, 1).unwrap_or("seq_cst");
    let addr = emit_arg(backend, out, &args[0], indent);
    let ptr = backend.fun.gen_reg();
    backend.inttoptr_word(out, indent, &ptr, &addr.to_string());
    writeln!(
        out,
        "{}{} = load atomic i64, ptr {} {}, align 8",
        indent, v, ptr, ord
    )
    .ok();
    // 2026-11-28 (RC1): the atomic slot is an i64 WORD; the loaded value's
    // record must say so, or the next consumer (an `add i32` at the target
    // word) names i32 over an unrecorded-then-type-guessed register
    // (spsc_smoke). The record-first consumer adapts (trunc) correctly.
    backend.fun.record_value_width(v, BOXED_WORD);
    BTypedRegister {
        name: v.to_string(),
        ty: Type::int(),
    }
}

fn emit_atomic_store(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let ord = ordering_arg(args, 2).unwrap_or("seq_cst");
    let addr = emit_arg(backend, out, &args[0], indent);
    let ptr = backend.fun.gen_reg();
    backend.inttoptr_word(out, indent, &ptr, &addr.to_string());
    let val = emit_arg(backend, out, &args[1], indent);
    // 2026-11-28 (RC1): the value's spelling is its record — an i32-recorded
    // `add` (spsc `next` at the target word) fed `store atomic i64 <i32>`.
    // Widen to the slot's i64 with a record so the store names honestly.
    backend.harvest_emitted_widths(out);
    let val = if backend.fun.value_llvm_ty.get(&val).map(|w| w == BOXED_WORD) == Some(true) {
        val
    } else {
        let w = backend.fun.gen_reg();
        writeln!(out, "{}{} = zext i32 {} to {}", indent, w, val, BOXED_WORD).ok();
        backend.fun.record_value_width(&w, BOXED_WORD);
        w
    };
    // 2026-07-15: LLVM 18 syntax: no comma before ordering, align required
    writeln!(
        out,
        "{}store atomic i64 {}, ptr {} {}, align 8",
        indent, val, ptr, ord
    )
    .ok();
    writeln!(out, "{}{} = add i64 0, 0", indent, v).ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::void(),
    }
}

fn emit_atomic_cas(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let (succ_ord, fail_ord) = cas_orderings(args, 3);
    let addr = emit_arg(backend, out, &args[0], indent);
    let ptr = backend.fun.gen_reg();
    backend.inttoptr_word(out, indent, &ptr, &addr.to_string());
    let exp = emit_arg(backend, out, &args[1], indent);
    let des = emit_arg(backend, out, &args[2], indent);
    let cx = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = cmpxchg ptr {}, i64 {}, i64 {} {} {}",
        indent, cx, ptr, exp, des, succ_ord, fail_ord
    )
    .ok();
    // 2026-07-15: cmpxchg returns {i64, i1} — extract the value
    writeln!(
        out,
        "{}{} = extractvalue {{ i64, i1 }} {}, 0",
        indent, v, cx
    )
    .ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::int(),
    }
}

fn emit_atomic_xchg(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let ord = ordering_arg(args, 2).unwrap_or("seq_cst");
    let addr = emit_arg(backend, out, &args[0], indent);
    let ptr = backend.fun.gen_reg();
    backend.inttoptr_word(out, indent, &ptr, &addr.to_string());
    let val = emit_arg(backend, out, &args[1], indent);
    writeln!(
        out,
        "{}{} = atomicrmw xchg ptr {}, i64 {} {}",
        indent, v, ptr, val, ord
    )
    .ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::int(),
    }
}

fn emit_atomic_add(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    emit_atomic_rmw(backend, out, v, args, indent, "add")
}

/// 2026-10-01 (plan `2026-10-01-atomic-element-rmw.md`):
/// `AtomicCasAt#(buf, i, cmp, v[, ordering]) -> old` — the compare-
/// exchange is NOT an atomicrmw (LLVM has no cas rmw op): `cmpxchg`
/// returns the {old, flag} aggregate and we extract the old — the same
/// contract as the pointer-family AtomicCas# (swap iff equal, always
/// return old). The success/failure orderings both ride the requested
/// ordering (default seq_cst).
fn emit_atomic_cas_at(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let (success, failure) = cas_orderings(args, 4);
    let Some(Expr::Identifier(name)) = args.first() else {
        panic!(
            "AtomicCasAt#: the target must be an array variable - element-addressed \
             atomics name the binding"
        );
    };
    let Some(&fidx) = backend.ctx.field_index_map.get(name) else {
        panic!(
            "AtomicCasAt#: '{}' is not a state field - the element-addressed family \
             targets Int arrays declared in the program state",
            name
        );
    };
    let field_ty = backend.ctx.field_types[fidx].clone();
    if !field_ty.starts_with('[') {
        panic!(
            "AtomicCasAt#: '{}' is not an array (v1 is Int-arrays-only: GPU Float \
             arrays are f32 storage while CPU Float is f64 — Int is i64 in both \
             worlds)",
            name
        );
    }
    let idx_reg = backend.emit_expr(out, &args[1], indent);
    let base = backend.emit_state_gep(out, indent, "f", "%state", fidx);
    let gep_idx = backend.gep_index(out, indent, &idx_reg);
    let elem = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = getelementptr {}, ptr {}, i64 0, i64 {}",
        indent, elem, field_ty, base, gep_idx
    )
    .ok();
    let cmp = backend.emit_expr(out, &args[2], indent);
    let cmp_i64 = backend.adapt_to_i64(out, indent, &cmp);
    let val = backend.emit_expr(out, &args[3], indent);
    let val_i64 = backend.adapt_to_i64(out, indent, &val);
    let pair = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = cmpxchg ptr {}, i64 {}, i64 {} {} {}",
        indent, pair, elem, cmp_i64, val_i64, success, failure
    )
    .ok();
    writeln!(
        out,
        "{}{} = extractvalue {{ i64, i1 }} {}, 0",
        indent, v, pair
    )
    .ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::int(),
    }
}

/// 2026-10-01 (plan `2026-10-01-atomic-element-rmw.md`):
/// `AtomicAddAt#(buf, i, v[, ordering]) -> old` — the element-addressed
/// family. The target must be an Int ARRAY STATE FIELD (`field_index_map`,
/// `[N x i64]`) — the same addressing `buf[i] = x` uses
/// (`emit_state_gep` + element GEP) — then one `atomicrmw` at the
/// element. Reference semantics: interpreter `eval_atomic_at`.
fn emit_atomic_at(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
    rmw_op: &str,
) -> BTypedRegister {
    let ord = ordering_arg(args, 3).unwrap_or("seq_cst");
    let Some(Expr::Identifier(name)) = args.first() else {
        panic!(
            "AtomicAddAt#: the target must be an array variable - element-addressed \
             atomics name the binding (line-scoped contract, interpreter: \
             eval_atomic_at)"
        );
    };
    let Some(&fidx) = backend.ctx.field_index_map.get(name) else {
        panic!(
            "AtomicAddAt#: '{}' is not a state field - the element-addressed family \
             targets Int arrays declared in the program state",
            name
        );
    };
    let field_ty = backend.ctx.field_types[fidx].clone();
    if !field_ty.starts_with('[') {
        panic!(
            "AtomicAddAt#: '{}' is not an array (v1 is Int-arrays-only: GPU Float \
             arrays are f32 storage while CPU Float is f64 — Int is i64 in both \
             worlds)",
            name
        );
    }
    let idx_reg = backend.emit_expr(out, &args[1], indent);
    let base = backend.emit_state_gep(out, indent, "f", "%state", fidx);
    let gep_idx = backend.gep_index(out, indent, &idx_reg);
    let elem = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = getelementptr {}, ptr {}, i64 0, i64 {}",
        indent, elem, field_ty, base, gep_idx
    )
    .ok();
    let val = backend.emit_expr(out, &args[2], indent);
    let val_i64 = backend.adapt_to_i64(out, indent, &val);
    writeln!(
        out,
        "{}{} = atomicrmw {} ptr {}, i64 {} {}",
        indent, v, rmw_op, elem, val_i64, ord
    )
    .ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::int(),
    }
}

/// 2026-09-06 (plan 2026-09-06-cpp-expressiveness.md): the atomicrmw family
/// unified — add/sub/or/and/xor share one shape: `(ptr, val, order?) -> old`.
fn emit_atomic_rmw(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
    rmw_op: &str,
) -> BTypedRegister {
    let ord = ordering_arg(args, 2).unwrap_or("seq_cst");
    let addr = emit_arg(backend, out, &args[0], indent);
    let ptr = backend.fun.gen_reg();
    backend.inttoptr_word(out, indent, &ptr, &addr.to_string());
    let val = emit_arg(backend, out, &args[1], indent);
    writeln!(
        out,
        "{}{} = atomicrmw {} ptr {}, i64 {} {}",
        indent, v, rmw_op, ptr, val, ord
    )
    .ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::int(),
    }
}

/// 2026-09-06: width-parameterized atomic load — AtomicLoadN#(ptr, bytes,
/// order?). LLVM atomics require power-of-two sizes; 8 is the word width.
fn emit_atomic_load_n(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let ord = ordering_arg(args, 2).unwrap_or("seq_cst");
    let addr = emit_arg(backend, out, &args[0], indent);
    // Byte count is a literal (the Load#/Store# convention — Expr::Decimal).
    let bytes = args
        .get(1)
        .and_then(|a| {
            if let Expr::Decimal(n) = a {
                Some(*n as usize)
            } else {
                None
            }
        })
        .unwrap_or(8);
    let (ll_ty, align) = match bytes {
        1 => ("i8", 1),
        2 => ("i16", 2),
        4 => ("i32", 4),
        _ => ("i64", 8),
    };
    let ptr = backend.fun.gen_reg();
    backend.inttoptr_word(out, indent, &ptr, &addr.to_string());
    let raw = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = load atomic {}, ptr {} {}, align {}",
        indent, raw, ll_ty, ptr, ord, align
    )
    .ok();
    // A full-word load is already i64; an i64-to-i64 zext is invalid IR.
    let value = if ll_ty == BOXED_WORD {
        raw
    } else {
        writeln!(out, "{}{} = zext {} {} to i64", indent, v, ll_ty, raw).ok();
        v.to_string()
    };
    BTypedRegister {
        name: value,
        ty: Type::int(),
    }
}

/// 2026-09-06: width-parameterized atomic store — AtomicStoreN#(ptr, val,
/// bytes, order?).
fn emit_atomic_store_n(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let ord = ordering_arg(args, 3).unwrap_or("seq_cst");
    let addr = emit_arg(backend, out, &args[0], indent);
    let bytes = args
        .get(2)
        .and_then(|a| {
            if let Expr::Decimal(n) = a {
                Some(*n as usize)
            } else {
                None
            }
        })
        .unwrap_or(8);
    let (ll_ty, align) = match bytes {
        1 => ("i8", 1),
        2 => ("i16", 2),
        4 => ("i32", 4),
        _ => ("i64", 8),
    };
    let ptr = backend.fun.gen_reg();
    backend.inttoptr_word(out, indent, &ptr, &addr.to_string());
    let val_wide = emit_arg(backend, out, &args[1], indent);
    // 2026-11-28 (RC1): the value's spelling is its record — an i32-recorded
    // add (target-word arithmetic) fed `trunc i64 <i32>` (spsc_smoke Store64#).
    backend.harvest_emitted_widths(out);
    let val_ll = backend
        .fun
        .value_llvm_ty
        .get(&val_wide)
        .filter(|w| w.starts_with('i'))
        .cloned()
        .unwrap_or_else(|| "i64".to_string());
    let val = if val_ll == ll_ty {
        val_wide
    } else {
        let r = backend.fun.gen_reg();
        let op = {
            let bits = |s: &str| -> u32 { s[1..].parse::<u32>().unwrap_or(64) };
            if bits(&val_ll) < bits(ll_ty) {
                "zext"
            } else {
                "trunc"
            }
        };
        writeln!(
            out,
            "{}{} = {} {} {} to {}",
            indent, r, op, val_ll, val_wide, ll_ty
        )
        .ok();
        r
    };
    writeln!(
        out,
        "{}store atomic {} {}, ptr {} {}, align {}",
        indent, ll_ty, val, ptr, ord, align
    )
    .ok();
    writeln!(out, "{}{} = add i64 0, 0", indent, v).ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::void(),
    }
}

fn emit_fence(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let ord = ordering_arg(args, 0).unwrap_or("seq_cst");
    // A relaxed fence has no synchronization effect. LLVM fences require
    // acquire, release, acq_rel, or seq_cst.
    if ord != "monotonic" {
        writeln!(out, "{}fence {}", indent, ord).ok();
    }
    writeln!(out, "{}{} = add i64 0, 0", indent, v).ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::void(),
    }
}

// ─── Dynamic linker intrinsics ───────────────────────────────────────
// 2026-07-15: dlopen/dlsym/dlclose are C library functions, not syscalls.
// The backend emits calls to @dlopen/@dlsym/@dlclose which are resolved
// by the system linker at load time.

fn emit_dl_open(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let path = emit_arg(backend, out, &args[0], indent);
    let flags = emit_arg(backend, out, &args[1], indent);
    writeln!(
        out,
        "{}{} = call ptr @dlopen(ptr {}, i32 {})",
        indent, v, path, flags
    )
    .ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::ptr(Type::bits(8)),
    }
}

fn emit_dl_sym(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let handle = emit_arg(backend, out, &args[0], indent);
    let symbol = emit_arg(backend, out, &args[1], indent);
    writeln!(
        out,
        "{}{} = call ptr @dlsym(ptr {}, ptr {})",
        indent, v, handle, symbol
    )
    .ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::ptr(Type::bits(8)),
    }
}

fn emit_dl_close(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let handle = emit_arg(backend, out, &args[0], indent);
    writeln!(out, "{}{} = call i32 @dlclose(ptr {})", indent, v, handle).ok();
    let ext = backend.fun.gen_reg();
    writeln!(out, "{}{} = sext i32 {} to i64", indent, ext, v).ok();
    BTypedRegister {
        name: ext.to_string(),
        ty: Type::int(),
    }
}

// ─── Backtrace intrinsic ─────────────────────────────────────────────
// 2026-07-15: backtrace() walks the stack. Emits call to C runtime
// function @briev_backtrace() which uses glibc's backtrace().

// 2026-07-18: Deref# — load through pointer. The pointee type is resolved
// from the ptr argument's Type::Ptr(inner) and used as the LLVM load type.
fn emit_intrinsic_deref(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let ptr_reg = backend.emit_expr(out, &args[0], indent);
    let inner_ty = match &ptr_reg.ty {
        Type::Ptr(i) => *i.clone(),
        _ => Type::int(),
    };
    let llvm_ty = backend.llvm_type(&inner_ty);
    writeln!(
        out,
        "{}{} = load {}, ptr {}, align {}",
        indent,
        v,
        llvm_ty,
        ptr_reg.name,
        backend.align_of(&llvm_ty)
    )
    .ok();
    BTypedRegister {
        name: v.to_string(),
        ty: inner_ty,
    }
}

// 2026-07-18: Index# — get element at index. GEP + load through pointer.
fn emit_intrinsic_index(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let obj_reg = backend.emit_expr(out, &args[0], indent);
    let idx_reg = backend.emit_expr(out, &args[1], indent);
    let inner_ty = match &obj_reg.ty {
        Type::Ptr(i) => *i.clone(),
        _ => Type::int(),
    };
    let llvm_ty = backend.llvm_type(&inner_ty);
    let gep = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = getelementptr {}, ptr {}, i64 {}",
        indent, gep, llvm_ty, obj_reg.name, idx_reg.name
    )
    .ok();
    writeln!(
        out,
        "{}{} = load {}, ptr {}, align {}",
        indent,
        v,
        llvm_ty,
        gep,
        backend.align_of(&llvm_ty)
    )
    .ok();
    BTypedRegister {
        name: v.to_string(),
        ty: inner_ty,
    }
}

// ── Cast Resolution Pipeline ───────────────────────────────────────────
// 2026-07-30: Cast#(source, target) resolved by casting graph.
// Falls back to LLVM bitcast when no graph path exists.

fn emit_intrinsic_cast(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    if args.len() < 2 {
        return BTypedRegister {
            name: v.to_string(),
            ty: Type::int(),
        };
    }
    let src = backend.emit_expr(out, &args[0], indent);

    // Extract target type from second argument
    let target = extract_type_from_expr(&args[1]).unwrap_or(Type::int());

    // Try casting graph path first
    if let Some(result) = backend.emit_cast_path(out, v, &src, &target, indent) {
        return BTypedRegister {
            name: result.name,
            ty: target,
        };
    }

    // Fallback: LLVM bitcast
    let src_ll = backend.llvm_type(&src.ty);
    let target_ll = backend.llvm_type(&target);
    writeln!(
        out,
        "{}{} = bitcast {} {} to {}",
        indent, v, src_ll, src.name, target_ll
    )
    .ok();
    BTypedRegister {
        name: v.to_string(),
        ty: target,
    }
}

/// Extract a Type from an Expr that represents a type name.
fn extract_type_from_expr(expr: &Expr) -> Option<Type> {
    match expr {
        Expr::Identifier(name) => Some(Type::Custom(name.clone())),
        _ => None,
    }
}

// ─── Pointer arithmetic intrinsics ──────────────────────────────────
// 2026-09-06 (plan 2026-09-06-cpp-expressiveness.md): Ptr<T> arithmetic.
// PtrAdd#/PtrSub# emit GEP inbounds (out-of-bounds = UB caught by LLVM).
// PtrDiff# computes byte distance between two pointers from the same allocation.
// PtrEq#/PtrLt# are simple pointer comparisons.

fn emit_ptr_add(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    // 2026-09-06: the Briev pointer ABI is uniformly BOXED i64 handles
    // (`&` ptrtoints, Malloc# boxes) — the atomics' inttoptr convention.
    // PtrAdd# re-materializes the base, GEPs inbounds (out-of-bounds = UB
    // caught by LLVM), and re-boxes. The pointee drives the GEP step.
    let ptr_reg = backend.emit_expr(out, &args[0], indent);
    let offset = backend.emit_expr(out, &args[1], indent);
    let (inner_ty, result_ty) = match &ptr_reg.ty {
        Type::Ptr(i) | Type::PtrConst(i) => ((**i).clone(), ptr_reg.ty.clone()),
        _ => (Type::int(), Type::int()),
    };
    let llvm_ty = backend.llvm_type(&inner_ty);
    // 2026-12-18 (#310): preserve the typed-pointer result so a following
    // Load# sees Ptr<T> and emits a typed load; raw Int arithmetic stays Int.
    let base = backend.canonical_ptr(out, indent, &ptr_reg.name);
    let index = backend.gep_index(out, indent, &offset);
    let gep = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = getelementptr inbounds {}, ptr {}, i64 {}",
        indent, gep, llvm_ty, base, index
    )
    .ok();
    let word = backend.ptr_int_ty();
    writeln!(out, "{}{} = ptrtoint ptr {} to {}", indent, v, gep, word).ok();
    backend.fun.record_value_width(v.to_string(), &word);
    BTypedRegister {
        name: v.to_string(),
        ty: result_ty,
    }
}

fn emit_ptr_sub(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    // Negative PtrAdd# — one GEP with the negated offset.
    let ptr_reg = backend.emit_expr(out, &args[0], indent);
    let offset = backend.emit_expr(out, &args[1], indent);
    let (inner_ty, result_ty) = match &ptr_reg.ty {
        Type::Ptr(i) | Type::PtrConst(i) => ((**i).clone(), ptr_reg.ty.clone()),
        _ => (Type::int(), Type::int()),
    };
    let llvm_ty = backend.llvm_type(&inner_ty);
    // 2026-12-18 (#310): preserve the typed-pointer result; raw Int stays Int.
    let base = backend.canonical_ptr(out, indent, &ptr_reg.name);
    let index = backend.gep_index(out, indent, &offset);
    let neg_offset = backend.fun.gen_reg();
    writeln!(out, "{}{} = sub i64 0, {}", indent, neg_offset, index).ok();
    let gep = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = getelementptr inbounds {}, ptr {}, i64 {}",
        indent, gep, llvm_ty, base, neg_offset
    )
    .ok();
    let word = backend.ptr_int_ty();
    writeln!(out, "{}{} = ptrtoint ptr {} to {}", indent, v, gep, word).ok();
    backend.fun.record_value_width(v.to_string(), &word);
    BTypedRegister {
        name: v.to_string(),
        ty: result_ty,
    }
}

fn emit_ptr_diff(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    // Byte distance between two handles, divided by the element size —
    // both pointers must derive from the same allocation (proof
    // obligation; a cross-allocation diff is meaningless, not unsafe).
    let ptr1 = backend.emit_expr(out, &args[0], indent);
    let ptr2 = backend.emit_expr(out, &args[1], indent);
    let inner_ty = match &ptr1.ty {
        Type::Ptr(i) => *i.clone(),
        _ => Type::int(),
    };
    let byte_diff = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = sub i64 {}, {}",
        indent, byte_diff, ptr1.name, ptr2.name
    )
    .ok();
    let elem_size =
        crate::backend::llvm::types::type_size(&inner_ty, backend.ctx.type_universe.as_ref())
            .max(1);
    writeln!(
        out,
        "{}{} = sdiv i64 {}, {}",
        indent, v, byte_diff, elem_size
    )
    .ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::int(),
    }
}

fn emit_ptr_eq(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    // Handles are i64 — compare directly (no inttoptr round-trip).
    let ptr1 = backend.emit_expr(out, &args[0], indent);
    let ptr2 = backend.emit_expr(out, &args[1], indent);
    writeln!(
        out,
        "{}{} = icmp eq i64 {}, {}",
        indent, v, ptr1.name, ptr2.name
    )
    .ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::bool_(),
    }
}

fn emit_ptr_lt(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let ptr1 = backend.emit_expr(out, &args[0], indent);
    let ptr2 = backend.emit_expr(out, &args[1], indent);
    writeln!(
        out,
        "{}{} = icmp ult i64 {}, {}",
        indent, v, ptr1.name, ptr2.name
    )
    .ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::bool_(),
    }
}

// ─── Portable SIMD intrinsics ───────────────────────────────────────
// 2026-09-06 (plan 2026-09-06-cpp-expressiveness.md): memory-to-memory
// element-wise intrinsics — SimdAdd#(dst, a, b, count) and siblings.
//
// WHY memory-to-memory: Briev's Type::Vector lowers to LLVM `[N x T]`
// arrays (aggregates — no arithmetic), so SSA vector registers cannot
// escape into the type model. The chunked form works entirely in the
// memory model. Element-wise chunking is OVERLAP-SAFE (per chunk, all
// loads precede the store) — dst may alias a/b, the exact case where
// the auto-vectorizer's profitability heuristics decline. The intrinsic
// FORCES the vector shape: constant count → straight-line <4 x T>
// chunks + inline scalar tail; runtime count → counted chunk loop +
// scalar tail loop (alloca induction variables — SROA promotes them to
// registers at -O3, so the loop shape costs nothing).
//
// PORTABILITY: `<4 x float>`/`<4 x i64>`/`<2 x double>` are legal LLVM
// IR on every target — ISel lowers to AVX/SSE/NEON, or scalarizes on
// targets with no vector unit. Fma emits mul+add fast pairs; with
// fast-math, ISel contracts them to vfmadd/fmadd on FMA targets and
// keeps unfused mul+add elsewhere — the portable optimal choice.

/// The SIMD op family — one shape, four arithmetic kinds.
#[derive(Clone, Copy)]
enum SimdKind {
    Add,
    Sub,
    Mul,
    Fma,
}

impl SimdKind {
    /// (int op, float op) for <W x T> vector arithmetic. Float uses the
    /// `fast` flag — contraction to FMA requires it.
    fn op(self, is_float: bool) -> &'static str {
        match (self, is_float) {
            (SimdKind::Add, true) => "fadd fast",
            (SimdKind::Sub, true) => "fsub fast",
            (SimdKind::Mul, true) => "fmul fast",
            (SimdKind::Fma, true) => "fmul fast",
            (SimdKind::Add, false) => "add",
            (SimdKind::Sub, false) => "sub",
            (SimdKind::Mul, false) => "mul",
            (SimdKind::Fma, false) => "mul",
        }
    }
    /// The follow-up op for Fma (mul then add); None for pure ops.
    /// Float gets the `fast` pair; int gets plain add.
    fn followup(self, is_float: bool) -> Option<&'static str> {
        match (self, is_float) {
            (SimdKind::Fma, true) => Some("fadd fast"),
            (SimdKind::Fma, false) => Some("add"),
            _ => None,
        }
    }
}

/// Alignment for a SIMD element spelling (safe-element alignment —
/// vector loads use the ELEMENT alignment, never an over-alignment the
/// base pointer may not satisfy).
fn simd_elem_align(elem: &str) -> u64 {
    match elem {
        "float" => 4,
        "double" => 8,
        _ => 8,
    }
}

/// SIMD element shape from a pointee type — (llvm elem type, vector
/// width, is_float). Storage size drives the int shapes: the intrinsic
/// adds the values AS STORED (a 12-bit field in 2 bytes adds as i16 —
/// modular on the container, correct for the buffer-add use case).
/// The typechecker gates non-scalar pointees out before codegen.
fn simd_elem_shape(ty: &Type, backend: &LlvmBackend) -> (&'static str, usize, bool) {
    let fbits = backend.float_category_bits(ty);
    match fbits {
        Some(32) => return ("float", 4, true),
        Some(64) => return ("double", 2, true),
        _ => {}
    }
    match crate::backend::llvm::types::type_size(ty, backend.ctx.type_universe.as_ref()) {
        1 => ("i8", 16, false),
        2 => ("i16", 8, false),
        4 => ("i32", 8, false),
        _ => ("i64", 4, false),
    }
}

/// Materialize a Ptr from an argument — the Briev pointer ABI is
/// uniformly boxed i64 handles (`&` ptrtoints, Malloc# boxes, and
/// `as Ptr<T>` retypes without changing the SSA value), so the base is
/// ALWAYS re-materialized via inttoptr. The atomics' convention.
fn simd_ptr_arg(
    backend: &mut LlvmBackend,
    out: &mut String,
    arg: &Expr,
    indent: &str,
) -> (String, Type) {
    let reg = backend.emit_expr(out, arg, indent);
    let ptr = backend.fun.gen_reg();
    backend.inttoptr_word(out, indent, &ptr, &reg.name);
    (ptr, reg.ty.clone())
}

/// One vector chunk at element offset `idx_reg`: loads → compute →
/// store (that order is what makes overlapping dst/a/b safe).
#[allow(clippy::too_many_arguments)]
fn simd_vec_chunk(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    kind: SimdKind,
    elem: &str,
    is_float: bool,
    dst: &str,
    srcs: &[String],
    idx_reg: &str,
) {
    let width = if elem == "double" { 2 } else { 4 };
    let vec_ty = format!("<{} x {}>", width, elem);
    let align = simd_elem_align(elem);
    let dst_gep = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = getelementptr {}, ptr {}, i64 {}",
        indent, dst_gep, elem, dst, idx_reg
    )
    .ok();
    let mut vecs: Vec<String> = Vec::with_capacity(srcs.len());
    for src in srcs {
        let g = backend.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr {}, ptr {}, i64 {}",
            indent, g, elem, src, idx_reg
        )
        .ok();
        let l = backend.fun.gen_reg();
        writeln!(
            out,
            "{}{} = load {}, ptr {}, align {}",
            indent, l, vec_ty, g, align
        )
        .ok();
        vecs.push(l);
    }
    let acc = match kind.followup(is_float) {
        Some(follow) => {
            let m = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = {} {} {}, {}",
                indent,
                m,
                kind.op(is_float),
                vec_ty,
                vecs[0],
                vecs[1]
            )
            .ok();
            let a = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = {} {} {}, {}",
                indent, a, follow, vec_ty, m, vecs[2]
            )
            .ok();
            a
        }
        None => {
            let r = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = {} {} {}, {}",
                indent,
                r,
                kind.op(is_float),
                vec_ty,
                vecs[0],
                vecs[1]
            )
            .ok();
            r
        }
    };
    writeln!(
        out,
        "{}store {} {}, ptr {}, align {}",
        indent, vec_ty, acc, dst_gep, align
    )
    .ok();
}

/// One scalar element at element offset `idx_reg` (the tail path).
fn simd_scalar_element(
    backend: &mut LlvmBackend,
    out: &mut String,
    indent: &str,
    kind: SimdKind,
    elem: &str,
    is_float: bool,
    dst: &str,
    srcs: &[String],
    idx_reg: &str,
) {
    let align = simd_elem_align(elem);
    let dst_gep = backend.fun.gen_reg();
    writeln!(
        out,
        "{}{} = getelementptr {}, ptr {}, i64 {}",
        indent, dst_gep, elem, dst, idx_reg
    )
    .ok();
    let mut loads: Vec<String> = Vec::with_capacity(srcs.len());
    for src in srcs {
        let g = backend.fun.gen_reg();
        writeln!(
            out,
            "{}{} = getelementptr {}, ptr {}, i64 {}",
            indent, g, elem, src, idx_reg
        )
        .ok();
        let l = backend.fun.gen_reg();
        writeln!(
            out,
            "{}{} = load {}, ptr {}, align {}",
            indent, l, elem, g, align
        )
        .ok();
        loads.push(l);
    }
    let acc = match kind.followup(is_float) {
        Some(follow) => {
            let m = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = {} {} {}, {}",
                indent,
                m,
                kind.op(is_float),
                elem,
                loads[0],
                loads[1]
            )
            .ok();
            let a = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = {} {} {}, {}",
                indent, a, follow, elem, m, loads[2]
            )
            .ok();
            a
        }
        None => {
            let r = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = {} {} {}, {}",
                indent,
                r,
                kind.op(is_float),
                elem,
                loads[0],
                loads[1]
            )
            .ok();
            r
        }
    };
    writeln!(
        out,
        "{}store {} {}, ptr {}, align {}",
        indent, elem, acc, dst_gep, align
    )
    .ok();
}

/// 2026-09-06: the portable SIMD binary/FMA family. Shape:
/// `SimdAdd#(dst, a, b, count)` / `SimdFma#(dst, a, b, c, count)` —
/// `dst[i] = a[i] op b[i] (+ c[i])` for i in 0..count. Constant counts
/// emit straight-line vector chunks + inline scalar tail; runtime
/// counts emit counted chunk + tail loops with alloca induction
/// variables. All pointers may alias.
fn emit_simd_binary(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
    kind: SimdKind,
) -> BTypedRegister {
    let (dst_reg, dst_ty) = simd_ptr_arg(backend, out, &args[0], indent);
    let (a_reg, _) = simd_ptr_arg(backend, out, &args[1], indent);
    let (b_reg, _) = simd_ptr_arg(backend, out, &args[2], indent);
    let is_fma = matches!(kind, SimdKind::Fma);
    let (c_reg, srcs): (String, Vec<String>) = if is_fma {
        let (c, _) = simd_ptr_arg(backend, out, &args[3], indent);
        (c.clone(), vec![a_reg, b_reg, c])
    } else {
        (String::new(), vec![a_reg, b_reg])
    };
    let count_idx = if is_fma { 4 } else { 3 };
    let count_const = args.get(count_idx).and_then(|a| {
        if let Expr::Decimal(n) = a {
            Some(*n as usize)
        } else {
            None
        }
    });

    // Element shape from the DESTINATION pointee (results flow into dst).
    let pointee = match &dst_ty {
        Type::Ptr(i) => (**i).clone(),
        _ => Type::int(),
    };
    let (elem, width, is_float) = simd_elem_shape(&pointee, backend);

    match count_const {
        Some(n) => {
            // Constant count: straight-line chunks + inline scalar tail.
            let chunks = n / width;
            let rem = n % width;
            for c in 0..chunks {
                let idx = backend.fun.gen_reg();
                writeln!(out, "{}{} = add i64 0, {}", indent, idx, c * width).ok();
                simd_vec_chunk(
                    backend, out, indent, kind, elem, is_float, &dst_reg, &srcs, &idx,
                );
            }
            for e in (chunks * width)..n {
                let idx = backend.fun.gen_reg();
                writeln!(out, "{}{} = add i64 0, {}", indent, idx, e).ok();
                simd_scalar_element(
                    backend, out, indent, kind, elem, is_float, &dst_reg, &srcs, &idx,
                );
            }
        }
        None => {
            // Runtime count: counted chunk loop + scalar tail loop, with
            // alloca induction variables (SROA promotes them at -O3).
            let count_reg = emit_arg(backend, out, &args[count_idx], indent);
            let i_slot = backend.fun.gen_reg();
            writeln!(out, "{}{} = alloca i64, align 8", indent, i_slot).ok();
            writeln!(out, "{}store i64 0, ptr {}", indent, i_slot).ok();
            // Label names: one counter slice per intrinsic call site
            // (the emit_alloc_tri uniqueness pattern — no gen_label API).
            let uid = backend.fun.txn_counter;
            backend.fun.txn_counter += 1;
            let hdr = format!("simd_vec_{}", uid);
            let body = format!("simd_body_{}", uid);
            let tail = format!("simd_tail_{}", uid);
            writeln!(out, "{}br label %{}", indent, hdr).ok();
            writeln!(out, "{}:", hdr).ok();
            let i = backend.fun.gen_reg();
            writeln!(out, "{}{} = load i64, ptr {}", indent, i, i_slot).ok();
            let limit = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = sub i64 {}, {}",
                indent, limit, count_reg, width
            )
            .ok();
            let cond = backend.fun.gen_reg();
            writeln!(out, "{}{} = icmp sle i64 {}, {}", indent, cond, i, limit).ok();
            writeln!(
                out,
                "{}br i1 {}, label %{}, label %{}",
                indent, cond, body, tail
            )
            .ok();
            writeln!(out, "{}:", body).ok();
            simd_vec_chunk(
                backend, out, indent, kind, elem, is_float, &dst_reg, &srcs, &i,
            );
            let i_next = backend.fun.gen_reg();
            writeln!(out, "{}{} = add i64 {}, {}", indent, i_next, i, width).ok();
            writeln!(out, "{}store i64 {}, ptr {}", indent, i_next, i_slot).ok();
            writeln!(out, "{}br label %{}", indent, hdr).ok();
            // Scalar tail: from the first index without a full chunk.
            writeln!(out, "{}:", tail).ok();
            let j_slot = backend.fun.gen_reg();
            writeln!(out, "{}{} = alloca i64, align 8", indent, j_slot).ok();
            writeln!(out, "{}store i64 {}, ptr {}", indent, i, j_slot).ok();
            let thdr = format!("simd_scal_{}", uid);
            let tbody = format!("simd_scal_body_{}", uid);
            let end = format!("simd_end_{}", uid);
            writeln!(out, "{}br label %{}", indent, thdr).ok();
            writeln!(out, "{}:", thdr).ok();
            let j = backend.fun.gen_reg();
            writeln!(out, "{}{} = load i64, ptr {}", indent, j, j_slot).ok();
            let cond2 = backend.fun.gen_reg();
            writeln!(
                out,
                "{}{} = icmp slt i64 {}, {}",
                indent, cond2, j, count_reg
            )
            .ok();
            writeln!(
                out,
                "{}br i1 {}, label %{}, label %{}",
                indent, cond2, tbody, end
            )
            .ok();
            writeln!(out, "{}:", tbody).ok();
            simd_scalar_element(
                backend, out, indent, kind, elem, is_float, &dst_reg, &srcs, &j,
            );
            let j_next = backend.fun.gen_reg();
            writeln!(out, "{}{} = add i64 {}, 1", indent, j_next, j).ok();
            writeln!(out, "{}store i64 {}, ptr {}", indent, j_next, j_slot).ok();
            writeln!(out, "{}br label %{}", indent, thdr).ok();
            writeln!(out, "{}:", end).ok();
        }
    }
    let _ = c_reg;
    BTypedRegister {
        name: v.to_string(),
        ty: Type::void(),
    }
}

fn emit_external_call(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    name: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let typed_regs: Vec<BTypedRegister> = args
        .iter()
        .map(|a| backend.emit_expr(out, a, indent))
        .collect();
    // 2026-07-25: External calls expect i64 arguments. Always pass as i64
    // to match the C ABI. The type checker may narrow to i8/i16/i32, but
    // the actual SSA value is already i64 from ptrtoint.
    let arg_strs: Vec<String> = typed_regs
        .iter()
        .map(|reg| format!("i64 {}", reg.name))
        .collect();
    let clean_name = name.trim_end_matches('#');
    writeln!(
        out,
        "{}{} = call i64 @{}({})",
        indent,
        v,
        clean_name,
        arg_strs.join(", ")
    )
    .ok();
    BTypedRegister {
        name: v.to_string(),
        ty: Type::int(),
    }
}

/// 2026-08-01 (audit): the generic `Print#` convenience intrinsic — dispatch
/// the emission by the argument's protocol category, resolved via the casting
/// graph's type_to_protocol (Cast. universe properties, never type names).
/// `String` → `print_str(ptr)`, `Char` → `put_char`, `Bool` →
/// `print_bool` (true/false — an explicit cast to Int is what yields 1/0),
/// `Float` → `print_float`/`__print_float64`, else `print_int`.
///
/// A boxed Bool/Char param is registered as `Type::int()` in SSA (its reg is
/// the boxed i64), so the category must come from the DECLARED type
/// (`let_original_types`) for identifier args — that is what carries the
/// `Bool`/`Char` protocol. Boxed scalar regs are already i64 and are passed
/// directly; native regs (i8 Bool, i32 Char) are widened to the i64 ABI.
/// The declared ABI return type of a print-family callee.
///
/// 2026-11-24 (BUGS.md wasm32 width class): these call sites hardcoded
/// `call i64 @sym`, but the callee is a Briev `defn` from
/// `lib/std/cast_lanes.bv` whose contract is `-> Int` — emitted as the TARGET
/// word (`define i32 @print_str` on wasm32). The call therefore disagreed with
/// its own callee, and every consumer of the result saw an i64 register typed
/// `Int` (i32 on wasm32) and emitted an invalid `sext i32 %v to i64`. Derive the
/// return type from the callee's declared signature; an unknown symbol keeps the
/// previous i64 (the runtime C symbols return i64 on every target).
fn print_call_ret_ty(backend: &LlvmBackend, sym: &str) -> String {
    backend
        .ctx
        .defn_return_types
        .get(sym)
        .and_then(|types| types.first())
        .map(|ty| backend.llvm_type(ty))
        .filter(|llvm_ty| llvm_ty != "void")
        .unwrap_or_else(|| "i64".to_string())
}

fn emit_intrinsic_print(
    backend: &mut LlvmBackend,
    out: &mut String,
    v: &str,
    args: &[Expr],
    indent: &str,
) -> BTypedRegister {
    let a = backend.emit_expr(out, &args[0], indent);
    let dispatch_ty = match &args[0] {
        Expr::Identifier(name) => backend
            .fun
            .let_original_types
            .get(name)
            .cloned()
            .unwrap_or_else(|| a.ty.clone()),
        _ => a.ty.clone(),
    };
    let (category, _variant) = match backend.ctx.type_universe.as_ref() {
        Some(u) => backend
            .ctx
            .casting_graph
            .as_ref()
            .map(|g| g.type_to_protocol(u, &dispatch_ty))
            .unwrap_or_else(|| ("Bit".to_string(), String::new())),
        None => ("Bit".to_string(), String::new()),
    };
    match category.as_str() {
        "String" => {
            // A Briev String value IS the ptr to a length-prefixed
            // [len][bytes] buffer; print_str takes that pointer.
            let sym = print_symbol(backend, "print_str", "frgn__print_str", "__print_str");
            let pre = defn_call_prefix(backend, &sym, out, indent);
            let ret_ty = print_call_ret_ty(backend, &sym);
            writeln!(
                out,
                "{}{} = call {ret_ty} @{}({}ptr {})",
                indent, v, sym, pre, a.name
            )
            .ok();
        }
        "Char" => {
            if backend.fun.boxed_scalar_regs.contains(&a.name) {
                // A boxed Char param is already i64 — pass directly.
                let sym = print_symbol(backend, "put_char", "frgn__print_char", "__print_char");
                let pre = defn_call_prefix(backend, &sym, out, indent);
                let ret_ty = print_call_ret_ty(backend, &sym);
                writeln!(
                    out,
                    "{}{} = call {ret_ty} @{}({}i64 {})",
                    indent, v, sym, pre, a.name
                )
                .ok();
            } else {
                // Native Char regs are i32 (literal/let/field/cast) —
                // widen to the i64 ABI before the call.
                let wide = backend.fun.gen_reg();
                writeln!(out, "{}{} = zext i32 {} to i64", indent, wide, a.name).ok();
                let sym = print_symbol(backend, "put_char", "frgn__print_char", "__print_char");
                let pre = defn_call_prefix(backend, &sym, out, indent);
                let ret_ty = print_call_ret_ty(backend, &sym);
                writeln!(
                    out,
                    "{}{} = call {ret_ty} @{}({}i64 {})",
                    indent, v, sym, pre, wide
                )
                .ok();
            }
        }
        "Bool" => {
            if backend.fun.boxed_scalar_regs.contains(&a.name) {
                // A boxed Bool param is already i64 0/1 — pass directly.
                let sym = print_symbol(backend, "print_bool", "frgn__print_bool", "__print_bool");
                let pre = defn_call_prefix(backend, &sym, out, indent);
                let ret_ty = print_call_ret_ty(backend, &sym);
                writeln!(
                    out,
                    "{}{} = call {ret_ty} @{}({}i64 {})",
                    indent, v, sym, pre, a.name
                )
                .ok();
            } else {
                // Bool regs are i8 (Expr::Bool emits `add i8 0, 1/0`);
                // widen to the i64 ABI before the call.
                let wide = backend.fun.gen_reg();
                writeln!(out, "{}{} = zext i8 {} to i64", indent, wide, a.name).ok();
                let sym = print_symbol(backend, "print_bool", "frgn__print_bool", "__print_bool");
                let pre = defn_call_prefix(backend, &sym, out, indent);
                let ret_ty = print_call_ret_ty(backend, &sym);
                writeln!(
                    out,
                    "{}{} = call {ret_ty} @{}({}i64 {})",
                    indent, v, sym, pre, wide
                )
                .ok();
            }
        }
        "Float" => {
            // A boxed Float param (i64 handle boxed at defn entry) must be
            // unboxed through the float cache before the call (the
            // 2026-08-01 C3 fix).
            let unboxed = backend
                .fun
                .reg_float_cache
                .get(&a.name)
                .cloned()
                .unwrap_or_else(|| a.name.clone());
            let (arg_llvm, helper, briev_name, fallback_c) = if a.ty == Type::float64() {
                // Float64 has no pure-Briev helper yet (C-backed, ffi/io.bv) —
                // print_symbol finds no `print_float64` defn and falls back.
                (
                    "double",
                    "print_float64",
                    "frgn__print_float64",
                    "__print_float64",
                )
            } else {
                ("float", "print_float", "frgn__print_float", "__print_float")
            };
            // 2026-11-26: the print ABI takes `float`/`double`; a Float16
            // register must be widened (fpext half → float) or the call emits
            // `@print_float(float %halfreg)` — invalid IR (BUGS.md).
            let print_reg = if backend.llvm_type(&a.ty) == "half" {
                let wide = backend.fun.gen_reg();
                writeln!(out, "{}{} = fpext half {} to float", indent, wide, unboxed).ok();
                wide
            } else {
                unboxed
            };
            let sym = print_symbol(backend, helper, briev_name, fallback_c);
            let pre = defn_call_prefix(backend, &sym, out, indent);
            let ret_ty = print_call_ret_ty(backend, &sym);
            writeln!(
                out,
                "{}{} = call {ret_ty} @{}({}{} {})",
                indent, v, sym, pre, arg_llvm, print_reg
            )
            .ok();
        }
        _ => {
            let llvm_ty = backend.llvm_type(&a.ty);
            let sym = print_symbol(backend, "print_int", "frgn__print_int", "__print_int");
            let pre = defn_call_prefix(backend, &sym, out, indent);
            let ret_ty = print_call_ret_ty(backend, &sym);
            writeln!(
                out,
                "{}{} = call {ret_ty} @{}({}{} {})",
                indent, v, sym, pre, llvm_ty, a.name
            )
            .ok();
        }
    }
    BTypedRegister {
        name: v.to_string(),
        ty: Type::int(),
    }
}

/// 2026-09-08 (anti-pattern audit): resolve the C linker symbol for a print
/// runtime function through the frgn_map (declared by lib/std/ffi/io.bv as
/// `frgn frgn__print_int ... : __print_int`). Previously the C symbol was
/// hardcoded here — three copies of the same name across intrinsics.rs,
/// loop_engine/analysis.rs, and emit_stmt.rs. The `--no-stdlib` fallback is
/// the C symbol itself (keeps the intrinsic working without stdlib, per the
/// intrinsics-vs-stdlib rule). `__print_str` is the backend-declared B0
/// exception: its stdlib frgn was removed (dead + broken), so the lookup
/// always falls back for String.

/// 2026-09-09 (Family A/B, briev-native runtime): when the callee symbol is
/// a pure-Briev defn (present in defn_params), the call must pass the
/// enclosing function's %state as the hidden first parameter — every Briev
/// definition is emitted with the state pointer (emit_definition,
/// needs_state) and Briev-level call sites pass it (emit_user_call). The C
/// symbols take no state. Returns the prefix for the argument list.
fn defn_state_prefix(backend: &LlvmBackend, sym: &str) -> &'static str {
    if backend.ctx.defn_takes_state(sym) {
        "ptr %state, "
    } else {
        ""
    }
}

/// 2026-10-21 (plain-context experiment): hidden state + plain prefixes for a
/// print-family call. Emits the `%plain` pointer load when the caller has no
/// plain parameter (txns/cold bodies).
fn defn_call_prefix(
    backend: &mut LlvmBackend,
    sym: &str,
    out: &mut String,
    indent: &str,
) -> String {
    let mut prefix = String::new();
    if backend.ctx.defn_takes_state(sym) {
        prefix.push_str("ptr %state, ");
    }
    if backend.plain_context_active() && backend.ctx.defn_takes_plain(sym) {
        let p = backend.emit_plain_ptr_value(out, indent);
        prefix.push_str(&format!("ptr {}, ", p));
    }
    prefix
}

fn frgn_symbol(backend: &LlvmBackend, briev_name: &str, fallback_c: &str) -> String {
    backend
        .ctx
        .frgn_map
        .get(briev_name)
        .map(|sig| sig.name.clone())
        .unwrap_or_else(|| fallback_c.to_string())
}

/// 2026-10-15 (core-usable purge): a print-family call resolves to the
/// pure-Briev helper's PLAIN name when its defn is in the unit (the helper
/// then owns the symbol and takes %state — `defn_state_prefix` keys off the
/// same set, so name and state stay coherent), else to the frgn_map/C
/// fallback — the `--no-stdlib` C symbol (`__print_float64` is C-backed in
/// every mode; ffi/io.bv).
/// Undo: call `frgn_symbol(briev_name, fallback_c)` directly at the site.
fn print_symbol(backend: &LlvmBackend, helper: &str, briev_name: &str, fallback_c: &str) -> String {
    if backend.ctx.defn_params.contains_key(helper) {
        helper.to_string()
    } else {
        frgn_symbol(backend, briev_name, fallback_c)
    }
}

/// 2026-10-15 (core-usable purge, family 4): runtime-bridge call sites —
/// the pure-Briev defn's PLAIN name when present (it then owns the symbol
/// and the %state gate keys off the same set), else the C-fallback symbol
/// (the emit_toplevel/mod.rs declares — the __ ABI names, out of scope).
/// Undo: hardcode `fallback_c` at the site.
fn bridge_symbol(backend: &LlvmBackend, defn: &str, fallback_c: &str) -> String {
    if backend.ctx.defn_params.contains_key(defn) {
        defn.to_string()
    } else {
        fallback_c.to_string()
    }
}

#[cfg(test)]
mod syscall_table_tests {
    use super::*;

    /// 2026-11-20 (wave-5 W5-1): aarch64 must resolve asm-generic numbers —
    /// before the shared table, aarch64 fell through to x86_64 (Read 0 vs
    /// 63, Socket 41 vs 198). x86_64 keeps its own numbers. riscv64 shares
    /// the asm-generic table with aarch64.
    #[test]
    fn aarch64_resolves_asm_generic_numbers() {
        assert_eq!(
            resolve_syscall_number("Read", "aarch64-unknown-linux-gnu"),
            Some(63)
        );
        assert_eq!(
            resolve_syscall_number("Write", "aarch64-unknown-linux-gnu"),
            Some(64)
        );
        assert_eq!(
            resolve_syscall_number("Socket", "aarch64-unknown-linux-gnu"),
            Some(198)
        );
        assert_eq!(
            resolve_syscall_number("NanoSleep", "aarch64-unknown-linux-gnu"),
            Some(101)
        );
        // riscv64 shares the table.
        assert_eq!(
            resolve_syscall_number("Read", "riscv64-unknown-linux-gnu"),
            Some(63)
        );
        // x86_64 keeps its own table.
        assert_eq!(
            resolve_syscall_number("Read", "x86_64-unknown-linux-gnu"),
            Some(0)
        );
        assert_eq!(
            resolve_syscall_number("Socket", "x86_64-unknown-linux-gnu"),
            Some(41)
        );
        // Unmapped operation: None (the caller emits an ordinary runtime value
        // arg, pairing with the @briev_syscall C fallback).
        assert_eq!(resolve_syscall_number("Read", "wasm32-unknown-wasi"), None);
        assert_eq!(quoted_syscall_op(b"Exit", "wasm32-unknown-wasi"), Some(231));
        assert_eq!(
            quoted_syscall_op(b"ExitGroup", "wasm32-unknown-wasi"),
            Some(231)
        );
    }

    /// 2026-12-09 (endprogram segfault): the stdlib spells syscalls by op name
    /// — `SysCall#("Exit", code, ...)` — because a raw number is correct only
    /// on the triple it was written for (231 is exit_group on x86_64, ioctl on
    /// aarch64). A quoted first argument arrives as `Expr::Quoted`, which the
    /// emitter used to ptrtoint into the syscall-number register: `endprogram`
    /// then executed a garbage syscall and segfaulted on every target. This
    /// pins the resolution that broke, per triple, for all three families the
    /// stdlib calls.
    #[test]
    fn quoted_op_name_resolves_per_triple() {
        // Exit: 60 on x86_64, 93 on the asm-generic table (aarch64/riscv64).
        assert_eq!(
            quoted_syscall_op(b"Exit", "x86_64-unknown-linux-gnu"),
            Some(60)
        );
        assert_eq!(
            quoted_syscall_op(b"Exit", "aarch64-unknown-linux-gnu"),
            Some(93)
        );
        assert_eq!(
            quoted_syscall_op(b"Exit", "riscv64-unknown-linux-gnu"),
            Some(93)
        );
        // The other quoted ops the stdlib reaches through the same door.
        assert_eq!(
            quoted_syscall_op(b"Write", "aarch64-unknown-linux-gnu"),
            Some(64)
        );
        assert_eq!(
            quoted_syscall_op(b"ClockGetTime", "riscv64-unknown-linux-gnu"),
            Some(113)
        );
    }

    /// A quoted first argument that is NOT an op name must keep ordinary value
    /// emission: a `SysCall#` wrapper threading a String parameter through is
    /// legal, and the resolution must not fabricate a number for it.
    #[test]
    fn quoted_non_op_name_is_not_resolved() {
        assert_eq!(
            quoted_syscall_op(b"syscall3", "x86_64-unknown-linux-gnu"),
            None
        );
        assert_eq!(
            quoted_syscall_op(b"", "x86_64-unknown-linux-gnu"),
            None,
            "an empty string is not an op name"
        );
        assert_eq!(
            quoted_syscall_op(&[0xff, 0xfe], "x86_64-unknown-linux-gnu"),
            None,
            "non-UTF8 bytes cannot name an op"
        );
    }

    /// 2026-12-09 (syscall-table-config): the four ops the stdlib needs that
    /// the old Rust `match` tables did not cover. Every expected value here is
    /// the header's own number — the first authoring of this table from
    /// `asm/unistd_64.h` corrected five inherited rows (asm-generic GetDents64
    /// 26->61, Wait4 261->260, GetSockName 205->204, Mlock 221->228, and x86_64
    /// GetPPid 40->110), so the pins below are header truth, not the old
    /// transcription.
    #[test]
    fn table_covers_new_stdlib_ops() {
        // GetSockName: 51 on x86_64, 204 on asm-generic.
        assert_eq!(
            resolve_syscall_number("GetSockName", "x86_64-unknown-linux-gnu"),
            Some(51)
        );
        assert_eq!(
            resolve_syscall_number("GetSockName", "aarch64-unknown-linux-gnu"),
            Some(204)
        );
        // ExecVe: 59 on x86_64, 221 on asm-generic.
        assert_eq!(
            resolve_syscall_number("ExecVe", "x86_64-unknown-linux-gnu"),
            Some(59)
        );
        assert_eq!(
            resolve_syscall_number("ExecVe", "riscv64-unknown-linux-gnu"),
            Some(221)
        );
        // Wait4: 61 on x86_64, 260 on asm-generic.
        assert_eq!(
            resolve_syscall_number("Wait4", "x86_64-unknown-linux-gnu"),
            Some(61)
        );
        assert_eq!(
            resolve_syscall_number("Wait4", "aarch64-unknown-linux-gnu"),
            Some(260)
        );
        // GetDents64: 217 on x86_64, 61 on asm-generic.
        assert_eq!(
            resolve_syscall_number("GetDents64", "x86_64-unknown-linux-gnu"),
            Some(217)
        );
        assert_eq!(
            resolve_syscall_number("GetDents64", "riscv64-unknown-linux-gnu"),
            Some(61)
        );
        // ExitGroup: 231 on x86_64, 94 on asm-generic (asm-generic DOES have
        // exit_group — it was 26 rows into the table, not a synonym for exit).
        assert_eq!(
            resolve_syscall_number("ExitGroup", "x86_64-unknown-linux-gnu"),
            Some(231)
        );
        assert_eq!(
            resolve_syscall_number("ExitGroup", "aarch64-unknown-linux-gnu"),
            Some(94)
        );
    }

    /// 2026-12-09 (syscall-table-config): an op name that is NOT in the
    /// table for the target resolves to `None` — the caller (emit_syscall)
    /// falls through to ordinary value emission (a raw number or a String-
    /// valued wrapper parameter). This is the pre-config behaviour preserved
    /// for non-portable spellings; the diagnostic "add it to
    /// config/syscall-table.toml" is the fix the user sees when a portable
    /// spelling is missing from the table.
    #[test]
    fn unknown_op_is_none() {
        // Not in the table at all.
        assert_eq!(
            resolve_syscall_number("NotAnOp", "x86_64-unknown-linux-gnu"),
            None
        );
        // In the x86_64 table but not the asm-generic table (MkNod, SemGet).
        assert_eq!(
            resolve_syscall_number("MkNod", "aarch64-unknown-linux-gnu"),
            None
        );
        assert_eq!(
            resolve_syscall_number("Open", "aarch64-unknown-linux-gnu"),
            None,
            "asm-generic has no `open` — the portable spelling is Openat"
        );
        assert_eq!(
            resolve_syscall_number("Openat", "aarch64-unknown-linux-gnu"),
            Some(56)
        );
        // The wasm host has no Read operation.
        assert_eq!(
            resolve_syscall_number("Read", "wasm32-unknown-unknown"),
            None
        );
    }
}

#[cfg(test)]
mod raw_clobber_tests {
    use super::*;

    fn quoted(text: &str) -> Expr {
        Expr::Quoted(text.as_bytes().to_vec())
    }

    /// 2026-12-06 (plan B4 / INV-21): without a declaration the operands begin
    /// immediately — the pre-existing raw form keeps working unchanged.
    #[test]
    fn absent_declaration_keeps_the_old_operand_position() {
        assert_eq!(raw_clobber_decl(None), (2, Vec::new()));
        assert_eq!(
            raw_clobber_decl(Some(&quoted("mov $1, $0"))),
            (2, Vec::new()),
            "a template is not a clobber declaration"
        );
    }

    /// A declared list is parsed, decorated and shifts the operands by one.
    #[test]
    fn declared_clobbers_are_parsed_and_shift_the_operands() {
        let (start, clobbers) = raw_clobber_decl(Some(&quoted("clobbers:rax, ~{rdx}")));
        assert_eq!(start, 3);
        assert_eq!(clobbers, vec!["rax".to_string(), "rdx".to_string()]);
    }

    // 2026-12-07 (BUGS #3): the grammar check moved to the typechecker, so
    // these two tests pin the SHARED grammar (`BadRegisters::parse_clobber_list`)
    // directly — the emitter's own panic is unreachable for programs that
    // typechecked, so asserting on its message would test nothing.
    /// A malformed entry is rejected with the spelling rule named.
    #[test]
    fn malformed_clobber_is_rejected_by_the_shared_grammar() {
        let err =
            crate::backend::bad::registry::BadRegisters::parse_clobber_list("%rax").unwrap_err();
        assert!(err.contains("is not a register name"), "got: {err}");
    }

    /// An empty list declares nothing, which would look like a promise and
    /// behave like none.
    #[test]
    fn empty_clobber_list_is_rejected_by_the_shared_grammar() {
        let err = crate::backend::bad::registry::BadRegisters::parse_clobber_list("").unwrap_err();
        assert!(err.contains("declares nothing"), "got: {err}");
    }
}
