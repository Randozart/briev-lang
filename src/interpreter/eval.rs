// ── Expression Evaluation ──────────────────────────────────────────────
// 2026-07-12: Phase 3.1 — Flat dispatch, one arm per Expr variant.
// Call with # suffix dispatches to execute_intrinsic().
// Each complex arm is extracted into a named helper for flat code.

use crate::ast::*;
use crate::errors::RuntimeError;
use crate::interpreter::{
    Atom, Value, VirtualHeap, bool_to_bits, charge_fuel, emit_output_bytes, emit_output_text,
    enter_call, execute_intrinsic, f16_bits_to_f32, f32_to_f16_bits, f64_to_bits, i64_to_bits,
    round_f64_to_f16, zero_bits,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// 2026-08-06 (fix): the interpreter's scoped bindings + the function registry,
/// bundled so eval helpers stay under the Praetor 6-param gate now that
/// user-function dispatch (root-cause fix) threads the registry through.
pub struct EvalScope<'a> {
    pub bindings: &'a mut HashMap<String, Value>,
    pub functions: &'a HashMap<String, crate::interpreter::FunctionDef>,
}

/// 2026-12-23: unsuffixed float literals default to binary32. A direct
/// literal in a declared wider float context is encoded at that width in one
/// step; compound expressions keep their own operand width (mirroring
/// `prime_float_literal_width` and `emit_float_literal_at` in LLVM codegen).
fn float_literal_value(value: f64, expected_float_width: Option<u32>) -> Value {
    match expected_float_width {
        Some(16) => Value::Atom(Atom::Float16(round_f64_to_f16(value))),
        Some(32) | None => Value::float32(value as f32),
        _ => Value::float(value),
    }
}

/// The one shape that may consume an enclosing declared float width: a direct
/// float literal or its negation. A cast target and a `let`/parameter/return
/// annotation use this same predicate so a compound expression is never
/// accidentally narrowed or widened as a whole.
fn is_direct_float_literal(expr: &Expr) -> bool {
    match expr {
        Expr::Float(_) => true,
        Expr::UnaryOp(UnaryOpKind::Neg, inner) => matches!(inner.as_ref(), Expr::Float(_)),
        _ => false,
    }
}

/// Evaluate an expression to a Value.
/// Flat dispatch: one match arm per Expr variant.
pub fn eval_expr(
    expr: &Expr,
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    eval_expr_with_width(expr, None, heap, bindings, functions)
}

/// Evaluate an expression with an optional declared float width that applies
/// ONLY to a direct float literal leaf (see `is_direct_float_literal`).
pub(super) fn eval_expr_with_width(
    expr: &Expr,
    expected_float_width: Option<u32>,
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    charge_fuel()?;
    let mut value = match expr {
        // ── Literals ────────────────────────────────────────────
        Expr::Decimal(n) => Ok(i64_to_bits(*n)),
        Expr::TaggedLiteral(n, _) => Ok(i64_to_bits(*n)),
        Expr::Float(f) => Ok(float_literal_value(*f, expected_float_width)),
        // 2026-08-01 (audit): first-class Bool/Char values — the codegen
        // dispatches Print# by protocol category, so the interpreter must carry
        // char/bool-ness to print characters / true-false. as_i64/as_f64
        // promote both (C-style), so arithmetic/comparisons are unchanged.
        Expr::Bool(b) => Ok(Value::Atom(Atom::Bool(*b))),
        Expr::BeginProgram => Ok(Value::Atom(Atom::Bool(true))),
        Expr::Char(c) => Ok(Value::Atom(Atom::Char(*c))),
        Expr::TaggedQuotedLiteral(bytes, tag) if tag == "b" => Ok(Value::bits(bytes.clone())),
        Expr::Quoted(bytes) | Expr::TaggedQuotedLiteral(bytes, _) => Ok(Value::Bits(
            super::InlineBytes::new(bytes.clone(), super::ByteOrigin::Literal),
        )),
        // 2026-09-28 (E3): the `[*]` selector is an electronics-only leaf,
        // eagerly expanded in analysis — never an interpreter value.
        Expr::Wildcard => Err(RuntimeError::TypeError {
            expected: "an evaluable expression".into(),
            found: "the `[*]` wildcard selector (electronics-only)".into(),
        }),

        // ── References ──────────────────────────────────────────
        Expr::Identifier(name) => read_identifier(name, bindings, functions),

        // ── Calls ───────────────────────────────────────────────
        Expr::Call(name, args, _) => {
            // 2026-10-01 (plan 2026-10-01-atomic-element-rmw.md): the
            // element-addressed atomic family mutates the BINDING in
            // place — reference semantics (the generic by-value call
            // path would mutate a clone and silently drop the effect;
            // this is the same store the element-assign path mutates).
            if name.starts_with("Atomic") && name.ends_with("At#") {
                return eval_atomic_at(name, args, heap, bindings);
            }
            eval_call(name, args, heap, bindings, functions)
        }

        // ── Binary operators ─────────────────────────────────────
        Expr::BinaryOp(kind, lhs, rhs) => eval_binary_op(
            kind,
            lhs,
            rhs,
            heap,
            &mut EvalScope {
                bindings: &mut *bindings,
                functions: functions,
            },
        ),

        // ── Unary operators ──────────────────────────────────────
        Expr::UnaryOp(kind, expr) => {
            eval_unary_op(kind, expr, expected_float_width, heap, bindings, functions)
        }

        // ── Block ────────────────────────────────────────────────
        Expr::Block(stmts) => eval_scoped_block(stmts, heap, bindings, functions),

        // ── If ───────────────────────────────────────────────────
        Expr::If(cond, then, else_) => eval_if(
            cond,
            then,
            else_,
            heap,
            &mut EvalScope {
                bindings: &mut *bindings,
                functions: functions,
            },
        ),

        // ── Tuple ────────────────────────────────────────────────
        Expr::Tuple(exprs) => {
            let values: Result<Vec<Value>, _> = exprs
                .iter()
                .map(|e| eval_expr(e, heap, bindings, functions))
                .collect();
            Ok(Value::product(values?))
        }

        // ── List ─────────────────────────────────────────────────
        Expr::List(exprs) => {
            let values: Result<Vec<Value>, _> = exprs
                .iter()
                .map(|e| eval_expr(e, heap, bindings, functions))
                .collect();
            Ok(Value::product(values?))
        }

        // ── Field access ─────────────────────────────────────────
        Expr::Field(obj, name) => eval_field(obj, name, heap, bindings, functions),

        // ── Index ────────────────────────────────────────────────
        Expr::Index(obj, index) => eval_index(obj, index, heap, bindings, functions),

        // ── Cast ─────────────────────────────────────────────────
        // 2026-08-01 (audit): the codegen emits a real conversion when the
        // protocol category changes (Bool→Int yields 1/0, Char→Int the code
        // point, Int→Char builds a character), so the interpreter must convert
        // the VALUE, not just reinterpret bits — otherwise `Print#((b as Int))`
        // would print "true" here but "1" in the backend. The target category
        // is resolved through the casting graph (Cast. universe properties,
        // the same source as codegen) — never by type name. Custom types
        // resolve to "Bit" (identity reinterpretation, matching codegen's
        // fallback).
        Expr::Cast(expr, ty) => {
            let cast_width = is_direct_float_literal(expr)
                .then(|| declared_float_bits(ty))
                .flatten()
                .and_then(|b| u32::try_from(b).ok());
            let v = eval_expr_with_width(expr, cast_width, heap, bindings, functions)?;
            // 2026-08-13 (pack): `x as Bits<N>` is a width assertion — the
            // category fallback below was identity for sub-byte widths
            // (`16 as Bits<4>` held 16). Truncate an integer source to exactly
            // N bits, mirroring the backend's cast path (trunc i{N}).
            if let Some(bits) = crate::type_universe::bits_width(ty) {
                return Ok(eval_bits_cast(v, bits));
            }
            let category = target_protocol_category(ty);
            let cast_result = match category.as_str() {
                // Raw-word doors expose the String header. Ptr spellings keep
                // the scalar path below so ordinary pointer arithmetic works.
                "Blob" | "Data"
                    if category == "Blob" || matches!(ty, Type::Custom(n) if n == "Data") =>
                {
                    match &v {
                        Value::Bits(bytes) => Ok(Value::Data(heap.string_address(bytes))),
                        // 2026-11-19 (issue #137): a binary32-stored float's
                        // raw word IS the binary32 bit pattern, zero-extended to
                        // the i64 carrier (the native store-f32/load-i64 ABI);
                        // binary64 keeps its full pattern.
                        Value::Atom(Atom::Float32(f)) => Ok(Value::Data(f.to_bits() as u64)),
                        Value::Atom(Atom::Float16(f)) => {
                            Ok(Value::Data(f32_to_f16_bits(*f) as u64))
                        }
                        Value::Atom(Atom::Float(number)) => Ok(Value::Data(number.to_bits())),
                        Value::Atom(_) => Ok(Value::Data(v.as_i64().unwrap_or(0) as u64)),
                        _ => Ok(v),
                    }
                }
                "Data"
                    if matches!(ty, Type::Applied(base, _) if base == "Ptr")
                        || matches!(ty, Type::Ptr(_) | Type::PtrConst(_)) =>
                {
                    Ok(v)
                }
                "Int" | "UInt" => match v {
                    // 2026-11-29: the String door parses decimal text through
                    // the active prelude, including prefixes and signs. Raw
                    // Data addresses retain their independent word door below.
                    Value::Bits(_) => {
                        let lane = if category == "UInt" {
                            "str_to_uint"
                        } else {
                            "str_to_int"
                        };
                        call_user_fn(heap, bindings, functions, lane, vec![v.clone()])
                            .unwrap_or(Ok(v))
                    }
                    Value::Data(bits) => Ok(Value::int(bits as i64)),
                    Value::Atom(Atom::Bool(b)) => Ok(Value::Atom(Atom::Int(if b { 1 } else { 0 }))),
                    Value::Atom(Atom::Char(c)) => Ok(Value::Atom(Atom::Int(c as i64))),
                    // 2026-11-10 (fuzz finding): `f as Int` must TRUNCATE a
                    // Float (LLVM fptosi), not fall through to identity — the
                    // backend converts, so the reference must too (Rule 5).
                    Value::Atom(Atom::Float32(f)) => Ok(Value::int(f as i64)),
                    Value::Atom(Atom::Float16(f)) => Ok(Value::int(f as i64)),
                    Value::Atom(Atom::Float(f)) => Ok(Value::Atom(Atom::Int(f as i64))),
                    _ => Ok(v),
                },
                "Float" => match v {
                    // 2026-11-22 (issues #153/#155): the String→Float door. The
                    // interpreter kept this as IDENTITY, so `"1.25" as Float64`
                    // stayed a String value and every comparison against a
                    // number was false — the reference engine could not even
                    // express the binary64 seam its codegen implements. Parse
                    // with strtod's contract (leading whitespace and sign, then
                    // digits/dot/exponent; the number ends at the first other
                    // byte) at f64 precision: the interpreter's Float is
                    // already binary64, so no narrowing happens here.
                    Value::Bits(bytes) => Ok(Value::float(parse_float_prefix(
                        &String::from_utf8_lossy(&bytes),
                    ))),
                    Value::Data(bits) => Ok(reinterpret_float_word(bits, ty)),
                    Value::Atom(Atom::Bool(b)) => {
                        Ok(Value::Atom(Atom::Float(if b { 1.0 } else { 0.0 })))
                    }
                    Value::Atom(Atom::Char(c)) => Ok(Value::Atom(Atom::Float(c as i64 as f64))),
                    // 2026-11-10 (fuzz finding): `n as Float` must CONVERT an
                    // Int (LLVM sitofp), not fall through to identity.
                    Value::Atom(Atom::Int(n)) => Ok(Value::Atom(Atom::Float(n as f64))),
                    _ => Ok(v),
                },
                "Char" => match v {
                    Value::Data(bits) => {
                        Ok(Value::char(char::from_u32(bits as u32).unwrap_or('?')))
                    }
                    Value::Atom(Atom::Int(n)) => Ok(Value::Atom(Atom::Char(
                        char::from_u32(n as u32).unwrap_or('?'),
                    ))),
                    _ => Ok(v),
                },
                "Bool" => match v {
                    Value::Data(bits) => Ok(Value::bool(bits as u8 != 0)),
                    _ => Ok(v),
                },
                // 2026-10-20 (interpreter parity trio): the casting graph's
                // String-target lanes (src/casting/graph.rs) were unhandled —
                // a cast fell through to identity, so `65 as Char as String`
                // yielded the Char atom itself (`CharCount#` = 0), breaking
                // base64_encode and every lane consumer in the reference
                // engine. Two value categories:
                //   1. Data — the Blob→String door: the word addresses a
                //      `[len: i64][bytes]` buffer, copied into a String.
                //   2. a scalar source — dispatch the graph's ExtCall lane
                //      (char_to_str / int_to_str / float_to_str / bool_to_str).
                "String" => {
                    // 2026-11-19: named/returned Data must retain its category.
                    // Inspecting nested cast syntax lost that category through
                    // bindings and made int_to_str recursively format its own
                    // buffer address. Retire with typed interpreter execution.
                    if let Value::Data(bits) = v {
                        return Ok(door_string_from_addr(&Value::int(bits as i64), heap));
                    }
                    let lane = match &v {
                        Value::Atom(Atom::Char(_)) => "char_to_str",
                        Value::Atom(Atom::Int(_)) => "int_to_str",
                        Value::Atom(Atom::Float(_) | Atom::Float32(_) | Atom::Float16(_)) => {
                            "float_to_str"
                        }
                        Value::Atom(Atom::Bool(_)) => "bool_to_str",
                        // Already String-like (Value::Bits) — identity.
                        _ => return Ok(v),
                    };
                    match call_user_fn(heap, bindings, functions, lane, vec![v.clone()]) {
                        Some(res) => res,
                        // The lane function is not in this program (no stdlib
                        // cast lanes): keep the value rather than inventing a
                        // representation.
                        None => Ok(v),
                    }
                }
                _ => Ok(v),
            }?;
            // 2026-11-19 (issue #137): a Float32 cast target narrows the
            // produced value to binary32 storage — `(1.5 as Float32) as Data`
            // must round-trip the binary32 word, and a named binding of that
            // cast result keeps the width.
            Ok(coerce_declared_float_width(Some(ty), cast_result))
        }

        // ── IsType ───────────────────────────────────────────────
        Expr::IsType(expr, ty) => {
            let val = eval_expr(expr, heap, bindings, functions)?;
            crate::interpreter::casts::eval_is_type(&val, ty)
        }

        // ── Within ───────────────────────────────────────────────
        Expr::Within(expr, _scope) => eval_expr(expr, heap, bindings, functions),

        // ── Match ────────────────────────────────────────────────
        Expr::Match(scrutinee, arms) => eval_match(scrutinee, arms, heap, bindings, functions),

        // ── Lambda ───────────────────────────────────────────────
        // 2026-08-06 (Slice E): capture the current bindings as the closure
        // environment. Application binds params into a fresh env seeded from
        // this snapshot (see eval_call), so captures are by-value and
        // re-entrant.
        Expr::Lambda(params, body) => {
            let capture_names = closure_capture_names(body, params, functions);
            let mut env = HashMap::with_capacity(capture_names.len());
            for name in capture_names {
                if let Some(value) = bindings.get(&name) {
                    env.insert(name, value.clone());
                }
            }
            Ok(Value::Closure {
                params: Arc::new(params.clone()),
                body: Arc::new((**body).clone()),
                env: Arc::new(env),
            })
        }

        // ── Derivation block ─────────────────────────────────────
        // 2026-08-06 (Slice D): a derivation block is a meta-declaration, not
        // a runtime value; codegen emits `add 0, 0` (void) for it, so the
        // interpreter returns Void. Derivation example verification runs
        // through derive::verify_derivation_assertions, not this path.
        Expr::DerivationBlock(_) => Ok(Value::Void),

        // ── Struct literal ───────────────────────────────────────
        Expr::StructLiteral {
            type_name,
            fields,
            specs: _,
        } => {
            let mut names = Vec::with_capacity(fields.len());
            let values: Result<Vec<Value>, _> = fields
                .iter()
                .map(|(name, expr)| {
                    names.push(name.clone());
                    eval_expr(expr, heap, bindings, functions)
                })
                .collect();
            let values = values?;
            // 2026-10-20 (interpreter parity trio): an OBJ literal is an
            // INSTANCE, not an anonymous product. Struct literals previously
            // discarded `type_name`, so `g.put_u8(...)` on a GrowBuf value
            // fell through the Instance-only method dispatch to the UFCS
            // fallthrough and silently returned Void (equilibrium, no error).
            // Registered obj shapes (load_program) decide: an obj gets an
            // identity-bearing Instance; every other struct stays a Product.
            let is_obj = crate::interpreter::obj_shapes()
                .map(|shapes| shapes.contains_key(type_name))
                .unwrap_or(false);
            if is_obj {
                let mut map: HashMap<String, Value> = HashMap::new();
                for (n, v) in names.into_iter().zip(values.into_iter()) {
                    map.insert(n, v);
                }
                return Ok(Value::Instance {
                    type_name: type_name.clone(),
                    fields: std::rc::Rc::new(std::cell::RefCell::new(map)),
                });
            }
            Ok(Value::named_product(values, names))
        }

        // ── Dereference ──────────────────────────────────────────
        // 2026-07-18: Evaluate inner, expect Value::Ref(wrapped), return *wrapped.
        Expr::Deref(inner) => {
            let val = eval_expr(inner, heap, bindings, functions)?;
            match val {
                Value::Ref(wrapped) => Ok((*wrapped).clone()),
                pointer @ Value::Pointer { .. } => read_pointer(&pointer, 0),
                other => Ok(other),
            }
        }
        // ── Address-of ───────────────────────────────────────────
        // 2026-07-18: Wrap the inner value in Value::Ref to represent a pointer.
        Expr::Consume(inner) => eval_expr(inner, heap, bindings, functions),
        // 2026-08-09 (Phase 10): `await task` — the deterministic reference
        // scheduler runs a spawned task inline, so its handle already holds
        // the result; await reads it (the handle's consumption is enforced by
        // the ownership analysis).
        // 2026-08-23 (async Phase A2): await consumes a task handle. In the
        // eager model this was pass-through; now it triggers lazy execution
        // of the pending task's body via the task table.
        // 2026-08-23 (async Phase A3): await triggers round-robin scheduling.
        // 2026-08-26 (async Phase B): segments run through the shared
        // `run_task_segment` executor (CURRENT_TASK set/clear, TaskBlocked
        // translation). A blocked task drops out of the runnable pool until
        // a port fire re-marks it Ready; results are stored ONLY on
        // completion (the A3 code stored transiently every pass).
        Expr::Await(inner) => {
            let inner_val = eval_expr(inner, heap, bindings, functions)?;
            if let Value::Atom(Atom::Int(raw_id)) = &inner_val {
                if *raw_id >= 0 {
                    let target_id = *raw_id as u64;
                    if !crate::interpreter::task_is_done(target_id) {
                        'scheduler: loop {
                            if crate::interpreter::task_is_done(target_id) {
                                break;
                            }
                            let runnable = crate::interpreter::collect_runnable();
                            // Empty pool with the target unfinished = deadlock
                            // posture (every remaining task Waiting): return
                            // the handle (SPEC §12.2 — cooperative scheduler,
                            // no preemption, no hang).
                            if runnable.is_empty() {
                                break;
                            }
                            for (tid, fn_name, arg_vals, segments, current) in &runnable {
                                if crate::interpreter::task_is_done(*tid) {
                                    continue;
                                }
                                if *current >= segments.len() {
                                    continue;
                                }
                                let job = SegmentJob {
                                    tid: *tid,
                                    fn_name,
                                    args: arg_vals,
                                    segments,
                                    current: *current,
                                };
                                match run_task_segment(&job, heap, functions)? {
                                    SegmentOutcome::Blocked => {}
                                    SegmentOutcome::Term(v) => {
                                        crate::interpreter::mark_done_with_result(*tid, v);
                                        if *tid == target_id {
                                            break 'scheduler;
                                        }
                                    }
                                    SegmentOutcome::Completed(v) => {
                                        let finished =
                                            crate::interpreter::advance_segment_status(*tid);
                                        if finished {
                                            crate::interpreter::mark_done_with_result(*tid, v);
                                            if *tid == target_id {
                                                break 'scheduler;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if let Some(result) = crate::interpreter::get_task_result(target_id) {
                        return Ok(result);
                    }
                }
            }
            Ok(inner_val)
        }
        Expr::AddrOf(inner) => eval_addr_of(inner, heap, bindings, functions),

        // ── Field / reflection / method ─────────────────────────
        Expr::Reflect(recv, name, kind) => eval_reflect(
            recv,
            name,
            *kind,
            heap,
            &mut EvalScope {
                bindings: &mut *bindings,
                functions: functions,
            },
        ),
        Expr::MethodCall(recv, name, args, _) => eval_method_call(
            recv,
            name,
            args,
            heap,
            &mut EvalScope {
                bindings: &mut *bindings,
                functions: functions,
            },
        ),

        // ── Formatting annotation ────────────────────────────────
        Expr::FormattingAnnotation(_) => Ok(Value::Void),

        // 2026-07-19: Plugin-intercept calls must be resolved by Front plugins
        // before evaluation. The compiler's build path rewrites the lowercase
        // macros (`print!`, `println!`, `get_env!`, `get_env_int!`) at the
        // Parsed stage; this native path keeps direct interpreter use correct
        // (rule #4: the interpreter is the reference) and reports a rename
        // hint for the deprecated PascalCase names.
        Expr::PluginIntercept {
            name,
            args,
            receiver,
            ..
        } => eval_intercept(name, receiver.as_deref(), args, heap, bindings, functions),
        Expr::Exists(_) => {
            unreachable!("fn? only in stage eval")
        }
        Expr::Slice {
            array,
            start,
            end,
            stride,
        } => eval_slice(
            array,
            SliceBounds {
                start: start.as_deref(),
                end: end.as_deref(),
                stride: stride.as_deref(),
            },
            heap,
            bindings,
            functions,
        ),
        // 2026-08-07 (Phase 7): an iterable range value — consumed by
        // `foreach` (SPEC §11.4).
        Expr::Spawn {
            type_name,
            args,
            storage,
        } => {
            // 2026-08-07 (instance pools): the interpreter reference evaluates
            // the spawn args; the handle is a synthetic atom (the codegen
            // allocates the real pool row).
            // 2026-08-09 (Phase 10): `spawn defn(args)` is a TASK spawn — the
            // deterministic reference scheduler runs the task inline, so the
            // handle IS the callable's result (SPEC §12.2). Distinguish a task
            // (a registered function) from an obj base.
            if functions.contains_key(type_name) {
                return eval_task_spawn(type_name, args, heap, bindings, functions);
            }
            // 2026-08-22 (Phase 7b, SPEC §9.5): a PORTED obj spawn builds a
            // real instance — input ports bind positionally to the evaluated
            // arguments (an EventQ argument SHARES the producer's slot; plain
            // values wrap as an already-ready event), output ports get fresh
            // slots, plain fields default.
            let shape = crate::interpreter::obj_shapes().and_then(|o| o.get(type_name).cloned());
            if let Some(shape) = shape {
                if args.len() != shape.ports_in.len() {
                    return Err(RuntimeError::TypeError {
                        expected: format!(
                            "{} constructor takes {} port argument(s)",
                            type_name,
                            shape.ports_in.len()
                        ),
                        found: format!("{} argument(s)", args.len()),
                    });
                }
                let mut fields: HashMap<String, Value> = HashMap::new();
                for ((pname, _pty), a) in shape.ports_in.iter().zip(args.iter()) {
                    let v = eval_expr(a, heap, bindings, functions)?;
                    let wrapped = match v {
                        Value::EventQ(_) => v,
                        other => Value::EventQ(std::rc::Rc::new(std::cell::RefCell::new(
                            crate::interpreter::EventSlot {
                                ready: true,
                                payload: Some(other),
                                waiters: Vec::new(),
                            },
                        ))),
                    };
                    fields.insert(pname.clone(), wrapped);
                }
                for (oname, _) in &shape.ports_out {
                    fields.insert(
                        oname.clone(),
                        Value::EventQ(std::rc::Rc::new(std::cell::RefCell::new(
                            crate::interpreter::EventSlot {
                                ready: false,
                                payload: None,
                                waiters: Vec::new(),
                            },
                        ))),
                    );
                }
                for (fname, fty) in &shape.fields {
                    fields.insert(fname.clone(), default_for_type(fty));
                }
                return Ok(Value::Instance {
                    type_name: type_name.clone(),
                    fields: std::rc::Rc::new(std::cell::RefCell::new(fields)),
                });
            }
            for a in args {
                eval_expr(a, heap, bindings, functions)?;
            }
            Ok(Value::Atom(Atom::Int(0)))
        }
        Expr::Range {
            start,
            end,
            inclusive,
        } => {
            let s = eval_expr(start, heap, bindings, functions)?
                .as_i64()
                .ok_or_else(|| RuntimeError::TypeError {
                    expected: "an integer range bound".into(),
                    found: "non-integer range bound".into(),
                })?;
            let e = eval_expr(end, heap, bindings, functions)?
                .as_i64()
                .ok_or_else(|| RuntimeError::TypeError {
                    expected: "an integer range bound".into(),
                    found: "non-integer range bound".into(),
                })?;
            Ok(Value::Range {
                start: s,
                end: e,
                inclusive: *inclusive,
            })
        }
        Expr::UnitLiteral { value, unit } => {
            // 2026-10-05 (Phase 0.6b): the reference interpreter must
            // agree with codegen on the physical magnitude — SI, not the
            // raw stored number (Rule 5: the interpreter is the reference).
            Ok(f64_to_bits(crate::parser::quantity::literal_si(
                *value, unit,
            )))
        }
    }?;
    heap.refresh_bytes(&mut value)?;
    Ok(value)
}

/// 2026-08-09 (Phase 10): `spawn defn(args)` — a TASK spawn evaluated inline.
/// The deterministic reference scheduler runs the task to completion, so the
/// returned handle IS the callable's result (SPEC §12.2).
fn eval_task_spawn(
    type_name: &str,
    args: &[Expr],
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    // 2026-08-23 (async scheduler Phase A2, SPEC §12.2): LAZY execution —
    // spawn captures the function + evaluated args but does NOT run the body.
    // The first `await` triggers execution. This is the foundation for
    // cooperative scheduling: a spawned task exists as a Ready entry in the
    // task table; `free` before await cancels it (body never runs).
    let mut arg_vals = Vec::new();
    for a in args {
        arg_vals.push(eval_expr(a, heap, bindings, functions)?);
    }
    let defn = functions
        .get(type_name)
        .cloned()
        .ok_or_else(|| RuntimeError::UndefinedFunction(type_name.to_string()))?;
    let task_id = next_task_id();
    // 2026-08-26 (Phase B): parameter names feed the port-read pre-split —
    // a blocking read must head its segment (plan §4).
    crate::interpreter::register_pending_task(
        task_id,
        type_name.to_string(),
        arg_vals,
        defn.body.clone(),
        &defn.parameters,
    );
    // Return a task-id marker — await triggers lazy segment-by-segment execution.
    Ok(Value::Atom(Atom::Int(task_id as i64)))
}

/// 2026-08-26 (async Phase B): outcome of running ONE segment of a task.
/// - `Completed(v)`: the segment ran off its end — advance the cursor.
/// - `Term(v)`: `term expr;` fired mid-segment — the task is DONE with `v`.
/// - `Blocked`: an unready port read suspended the task (already registered
///   as a slot waiter, status `Waiting`). The cursor does NOT advance; the
///   post-wake re-run starts from this segment's first statement.
enum SegmentOutcome {
    Completed(Value),
    Term(Value),
    Blocked,
}

/// One scheduling unit: a task's next segment plus its identity/captured
/// args, as produced by `collect_runnable`.
struct SegmentJob<'a> {
    tid: u64,
    fn_name: &'a str,
    args: &'a [Value],
    segments: &'a [Vec<Statement>],
    current: usize,
}

/// 2026-08-26 (async Phase B): shared single-segment executor — the ONE
/// place that sets/clears CURRENT_TASK and translates TaskBlocked. Used by
/// the await round-robin. Replaces the duplicated A2-era
/// `execute_pending_task` (dead since the round-robin landed).
fn run_task_segment(
    job: &SegmentJob,
    heap: &mut VirtualHeap,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<SegmentOutcome, RuntimeError> {
    let Some(defn) = functions.get(job.fn_name) else {
        return Ok(SegmentOutcome::Term(Value::Void));
    };
    let mut cb: HashMap<String, Value> = HashMap::new();
    for (i, pname) in defn.parameters.iter().enumerate() {
        if let Some(v) = job.args.get(i) {
            cb.insert(pname.clone(), v.clone());
        }
    }
    crate::interpreter::set_current_task(Some(job.tid));
    let mut out = Ok(SegmentOutcome::Completed(Value::Void));
    for stmt in &job.segments[job.current] {
        match eval_statement(stmt, heap, &mut cb, functions) {
            Ok(v) => out = Ok(SegmentOutcome::Completed(v)),
            Err(RuntimeError::TermReturn(v)) => {
                out = Ok(SegmentOutcome::Term(v));
                break;
            }
            Err(RuntimeError::TaskBlocked) => {
                out = Ok(SegmentOutcome::Blocked);
                break;
            }
            Err(e) => {
                out = Err(e);
                break;
            }
        }
    }
    crate::interpreter::set_current_task(None);
    out
}

// 2026-08-23 (async scheduler Phase A1): thread-local task bookkeeping,
// accessible from deep inside expression evaluation where no &mut Interpreter
// is in scope. Same pattern as OBJ_SHAPES / VARIANT_DEFS.
// 2026-08-26 (Phase B): the dead A1-era TASK_TABLE mirror here is removed —
// the authoritative table lives in interpreter/mod.rs; duplicates silently
// diverge.
use std::cell::Cell;
thread_local! {
    static TASK_ID_COUNTER: Cell<u64> = const { Cell::new(0) };
    /// Declared return width of the innermost user callable currently
    /// evaluating. `term 0.1` inside a `-> Double` defn reads this so the
    /// direct literal is encoded at binary64 rather than rounded to binary32
    /// first. A guard restores the previous value on every exit path.
    static RETURN_FLOAT_WIDTH: Cell<Option<u32>> = const { Cell::new(None) };
}

struct ReturnFloatWidthGuard(Option<u32>);

impl Drop for ReturnFloatWidthGuard {
    fn drop(&mut self) {
        RETURN_FLOAT_WIDTH.with(|c| c.set(self.0));
    }
}

fn with_return_float_width<T>(width: Option<u32>, body: impl FnOnce() -> T) -> T {
    let saved = RETURN_FLOAT_WIDTH.with(|c| c.replace(width));
    let _guard = ReturnFloatWidthGuard(saved);
    body()
}

fn current_return_float_width() -> Option<u32> {
    RETURN_FLOAT_WIDTH.with(|c| c.get())
}

fn declared_float_width_u32(ty: &crate::ast::Type) -> Option<u32> {
    declared_float_bits(ty).and_then(|bits| u32::try_from(bits).ok())
}

/// The declared float width carried by a binding, including the width-only
/// placeholder for an unassigned bare local. Unlike `float_width_bits`, this
/// answers for the placeholder too, because the first assignment needs the
/// declaration width before a value exists. Undo: remove with the placeholder.
fn binding_float_width(value: &Value) -> Option<u32> {
    match value {
        Value::Alias(cell) => binding_float_width(&cell.borrow()),
        Value::UninitializedFloat(width) => Some(*width),
        _ => value.float_width_bits(),
    }
}

/// Width needed to evaluate the RHS of an assignment before the target is
/// overwritten. Direct bindings carry it in the value; a pointer cell carries
/// the same placeholder after `&d` aliases a bare float local. Undo: remove
/// with the placeholder and static first-assignment coercion.
fn assignment_float_width(lhs: &Expr, bindings: &HashMap<String, Value>) -> Option<u32> {
    match lhs {
        Expr::Identifier(name) => bindings.get(name).and_then(binding_float_width),
        Expr::Deref(ptr) => match ptr.as_ref() {
            Expr::Identifier(name) => match bindings.get(name) {
                Some(Value::Pointer { cell, .. }) => binding_float_width(&cell.borrow()),
                _ => None,
            },
            Expr::AddrOf(inner) => match inner.as_ref() {
                Expr::Identifier(name) => bindings.get(name).and_then(binding_float_width),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

fn next_task_id() -> u64 {
    TASK_ID_COUNTER.with(|c| {
        let id = c.get();
        c.set(id + 1);
        id
    })
}

/// Capture only the dynamic-scope names a lambda body can reach, including the
/// transitive dependencies of functions it calls and implicit cast lanes. The
/// old implementation snapshotted the complete interpreter binding map into
/// every closure and then cloned that map on every invocation.
fn closure_capture_names(
    body: &Expr,
    params: &[String],
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> std::collections::BTreeSet<String> {
    let mut names = std::collections::BTreeSet::new();
    let mut callees = std::collections::BTreeSet::new();
    let mut methods = std::collections::BTreeSet::new();
    let mut visit = |expr: &Expr| match expr {
        Expr::Identifier(name) => {
            names.insert(name.clone());
        }
        Expr::Call(name, _, _) => {
            names.insert(name.clone());
            callees.insert(name.clone());
        }
        Expr::MethodCall(_, name, _, _) => {
            methods.insert(name.clone());
        }
        Expr::Cast(_, ty) => {
            for lane in implicit_cast_lanes(ty) {
                names.insert((*lane).to_string());
                callees.insert((*lane).to_string());
            }
        }
        _ => {}
    };
    crate::ast::visit::walk_expr(body, &mut visit);
    for callee in callees {
        if let Some(def) = functions.get(&callee) {
            names.extend(def.binding_deps.iter().cloned());
        } else {
            let suffix = format!("::{callee}");
            for (key, def) in functions {
                if key.ends_with(&suffix) {
                    names.extend(def.binding_deps.iter().cloned());
                }
            }
        }
    }
    for method in methods {
        let suffix = format!("::{method}");
        for (key, def) in functions {
            if key.ends_with(&suffix) {
                names.extend(def.binding_deps.iter().cloned());
            }
        }
    }
    for param in params {
        // A formal parameter shadows any same-named capture and is bound at
        // application time, so it never needs to be snapshotted.
        names.remove(param);
    }
    names
}

/// Build a dependency-scoped call frame from the caller's dynamic bindings.
/// This is the exact subset `finalize_binding_dependencies` proved reachable
/// from this callee; shared Values keep identity semantics without copying
/// the complete interpreter state on every call.
fn function_scope(
    fn_def: &crate::interpreter::FunctionDef,
    bindings: &HashMap<String, Value>,
) -> HashMap<String, Value> {
    let mut local = HashMap::with_capacity(fn_def.binding_deps.len() + fn_def.parameters.len());
    for name in fn_def.binding_deps.iter() {
        if let Some(value) = bindings.get(name) {
            local.insert(name.clone(), value.clone());
        }
    }
    local
}

/// Evaluate a function/intrinsic call.
fn eval_call(
    name: &str,
    args: &[Expr],
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    charge_fuel()?;
    let _call_depth = enter_call()?;
    // 2026-12-23: a direct literal argument is encoded at the callee's
    // declared float width, not rounded at binary32 first.
    let param_widths: Option<Vec<Option<u32>>> = if name.ends_with('#') {
        None
    } else {
        functions.get(name).map(|fd| {
            fd.param_types
                .iter()
                .map(declared_float_width_u32)
                .collect()
        })
    };
    let evaluated: Vec<Value> = args
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let width = param_widths
                .as_ref()
                .and_then(|widths| widths.get(i).copied().flatten());
            eval_expr_with_width(a, width, heap, bindings, functions)
        })
        .collect::<Result<Vec<_>, _>>()?;

    if name.ends_with('#') {
        execute_intrinsic(name, &evaluated, heap)
    } else {
        // 2026-08-06 (Slice E): a closure binding applies — params bind into a
        // fresh env seeded from the captured snapshot, body evaluates in it.
        // A non-closure binding is returned as-is (the simplified Call model);
        // an absent name is an error.
        match bindings.get(name) {
            Some(Value::Closure { params, body, env }) => {
                if params.len() != evaluated.len() {
                    return Err(RuntimeError::TypeError {
                        expected: format!("{} arguments", params.len()),
                        found: format!("{} arguments", evaluated.len()),
                    });
                }
                let mut local: HashMap<String, Value> = (**env).clone();
                for (p, v) in params.iter().zip(evaluated.into_iter()) {
                    local.insert(p.clone(), v);
                }
                eval_expr(body, heap, &mut local, functions)
            }
            Some(v) => {
                // 2026-12-26 (blood-adoption P5): the synthesized defn-value
                // closure calls the defn by name while its parameters are in
                // scope; a parameter sharing the defn's name must not shadow
                // the call (the typechecker resolves `name(...)` to the
                // defn, so the runtime resolves it the same way).
                if functions.contains_key(name) {
                    if let Some(result) = call_user_fn(heap, bindings, functions, name, evaluated) {
                        return result;
                    }
                }
                Ok(v.clone())
            }
            // 2026-08-06 (fix): a user-defined function (defn/txn) applies with
            // DYNAMIC scoping — its body reads the CALLER's state, so the local
            // env is seeded from the caller's bindings (not a captured
            // snapshot). A `term <value>` inside the body is the return.
            None => {
                // 2026-08-23 (enum construction): a call naming a declared
                // ENUM VARIANT constructs a Sum — after closures/functions,
                // so user fns shadow variants.
                let is_variant = crate::interpreter::variant_defs()
                    .map(|v| v.contains_key(name))
                    .unwrap_or(false);
                if is_variant {
                    // Qualified calls store the BARE variant — the canonical
                    // tag inside Sum values (patterns normalize likewise).
                    let bare = name.rsplit("::").next().unwrap_or(name).to_string();
                    return Ok(Value::sum(bare, evaluated));
                }
                match functions.get(name) {
                    Some(fn_def) => {
                        if fn_def.parameters.len() != evaluated.len() {
                            return Err(RuntimeError::TypeError {
                                expected: format!("{} arguments", fn_def.parameters.len()),
                                found: format!("{} arguments", evaluated.len()),
                            });
                        }
                        let mut local = function_scope(fn_def, bindings);
                        // 2026-11-19 (issue #137): a Float32-typed parameter
                        // receives binary32 storage — the declared width is
                        // static, so the binding coerces.
                        for (i, (p, v)) in fn_def
                            .parameters
                            .iter()
                            .zip(evaluated.into_iter())
                            .enumerate()
                        {
                            let declared = fn_def.param_types.get(i);
                            local.insert(p.clone(), coerce_declared_float_width(declared, v));
                        }
                        // 2026-10-05 (callable-txn convergence): a `txn` loops
                        // until its postcondition holds; the pre gates each entry.
                        // 2026-10-16 (term-semantics plan §1): `kind` decides the
                        // shape — a txn converges (below); a defn is LINEAR (runs
                        // once; its P-gated bare terms were lowered into the body
                        // at registration, so the post lives at the term sites,
                        // not in a dispatch loop). Mirrors the backend (Rule 5).
                        if fn_def.kind == crate::interpreter::FnKind::Defn {
                            let return_width = fn_def
                                .return_type
                                .as_ref()
                                .and_then(declared_float_width_u32);
                            return with_return_float_width(return_width, || {
                                match eval_block(&fn_def.body, heap, &mut local, functions) {
                                    // 2026-11-19 (issue #137): a declared
                                    // return width lands the term value at the
                                    // boundary (the backend fpexts/truncs at
                                    // the call ABI).
                                    Ok(v) => Ok(coerce_declared_float_width(
                                        fn_def.return_type.as_ref(),
                                        v,
                                    )),
                                    Err(RuntimeError::TermReturn(v)) => Ok(
                                        coerce_declared_float_width(fn_def.return_type.as_ref(), v),
                                    ),
                                    Err(e) => Err(e),
                                }
                            });
                        }
                        let mut result = Value::Atom(Atom::Int(0));
                        loop {
                            if let Some(c) = &fn_def.contract {
                                if !matches!(c.pre_condition, Expr::Bool(true)) {
                                    let pv =
                                        eval_expr(&c.pre_condition, heap, &mut local, functions)?;
                                    if !pv.is_true() {
                                        break;
                                    }
                                }
                            }
                            match eval_block(&fn_def.body, heap, &mut local, functions) {
                                Ok(v) => result = v,
                                Err(RuntimeError::TermReturn(v)) => result = v,
                                Err(e) => return Err(e),
                            }
                            match &fn_def.contract {
                                Some(c) if !matches!(c.post_condition, Expr::Bool(true)) => {
                                    let qv =
                                        eval_expr(&c.post_condition, heap, &mut local, functions)?;
                                    if qv.is_true() {
                                        break;
                                    }
                                }
                                _ => break,
                            }
                        }
                        Ok(result)
                    }
                    // 2026-10-20 (interpreter parity trio): UFCS / free form of
                    // an obj member — `put_u8(g, v)` where `put_u8` is declared
                    // inside `obj GrowBuf`. No bare function is registered for
                    // members, so dispatch on the first Instance argument.
                    None => {
                        if let Some(first) = evaluated.first() {
                            if let Value::Instance { type_name, .. } = first {
                                let key = format!("{}::{}", type_name, name);
                                if functions.contains_key(&key) {
                                    let rest: Vec<Value> = evaluated[1..].to_vec();
                                    let mut scope = EvalScope {
                                        bindings,
                                        functions,
                                    };
                                    return dispatch_method_value(
                                        first.clone(),
                                        name,
                                        rest,
                                        heap,
                                        &mut scope,
                                    );
                                }
                            }
                        }
                        Err(RuntimeError::UndefinedFunction(name.into()))
                    }
                }
            }
        }
    }
}

/// 2026-10-20 (interpreter parity trio): invoke a user function by name with
/// the interpreter's dynamic-scope convention (the same shape the Expr::Call
/// handler uses). `None` = the name is not a user function in this program.
fn call_user_fn(
    heap: &mut crate::interpreter::VirtualHeap,
    bindings: &HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
    name: &str,
    args: Vec<Value>,
) -> Option<Result<Value, RuntimeError>> {
    let fn_def = functions.get(name)?;
    if fn_def.parameters.len() != args.len() {
        return None;
    }
    if let Err(error) = charge_fuel() {
        return Some(Err(error));
    }
    let _call_depth = match enter_call() {
        Ok(guard) => guard,
        Err(error) => return Some(Err(error)),
    };
    let mut local = function_scope(fn_def, bindings);
    // 2026-11-19 (issue #137): declared-width coercion at param binding and
    // at the returned value (same as the Expr::Call path above).
    for (i, (p, v)) in fn_def.parameters.iter().zip(args.into_iter()).enumerate() {
        let declared = fn_def.param_types.get(i);
        local.insert(p.clone(), coerce_declared_float_width(declared, v));
    }
    let return_width = fn_def
        .return_type
        .as_ref()
        .and_then(declared_float_width_u32);
    Some(with_return_float_width(return_width, || {
        match eval_block(&fn_def.body, heap, &mut local, functions) {
            Err(RuntimeError::TermReturn(v)) => {
                Ok(coerce_declared_float_width(fn_def.return_type.as_ref(), v))
            }
            other => other,
        }
    }))
}

/// Native briev_bits_to_str copies the length-prefixed payload into a fresh
/// owned String. Its address is independent of the source buffer.
fn door_string_from_addr(v: &Value, heap: &VirtualHeap) -> Value {
    let Value::Atom(Atom::Int(addr)) = v else {
        return v.clone();
    };
    let address = *addr as u64;
    match heap.string_payload(address) {
        Some(bytes) => Value::bits(bytes.to_vec()),
        None => Value::bits(Vec::new()),
    }
}

/// 2026-08-06 (Slice B): Index a value. A `Product` is indexed by element
/// position; raw `Bits` by byte offset (String/Data content). Out-of-bounds
/// or non-indexable values are errors — no placeholder, no silent `zero_bits`.
/// 2026-10-01 (plan `2026-10-01-atomic-element-rmw.md`): the
/// element-addressed atomic family. `AtomicAddAt#(buf, i, v) -> old` —
/// the target must be an ARRAY VARIABLE (an Identifier binding); the RMW
/// lands in the binding itself (clone-mutate-reinsert, the exact store
/// the `buf[i] = v` assignment path uses). Single-threaded check mode:
/// ordering is moot, the read-modify-write pairing is the contract.
/// The (comparator, new-value) operands of a CAS — args[2]/args[3]
/// (args[2] is the prelude's value slot for the RMW family; CAS
/// re-purposes it). 2026-10-01 (plan `2026-10-01-atomic-element-rmw.md`).
fn eval_cas_operands(
    args: &[Expr],
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
) -> Result<(i64, i64), RuntimeError> {
    let mut int_arg = |i: usize, what: &str| -> Result<i64, RuntimeError> {
        let val = eval_expr(
            args.get(i).ok_or_else(|| RuntimeError::TypeError {
                expected: format!("AtomicCasAt#(buf, i, cmp, v) - missing {what}"),
                found: "too few arguments".into(),
            })?,
            heap,
            bindings,
            &HashMap::new(),
        )?;
        val.as_i64().ok_or_else(|| RuntimeError::TypeError {
            expected: format!("an Int {what}"),
            found: "non-integer".into(),
        })
    };
    let cmp = int_arg(2, "comparator")?;
    let new_v = int_arg(3, "new value")?;
    Ok((cmp, new_v))
}

fn eval_atomic_at(
    name: &str,
    args: &[Expr],
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
) -> Result<Value, RuntimeError> {
    let unsupported = || RuntimeError::TypeError {
        expected: format!("{name}(buf, i, v) - buf is an Int array variable, i and v Ints"),
        found: "argument shape".into(),
    };
    if args.len() < 3 {
        return Err(unsupported());
    }
    let Expr::Identifier(buf_name) = &args[0] else {
        return Err(RuntimeError::TypeError {
            expected: format!("{name} target is an array variable"),
            found: "compound expression - element-addressed atomics name the binding".into(),
        });
    };
    let iv = eval_expr(&args[1], heap, bindings, &HashMap::new())?;
    let i = iv.as_i64().ok_or_else(|| RuntimeError::TypeError {
        expected: "an integer index".into(),
        found: "non-integer index".into(),
    })?;
    let vv = eval_expr(&args[2], heap, bindings, &HashMap::new())?;
    let v = vv.as_i64().ok_or_else(|| RuntimeError::TypeError {
        expected: "an Int value".into(),
        found: "non-integer value".into(),
    })?;
    let cur = bindings
        .get(buf_name)
        .cloned()
        .ok_or_else(|| RuntimeError::UndefinedVariable {
            name: buf_name.clone(),
        })?;
    let Value::Product { mut fields, .. } = cur else {
        return Err(RuntimeError::TypeError {
            expected: format!("an Int array binding for '{buf_name}'"),
            found: format!("{}", describe_value(&cur)),
        });
    };
    // Product fields are shared for cheap call-frame copies. These atomic
    // operations are the rare mutating reads, so copy on write exactly once.
    let vec = Rc::make_mut(&mut fields);
    let len = vec.len() as i64;
    if i < 0 || i >= len {
        return Err(RuntimeError::HeapError(format!(
            "index {} out of bounds for '{}' ({} elements)",
            i, buf_name, len
        )));
    }
    let old = vec[i as usize].as_i64().unwrap_or(0);
    match name {
        "AtomicAddAt#" => {
            vec[i as usize] = Value::int(old.wrapping_add(v));
        }
        // 2026-10-01 (plan 2026-10-01-atomic-element-rmw.md): the family
        // expansion — Sub (the pattern is repeatable derivation).
        "AtomicSubAt#" => {
            vec[i as usize] = Value::int(old.wrapping_sub(v));
        }
        // 2026-10-01: Xchg — plain store-return-old (the exchange RMW).
        "AtomicXchgAt#" => {
            vec[i as usize] = Value::int(v);
        }
        // 2026-10-01: Cas — swap iff equal, ALWAYS return old (the same
        // contract as the pointer-family AtomicCas#). Takes (buf, i,
        // cmp, v): the comparator is args[2] (the prelude's `v` slot for
        // the RMW family) and the NEW value is args[3].
        "AtomicCasAt#" => {
            let (cmp, new_v) = eval_cas_operands(args, heap, bindings)?;
            if old == cmp {
                vec[i as usize] = Value::int(new_v);
            }
        }
        other => {
            return Err(RuntimeError::TypeError {
                expected: "an implemented At-family atomic".into(),
                found: format!("{other} - Add, Sub, Xchg and Cas exist"),
            });
        }
    }
    bindings.insert(
        buf_name.clone(),
        Value::Product {
            fields,
            names: None,
        },
    );
    Ok(Value::int(old))
}

/// Unwrap an internal alias cell to its current value (ordinary identifier
/// reads have value semantics; only pointer/slice holders retain the Rc).
fn unwrap_alias_value(value: &Value) -> Value {
    match value {
        Value::Alias(cell) => {
            let inner = cell.borrow().clone();
            unwrap_alias_value(&inner)
        }
        _ => value.clone(),
    }
}

/// Read a binding through its alias cell and reject a declared-but-unassigned
/// float slot. The placeholder exists only to carry the declaration width to
/// the first assignment; it must never be observable as a numeric value. Undo:
/// follow the placeholder removal above.
fn read_binding(name: &str, bindings: &HashMap<String, Value>) -> Result<Value, RuntimeError> {
    let value = bindings.get(name).map(unwrap_alias_value).ok_or_else(|| {
        RuntimeError::UndefinedVariable {
            name: name.to_string(),
        }
    })?;
    if matches!(value, Value::UninitializedFloat(_)) {
        return Err(RuntimeError::UninitializedVariable {
            name: name.to_string(),
        });
    }
    Ok(value)
}

/// 2026-12-26 (blood-adoption P5): an identifier naming a top-level `defn`
/// evaluates to a callable value — the closure ABI the typechecker and LLVM
/// already give `f: T -> U` arguments (the defn-name bridge). A binding
/// wins when the name is bound, so this only fires for an unbound
/// identifier naming a registered defn. `txn` names stay undefined: a
/// converging command is not a value. Undo: return `UndefinedVariable`
/// here when the typechecker stops admitting defn-name values.
fn read_identifier(
    name: &str,
    bindings: &HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    match read_binding(name, bindings) {
        Ok(value) => Ok(value),
        Err(err @ RuntimeError::UndefinedVariable { .. }) => {
            let Some(def) = functions.get(name) else {
                return Err(err);
            };
            if def.kind != crate::interpreter::FnKind::Defn {
                return Err(err);
            }
            Ok(function_value(def, bindings))
        }
        Err(err) => Err(err),
    }
}

/// 2026-12-26 (blood-adoption P5): a registered `defn` as a callable value.
/// The closure body calls the defn by name with the parameters as
/// arguments, so application runs the ordinary call path (dynamic scope,
/// declared float widths, `term` return). The capture set is the defn's
/// `binding_deps` — the same dynamic-scope names `function_scope` copies at
/// a direct call site.
fn function_value(
    def: &crate::interpreter::FunctionDef,
    bindings: &HashMap<String, Value>,
) -> Value {
    let params = def.parameters.clone();
    let args: Vec<Expr> = params.iter().map(|p| Expr::Identifier(p.clone())).collect();
    let env: HashMap<String, Value> = def
        .binding_deps
        .iter()
        .filter_map(|n| bindings.get(n).map(|v| (n.clone(), v.clone())))
        .collect();
    Value::Closure {
        params: Arc::new(params),
        body: Arc::new(Expr::Call(def.name.clone(), args, None)),
        env: Arc::new(env),
    }
}

/// Convert a binding to shared storage if it is not already shared, preserving
/// the value that was there. `&name` then returns a pointer/slice to this
/// cell; parameter passing clones the Rc, so callee writes reach the caller.
fn ensure_binding_alias(
    bindings: &mut HashMap<String, Value>,
    name: &str,
) -> Result<Rc<RefCell<Value>>, RuntimeError> {
    if let Some(Value::Alias(cell)) = bindings.get(name) {
        return Ok(cell.clone());
    }
    let Some(value) = bindings.get(name).cloned() else {
        return Err(RuntimeError::UndefinedVariable {
            name: name.to_string(),
        });
    };
    let cell = Rc::new(RefCell::new(unwrap_alias_value(&value)));
    bindings.insert(name.to_string(), Value::Alias(cell.clone()));
    Ok(cell)
}

fn index_from_value(value: Value) -> Result<usize, RuntimeError> {
    let raw = value.as_i64().ok_or_else(|| RuntimeError::TypeError {
        expected: "an integer index".into(),
        found: format!("{}", describe_value(&value)),
    })?;
    if raw < 0 {
        return Err(RuntimeError::TypeError {
            expected: "a non-negative index".into(),
            found: format!("negative index {}", raw),
        });
    }
    Ok(raw as usize)
}

/// Evaluate `&place`: array/whole-value places become length-bearing slices,
/// element and scalar places become pointers. The returned Pointer keeps the
/// caller's storage behind an Rc and records the exact index path to the
/// pointee, which makes nested field/element mutation reach the original.
fn eval_addr_of(
    inner: &Expr,
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    match inner {
        Expr::Identifier(name) => {
            let cell = ensure_binding_alias(bindings, name)?;
            let len = match &*cell.borrow() {
                Value::Product { fields, names } if names.is_none() => Some(fields.len()),
                _ => None,
            };
            Ok(Value::Pointer {
                cell,
                indices: Vec::new(),
                len,
                readonly: false,
            })
        }
        Expr::Index(base, index_expr) => {
            let idx_value = eval_expr(index_expr, heap, bindings, functions)?;
            let extra = index_from_value(idx_value)?;
            let base_value = eval_expr(base, heap, bindings, functions)?;
            if let Value::Pointer {
                cell,
                indices,
                len,
                readonly,
            } = base_value
            {
                return Ok(Value::Pointer {
                    cell,
                    indices: indexed_pointer_indices(&indices, len, extra)?,
                    len: None,
                    readonly,
                });
            }
            // A value-shaped base (an array/row/struct) is addressed and the
            // index descends into it. This covers `&arr[i]`, `&arr[i][j]` and
            // `&arr[i].field` without flattening the path.
            let base_ptr = eval_addr_of(base, heap, bindings, functions)?;
            let Value::Pointer {
                cell,
                mut indices,
                readonly,
                ..
            } = base_ptr
            else {
                unreachable!("eval_addr_of always returns a Pointer");
            };
            indices.push(extra);
            Ok(Value::Pointer {
                cell,
                indices,
                len: None,
                readonly,
            })
        }
        Expr::Field(base, field) => eval_field_addr(base, field, heap, bindings, functions),
        Expr::Deref(ptr_expr) => {
            let value = eval_expr(ptr_expr, heap, bindings, functions)?;
            match value {
                pointer @ Value::Pointer { .. } => Ok(pointer),
                other => Ok(Value::Ref(Box::new(other))),
            }
        }
        other => {
            let value = eval_expr(other, heap, bindings, functions)?;
            Ok(Value::Ref(Box::new(value)))
        }
    }
}

/// Address one field of an existing pointer/slice receiver while preserving
/// the caller's storage and the full nested index path.
fn eval_field_addr(
    base: &Expr,
    field: &str,
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    let base_value = eval_expr(base, heap, bindings, functions)?;
    let base_ptr = match base_value {
        pointer @ Value::Pointer { .. } => pointer,
        _ => eval_addr_of(base, heap, bindings, functions)?,
    };
    let Value::Pointer {
        cell,
        mut indices,
        readonly,
        ..
    } = base_ptr
    else {
        unreachable!("eval_addr_of always returns a Pointer");
    };
    let field_idx = {
        let borrow = cell.borrow();
        let target = value_at_path(&borrow, &indices)?;
        product_field_index(target, field)?
    };
    let target_is_array = {
        let borrow = cell.borrow();
        let target = value_at_path(&borrow, &indices)?;
        matches!(
            target,
            Value::Product { fields, names } if names.is_none() && field_idx < fields.len()
        )
    };
    indices.push(field_idx);
    let len = if target_is_array {
        let borrow = cell.borrow();
        match value_at_path(&borrow, &indices)? {
            Value::Product { fields, .. } => Some(fields.len()),
            _ => None,
        }
    } else {
        None
    };
    Ok(Value::Pointer {
        cell,
        indices,
        len,
        readonly,
    })
}

fn indexed_pointer_indices(
    indices: &[usize],
    len: Option<usize>,
    extra: usize,
) -> Result<Vec<usize>, RuntimeError> {
    if let Some(limit) = len {
        if extra >= limit {
            return Err(index_oob(extra, limit));
        }
        let mut path = indices.to_vec();
        path.push(extra);
        return Ok(path);
    }
    if indices.is_empty() {
        if extra == 0 {
            return Ok(Vec::new());
        }
        return Err(index_oob(extra, 1));
    }
    let mut path = indices.to_vec();
    let last = path.last_mut().expect("non-empty pointer path");
    *last = last.saturating_add(extra);
    Ok(path)
}

fn value_at_path<'a>(root: &'a Value, path: &[usize]) -> Result<&'a Value, RuntimeError> {
    let mut current = root;
    for &index in path {
        let Value::Product { fields, .. } = current else {
            return Err(RuntimeError::TypeError {
                expected: "an addressable nested product".into(),
                found: describe_value(current),
            });
        };
        current = fields
            .get(index)
            .ok_or_else(|| index_oob(index, fields.len()))?;
    }
    Ok(current)
}

fn value_at_path_mut<'a>(
    root: &'a mut Value,
    path: &[usize],
) -> Result<&'a mut Value, RuntimeError> {
    let mut current = root;
    for &index in path {
        let Value::Product { fields, .. } = current else {
            return Err(RuntimeError::TypeError {
                expected: "an addressable nested product".into(),
                found: describe_value(current),
            });
        };
        let len = fields.len();
        let fields = Rc::make_mut(fields);
        current = fields.get_mut(index).ok_or_else(|| index_oob(index, len))?;
    }
    Ok(current)
}

fn product_field_index(value: &Value, field: &str) -> Result<usize, RuntimeError> {
    let Value::Product { fields, names } = value else {
        return Err(RuntimeError::TypeError {
            expected: format!("a named product for field '.{}'", field),
            found: describe_value(value),
        });
    };
    let index = names
        .as_ref()
        .and_then(|names| names.iter().position(|name| name == field))
        .or_else(|| {
            if names.is_none() {
                field.parse::<usize>().ok()
            } else {
                None
            }
        });
    let Some(index) = index else {
        return Err(RuntimeError::TypeError {
            expected: format!("a field named '{}'", field),
            found: describe_value(value),
        });
    };
    if index >= fields.len() {
        return Err(index_oob(index, fields.len()));
    }
    Ok(index)
}

pub(crate) fn read_pointer(pointer: &Value, extra: usize) -> Result<Value, RuntimeError> {
    let Value::Pointer {
        cell, indices, len, ..
    } = pointer
    else {
        return Err(RuntimeError::TypeError {
            expected: "a pointer or slice".into(),
            found: describe_value(pointer),
        });
    };
    let path = indexed_pointer_indices(indices, *len, extra)?;
    let borrow = cell.borrow();
    let value = value_at_path(&borrow, &path)?.clone();
    if matches!(value, Value::UninitializedFloat(_)) {
        // Undo: remove with the placeholders; pointer reads must stay strict.
        return Err(RuntimeError::UninitializedVariable {
            name: "pointer target".into(),
        });
    }
    Ok(value)
}

fn write_pointer_at_path(
    cell: &Rc<RefCell<Value>>,
    path: &[usize],
    value: Value,
) -> Result<(), RuntimeError> {
    let mut target = cell.borrow_mut();
    if path.is_empty() {
        *target = value;
        return Ok(());
    }
    let slot = value_at_path_mut(&mut target, path)?;
    *slot = value;
    Ok(())
}

fn write_pointer(pointer: &Value, extra: usize, value: Value) -> Result<(), RuntimeError> {
    let Value::Pointer {
        cell,
        indices,
        len,
        readonly,
    } = pointer
    else {
        return Err(RuntimeError::TypeError {
            expected: "a writable pointer or slice".into(),
            found: describe_value(pointer),
        });
    };
    if *readonly {
        return Err(RuntimeError::TypeError {
            expected: "a writable pointer or slice".into(),
            found: "read-only pointer".into(),
        });
    }
    let path = indexed_pointer_indices(indices, *len, extra)?;
    write_pointer_at_path(cell, &path, value)
}

/// Descend into a product-valued place (a row or nested object) rather than
/// applying pointer arithmetic to its last index.
fn write_pointer_child(pointer: &Value, index: usize, value: Value) -> Result<(), RuntimeError> {
    let Value::Pointer {
        cell,
        indices,
        readonly,
        ..
    } = pointer
    else {
        return Err(RuntimeError::TypeError {
            expected: "a writable nested array".into(),
            found: describe_value(pointer),
        });
    };
    if *readonly {
        return Err(RuntimeError::TypeError {
            expected: "a writable nested array".into(),
            found: "read-only pointer".into(),
        });
    }
    let mut path = indices.clone();
    path.push(index);
    write_pointer_at_path(cell, &path, value)
}

fn eval_index(
    obj: &Expr,
    index: &Expr,
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    // Common reference-interpreter hot path: `state.entries[i]` and
    // `entries[i].field`. Resolve the container by reference and clone only
    // the selected element. Pure scalar indices preserve evaluation order (no
    // side effects); anything else uses the general path below.
    if let Some(index_value) = pure_bound_index(index, bindings)
        && let Some((container, depth)) = bound_place(obj, bindings)
    {
        let idx = index_from_value(index_value)?;
        match container {
            Value::Product { fields, .. } => {
                for _ in 0..depth {
                    charge_fuel()?;
                }
                return fields
                    .get(idx)
                    .cloned()
                    .ok_or_else(|| index_oob(idx, fields.len()));
            }
            Value::Bits(bytes) => {
                for _ in 0..depth {
                    charge_fuel()?;
                }
                return bytes
                    .get(idx)
                    .copied()
                    .map(|byte| Value::int(i64::from(byte)))
                    .ok_or_else(|| index_oob(idx, bytes.len()));
            }
            _ => {}
        }
    }
    let obj_val = eval_expr(obj, heap, bindings, functions)?;
    let idx_val = eval_expr(index, heap, bindings, functions)?;
    // 2026-08-07 (Phase 7): a Bool-vector index is a MASK — `data[mask]`
    // selects the bytes at the true positions (SPEC §16.5). Otherwise the
    // scalar integer-index path below applies.
    if let Some(mask) = bool_mask_from_value(&idx_val) {
        return eval_masked_index(obj_val, &mask);
    }
    let idx = index_from_value(idx_val)?;
    if matches!(obj_val, Value::Pointer { .. }) {
        return read_pointer(&obj_val, idx);
    }
    if let Value::Alias(cell) = obj_val {
        return read_pointer(
            &Value::Pointer {
                cell,
                indices: Vec::new(),
                len: None,
                readonly: false,
            },
            idx,
        );
    }
    match obj_val {
        Value::Product { fields, .. } => fields
            .get(idx)
            .cloned()
            .ok_or_else(|| index_oob(idx, fields.len())),
        Value::Bits(bytes) => bytes
            .get(idx)
            .copied()
            .map(|byte| Value::int(i64::from(byte)))
            .ok_or_else(|| index_oob(idx, bytes.len())),
        other => Err(RuntimeError::TypeError {
            expected: "an indexable value (list, tuple, or bits)".into(),
            found: format!("{}", describe_value(&other)),
        }),
    }
}

/// 2026-08-07 (Phase 7): a Bool-vector value (a product of Bool atoms) used
/// as a mask index. Returns the mask bits, or None if the value is not a
/// Bool vector.
fn bool_mask_from_value(v: &Value) -> Option<Vec<bool>> {
    let Value::Product { fields, .. } = v else {
        return None;
    };
    let mut bits = Vec::with_capacity(fields.len());
    for f in fields.iter() {
        match f {
            Value::Atom(Atom::Bool(b)) => bits.push(*b),
            _ => return None,
        }
    }
    Some(bits)
}

/// 2026-08-07 (Phase 7): masked select — the elements at the true mask
/// positions, in ascending order. Over a `Product` (an Int/Bool vector) the
/// selected FIELDS form a new product; over byte data the selected bytes form
/// a new Bits value. A mask longer than the source truncates (the mask
/// governs), matching the runtime helpers.
fn eval_masked_index(obj_val: Value, mask: &[bool]) -> Result<Value, RuntimeError> {
    match obj_val {
        Value::Bits(bytes) => {
            let selected: Vec<u8> = bytes
                .iter()
                .enumerate()
                .filter(|(i, _)| mask.get(*i).copied().unwrap_or(false))
                .map(|(_, b)| *b)
                .collect();
            Ok(Value::bits(selected))
        }
        Value::Product { fields, names } => {
            let selected: Vec<Value> = fields
                .iter()
                .enumerate()
                .filter(|(i, _)| mask.get(*i).copied().unwrap_or(false))
                .map(|(_, f)| f.clone())
                .collect();
            let selected_names = names.map(|ns| {
                Arc::new(
                    ns.iter()
                        .enumerate()
                        .filter(|(i, _)| mask.get(*i).copied().unwrap_or(false))
                        .map(|(_, n)| n.clone())
                        .collect(),
                )
            });
            Ok(Value::Product {
                fields: Rc::new(selected),
                names: selected_names,
            })
        }
        other => Err(RuntimeError::TypeError {
            expected: "byte data (Data) or a vector (list of elements)".into(),
            found: format!("{}", describe_value(&other)),
        }),
    }
}

/// A user-facing out-of-bounds index error (house style: what's wrong + fix).
fn index_oob(index: usize, len: usize) -> RuntimeError {
    RuntimeError::HeapError(format!("index {} out of bounds (length {})", index, len))
}

/// Short value description for error messages (not Debug — stay terse).
/// 2026-08-22 (Phase 3): does `val` carry the dynamic shape of type `ty`?
/// See the TypedBinding arm of `pattern_match` for the boundary rationale.
fn value_has_type_shape(ty: &crate::ast::Type, val: &Value) -> bool {
    match ty {
        crate::ast::Type::Custom(name) => match name.as_str() {
            "Int" | "UInt" => matches!(val, Value::Atom(Atom::Int(_))),
            "Float" | "Float32" | "Float64" | "Double" | "Half" | "Float16" => val.is_float(),
            "Bool" => matches!(val, Value::Atom(Atom::Bool(_))),
            "Char" => matches!(val, Value::Atom(Atom::Char(_))),
            // String values live as Bits in the interpreter.
            "String" => matches!(val, Value::Bits(_)),
            _ => true,
        },
        _ => true,
    }
}

/// 2026-08-22 (Phase 7b): zero-value defaults for obj slot fields.
fn default_for_type(ty: &crate::ast::Type) -> Value {
    use crate::ast::Type;
    match ty {
        Type::Custom(n) => match n.as_str() {
            "Bool" => Value::Atom(Atom::Bool(false)),
            "Float" | "Float32" => Value::float32(0.0),
            "Float64" | "Double" => Value::float(0.0),
            "Half" | "Float16" => Value::float16(0.0),
            _ => Value::Atom(Atom::Int(0)),
        },
        Type::Bits(_) => Value::bits(vec![0; ((ty.bit_width() as usize) + 7) / 8]),
        _ => Value::Atom(Atom::Int(0)),
    }
}

fn describe_value(v: &Value) -> String {
    match v {
        Value::Atom(Atom::Int(n)) => format!("integer {}", n),
        Value::Atom(Atom::Float(f)) => format!("float {}", f),
        Value::Atom(Atom::Float32(f)) => format!("float32 {}", f),
        Value::Atom(Atom::Float16(f)) => format!("float16 {}", f),
        Value::Atom(Atom::Bool(b)) => format!("boolean {}", b),
        Value::Atom(Atom::Char(c)) => format!("character '{}'", c),
        Value::Bits(_) => "raw bits".into(),
        Value::Product { .. } => "product".into(),
        Value::Dyn { trait_name, .. } => format!("dyn {} value", trait_name),
        // 2026-08-22 (Phase 7b): ports and instances describe by identity.
        Value::EventQ(_) => "event port".into(),
        Value::Instance { type_name, .. } => format!("{} instance", type_name),
        Value::Data(_) => "Data".into(),
        Value::Void => "void".into(),
        Value::Ref(_) => "reference".into(),
        Value::Alias(_) => "bound value".into(),
        Value::Pointer { len: Some(_), .. } => "slice".into(),
        Value::Pointer { len: None, .. } => "pointer".into(),
        Value::Closure { .. } => "closure".into(),
        Value::Sum { .. } => "sum".into(),
        Value::Range { .. } => "range".into(),
        Value::UninitializedFloat(_) => "uninitialized float".into(),
    }
}

/// One projection collected while walking a bound place expression before the
/// live binding is borrowed. Keeping the projection as data lets field and
/// index reads clone only the selected leaf instead of copying every
/// intermediate product (the reference interpreter's largest hot-path cost).
enum BoundStep<'a> {
    Field(&'a str),
    Index(usize),
}

/// Evaluate a side-effect-free scalar index without invoking arbitrary calls or
/// mutations. `None` deliberately falls back to the general evaluator so error
/// ordering and event/alias handling stay unchanged.
fn pure_bound_index(expr: &Expr, bindings: &HashMap<String, Value>) -> Option<Value> {
    match expr {
        Expr::Decimal(n) => Some(Value::int(*n)),
        Expr::Bool(b) => Some(Value::Atom(Atom::Bool(*b))),
        Expr::Char(c) => Some(Value::Atom(Atom::Char(*c))),
        Expr::Identifier(name) => match bindings.get(name)? {
            value @ (Value::Atom(_) | Value::Data(_)) => Some(value.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// Resolve a pure place expression (an identifier plus any chain of field and
/// index projections) to a borrow of the live binding. The returned count is
/// the number of projection steps skipped so callers can charge deterministic
/// fuel as the general evaluator would.
///
/// Only products are traversed by reference. Alias/pointer receivers,
/// byte-indexed values, event ports, calls, and dynamic projections fall back
/// to ordinary evaluation rather than changing their semantics.
fn bound_place<'a>(
    expr: &'a Expr,
    bindings: &'a HashMap<String, Value>,
) -> Option<(&'a Value, usize)> {
    let mut steps: Vec<BoundStep<'a>> = Vec::new();
    let mut cursor = expr;
    let root_name = loop {
        match cursor {
            Expr::Identifier(name) => break name,
            Expr::Field(parent, field) => {
                steps.push(BoundStep::Field(field));
                cursor = parent;
            }
            Expr::Index(parent, index) => {
                let index_value = pure_bound_index(index, bindings)?;
                let index = index_from_value(index_value).ok()?;
                steps.push(BoundStep::Index(index));
                cursor = parent;
            }
            _ => return None,
        }
    };
    let mut value = bindings.get(root_name)?;
    // Alias cells and uninitialised placeholders need the normal read path.
    if matches!(value, Value::Alias(_) | Value::UninitializedFloat(_)) {
        return None;
    }
    for step in steps.iter().rev() {
        value = match (step, value) {
            (BoundStep::Field(field), Value::Product { .. }) => {
                product_field_ref(value, field).ok()?
            }
            (BoundStep::Index(index), Value::Product { fields, .. }) => fields.get(*index)?,
            _ => return None,
        };
    }
    Some((value, steps.len()))
}

/// 2026-08-06 (Slice D): field access on a struct value. The receiver must be
/// a named product (built by a struct literal); the field index is resolved
/// from the value's declared field-name map — no type registry involved.
fn eval_field(
    obj: &Expr,
    name: &str,
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    if let Some((value, depth)) = bound_place(obj, bindings)
        && matches!(value, Value::Product { .. })
    {
        for _ in 0..depth {
            charge_fuel()?;
        }
        return product_field_ref(value, name).cloned();
    }
    let recv = eval_expr(obj, heap, bindings, functions)?;
    let recv = unwrap_alias_value(&recv);
    if let Value::Pointer {
        cell,
        indices,
        len,
        readonly,
    } = recv
    {
        return eval_pointer_field(name, cell, indices, len, readonly);
    }
    match recv {
        value @ Value::Product { .. } => product_field_ref(&value, name).cloned(),
        // 2026-08-22 (Phase 7b, SPEC §9.5): instance fields — ports yield
        // their SHARED EventQ handle (the wire), slots their current value.
        Value::Instance { fields, .. } => {
            let f = fields.borrow();
            f.get(name).cloned().ok_or_else(|| RuntimeError::TypeError {
                expected: format!("a declared port or slot named '{}'", name),
                found: format!("instance with fields {:?}", f.keys().collect::<Vec<_>>()),
            })
        }
        // An EVENT PORT: any name projects the current payload's members.
        // Readiness uses::Ready (reflection), not .Ready (field).
        Value::EventQ(q) => {
            // 2026-08-26 (async Phase B): decide suspension BEFORE taking the
            // match borrow — block_current_task_on_slot mutates the waiters
            // list and a held borrow would panic.
            if q.borrow().payload.is_none() && crate::interpreter::current_task_id().is_some() {
                crate::interpreter::block_current_task_on_slot(&q);
                return Err(RuntimeError::TaskBlocked);
            }
            let slot = q.borrow();
            match &slot.payload {
                Some(Value::Product { fields, names }) => {
                    match names
                        .as_ref()
                        .and_then(|ns| ns.iter().position(|n| n == name))
                    {
                        Some(i) => fields
                            .get(i)
                            .cloned()
                            .ok_or_else(|| field_oob(name, fields.len())),
                        None => Err(RuntimeError::TypeError {
                            expected: format!("a payload field named '{}'", name),
                            found: format!(
                                "product with fields {:?}",
                                names.as_ref().map(|ns| ns.as_ref()).unwrap_or(&vec![])
                            ),
                        }),
                    }
                }
                Some(other) => Err(RuntimeError::TypeError {
                    expected: format!("a payload with field '{}'", name),
                    found: describe_value(other),
                }),
                None => {
                    // Unready OUTSIDE a task: strict error stands — top-level
                    // reads gate on::Ready (SPEC §9.5). TEMP undo: collapse
                    // this whole pre-check + arm to revert Phase B blocking.
                    Err(RuntimeError::TypeError {
                        expected: format!("'{}' on an event port", name),
                        found: "no pending event — the port is not Ready".into(),
                    })
                }
            }
        }
        other => Err(RuntimeError::TypeError {
            expected: "a struct value".into(),
            found: describe_value(&other),
        }),
    }
}

/// Project one field from a product value. Named products (struct literals)
/// resolve by declared field name; unnamed products (tuple/list literals)
/// resolve a numeric projection `.N` positionally (SPEC tuple access).
fn product_field_ref<'a>(value: &'a Value, name: &str) -> Result<&'a Value, RuntimeError> {
    let Value::Product { fields, names } = value else {
        return Err(RuntimeError::TypeError {
            expected: format!("a field named '{}'", name),
            found: describe_value(value),
        });
    };
    let index = names
        .as_ref()
        .and_then(|ns| ns.iter().position(|n| n == name))
        .or_else(|| {
            if names.is_none() {
                name.parse::<usize>().ok()
            } else {
                None
            }
        });
    match index {
        Some(i) => fields.get(i).ok_or_else(|| field_oob(name, fields.len())),
        None => Err(RuntimeError::TypeError {
            expected: format!("a field named '{}'", name),
            found: describe_value(value),
        }),
    }
}

/// Field projections on a pointer/slice receiver: `.len` is the element
/// count and `.data` is the pointer to element zero. Both keep the caller's
/// storage so writes through `.data[i]` reach the original.
fn eval_pointer_field(
    name: &str,
    cell: std::rc::Rc<std::cell::RefCell<Value>>,
    mut indices: Vec<usize>,
    len: Option<usize>,
    readonly: bool,
) -> Result<Value, RuntimeError> {
    match name {
        "len" => {
            let n = len.unwrap_or_else(|| {
                let borrow = cell.borrow();
                match value_at_path(&borrow, &indices) {
                    Ok(Value::Product { fields, .. }) => fields.len(),
                    _ => 0,
                }
            });
            Ok(Value::int(n as i64))
        }
        "data" => {
            indices.push(0);
            Ok(Value::Pointer {
                cell,
                indices,
                len: None,
                readonly,
            })
        }
        other => Err(RuntimeError::TypeError {
            expected: "a slice field '.len' or '.data'".into(),
            found: format!("'.{}'", other),
        }),
    }
}

/// A user-facing field-index error (house style: what's wrong + fix).
fn field_oob(name: &str, len: usize) -> RuntimeError {
    RuntimeError::TypeError {
        expected: format!("a field in the declared struct ({} fields)", len),
        found: format!("field '{}'", name),
    }
}

/// 2026-08-06 (Slice D): a method call. The full method-body dispatch needs
/// the typechecker's member registry (codegen uses obj_members), which the
/// dynamic interpreter does not carry. Evaluate the receiver and args for
/// side effects, then: an intrinsic (`name#`) dispatches with recv+args;
/// otherwise the name is looked up as a binding (mirroring the Call
/// simplification). No match returns Void rather than faking success.
fn eval_method_call(
    recv: &Expr,
    name: &str,
    args: &[Expr],
    heap: &mut VirtualHeap,
    scope: &mut EvalScope,
) -> Result<Value, RuntimeError> {
    let recv_val = eval_expr(recv, heap, scope.bindings, scope.functions)?;
    // 2026-12-23: a direct float literal argument to an instance/dyn method
    // keeps the declared parameter width, matching plain calls.
    let widths = method_param_widths(&recv_val, name, args.len(), scope.functions);
    let arg_vals: Result<Vec<Value>, _> = args
        .iter()
        .enumerate()
        .map(|(i, a)| {
            eval_expr_with_width(
                a,
                widths.get(i).copied().flatten(),
                heap,
                scope.bindings,
                scope.functions,
            )
        })
        .collect();
    dispatch_method_value(recv_val, name, arg_vals?, heap, scope)
}

/// Declared parameter float widths for a method receiver, skipping an
/// explicit Self-first parameter. Empty when the receiver shape has no
/// registered callable.
fn method_param_widths(
    recv: &Value,
    name: &str,
    argc: usize,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Vec<Option<u32>> {
    let key = match recv {
        Value::Instance { type_name, .. } => format!("{}::{}", type_name, name),
        Value::Dyn { concrete, .. } => format!("{}::{}", concrete, name),
        _ => return Vec::new(),
    };
    let Some(fn_def) = functions.get(&key) else {
        return Vec::new();
    };
    let self_first = fn_def.parameters.len() == argc + 1;
    fn_def
        .param_types
        .iter()
        .skip(usize::from(self_first))
        .map(declared_float_width_u32)
        .collect()
}

/// 2026-09-16: dispatch a method call given the already-evaluated receiver and
/// arguments (chain back-references prepend leading values here).
fn dispatch_method_value(
    recv_val: Value,
    name: &str,
    arg_vals: Vec<Value>,
    heap: &mut VirtualHeap,
    scope: &mut EvalScope,
) -> Result<Value, RuntimeError> {
    charge_fuel()?;
    let _call_depth = enter_call()?;
    if name.ends_with('#') {
        let mut all = vec![recv_val];
        all.extend(arg_vals);
        return execute_intrinsic(name, &all, heap);
    }
    // 2026-08-22 (Phase 5b): dyn member dispatch — find the impl body under
    // `Concrete::fn`, thread the receiver when the trait fn's first parameter
    // is `Self`, and run it in a caller-seeded scope (the interpreter's
    // dynamic-scoping convention for user code).
    if let Value::Dyn {
        concrete, inner, ..
    } = &recv_val
    {
        let key = format!("{}::{}", concrete, name);
        let fn_def = scope
            .functions
            .get(&key)
            .ok_or_else(|| RuntimeError::UndefinedFunction(key.clone()))?;
        let mut params = fn_def.parameters.clone();
        let mut local = function_scope(fn_def, scope.bindings);
        // Receiver threading by shape: one more parameter than call-site
        // arguments means the trait fn is Self-first — the object goes in
        // as that parameter.
        let self_first = params.len() == arg_vals.len() + 1;
        if self_first {
            let recv_param = params.remove(0);
            local.insert(recv_param, (**inner).clone());
        }
        if params.len() != arg_vals.len() {
            return Err(RuntimeError::TypeError {
                expected: format!("{} arguments", params.len()),
                found: format!("{} arguments", arg_vals.len()),
            });
        }
        for (i, (p, v)) in params.iter().zip(arg_vals.into_iter()).enumerate() {
            let declared = fn_def.param_types.get(i + usize::from(self_first));
            local.insert(p.clone(), coerce_declared_float_width(declared, v));
        }
        let return_width = fn_def
            .return_type
            .as_ref()
            .and_then(declared_float_width_u32);
        return with_return_float_width(return_width, || {
            match eval_block(&fn_def.body, heap, &mut local, scope.functions) {
                Err(RuntimeError::TermReturn(v)) => {
                    Ok(coerce_declared_float_width(fn_def.return_type.as_ref(), v))
                }
                other => other,
            }
        });
    }
    // 2026-08-22 (Phase 7b, SPEC §9.5): INSTANCE member dispatch — the body
    // runs with the instance's slots and ports bound as names (the same
    // view the typechecker gives members); slot writes reflect back into
    // the instance so callers holding the identity observe mutations.
    if let Value::Instance { type_name, fields } = &recv_val {
        let key = format!("{}::{}", type_name, name);
        let fn_def = scope
            .functions
            .get(&key)
            .ok_or_else(|| RuntimeError::UndefinedFunction(key.clone()))?;
        let mut params = fn_def.parameters.clone();
        let mut local = function_scope(fn_def, scope.bindings);
        {
            let f = fields.borrow();
            for (k, v) in f.iter() {
                local.insert(k.clone(), v.clone());
            }
        }
        // A Self-first signature receives the instance itself.
        let self_first = params.len() == arg_vals.len() + 1;
        if self_first {
            let recv_param = params.remove(0);
            local.insert(recv_param, recv_val.clone());
        }
        if params.len() != arg_vals.len() {
            return Err(RuntimeError::TypeError {
                expected: format!("{} arguments", params.len()),
                found: format!("{} arguments", arg_vals.len()),
            });
        }
        for (i, (p, v)) in params.iter().zip(arg_vals.into_iter()).enumerate() {
            let declared = fn_def.param_types.get(i + usize::from(self_first));
            local.insert(p.clone(), coerce_declared_float_width(declared, v));
        }
        let return_width = fn_def
            .return_type
            .as_ref()
            .and_then(declared_float_width_u32);
        let result = with_return_float_width(return_width, || {
            match eval_block(&fn_def.body, heap, &mut local, scope.functions) {
                Err(RuntimeError::TermReturn(v)) => {
                    Ok(coerce_declared_float_width(fn_def.return_type.as_ref(), v))
                }
                other => other,
            }
        });
        // Write back slot values (ports are EventQ handles — never rebound).
        {
            let mut f = fields.borrow_mut();
            for (k, v) in local.iter() {
                if !matches!(v, Value::EventQ(_)) && f.contains_key(k) {
                    f.insert(k.clone(), v.clone());
                }
            }
        }
        return result;
    }
    Ok(scope.bindings.get(name).cloned().unwrap_or(Value::Void))
}

/// The three optional slice bounds (`array[start:end:stride]`), borrowed.
struct SliceBounds<'a> {
    start: Option<&'a Expr>,
    end: Option<&'a Expr>,
    stride: Option<&'a Expr>,
}

/// 2026-08-06 (Slice F): `array[start:end:stride]` — Python-style slicing
/// (SPEC §16.5) over raw `Bits` (string/bytes content) and `Product`
/// (list/tuple). Bounds follow the CPython algorithm: negative indices wrap,
/// out-of-range bounds clamp, defaults are start=0/end=len/stride=1, and a
/// negative stride walks the sequence in reverse. Stride 0 is an error.
fn eval_slice(
    array: &Expr,
    bounds: SliceBounds<'_>,
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    let arr = eval_expr(array, heap, bindings, functions)?;
    let start = eval_opt_int(bounds.start, heap, bindings, functions)?;
    let end = eval_opt_int(bounds.end, heap, bindings, functions)?;
    let stride = match bounds.stride {
        Some(s) => eval_expr(s, heap, bindings, functions)?
            .as_i64()
            .ok_or_else(|| RuntimeError::TypeError {
                expected: "an integer slice stride".into(),
                found: "non-integer stride".into(),
            })?,
        None => 1,
    };
    match arr {
        Value::Bits(bytes) => {
            let sel = slice_indices(bytes.len(), start, end, stride)?;
            Ok(Value::bits(sel.into_iter().map(|i| bytes[i]).collect()))
        }
        Value::Product { fields, names } => {
            let sel = slice_indices(fields.len(), start, end, stride)?;
            let sliced: Vec<Value> = sel.iter().map(|&i| fields[i].clone()).collect();
            let sliced_names = names.map(|ns| {
                Arc::new(
                    ns.iter()
                        .enumerate()
                        .filter(|(i, _)| sel.contains(i))
                        .map(|(_, n)| n.clone())
                        .collect(),
                )
            });
            Ok(Value::Product {
                fields: Rc::new(sliced),
                names: sliced_names,
            })
        }
        other => Err(RuntimeError::TypeError {
            expected: "a sliceable value (string or list)".into(),
            found: describe_value(&other),
        }),
    }
}

/// Evaluate an optional slice bound expression to an optional integer.
fn eval_opt_int(
    opt: Option<&Expr>,
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Option<i64>, RuntimeError> {
    match opt {
        Some(e) => eval_expr(e, heap, bindings, functions)?
            .as_i64()
            .map(Some)
            .ok_or_else(|| RuntimeError::TypeError {
                expected: "an integer slice bound".into(),
                found: "non-integer bound".into(),
            }),
        None => Ok(None),
    }
}

/// CPython `slice.indices` normalization: map (start, stop, step) to the
/// concrete index list. Negative bounds wrap by length; positive-step
/// clamps into [0, len], negative-step into [-1, len-1]; step 0 is an error.
fn slice_indices(
    length: usize,
    start: Option<i64>,
    stop: Option<i64>,
    step: i64,
) -> Result<Vec<usize>, RuntimeError> {
    if step == 0 {
        return Err(RuntimeError::TypeError {
            expected: "a non-zero slice stride".into(),
            found: "stride 0".into(),
        });
    }
    let len = length as i64;
    if step > 0 {
        let lo = start.map(|s| wrap_bound(s, len)).unwrap_or(0).clamp(0, len);
        let hi = stop
            .map(|s| wrap_bound(s, len))
            .unwrap_or(len)
            .clamp(0, len);
        let mut out = Vec::new();
        let mut i = lo;
        while i < hi {
            out.push(i as usize);
            i += step;
        }
        Ok(out)
    } else {
        let lo = start
            .map(|s| wrap_bound(s, len))
            .unwrap_or(len - 1)
            .clamp(-1, len - 1);
        let hi = stop
            .map(|s| wrap_bound(s, len))
            .unwrap_or(-1)
            .clamp(-1, len - 1);
        let mut out = Vec::new();
        let mut i = lo;
        while i > hi {
            out.push(i as usize);
            i += step;
        }
        Ok(out)
    }
}

/// Negative slice bounds wrap by the sequence length (Python convention).
fn wrap_bound(v: i64, len: i64) -> i64 {
    if v < 0 { v + len } else { v }
}

/// 2026-08-06 (Slice G): value-side reflection (typechecker's D1 table is the
/// authority on kind/target validity; this is the value computation).
/// Runtime targets: `Len` (String char count, product/sum field count),
/// `Absolute` (Int/Float abs). Compile-time targets: `Size`/`Bytes`
/// (field count or byte length), `Type` (the value's category string, or the
/// sum-variant name for a Sum). Unhandled targets return Void.
fn eval_reflect(
    recv: &Expr,
    name: &str,
    kind: ReflectKind,
    heap: &mut VirtualHeap,
    scope: &mut EvalScope,
) -> Result<Value, RuntimeError> {
    // Reflection is read-only. Borrow simple places (`entries::Length`,
    // `state.entries::Length`, `entries[i]::Length`) so a count or category
    // query does not clone the whole container first.
    let owned;
    let val: &Value = if let Some((value, depth)) = bound_place(recv, scope.bindings) {
        for _ in 0..depth {
            charge_fuel()?;
        }
        value
    } else {
        owned = eval_expr(recv, heap, scope.bindings, scope.functions)?;
        &owned
    };
    // 2026-11-21 (wave-9, one caret): `::` is the only surface spelling, so
    // every property dispatches by NAME here, not by tag. The old tag-matched
    // arms (Length/Ptr/Ready were "runtime"; Size/Bytes/Type/Element were
    // "compile-time") carried no semantic: runtime `Size` was deleted
    // (2026-08-14 §6a) and `Length` on a Vector is the same type fold
    // compile-time `Size` is. The property row decides.
    let _ = kind;
    match name {
        // Event port readiness — per-instance stored state.
        "Ready" => match val {
            Value::EventQ(q) => {
                let slot = q.borrow();
                Ok(Value::Atom(Atom::Bool(slot.ready)))
            }
            other => Err(RuntimeError::TypeError {
                expected: "an Event port for::Ready".into(),
                found: describe_value(other),
            }),
        },
        // Stored byte length (the [len] header). The UTF8 CHARACTER count is
        // the `CharCount#` intrinsic (a computed scan; SPEC §17.1/§17.3).
        "Length" => match val {
            Value::Bits(_) => {
                let bytes = val.string_bytes(heap).unwrap_or_default();
                Ok(Value::int(bytes.len() as i64))
            }
            (Value::Product { fields, .. }
            | Value::Sum {
                payload: fields, ..
            }) => Ok(Value::int(fields.len() as i64)),
            _ => Ok(Value::Void),
        },
        // 2026-08-14 (§6a.1 item 8): `::Size` and `::Bytes` are SPLIT —
        // `::Size` is the compile-time shape (a vector's element count; a
        // Product/Sum's field count; 1 for a scalar), matching the codegen's
        // vector_element_count; `::Bytes` is the stored BYTE length of a
        // Bits value. They were wrongly grouped before (Size returned byte
        // length).
        "Size" => match val {
            (Value::Product { fields, .. }
            | Value::Sum {
                payload: fields, ..
            }) => Ok(Value::int(fields.len() as i64)),
            _ => Ok(Value::int(1)),
        },
        // 2026-12-10 (type-facts plan): `::StorageClass` is COMPILE-TIME reflection
        // of what the compiler made of a value. The interpreter has no
        // materialisation view, so it answers `Unknown` and says so rather than
        // guessing a shape the backend did not pick.
        "StorageClass" => Ok(Value::int(
            crate::analysis::coll_storage::StorageClassArm::Unknown.number(),
        )),
        "Bytes" => match val {
            Value::Bits(bytes) => Ok(Value::int(bytes.len() as i64)),
            (Value::Product { fields, .. }
            | Value::Sum {
                payload: fields, ..
            }) => Ok(Value::int(fields.len() as i64)),
            // 2026-10-25: scalar `Bytes` is the value width, matching codegen's
            // non-string type_size path. The strict JSON integer accumulator
            // derives its minimum from `0::Bytes`; returning Void made the
            // reference reject every integer parse.
            Value::Data(_) | Value::Atom(Atom::Int(_)) | Value::Atom(Atom::Float(_)) => {
                Ok(Value::int(8))
            }
            Value::Atom(Atom::Bool(_)) => Ok(Value::int(1)),
            Value::Atom(Atom::Char(_)) => Ok(Value::int(4)),
            _ => Ok(Value::Void),
        },
        // `Type` (compile-time) is a frozen descriptor: the protocol category
        // code (must match the codegen's type_category_code, rule #4).
        "Type" => Ok(Value::int(reflect_type_code(val))),
        // 2026-08-14 (boundary plan): `Element` (compile-time) = the ELEMENT
        // type's category code of an iterable value — a `String` operand's
        // chars (`Char`), a Product's field sequence, a Range's counter
        // (`Int`). Matches the codegen's `::Element` fold (rule #4 parity).
        "Element" => Ok(Value::int(reflect_element_code(val))),
        _ => Ok(Value::Void),
    }
}

/// 2026-08-06 (Phase 8): the semantic category code for `Type` reflection —
/// must match backend/llvm/emit_expr.rs type_category_code.
/// Codes: Int=0, Float=1, Bool=2, Char=3, Bits=4, Product=5, Sum=6,
/// Ref=7, Closure=8, Void=9.
fn reflect_type_code(v: &Value) -> i64 {
    if let Value::Alias(cell) = v {
        return reflect_type_code(&cell.borrow());
    }
    match v {
        Value::Alias(_) | Value::Pointer { .. } => 7,
        Value::Atom(Atom::Int(_)) => 0,
        Value::Atom(Atom::Float(_)) => 1,
        Value::Atom(Atom::Float32(_)) => 1,
        Value::Atom(Atom::Float16(_)) => 1,
        Value::Atom(Atom::Bool(_)) => 2,
        Value::Atom(Atom::Char(_)) => 3,
        Value::Bits(_) => 4,
        Value::Product { .. } => 5,
        // A trait object marshals as its inner payload (the concrete value);
        // the trait/concrete names are compile-time dispatch metadata.
        Value::Dyn { inner, .. } => reflect_type_code(inner),
        // Ports marshal through their current payload; instances as products
        // of their field values.
        Value::EventQ(q) => {
            let slot = q.borrow();
            match &slot.payload {
                Some(p) => reflect_type_code(p),
                None => 9, // Void when no event is pending
            }
        }
        Value::Instance { fields, .. } => {
            let vals: Vec<Value> = fields.borrow().values().cloned().collect();
            reflect_type_code(&Value::Product {
                fields: Rc::new(vals),
                names: None,
            })
        }
        Value::Sum { .. } => 6,
        Value::Data(_) => 4,
        Value::Ref(_) => 7,
        Value::Closure { .. } => 8,
        Value::Range { .. } => 10,
        Value::Void => 9,
        // A placeholder never escapes a binding read; this branch keeps
        // reflection total if a caller inspects the raw binding map.
        Value::UninitializedFloat(_) => 9,
    }
}

/// 2026-08-14 (boundary plan): the ELEMENT type's category code of an iterable
/// value, for `x::Element`. A `String` operand iterates `Char` (SPEC §17.2);
/// a Product's element is the category of its first field (the field sequence
/// is the element sequence); a Range iterates `Int` counters. Must agree with
/// the codegen's fold of the receiver's static element type (rule #4 parity) —
/// the typechecker is the authority on validity; this is the value computation.
fn reflect_element_code(v: &Value) -> i64 {
    match v {
        Value::Bits(_) => 3, // Char — a `String` operand iterates codepoints
        Value::Product { fields, .. } => fields.first().map(reflect_type_code).unwrap_or(5), // empty product → its own category (Product)
        Value::Range { .. } => 0, // Int counter
        Value::Sum { .. } => 6,
        other => reflect_type_code(other),
    }
}

/// 2026-08-06 (Slice C): Evaluate a match expression. The scrutinee is
/// matched against each arm in order: a pattern match with the arm's bindings
/// in scope, then a `when` guard if present. The first arm whose pattern
/// matches AND guard passes wins; its body runs with the pattern bindings.
/// No arm matching is a non-exhaustive match error.
///
/// 2026-10-06 (BUGS.md "json.bv array parsing hangs in the interpreter"): the
/// arm body used to be evaluated against a CLONE of `bindings`, so a
/// block-bodied arm — the parser routes every `match` to `Expr::Match`, whose
/// arms may hold `Expr::Block` of statements — discarded all of its writes.
/// json's `parse_array_elems` therefore never advanced `pos` and its `txn`
/// postcondition never held: the convergence loop spun forever. Pattern
/// bindings are now installed on the LIVE map (arm-scoped via `BindingScope`)
/// so the body's writes (`x = …`, `coll <- …`, `term`) reach the caller.
fn eval_match(
    scrutinee: &Expr,
    arms: &[MatchArm],
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    let val = eval_expr(scrutinee, heap, bindings, functions)?;
    for arm in arms {
        // Test the pattern against a SCRATCH map (a failed match may leave
        // partial bindings). On success install its bindings on the live map.
        // pattern_match only inserts bindings; it never reads existing ones.
        let mut scratch = HashMap::with_capacity(4);
        if !match_with_bounds(&arm.pattern, &val, &mut scratch, &mut |e| {
            eval_expr(e, heap, bindings, functions).map(Some)
        })? {
            continue;
        }
        let scope = BindingScope::install(bindings, &scratch);
        if let Some(guard) = &arm.guard {
            let gv = eval_expr(guard, heap, bindings, functions);
            let passes = matches!(&gv, Ok(v) if v.is_true());
            if !passes {
                scope.restore(bindings);
                gv?; // a guard ERROR propagates; Ok(false) tries the next arm
                continue;
            }
        }
        let out = eval_expr(&arm.body, heap, bindings, functions);
        scope.restore(bindings);
        return out;
    }
    Err(RuntimeError::NonExhaustiveMatch(describe_value(&val)))
}

/// 2026-12-26: a lexical binder replaces one slot in the live environment.
/// Restore displaced slots in reverse declaration order, including repeated
/// shadowing. Keep ordinary writes and existing aliases live across the scope.
/// Remove when the interpreter stores values by resolved binding identity.
#[derive(Default)]
struct BindingScope {
    saved: Vec<(String, Option<Value>)>,
}

impl BindingScope {
    fn install(live: &mut HashMap<String, Value>, scratch: &HashMap<String, Value>) -> Self {
        let mut names: Vec<_> = scratch.keys().collect();
        names.sort();
        let mut scope = Self::default();
        for name in names {
            scope.bind(live, name, Some(scratch[name].clone()));
        }
        scope
    }

    fn bind(&mut self, live: &mut HashMap<String, Value>, name: &str, value: Option<Value>) {
        let previous = bind_local(live, name, value);
        self.saved.push((name.to_string(), previous));
    }

    fn restore(self, live: &mut HashMap<String, Value>) {
        for (name, old) in self.saved.into_iter().rev() {
            match old {
                Some(v) => {
                    live.insert(name, v);
                }
                None => {
                    live.remove(&name);
                }
            }
        }
    }
}

/// Match a pattern against a value, inserting pattern bindings into
/// `bindings`. A failed match may leave partial bindings — callers use a
/// scratch binding map per arm. `EnumVariant` matches the derive CEGIS
/// `Sum { name, payload }` carrier; `Tuple` matches `Product`.
pub fn pattern_match(pat: &Pattern, val: &Value, bindings: &mut HashMap<String, Value>) -> bool {
    match_with_bounds(pat, val, bindings, &mut |e| Ok(literal_pattern_value(e))).unwrap_or(false)
}

// 2027-01-01 §11.3.1: keep binding scratch separate from the live evaluation
// environment until the whole pattern succeeds. The literal API has no heap.
fn match_with_bounds(
    pat: &Pattern,
    val: &Value,
    bindings: &mut HashMap<String, Value>,
    bound: &mut dyn FnMut(&Expr) -> Result<Option<Value>, RuntimeError>,
) -> Result<bool, RuntimeError> {
    Ok(match pat {
        Pattern::Wildcard => true,
        Pattern::Binding(name) => {
            bindings.insert(name.clone(), val.clone());
            true
        }
        // 2026-08-22 (spec-conformance plan Phase 3, SPEC §8.4): a typed
        // binding matches when the VALUE carries the member's dynamic shape.
        // Atom members (Int/Float/Bool/Char) are checked by variant; String
        // members match the Bits representation (the interpreter's string
        // carrier). Types with no dynamic shape in the interpreter (custom
        // structs, generics) bind unconditionally — their membership is
        // guaranteed statically by the typechecker.
        Pattern::TypedBinding(name, ty) => {
            let ok = value_has_type_shape(ty, val);
            if ok {
                bindings.insert(name.clone(), val.clone());
            }
            ok
        }
        Pattern::Literal(lit) => match literal_pattern_value(lit) {
            Some(lv) => &lv == val,
            None => false,
        },
        Pattern::Range(start, end) | Pattern::RangeInclusive(start, end) => {
            let (Some(lo), Some(hi)) = (bound(start)?, bound(end)?) else {
                return Ok(false);
            };
            ordered_compare(&lo, val, |a, b| a <= b, |a, b| a <= b)
                && if matches!(pat, Pattern::RangeInclusive(..)) {
                    ordered_compare(val, &hi, |a, b| a <= b, |a, b| a <= b)
                } else {
                    ordered_compare(val, &hi, |a, b| a < b, |a, b| a < b)
                }
        }
        Pattern::Multi(ps) => {
            for sp in ps {
                let mut trial = HashMap::new();
                if match_with_bounds(sp, val, &mut trial, bound)? {
                    bindings.extend(trial);
                    return Ok(true);
                }
            }
            false
        }
        Pattern::Tuple(_) | Pattern::EnumVariant(..) => match_fields(pat, val, bindings, bound)?,
    })
}

fn match_fields(
    pat: &Pattern,
    val: &Value,
    bindings: &mut HashMap<String, Value>,
    bound: &mut dyn FnMut(&Expr) -> Result<Option<Value>, RuntimeError>,
) -> Result<bool, RuntimeError> {
    let (patterns, values) = match (pat, val) {
        (Pattern::Tuple(ps), Value::Product { fields, .. }) => (ps, fields),
        // Qualified paths and bare tags denote the same variant.
        (Pattern::EnumVariant(name, ps), Value::Sum { name: tag, payload })
            if name.rsplit("::").next() == tag.rsplit("::").next() =>
        {
            (ps, payload)
        }
        _ => return Ok(false),
    };
    if patterns.len() != values.len() {
        return Ok(false);
    }
    for (p, v) in patterns.iter().zip(values.iter()) {
        if !match_with_bounds(p, v, bindings, bound)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The value a literal pattern denotes — no evaluation, only literals.
/// Non-literal expressions in a pattern position fail to match.
fn literal_pattern_value(lit: &Expr) -> Option<Value> {
    match lit {
        Expr::Decimal(n) => Some(Value::int(*n)),
        Expr::TaggedLiteral(n, _) => Some(Value::int(*n)),
        Expr::Float(f) => Some(float_literal_value(*f, None)),
        Expr::Bool(b) => Some(Value::bool(*b)),
        Expr::Char(c) => Some(Value::char(*c)),
        Expr::Quoted(bytes) | Expr::TaggedQuotedLiteral(bytes, _) => {
            Some(Value::bits(bytes.clone()))
        }
        _ => None,
    }
}

/// 2026-08-01: Native evaluation for plugin intercepts — the reference
/// implementation of the lowercase macros. The build path rewrites these
/// to stdlib/intrinsic calls at the Parsed stage; this path keeps the
/// interpreter correct when it runs the raw AST. Format strings parse
/// identically to codegen via crate::plugin::print_plugin::checked_format.
fn eval_intercept(
    name: &str,
    receiver: Option<&Expr>,
    args: &[Expr],
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    // 2026-09-16 (Bug A): a chained plugin call (`obj.print!(x)`) passes the
    // receiver as the first argument (UFCS-style) — it is evaluated (side
    // effects preserved) and reaches the plugin as args[0]. It is no longer
    // silently dropped.
    let full_args: Vec<Expr> = match receiver {
        Some(r) => {
            let mut v = vec![(*r).clone()];
            v.extend(args.iter().cloned());
            v
        }
        None => args.to_vec(),
    };
    match name {
        "print" | "println" => eval_print_macro(name, &full_args, heap, bindings, functions),
        "get_env" => {
            let key = eval_string_arg(&full_args, heap, bindings, functions)?;
            let val = crate::host::with_host(|host| host.env_get(&key))
                .map_err(RuntimeError::Host)?
                .unwrap_or_default();
            Ok(Value::bits(val.into_bytes()))
        }
        "get_env_int" => {
            let key = eval_string_arg(&full_args, heap, bindings, functions)?;
            let val = crate::host::with_host(|host| host.env_get(&key))
                .map_err(RuntimeError::Host)?
                .unwrap_or_default();
            Ok(i64_to_bits(val.parse::<i64>().unwrap_or(0)))
        }
        // Deprecated PascalCase names — rejected by the typechecker with a
        // rename hint in the build path; mirrored here for interpreter parity.
        "Print" | "PrintLn" => Err(RuntimeError::UnsupportedIntrinsic(format!(
            "'{}!' is deprecated — use the lowercase 'print!' / 'println!' macros",
            name
        ))),
        "GetEnvInt" | "GetEnv" | "GetEnvOrDefault" => {
            Err(RuntimeError::UnsupportedIntrinsic(format!(
                "'{}!' is deprecated — use the lowercase 'get_env_int!' / 'get_env!' macros",
                name
            )))
        }
        _ => Err(RuntimeError::UnsupportedIntrinsic(format!(
            "plugin-intercept {}",
            name
        ))),
    }
}

/// Evaluate the print!/println! macro against runtime values.
fn eval_print_macro(
    name: &str,
    args: &[Expr],
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    let is_println = name == "println";
    if args.is_empty() {
        if is_println {
            // 2026-08-01 (audit): the newline is a Char literal printed through
            // the generic Print# path (line termination is the macro's job).
            print_value(&Value::Atom(Atom::Char('\n')), heap)?;
            return Ok(Value::Void);
        }
        return Err(RuntimeError::UnsupportedIntrinsic(
            "print! requires a value or a format-string argument".to_string(),
        ));
    }

    if let Expr::Quoted(fmt) = &args[0] {
        use crate::plugin::print_plugin::{FmtPart, checked_format};

        let parts =
            checked_format(fmt, args.len() - 1).map_err(RuntimeError::UnsupportedIntrinsic)?;
        let values = args[1..]
            .iter()
            .map(|arg| eval_expr(arg, heap, bindings, functions))
            .collect::<Result<Vec<_>, _>>()?;
        for part in parts {
            match part {
                FmtPart::Literal(segment) => emit_output_bytes(&segment)?,
                FmtPart::Argument(index) => print_value(&values[index], heap)?,
            }
        }
    } else {
        let value = eval_expr(&args[0], heap, bindings, functions)?;
        print_value(&value, heap)?;
    }

    if is_println {
        print_value(&Value::Atom(Atom::Char('\n')), heap)?;
    }
    Ok(Value::Void)
}

/// Print a runtime value by its representation: Float, integer, character,
/// boolean, or string bits — mirroring the generic `Print#` dispatch in
/// codegen. Bool prints true/false (its natural representation; an explicit
/// cast to Int is what yields 1/0), matching `print_bool`.
fn print_value(value: &Value, heap: &mut VirtualHeap) -> Result<(), RuntimeError> {
    match value {
        Value::Atom(Atom::Float(f)) => emit_output_text(&f.to_string())?,
        // 2026-11-19 (issue #137): a Float32 prints its f32 value (the
        // backend formats the narrowed storage, not a re-widened f64).
        Value::Atom(Atom::Float32(f)) => emit_output_text(&f.to_string())?,
        Value::Atom(Atom::Float16(f)) => emit_output_text(&f.to_string())?,
        Value::Atom(Atom::Int(n)) => emit_output_text(&n.to_string())?,
        Value::Atom(Atom::Bool(b)) => emit_output_text(if *b { "true" } else { "false" })?,
        Value::Atom(Atom::Char(c)) => emit_output_text(&c.to_string())?,
        Value::Bits(bytes) => {
            execute_intrinsic("Print#", &[Value::Bits(bytes.clone())], heap)?;
        }
        _ => {}
    }
    Ok(())
}

/// The longest prefix of `text` that is a decimal number, parsed as f64 —
/// strtod's contract for the corpus surface (the same rule `str_to_float`
/// implements in stdlib/cast_lanes.bv): skip leading whitespace, accept a sign,
/// digits with an optional dot, an optional exponent, and stop at the first
/// byte that cannot continue the number. No hex floats, no inf/nan literals.
fn parse_float_prefix(text: &str) -> f64 {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() && (bytes[i] as char).is_ascii_whitespace() {
        i += 1;
    }
    let start_number = i;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let mut seen_digit = false;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
        seen_digit = true;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        let dot = i;
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
            seen_digit = true;
        }
        if !seen_digit {
            // A lone dot is not a number; drop it from the slice.
            i = dot;
        }
    }
    if !seen_digit {
        return 0.0;
    }
    // Exponent: only consume it when at least one digit follows, so `1e` and
    // `1ex` keep the mantissa instead of losing the value.
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let mut j = i + 1;
        if j < bytes.len() && (bytes[j] == b'+' || bytes[j] == b'-') {
            j += 1;
        }
        let digits_start = j;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j > digits_start {
            i = j;
        }
    }
    text[start_number..i].parse::<f64>().unwrap_or(0.0)
}

/// Resolve a cast target type's protocol category through the casting graph
/// (Cast. universe properties) — the same source the LLVM backend uses, so
/// the interpreter's value conversion matches codegen. Never type-name
/// matching. The lazily-built default universe covers the bootstrap
/// primitives; custom types resolve to "Bit" (identity reinterpretation).
fn target_protocol_category(ty: &Type) -> String {
    known_target_protocol_category(ty).unwrap_or_else(|| "Data".into())
}

/// User-defined cast lanes invoked implicitly by `eval_expr`'s `Expr::Cast`
/// arm. Call-graph finalization unions their transitive binding dependencies
/// so a caller's dependency-scoped frame carries globals needed downstream.
pub(super) fn implicit_cast_lanes(ty: &Type) -> &'static [&'static str] {
    match target_protocol_category(ty).as_str() {
        "Int" => &["str_to_int"],
        "UInt" => &["str_to_uint"],
        "String" => &["char_to_str", "int_to_str", "float_to_str", "bool_to_str"],
        _ => &[],
    }
}

/// 2026-11-19 (issue #137): narrow a produced float to its declared storage
/// width. The width is DERIVED from the type universe — the same rows the
/// backend reads (`Float`/`Float32` carry bits=32; `Float64` bits=64) — so
/// the reference stores exactly what codegen stores, and a renamed or
/// user-declared binary32 type narrows without any name list here. Called
/// at the static-width positions: `let` bindings, parameter binding, cast
/// targets, and returns.
pub(super) fn coerce_declared_float_width(ty: Option<&Type>, val: Value) -> Value {
    let Some(bits) = ty.and_then(declared_float_bits) else {
        return val;
    };
    coerce_value_to_float_width(val, bits)
}

/// Convert a numeric value to a declared float storage width. Float literals
/// are already encoded at the target width at the leaf; this handles named
/// values and the one sanctioned integer-literal construction (`let f: Float =
/// 5`). It widens or narrows an existing float exactly as the backend's
/// `fp_cast_op`/`fpext`/`fptrunc` lane does.
fn coerce_value_to_float_width(val: Value, bits: u64) -> Value {
    // A same-width conversion must be an identity: f32↔f64 round trips quiet
    // signaling NaN payloads (the interpreter's f32 carrier is proof, not an
    // operation). Preserve the stored atom exactly when it already has the
    // target width.
    if val
        .float_width_bits()
        .is_some_and(|current| u64::from(current) == bits)
    {
        return val;
    }
    match val {
        Value::Atom(Atom::Float(f)) => Value::float_at_width(f, bits),
        Value::Atom(Atom::Float32(f)) => Value::float_at_width(f as f64, bits),
        Value::Atom(Atom::Float16(f)) => Value::float_at_width(f as f64, bits),
        Value::Atom(Atom::Int(n)) => Value::float_at_width(n as f64, bits),
        other => other,
    }
}

fn declared_float_bits(ty: &Type) -> Option<u64> {
    let (graph, universe) = cast_context();
    let row = universe.get(ty.universe_key()?)?;
    row.properties.get("Cast.Float")?;
    Some(graph.compute_bits(universe, ty).unwrap_or(row.max_bits))
}

// #285 (2026-12-16): reinterpret at the selected width. Decoding binary32
// as binary64 before narrowing rounds ordinary words to zero and loses
// NaN payloads. Retire this helper when typed casts own the raw-word lane.
fn reinterpret_float_word(bits: u64, ty: &Type) -> Value {
    match declared_float_bits(ty) {
        Some(16) => Value::float16(f16_bits_to_f32(bits as u16)),
        Some(32) => Value::float32(f32::from_bits(bits as u32)),
        _ => Value::float(f64::from_bits(bits)),
    }
}

/// Preserve the distinction between a registered Data category and an unknown
/// type when testing membership; unknown types are only identity-cast fallbacks.
pub(super) fn known_target_protocol_category(ty: &Type) -> Option<String> {
    let (graph, universe) = cast_context();
    if ty.universe_key().is_some_and(|key| !universe.contains(key)) {
        return None;
    }
    Some(graph.type_to_protocol(universe, ty).0)
}

fn cast_context() -> &'static (
    crate::casting::graph::CastingGraph,
    crate::type_universe::TypeUniverse,
) {
    use crate::{casting::graph::CastingGraph, type_universe::TypeUniverse};
    use std::sync::OnceLock;
    static CTX: OnceLock<(CastingGraph, TypeUniverse)> = OnceLock::new();
    CTX.get_or_init(|| (CastingGraph::new(), TypeUniverse::new()))
}

/// Evaluate args[0] and decode it as a string (Bits) for env-var keys.
/// 2026-08-13 (pack): `x as Bits<N>` truncates an integer value to N bits
/// (the cast width assertion, mirroring the backend's `trunc i{N}`). Bits<0>
/// is a zero-width domain; Bits<64> is identity.
fn eval_bits_cast(v: Value, bits: u64) -> Value {
    match v {
        Value::Data(word) => eval_bits_cast(Value::int(word as i64), bits),
        Value::Atom(Atom::Int(n)) => {
            let masked = if bits < 64 {
                let mask = if bits == 0 { 0u64 } else { (1u64 << bits) - 1 };
                n as u64 & mask
            } else {
                n as u64
            };
            Value::Atom(Atom::Int(masked as i64))
        }
        other => other,
    }
}

fn eval_string_arg(
    args: &[Expr],
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<String, RuntimeError> {
    let value = eval_expr(&args[0], heap, bindings, functions)?;
    match value {
        Value::Bits(bytes) => Ok(String::from_utf8_lossy(&bytes).to_string()),
        other => Err(RuntimeError::TypeError {
            expected: "String".into(),
            found: format!("{other:?}"),
        }),
    }
}

/// Ordered numeric comparison: a Float operand promotes the comparison to f64;
/// otherwise the operands compare as i64. Non-numeric operands are false.
/// 2026-11-13 (BUGS.md interpreter float relationals): Lt/Gt/Le/Ge previously
/// read `as_i64()` only, so every Float comparison fell through to `false`;
/// this made the reference interpreter disagree with native code for all float
/// ordering (on which the `test { expect … }` runner depends).
fn ordered_compare(
    lv: &Value,
    rv: &Value,
    int_pred: fn(i64, i64) -> bool,
    float_pred: fn(f64, f64) -> bool,
) -> bool {
    if lv.is_float() || rv.is_float() {
        return match (lv.as_number_f64(), rv.as_number_f64()) {
            (Some(a), Some(b)) => float_pred(a, b),
            _ => false,
        };
    }
    match (lv.as_i64(), rv.as_i64()) {
        (Some(a), Some(b)) => int_pred(a, b),
        _ => false,
    }
}

/// Evaluate a binary operation.
fn eval_binary_op(
    kind: &BinaryOpKind,
    lhs: &Expr,
    rhs: &Expr,
    heap: &mut VirtualHeap,
    scope: &mut EvalScope,
) -> Result<Value, RuntimeError> {
    // 2026-10-06 (BUGS.md "json.bv array parsing hangs in the interpreter"):
    // `&&`/`||` SHORT-CIRCUIT — the backend and the C reference do, and
    // contracts rely on it (`[pos >= CharCount#(s) || !is_digit(char_at(s,pos))]`
    // must not read past the end). This must happen BEFORE the RHS is
    // evaluated for width priming below.
    match kind {
        BinaryOpKind::And => {
            let lv = eval_expr(lhs, heap, scope.bindings, scope.functions)?;
            if !lv.is_true() {
                return Ok(Value::Atom(Atom::Bool(false)));
            }
            let rv = eval_expr(rhs, heap, scope.bindings, scope.functions)?;
            return Ok(Value::Atom(Atom::Bool(rv.is_true())));
        }
        BinaryOpKind::Or => {
            let lv = eval_expr(lhs, heap, scope.bindings, scope.functions)?;
            if lv.is_true() {
                return Ok(Value::Atom(Atom::Bool(true)));
            }
            let rv = eval_expr(rhs, heap, scope.bindings, scope.functions)?;
            return Ok(Value::Atom(Atom::Bool(rv.is_true())));
        }
        _ => {}
    }
    // 2026-12-23: a direct float literal next to a float-typed peer is
    // evaluated at that peer's declared width (matching the backend's
    // operand priming). Evaluate the non-literal side once and prime the
    // pure literal; when both are literals the default binary32 applies.
    let lhs_lit = is_direct_float_literal(lhs);
    let rhs_lit = is_direct_float_literal(rhs);
    let (lv, rv) = if lhs_lit && !rhs_lit {
        let rv = eval_expr(rhs, heap, scope.bindings, scope.functions)?;
        let width = rv.float_width_bits();
        let lv = eval_expr_with_width(lhs, width, heap, scope.bindings, scope.functions)?;
        (lv, rv)
    } else {
        let lv = eval_expr(lhs, heap, scope.bindings, scope.functions)?;
        let rv = if rhs_lit && !lhs_lit {
            let width = lv.float_width_bits();
            eval_expr_with_width(rhs, width, heap, scope.bindings, scope.functions)?
        } else {
            eval_expr(rhs, heap, scope.bindings, scope.functions)?
        };
        (lv, rv)
    };

    match kind {
        BinaryOpKind::Add => {
            // 2026-08-03: `+` is string concat for String/Blob operands (the
            // Concat op). The backend routes +-on-strings to concat via the
            // string_concat rewrite; the interpreter must match (rule 4).
            if let (Some(a), Some(b)) = (lv.string_bytes(heap), rv.string_bytes(heap)) {
                let mut out = a;
                out.extend_from_slice(&b);
                return Ok(Value::bits(out));
            }
            // Simplified: try arithmetic, fall back to intrinsic
            let la = lv.as_i64();
            let ra = rv.as_i64();
            match (la, ra) {
                (Some(a), Some(b)) => Ok(i64_to_bits(a.wrapping_add(b))),
                _ => execute_intrinsic("Add#", &[lv, rv], heap),
            }
        }
        BinaryOpKind::Concat => {
            // 2026-08-03: `++`/Concat — string concatenation (interpreter
            // reference for the backend's Concat emitter).
            if let (Some(a), Some(b)) = (lv.string_bytes(heap), rv.string_bytes(heap)) {
                let mut out = a;
                out.extend_from_slice(&b);
                return Ok(Value::bits(out));
            }
            execute_intrinsic("Concat#", &[lv, rv], heap)
        }
        BinaryOpKind::Sub => {
            let la = lv.as_i64();
            let ra = rv.as_i64();
            match (la, ra) {
                (Some(a), Some(b)) => Ok(i64_to_bits(a.wrapping_sub(b))),
                _ => execute_intrinsic("Sub#", &[lv, rv], heap),
            }
        }
        BinaryOpKind::Mul => {
            let la = lv.as_i64();
            let ra = rv.as_i64();
            match (la, ra) {
                (Some(a), Some(b)) => Ok(i64_to_bits(a.wrapping_mul(b))),
                _ => execute_intrinsic("Mul#", &[lv, rv], heap),
            }
        }
        BinaryOpKind::Eq => {
            // 2026-08-01 (B1): content equality — two Strings are equal when
            // their payload bytes match, not when they live at the same
            // address. string_bytes() derefs both representations (raw Bits
            // and heap handles); when BOTH operands are Strings, compare
            // content. Otherwise fall through to numeric equality (ints,
            // floats, bools). This is the interpreter-first half of B1 (rule
            // #4); the LLVM backend mirrors it in emit_expr.rs.
            match (lv.string_bytes(heap), rv.string_bytes(heap)) {
                (Some(a), Some(b)) => Ok(Value::Atom(Atom::Bool(a == b))),
                // 2026-11-13 (BUGS.md interpreter float relationals): a Float
                // operand compares in the f64 domain. Reading as_i64() alone
                // returned None for both Floats, so `None == None` made every
                // float equality spuriously true in the interpreter.
                _ if lv.is_float() || rv.is_float() => Ok(Value::Atom(Atom::Bool(
                    match (lv.as_number_f64(), rv.as_number_f64()) {
                        (Some(a), Some(b)) => a == b,
                        _ => false,
                    },
                ))),
                _ => Ok(Value::Atom(Atom::Bool(lv.as_i64() == rv.as_i64()))),
            }
        }
        BinaryOpKind::Lt => Ok(Value::Atom(Atom::Bool(ordered_compare(
            &lv,
            &rv,
            |a, b| a < b,
            |a, b| a < b,
        )))),
        BinaryOpKind::Gt => Ok(Value::Atom(Atom::Bool(ordered_compare(
            &lv,
            &rv,
            |a, b| a > b,
            |a, b| a > b,
        )))),
        BinaryOpKind::Le => Ok(Value::Atom(Atom::Bool(ordered_compare(
            &lv,
            &rv,
            |a, b| a <= b,
            |a, b| a <= b,
        )))),
        BinaryOpKind::Ge => Ok(Value::Atom(Atom::Bool(ordered_compare(
            &lv,
            &rv,
            |a, b| a >= b,
            |a, b| a >= b,
        )))),
        BinaryOpKind::Neq => {
            // 2026-08-01 (B1): content inequality — mirrors the Eq arm above
            // (deref both Strings, compare payload bytes).
            match (lv.string_bytes(heap), rv.string_bytes(heap)) {
                (Some(a), Some(b)) => Ok(Value::Atom(Atom::Bool(a != b))),
                // 2026-11-13 (BUGS.md interpreter float relationals): mirror the
                // Eq arm — Float operands compare in the f64 domain.
                _ if lv.is_float() || rv.is_float() => Ok(Value::Atom(Atom::Bool(
                    match (lv.as_number_f64(), rv.as_number_f64()) {
                        (Some(a), Some(b)) => a != b,
                        _ => false,
                    },
                ))),
                _ => Ok(Value::Atom(Atom::Bool(lv.as_i64() != rv.as_i64()))),
            }
        }
        BinaryOpKind::BitAnd | BinaryOpKind::BitOr | BinaryOpKind::BitXor => {
            // 2026-10-19 (BUGS.md 2026-10-18, interpreter compound-expression
            // defect — ROOT CAUSE): the B1 string default dereferenced INT
            // atoms as heap strings whenever the integer VALUE collided with
            // a live heap address — `(a << 16) | (b << 8)` produced large
            // integers, large integers landed inside live allocations, and
            // the byte-wise string path mangled them into stale-looking
            // values. The ambiguity is unfixable at the Value level (Int
            // atoms ARE the int representation), so the BITWISE OP now
            // disambiguates: two Int atoms are INTEGERS (the backend emits
            // integer ops — Rule 5 parity); the B1 string default applies
            // only to genuine `Value::Bits` byte strings.
            match (&lv, &rv) {
                (Value::Atom(Atom::Int(_)), Value::Atom(Atom::Int(_))) => {
                    execute_intrinsic(&format!("{:?}#", kind), &[lv, rv], heap)
                }
                _ => {
                    // 2026-08-01 (B1): String bitwise defaults — operate on content
                    // bytes and return a NEW string of the same length (interpreter
                    // half of B1; the backend mirrors it with briev_str_band/bor/bxor).
                    // When both operands deref as strings, apply the byte-wise op.
                    match (lv.string_bytes(heap), rv.string_bytes(heap)) {
                        (Some(a), Some(b)) => {
                            if a.len() != b.len() {
                                return Err(RuntimeError::TypeError {
                                    expected: "String bitwise operands of equal length".into(),
                                    found: format!("{} vs {} bytes", a.len(), b.len()),
                                });
                            }
                            let result: Vec<u8> = a
                                .iter()
                                .zip(b.iter())
                                .map(|(x, y)| match kind {
                                    BinaryOpKind::BitAnd => x & y,
                                    BinaryOpKind::BitOr => x | y,
                                    _ => x ^ y,
                                })
                                .collect();
                            Ok(Value::bits(result))
                        }
                        _ => {
                            // 2026-08-03: Non-string operands fall through to
                            // the integer bitwise intrinsics (BitAnd#/BitOr#/BitXor#).
                            execute_intrinsic(&format!("{:?}#", kind), &[lv, rv], heap)
                        }
                    }
                }
            }
        }
        _ => {
            // Pass through unknown operators as intrinsic calls
            let op_name = format!("{:?}#", kind);
            execute_intrinsic(&op_name, &[lv, rv], heap)
        }
    }
}

/// Evaluate a unary operation.
fn eval_unary_op(
    kind: &UnaryOpKind,
    expr: &Expr,
    expected_float_width: Option<u32>,
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    let val = eval_expr_with_width(expr, expected_float_width, heap, bindings, functions)?;
    match kind {
        UnaryOpKind::Neg => {
            // 2026-11-10 (fuzz finding): a Float must negate to a Float.
            // `as_i64()` returns None for a Float, so the old `unwrap_or(0)`
            // silently collapsed `-1.5` to `Int(0)`.
            if let Value::Atom(Atom::Float(f)) = &val {
                return Ok(Value::float(-f));
            }
            // 2026-11-19 (issue #137): binary32 storage negates in binary32
            // (the backend's fneg f32) — a Float32(-0.0) payload must keep
            // its sign bit, not fall through to the integer arm.
            if let Value::Atom(Atom::Float32(f)) = &val {
                return Ok(Value::float32(-f));
            }
            if let Value::Atom(Atom::Float16(f)) = &val {
                return Ok(Value::float16(-f));
            }
            let n = val.as_i64().unwrap_or(0);
            Ok(i64_to_bits(n.wrapping_neg()))
        }
        UnaryOpKind::Not => {
            let b = val.is_true();
            Ok(bool_to_bits(!b))
        }
        UnaryOpKind::BitNot => {
            // 2026-08-01 (B1): String unary bitwise default — complement each
            // content byte, same length (interpreter half; the backend emits
            // briev_str_bnot).
            if let Some(bytes) = val.string_bytes(heap) {
                return Ok(Value::bits(bytes.iter().map(|b| !b).collect()));
            }
            let n = val.as_i64().unwrap_or(0);
            Ok(i64_to_bits(!n))
        }
    }
}

/// Evaluate a block of statements.
fn eval_block(
    stmts: &[Statement],
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    let mut result = Value::Void;
    for stmt in stmts {
        result = eval_statement(stmt, heap, bindings, functions)?;
    }
    Ok(result)
}

/// Run lexical children against the live map, restoring declarations on
/// ordinary completion and on control signals such as `term` or `break`.
fn eval_scoped_block(
    stmts: &[Statement],
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    let mut scope = BindingScope::default();
    let result = stmts.iter().try_fold(Value::Void, |_, stmt| {
        eval_statement_in_scope(stmt, heap, bindings, functions, Some(&mut scope))
    });
    scope.restore(bindings);
    result
}

// ── 2026-10-16 (term-semantics plan §1): P-gated bare `term;` ──────────────
//
// A bare `term;` is the item asking "am I done?": the postcondition is
// evaluated AT the term site — met → return, unmet → continue. Lowering
// rewrites each bare `Term(None)` into `when P { term <void>; }` ONCE at
// FunctionDef construction, so every dispatch site (call, member dispatch,
// segment executor) shares the semantics without threading the contract
// through eval. A `Bool(true)` post (no P) lowers to an unconditional void
// return — trivially met. `Term(Some)` sites are untouched: defn
// value-terms return unconditionally; txn value-terms already gate at the
// body-end post check.

/// The void value a P-gated bare term returns: an empty block evaluates to
/// `Value::Void` (eval_block initializes its result that way).
fn term_void_expr() -> Expr {
    Expr::Block(vec![])
}

/// Lower every bare `term;` in `body` against the item's postcondition.
pub fn lower_bare_terms(body: &[Statement], post: &Expr) -> Vec<Statement> {
    body.iter()
        .map(|s| lower_stmt_bare_terms(s, post))
        .collect()
}

fn lower_stmt_bare_terms(s: &Statement, post: &Expr) -> Statement {
    match s {
        Statement::Term(None) => {
            let ret = Statement::Term(Some(term_void_expr()));
            match post {
                Expr::Bool(true) => ret,
                p => Statement::Guarded(p.clone(), vec![ret]),
            }
        }
        Statement::Guarded(c, b) => Statement::Guarded(c.clone(), lower_bare_terms(b, post)),
        Statement::Block(b) => Statement::Block(lower_bare_terms(b, post)),
        Statement::SyncBlock(b) => Statement::SyncBlock(lower_bare_terms(b, post)),
        Statement::Mutex(b) => Statement::Mutex(lower_bare_terms(b, post)),
        Statement::Defer(b) => Statement::Defer(lower_bare_terms(b, post)),
        Statement::Foreach {
            item,
            list,
            body,
            modifiers,
        } => Statement::Foreach {
            item: item.clone(),
            list: list.clone(),
            body: lower_bare_terms(body, post),
            modifiers: modifiers.clone(),
        },
        Statement::Match { expr, arms } => Statement::Match {
            expr: expr.clone(),
            arms: arms
                .iter()
                .map(|a| crate::ast::StmtMatchArm {
                    patterns: a.patterns.clone(),
                    body: lower_bare_terms(&a.body, post),
                })
                .collect(),
        },
        // InlineDefn is its OWN item — its bare terms target it, not the
        // enclosing callable. Left untouched.
        other => other.clone(),
    }
}

/// Evaluate an if expression.
fn eval_if(
    cond: &Expr,
    then: &Expr,
    else_: &Option<Box<Expr>>,
    heap: &mut VirtualHeap,
    scope: &mut EvalScope,
) -> Result<Value, RuntimeError> {
    let cv = eval_expr(cond, heap, scope.bindings, scope.functions)?;
    if cv.is_true() {
        eval_expr(then, heap, scope.bindings, scope.functions)
    } else if let Some(else_) = else_ {
        eval_expr(else_, heap, scope.bindings, scope.functions)
    } else {
        Ok(Value::Void)
    }
}

/// Evaluate a statement.
/// 2026-08-17 (foreach break): evaluate a `foreach` body once. Returns
/// `false` if the body executed a `break;` (the innermost foreach must stop
/// iterating). A `Break` is swallowed here — it never propagates outward.
/// `result` accumulates the last statement's value (the foreach's return
/// value), matching the pre-break semantics.
fn run_foreach_body(
    body: &[Statement],
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
    result: &mut Value,
) -> Result<bool, RuntimeError> {
    let mut scope = BindingScope::default();
    let outcome = body.iter().try_for_each(|stmt| {
        *result = eval_statement_in_scope(stmt, heap, bindings, functions, Some(&mut scope))?;
        Ok(())
    });
    scope.restore(bindings);
    match outcome {
        Ok(()) => Ok(true),
        Err(RuntimeError::Break) => Ok(false),
        Err(error) => Err(error),
    }
}

fn eval_arrow(
    (target, value, consume): (&Option<Box<Expr>>, &Expr, bool),
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    // 2027-01-02 (#347): match the scaffold's ExtractFrom for a
    // positional collection. Keep whole-value consumption for other
    // bindings until interpreter arrows dispatch checked op bodies.
    if consume
        && let Expr::Identifier(name) = value
        && let Some(Value::Product {
            fields,
            names: None,
        }) = bindings.get_mut(name)
    {
        let item = Rc::make_mut(fields).pop().ok_or(RuntimeError::Trap)?;
        arrow_write_target(target, None, item, true, bindings);
        return Ok(Value::Void);
    }
    let val = eval_expr(value, heap, bindings, functions)?;
    arrow_write_target(target, Some(value), val, consume, bindings);
    Ok(Value::Void)
}

/// 2026-10-06 (BUGS.md "List<T> + List<T> silently miscompiles", Rule 5
/// parity): the arrow's write half. The typechecker's dispatch
/// (`infer_statement` → `push_element_type`) routes `collection <- element` to
/// the target's `op InsertAt`; the backend emits the push (`emit_stmt`
/// `find_insert_strategy`). The interpreter only rebound the binding, so EVERY
/// list accumulator in the reference (`result <- list[i]` in iterator.bv,
/// json.bv's `elems <- frame.value`, hashmap `acc <- keys[i]`) silently kept
/// just the last element — `List + List` returned a count-1 scalar here while
/// the backend returned the concatenated list.
///
/// The interpreter's model is deliberately dynamic (a collection IS a
/// positional `Value::Product`; `Count#`/`At#`/`Slice#` already treat every
/// Product that way), so push is keyed on the target's current VALUE: a
/// positional Product grows, anything else is the plain assign. `&queue <- v`
/// (the documented push form, SPEC) and bare `queue <- v` both unwrap to the
/// identifier.
///
/// KNOWN LIMIT (BUGS.md, arrow-dispatch follow-up): the static type-driven
/// cases the typechecker distinguishes are only partially modeled — custom
/// extraction beyond positional products, the CopyFrom read
/// (`dest <- queue`), and collection types whose interpreter value starts as a
/// handle (`Stack` seeded `= 0`, `PiggyBank`). The principled fix is recording
/// the typechecker's arrow decision on the AST (frontend-driven dispatch) and
/// consuming it here. To undo: delete the push arm — the plain assign is the
/// old behavior.
fn arrow_write_target(
    target: &Option<Box<Expr>>,
    value: Option<&Expr>,
    val: Value,
    consume: bool,
    bindings: &mut HashMap<String, Value>,
) {
    if let Some(name) = arrow_target_name(target) {
        // 2026-08-22 (Phase 7b, SPEC §9.5): firing an event port first; else
        // INSERT (a positional Product grows); else plain assign.
        if !event_fire(&name, &val, bindings) {
            let pushed = !consume && push_element(&name, &val, bindings);
            if !pushed {
                bindings.insert(name, val);
            }
        }
    }
    if consume {
        // 2026-08-01 (Phase 3): a consumed value's local is dead after the
        // statement — remove it so a later read errors.
        if let Some(Expr::Identifier(name)) = value {
            bindings.remove(name);
        }
    }
}

/// The arrow target's binding name: `queue <- v` or `&queue <- v` (the
/// documented push form, SPEC) — `AddrOf` unwraps like the typechecker's
/// `push_element_type`.
fn arrow_target_name(target: &Option<Box<Expr>>) -> Option<String> {
    match target.as_ref().map(|t| t.as_ref()) {
        Some(Expr::Identifier(n)) => Some(n.clone()),
        Some(Expr::AddrOf(inner)) => match inner.as_ref() {
            Expr::Identifier(n) => Some(n.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// 2026-08-22 (Phase 7b, SPEC §9.5): firing an event port — `died <- value;`
/// where the binding holds an EventQ sets the shared slot (Ready + payload).
/// The handle itself is never rebound, so every wired consumer observes it.
/// 2026-08-26 (Phase B): firing also WAKES tasks blocked on this slot (drain
/// waiters → Ready). `fire_slot_wake` mutates the slot after the borrow ends.
fn event_fire(name: &str, val: &Value, bindings: &HashMap<String, Value>) -> bool {
    let Some(Value::EventQ(q)) = bindings.get(name) else {
        return false;
    };
    {
        let mut slot = q.borrow_mut();
        slot.ready = true;
        slot.payload = Some(val.clone());
    }
    crate::interpreter::fire_slot_wake(q);
    true
}

/// INSERT — a positional-product target grows by one element. The interpreter
/// is dynamically typed, so the target's current VALUE decides (a collection
/// is a positional `Value::Product`); anything else is the plain assign.
fn push_element(name: &str, val: &Value, bindings: &mut HashMap<String, Value>) -> bool {
    match bindings.get_mut(name) {
        Some(Value::Product {
            fields,
            names: None,
        }) => {
            Rc::make_mut(fields).push(val.clone());
            true
        }
        _ => false,
    }
}

// ── 2026-10-12 (List<dyn> contract, SPEC §8.6.1): let-binding coercion ───
// The annotation is the coercion site's license. A scalar `dyn Trait` wraps
// the whole value (Phase 5b); a collection annotation whose parameter is
// `dyn Trait` wraps EACH element. Both resolve the concrete type name from
// the expression SYNTACTICALLY (constructor or another dyn binding) — there
// is no runtime type reflection over plain products. The annotation shape is
// matched structurally (`Applied`/`Generic` argument positions), never by
// collection name.

/// The `dyn Trait` parameter of a collection annotation, if any:
/// `Collection<dyn Trait>` → `Some("Trait")`.
fn collection_dyn_trait(ty: Option<&crate::ast::Type>) -> Option<String> {
    let args = match ty? {
        crate::ast::Type::Applied(_, args) | crate::ast::Type::Generic(_, args) => args,
        _ => return None,
    };
    let arg = args
        .iter()
        .find(|a| matches!(a, crate::ast::Type::Dyn(_)))?;
    match arg {
        crate::ast::Type::Dyn(inner) => Some(match inner.as_ref() {
            crate::ast::Type::Custom(n) => n.clone(),
            other => format!("{}", other),
        }),
        _ => None,
    }
}

/// The trait of a scalar `dyn Trait` annotation.
fn scalar_dyn_trait(ty: Option<&crate::ast::Type>) -> Option<String> {
    match ty? {
        crate::ast::Type::Dyn(inner) => Some(match inner.as_ref() {
            crate::ast::Type::Custom(n) => n.clone(),
            other => format!("{}", other),
        }),
        _ => None,
    }
}

/// Resolve an element's concrete type name from its syntax — a constructor
/// names itself; an identifier must be another dyn binding. The error states
/// exactly what works today (the Phase 5c provenance limit, BUGS.md).
fn dyn_concrete_name(
    expr: &Expr,
    bindings: &HashMap<String, Value>,
    trait_name: &str,
) -> Result<String, RuntimeError> {
    match expr {
        Expr::StructLiteral { type_name, .. } => Ok(type_name.clone()),
        Expr::Identifier(src_name) => match bindings.get(src_name) {
            Some(Value::Dyn { concrete, .. }) => Ok(concrete.clone()),
            _ => Err(RuntimeError::TypeError {
                expected: format!(
                    "a constructor or another `dyn` binding to coerce into dyn {}",
                    trait_name
                ),
                found: "a plain value — bind it via a dyn-annotated let at the constructor site"
                    .into(),
            }),
        },
        _ => Err(RuntimeError::TypeError {
            expected: format!(
                "a constructor or another `dyn` binding to coerce into dyn {}",
                trait_name
            ),
            found: "this expression form".into(),
        }),
    }
}

/// Evaluate a `let` initializer, applying the dyn coercion the annotation
/// demands: collection-of-dyn wraps each element, scalar `dyn` wraps the
/// whole value.
fn eval_let_binding(
    ty: Option<&crate::ast::Type>,
    expr: &Expr,
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    // Collection-of-dyn: every element coerces at the construction site so a
    // fetched element dispatches to its impl body. A non-list initializer
    // under a collection-of-dyn annotation is refused loudly (the elements'
    // provenance is unknowable after the fact).
    if let Some(trait_name) = collection_dyn_trait(ty) {
        let elem_exprs = match expr {
            Expr::List(elem_exprs) => elem_exprs,
            _ => {
                return Err(RuntimeError::TypeError {
                    expected: format!(
                        "a list literal whose elements are constructors or `dyn` bindings, for the {}<dyn {}> annotation",
                        // The annotation's own shape, not a guessed name.
                        match ty.unwrap() {
                            crate::ast::Type::Applied(n, _) | crate::ast::Type::Generic(n, _) =>
                                n.clone(),
                            _ => String::new(),
                        },
                        trait_name
                    ),
                    found: "this expression form — element coercion happens only at the literal"
                        .into(),
                });
            }
        };
        let mut elems = Vec::with_capacity(elem_exprs.len());
        for el in elem_exprs {
            let v = eval_expr(el, heap, bindings, functions)?;
            let concrete = dyn_concrete_name(el, bindings, &trait_name)?;
            elems.push(Value::Dyn {
                trait_name: trait_name.clone(),
                concrete,
                inner: Box::new(v),
            });
        }
        return Ok(Value::product(elems));
    }
    let declared_width = ty.and_then(declared_float_width_u32);
    let val = eval_expr_with_width(expr, declared_width, heap, bindings, functions)?;
    // 2026-11-19 (issue #137): a declared float width coerces AT THE
    // BINDING — `let x: Float32 = ...` stores binary32, so every later
    // read (named operand, the raw-word door) sees the narrow value even
    // though the body's expressions are dynamically typed.
    let val = coerce_declared_float_width(ty, val);
    // Scalar `dyn Trait`: the annotation wraps the whole value — the
    // Phase 5b coercion site (concrete name from the expression syntactically).
    let Some(trait_name) = scalar_dyn_trait(ty) else {
        return Ok(val);
    };
    let concrete = dyn_concrete_name(expr, bindings, &trait_name)?;
    Ok(Value::Dyn {
        trait_name,
        concrete,
        inner: Box::new(val),
    })
}

/// 2026-11-10: bind a `let`. A single binder inserts under its own name; a
/// tuple destructuring `let (a, b) = pair;` binds each component positionally.
/// Before this, only the first binder was inserted, so every later binder
/// raised "undefined variable". A non-tuple or wrong-arity value is an error,
/// never a silent partial binding. Extracted to keep `eval_statement` flat.
fn bind_let_binding(
    name: &str,
    names: &[String],
    val: Value,
    mut bind: impl FnMut(&str, Option<Value>),
) -> Result<(), RuntimeError> {
    if names.len() <= 1 {
        bind(name, Some(val));
        return Ok(());
    }
    let Value::Product { fields, .. } = &val else {
        return Err(RuntimeError::TypeError {
            expected: format!("a {}-element tuple to destructure", names.len()),
            found: describe_value(&val),
        });
    };
    if fields.len() != names.len() {
        return Err(RuntimeError::TypeError {
            expected: format!("a tuple of {} elements", names.len()),
            found: format!("a tuple of {} elements", fields.len()),
        });
    }
    for (binding, value) in names.iter().zip(fields.iter()) {
        bind(binding, Some(value.clone()));
    }
    Ok(())
}

pub fn eval_statement(
    stmt: &Statement,
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
) -> Result<Value, RuntimeError> {
    eval_statement_in_scope(stmt, heap, bindings, functions, None)
}

fn bind_local(
    bindings: &mut HashMap<String, Value>,
    name: &str,
    value: Option<Value>,
) -> Option<Value> {
    match value {
        Some(value) => bindings.insert(name.to_string(), value),
        None => bindings.remove(name),
    }
}

fn eval_statement_in_scope(
    stmt: &Statement,
    heap: &mut VirtualHeap,
    bindings: &mut HashMap<String, Value>,
    functions: &HashMap<String, crate::interpreter::FunctionDef>,
    mut scope: Option<&mut BindingScope>,
) -> Result<Value, RuntimeError> {
    charge_fuel()?;
    match stmt {
        // 2026-08-22 (Phase 8): yield; is a no-op in the eager reference
        // scheduler — the concurrent scheduler's future suspension point.
        Statement::Yield => Ok(Value::Void),
        // 2026-11-10 (SPEC §8.11): `expect <bool>;` — a test assertion; the
        // reference interpreter is the v1 engine and reports the expression.
        Statement::Expect(expr) => {
            let value = eval_expr(expr, heap, bindings, functions)?;
            if value.is_true() {
                Ok(Value::Void)
            } else {
                Err(RuntimeError::ExpectationFailed(expr.to_string()))
            }
        }
        // 2026-10-20 (ruling ii — plan 2026-10-19-contract-tiers-and-
        // regularity.md): check is STATIC-ONLY — a proof dialogue with the
        // typechecker, fully consumed at compile time. There is nothing to
        // execute: the typechecker has proven the condition or rejected the
        // program. Both engines agree a static-only check has no runtime
        // meaning; the former runtime ContractViolation is retired.
        Statement::Check(_cond) => Ok(Value::Void),
        Statement::Let {
            name,
            names,
            ty,
            expr,
            ..
        } => {
            let value = expr
                .as_ref()
                .map(|expr| eval_let_binding(ty.as_ref(), expr, heap, bindings, functions))
                .transpose()?;
            let has_scope = scope.is_some();
            let mut bind = |name: &str, value: Option<Value>| match &mut scope {
                Some(scope) => scope.bind(bindings, name, value),
                None => {
                    bind_local(bindings, name, value);
                }
            };
            if let Some(value) = value {
                bind_let_binding(name, names, value, bind)?;
            } else if names.len() <= 1 {
                // Uninitialized floats carry their declared width for assignment;
                // other bare declarations hide any outer value until assigned.
                let placeholder = ty
                    .as_ref()
                    .and_then(declared_float_width_u32)
                    .map(Value::UninitializedFloat);
                if placeholder.is_some() || has_scope {
                    bind(name, placeholder);
                }
            }
            Ok(Value::Void)
        }
        Statement::Assign(lhs, rhs) => {
            // 2026-12-23: an assignment to an existing float binding keeps
            // that binding's width. A direct literal RHS is encoded there in
            // one step; a float value from another width is converted at the
            // slot boundary, mirroring the backend's coerce_register_value.
            let expected_width = assignment_float_width(lhs, bindings);
            let val = eval_expr_with_width(rhs, expected_width, heap, bindings, functions)?;
            let val = match expected_width {
                Some(width) => coerce_value_to_float_width(val, width as u64),
                None => val,
            };
            match lhs {
                Expr::Identifier(name) => {
                    if let Some(Value::Alias(cell)) = bindings.get(name) {
                        *cell.borrow_mut() = val;
                    } else {
                        bindings.insert(name.clone(), val);
                    }
                }
                Expr::Index(obj, idx) => {
                    let idx_val = eval_expr(idx, heap, bindings, functions)?;
                    let index = index_from_value(idx_val)?;
                    if let Expr::Identifier(name) = obj.as_ref() {
                        match bindings.get(name).cloned() {
                            Some(Value::Alias(cell)) => {
                                let contents = cell.borrow().clone();
                                if matches!(contents, Value::Pointer { .. }) {
                                    write_pointer(&contents, index, val)?;
                                } else {
                                    write_pointer(
                                        &Value::Pointer {
                                            cell,
                                            indices: Vec::new(),
                                            len: None,
                                            readonly: false,
                                        },
                                        index,
                                        val,
                                    )?;
                                }
                            }
                            Some(pointer @ Value::Pointer { .. }) => {
                                write_pointer(&pointer, index, val)?;
                            }
                            Some(Value::Product { mut fields, names }) => {
                                if index >= fields.len() {
                                    return Err(index_oob(index, fields.len()));
                                }
                                Rc::make_mut(&mut fields)[index] = val;
                                bindings.insert(name.clone(), Value::Product { fields, names });
                            }
                            Some(other) => {
                                return Err(RuntimeError::TypeError {
                                    expected: format!("indexable value for '{}'", name),
                                    found: describe_value(&other),
                                });
                            }
                            None => {
                                return Err(RuntimeError::UndefinedVariable { name: name.clone() });
                            }
                        }
                    } else {
                        let obj_val = eval_expr(obj, heap, bindings, functions)?;
                        if matches!(obj_val, Value::Pointer { .. }) {
                            write_pointer(&obj_val, index, val)?;
                        } else if matches!(obj_val, Value::Product { .. }) {
                            let address = eval_addr_of(obj, heap, bindings, functions)?;
                            write_pointer_child(&address, index, val)?;
                        } else {
                            return Err(RuntimeError::TypeError {
                                expected: "a writable array, pointer, or slice".into(),
                                found: describe_value(&obj_val),
                            });
                        }
                    }
                }
                Expr::Deref(ptr) => {
                    let ptr_val = eval_expr(ptr, heap, bindings, functions)?;
                    if matches!(ptr_val, Value::Pointer { .. }) {
                        write_pointer(&ptr_val, 0, val)?;
                    } else {
                        return Err(RuntimeError::TypeError {
                            expected: "a writable pointer".into(),
                            found: describe_value(&ptr_val),
                        });
                    }
                }
                other => {
                    return Err(RuntimeError::TypeError {
                        expected: "assignable target".into(),
                        found: format!("{:?}", other),
                    });
                }
            }
            Ok(Value::Void)
        }
        Statement::FreeHint(name) => {
            // 2026-08-26 (async Phase B): a freed TASK HANDLE cancels the
            // table entry — otherwise other awaits' round-robins would run a
            // task nobody can observe (SPEC §12.2 cancellation). Non-task
            // frees keep the Phase 5 behavior: local dies, later read errors.
            if let Some(Value::Atom(Atom::Int(raw))) = bindings.get(name) {
                if *raw >= 0 {
                    crate::interpreter::cancel_task(*raw as u64);
                }
            }
            bindings.remove(name);
            Ok(Value::Void)
        }
        Statement::KeepHint(_) => Ok(Value::Void),
        Statement::Trap => Err(RuntimeError::Trap),
        // 2026-09-06 (halt slice): the bare-metal stop — check mode reports
        // it like the backend's wfi-spin/trap emission.
        Statement::Halt => Err(RuntimeError::Halt),
        Statement::ArrowAssign {
            target,
            value,
            consume,
        } => eval_arrow((target, value, *consume), heap, bindings, functions),
        Statement::Expression(expr) => eval_expr(expr, heap, bindings, functions),
        Statement::Term(val) => {
            match val {
                Some(val) => {
                    // 2026-07-28: Term with value signals early return.
                    // 2026-12-23: a direct float literal carries the callable's
                    // declared return width.
                    let result = eval_expr_with_width(
                        val,
                        current_return_float_width(),
                        heap,
                        bindings,
                        functions,
                    )?;
                    Err(RuntimeError::TermReturn(result))
                }
                None => {
                    // Term without value is a convergence checkpoint — continue.
                    Ok(Value::Void)
                }
            }
        }
        // 2026-10-16 (tails plan §2): a defn-body tail is an
        // UNCONDITIONAL value return (distinct from P-gated bare `term;`).
        Statement::Tail(e) => {
            let result =
                eval_expr_with_width(e, current_return_float_width(), heap, bindings, functions)?;
            Err(RuntimeError::TermReturn(result))
        }
        Statement::Guarded(cond, body) => {
            let cv = eval_expr(cond, heap, bindings, functions)?;
            if cv.is_true() {
                eval_scoped_block(body, heap, bindings, functions)
            } else {
                Ok(Value::Void)
            }
        }
        Statement::Gate(cond) => {
            // 2026-07-26: Convergence gate — evaluate condition.
            // If false, the caller (txn runner) is expected to retry the body.
            // The compile-time analysis must prove this eventually converges.
            eval_expr(cond, heap, bindings, functions)?;
            Ok(Value::Void)
        }
        // 2026-12-09 (W6): `wait <e>;` — a timing gate. Spins until the
        // condition is true. In the interpreter, this is a no-op (the
        // condition is already true at the point of execution).
        Statement::Wait(cond) => {
            eval_expr(cond, heap, bindings, functions)?;
            Ok(Value::Void)
        }
        Statement::Block(body) | Statement::SyncBlock(body) | Statement::Mutex(body) => {
            eval_scoped_block(body, heap, bindings, functions)
        }
        Statement::EndProgram(val) => {
            // 2026-08-06 (endprogram plan): process boundary — a distinct
            // signal from TermReturn (which only ends the transaction). The
            // reactor stops on ProgramExit.
            match val {
                Some(val) => {
                    let result = eval_expr(val, heap, bindings, functions)?;
                    Err(RuntimeError::ProgramExit(result))
                }
                None => Err(RuntimeError::ProgramExit(Value::Void)),
            }
        }
        Statement::Rollback(_) => Ok(Value::Void),
        Statement::MetadataAssignment(_, _) => Ok(Value::Void),
        Statement::InlineAsm { .. } | Statement::InlineDefn(_) => Ok(Value::Void),
        // 2026-09-22 (D16 p3b): `open` — the netlist analysis consumes it,
        // not the runtime. No-op here.
        Statement::Open(..) => Ok(Value::Void),
        // 2026-08-09 (Phase 10): `defer` is handled by the Interpreter wrapper
        // (exec_stmt pushes the body onto the defer stack, flushed LIFO on
        // term/rollback/endprogram). This standalone arm is a defensive
        // no-op for direct eval_statement callers (tests).
        Statement::Defer(_) => Ok(Value::Void),
        // 2026-08-07 (Phase 7): `foreach(item in list)` — the sole iteration
        // keyword (SPEC §11.4). The iterable is an integer range (`0..=n`) or
        // a collection (a Product for lists/vectors, or Bits for Data).
        Statement::Break => {
            // 2026-08-17 (foreach break): signal the innermost enclosing
            // foreach to stop iterating. The foreach evaluator intercepts this
            // (does NOT propagate outward), so it never surfaces to a caller.
            Err(RuntimeError::Break)
        }
        Statement::Foreach {
            item, list, body, ..
        } => {
            let iterable = eval_expr(list, heap, bindings, functions)?;
            let previous = bindings.remove(item);
            let mut result = Value::Void;
            let outcome = visit_foreach_values(iterable, |value| {
                bindings.insert(item.to_owned(), value);
                run_foreach_body(body, heap, bindings, functions, &mut result)
            });
            crate::ast_helpers::restore_binding(bindings, item, previous);
            outcome.map(|()| result)
        }
        Statement::TrgBinding { .. } => Ok(Value::Void),
        Statement::Match { .. } => unreachable!("match only in $defn"),
    }
}

fn visit_foreach_values(
    iterable: Value,
    mut visit: impl FnMut(Value) -> Result<bool, RuntimeError>,
) -> Result<(), RuntimeError> {
    match iterable {
        Value::Range {
            start,
            end,
            inclusive,
        } => {
            for cur in (start..=end).take_while(|&cur| inclusive || cur < end) {
                if !visit(Value::Atom(Atom::Int(cur)))? {
                    break;
                }
            }
        }
        Value::Product { fields, .. } => {
            for f in fields.iter() {
                if !visit(f.clone())? {
                    break;
                }
            }
        }
        Value::Bits(bytes) => {
            // 2026-08-14 (String unification): a `String` operand
            // iterates CHARs — decode UTF8 codepoints, one per
            // iteration, matching the codegen's `briev_str_next_char`
            // lane (SPEC §17.2 String → Char). Data (raw bytes) has no
            // distinct value representation in the interpreter (both
            // are `Value::Bits`); the Quoted-literal path types as
            // String, so char decode is the reference semantics.
            let mut rest = &bytes[..];
            while !rest.is_empty() {
                let (ch, width) = foreach_char(rest);
                if !visit(Value::char(ch))? {
                    break;
                }
                rest = &rest[width..];
            }
        }
        other => {
            return Err(RuntimeError::TypeError {
                expected: "an iterable (a range, list, or byte data)".into(),
                found: format!("{}", describe_value(&other)),
            });
        }
    }
    Ok(())
}

// Preserve the interpreter's one-byte fallback for truncated sequences.
fn foreach_char(bytes: &[u8]) -> (char, usize) {
    let first = bytes[0];
    let (cp, width) = match first {
        0xc0..=0xdf if bytes.len() >= 2 => (first & 0x1f, 2),
        0xe0..=0xef if bytes.len() >= 3 => (first & 0x0f, 3),
        0xf0..=0xf7 if bytes.len() >= 4 => (first & 0x07, 4),
        _ => return (char::from(first), 1),
    };
    let mut scalar = u32::from(cp);
    for byte in &bytes[1..width] {
        scalar = (scalar << 6) | u32::from(byte & 0x3f);
    }
    (char::from_u32(scalar).unwrap_or('?'), width)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval1(expr: &Expr) -> Value {
        eval_expr(
            expr,
            &mut VirtualHeap::new(),
            &mut HashMap::new(),
            &HashMap::new(),
        )
        .unwrap()
    }

    /// Evaluate expecting an error — the error-testing twin of `eval1`.
    fn eval1_err(expr: &Expr) -> String {
        eval_expr(
            expr,
            &mut VirtualHeap::new(),
            &mut HashMap::new(),
            &HashMap::new(),
        )
        .err()
        .unwrap_or_else(|| panic!("expected error for {expr:?}"))
        .to_string()
    }

    /// 2026-10-05 (Phase 0.6b): a quantity literal evaluates to its SI
    /// magnitude, matching codegen — the reference must not hand back the
    /// raw stored number (`10ms` is 0.01, not 10).
    #[test]
    fn unit_literal_evaluates_to_si() {
        let v = eval1(&Expr::UnitLiteral {
            value: 10.0,
            unit: "ms".into(),
        });
        assert_eq!(v, f64_to_bits(0.01));
    }

    #[test]
    fn chained_plugin_evaluates_receiver() {
        // 2026-09-16 (Bug A): a chained plugin call evaluates its receiver —
        // an undefined receiver must error, not be silently dropped.
        let expr = Expr::PluginIntercept {
            name: "print".into(),
            args: vec![Expr::Decimal(1)],
            type_args: vec![],
            receiver: Some(Box::new(Expr::Identifier("nope".into()))),
        };
        let err = eval1_err(&expr);
        assert!(
            err.contains("nope"),
            "receiver must be evaluated; got: {err}"
        );
    }

    // 2026-08-01 (audit): Char/Bool are first-class values — literals
    // produce Value::Atom(Atom::Char)/Value::Atom(Atom::Bool), and casts convert across categories
    // (mirroring codegen, so Print# prints the same thing on both backends).

    #[test]
    fn test_char_literal_is_char_value() {
        assert_eq!(eval1(&Expr::Char('A')), Value::Atom(Atom::Char('A')));
        assert_eq!(eval1(&Expr::Char('A')).as_i64(), Some(65));
    }

    #[test]
    fn test_bool_literal_is_bool_value() {
        assert_eq!(eval1(&Expr::Bool(true)), Value::Atom(Atom::Bool(true)));
        assert_eq!(eval1(&Expr::Bool(true)).as_i64(), Some(1));
        assert!(eval1(&Expr::Bool(false)).is_true() == false);
    }

    #[test]
    fn test_cast_bool_to_int_is_0_or_1() {
        assert_eq!(
            eval1(&Expr::Cast(Box::new(Expr::Bool(true)), Type::int())),
            Value::Atom(Atom::Int(1))
        );
        assert_eq!(
            eval1(&Expr::Cast(Box::new(Expr::Bool(false)), Type::int())),
            Value::Atom(Atom::Int(0))
        );
    }

    #[test]
    fn test_cast_int_to_sub_byte_bits_truncates() {
        // 2026-08-13 (pack): `as Bits<N>` asserts width N — the interpreter
        // mirrors the backend's truncation, so `16 as Bits<4>` is 0 and a
        // 12-bit cast masks to 0xFFF. Whole-word widths (Bits<64>) are
        // identity.
        assert_eq!(
            eval1(&Expr::Cast(Box::new(Expr::Decimal(16)), Type::bits(4))),
            Value::Atom(Atom::Int(0))
        );
        assert_eq!(
            eval1(&Expr::Cast(Box::new(Expr::Decimal(0x1234)), Type::bits(12))),
            Value::Atom(Atom::Int(0x234))
        );
        assert_eq!(
            eval1(&Expr::Cast(
                Box::new(Expr::Decimal(0x1122334455667788)),
                Type::bits(64)
            )),
            Value::Atom(Atom::Int(0x1122334455667788))
        );
    }

    #[test]
    fn test_cast_char_to_int_is_code_point() {
        assert_eq!(
            eval1(&Expr::Cast(Box::new(Expr::Char('A')), Type::int())),
            Value::Atom(Atom::Int(65))
        );
    }

    #[test]
    fn test_cast_int_to_float_converts() {
        // 2026-11-10 (fuzz finding): `n as Float` used to fall through to
        // identity, leaving an Int where the backend produces a Float.
        // 2026-11-19 (issue #137): plain `Float` is binary32 storage (the
        // universe row bits=32), so the conversion lands in the binary32
        // atom — the backend emits an f32 for the same cast.
        assert_eq!(
            eval1(&Expr::Cast(Box::new(Expr::Decimal(7)), Type::float())),
            Value::float32(7.0)
        );
    }

    #[test]
    fn test_cast_float_to_int_truncates_toward_zero() {
        // 2026-11-10 (fuzz finding): `f as Int` used to fall through to
        // identity (returning the Float). The backend emits fptosi; the
        // reference must truncate toward zero.
        assert_eq!(
            eval1(&Expr::Cast(Box::new(Expr::Float(2.75)), Type::int())),
            Value::Atom(Atom::Int(2))
        );
        assert_eq!(
            eval1(&Expr::Cast(Box::new(Expr::Float(-2.75)), Type::int())),
            Value::Atom(Atom::Int(-2))
        );
    }

    #[test]
    fn test_cast_int_to_char_builds_character() {
        assert_eq!(
            eval1(&Expr::Cast(Box::new(Expr::Decimal(65)), Type::char_())),
            Value::Atom(Atom::Char('A'))
        );
    }

    #[test]
    fn test_char_promotes_in_arithmetic() {
        let add = Expr::BinaryOp(
            BinaryOpKind::Add,
            Box::new(Expr::Char('A')),
            Box::new(Expr::Decimal(1)),
        );
        assert_eq!(eval1(&add).as_i64(), Some(66));
    }

    #[test]
    fn test_plus_strings_concat() {
        // 2026-08-03: `+` is string concat for String operands.
        let expr = Expr::BinaryOp(
            BinaryOpKind::Add,
            Box::new(Expr::Quoted(b"foo".to_vec())),
            Box::new(Expr::Quoted(b"bar".to_vec())),
        );
        let result = eval1(&expr);
        assert_eq!(
            result.string_bytes(&VirtualHeap::new()),
            Some(b"foobar".to_vec())
        );
    }

    #[test]
    fn test_plus_ints_still_add() {
        // Numeric + stays arithmetic.
        let expr = Expr::BinaryOp(
            BinaryOpKind::Add,
            Box::new(Expr::Decimal(20)),
            Box::new(Expr::Decimal(22)),
        );
        assert_eq!(eval1(&expr).as_i64(), Some(42));
    }

    #[test]
    fn test_comparison_returns_bool_value() {
        let eq = Expr::BinaryOp(
            BinaryOpKind::Eq,
            Box::new(Expr::Decimal(42)),
            Box::new(Expr::Decimal(42)),
        );
        assert_eq!(eval1(&eq), Value::Atom(Atom::Bool(true)));
        assert!(eval1(&eq).is_true());
    }

    // 2026-11-13 (BUGS.md interpreter float relationals): the interpreter read
    // `as_i64()` only for Lt/Gt/Le/Ge, so every Float comparison returned
    // false, and Eq read `NaN == NaN`-style None==None as true. These lock the
    // f64 domain and the mixed int/float promotion.

    #[test]
    fn test_float_relationals_compare_in_f64() {
        let lt = Expr::BinaryOp(
            BinaryOpKind::Lt,
            Box::new(Expr::Float(0.5)),
            Box::new(Expr::Float(1.0)),
        );
        assert_eq!(eval1(&lt), Value::Atom(Atom::Bool(true)));
        let gt = Expr::BinaryOp(
            BinaryOpKind::Gt,
            Box::new(Expr::Float(2.5)),
            Box::new(Expr::Float(2.0)),
        );
        assert_eq!(eval1(&gt), Value::Atom(Atom::Bool(true)));
        let le = Expr::BinaryOp(
            BinaryOpKind::Le,
            Box::new(Expr::Float(3.4)),
            Box::new(Expr::Float(3.5)),
        );
        assert_eq!(eval1(&le), Value::Atom(Atom::Bool(true)));
    }

    #[test]
    fn test_float_relationals_promote_mixed_int() {
        let ge = Expr::BinaryOp(
            BinaryOpKind::Ge,
            Box::new(Expr::Float(1.0)),
            Box::new(Expr::Decimal(1)),
        );
        assert_eq!(eval1(&ge), Value::Atom(Atom::Bool(true)));
        let lt = Expr::BinaryOp(
            BinaryOpKind::Lt,
            Box::new(Expr::Decimal(2)),
            Box::new(Expr::Float(2.5)),
        );
        assert_eq!(eval1(&lt), Value::Atom(Atom::Bool(true)));
    }

    #[test]
    fn test_float_equality_is_value_based() {
        // (31/9) != 3.0 — previously both sides read as_i64()==None, so this
        // was spuriously true.
        let neq = Expr::BinaryOp(
            BinaryOpKind::Eq,
            Box::new(Expr::Float(31.0 / 9.0)),
            Box::new(Expr::Float(3.0)),
        );
        assert_eq!(eval1(&neq), Value::Atom(Atom::Bool(false)));
        let eq = Expr::BinaryOp(
            BinaryOpKind::Eq,
            Box::new(Expr::Float(0.5)),
            Box::new(Expr::Float(0.5)),
        );
        assert_eq!(eval1(&eq), Value::Atom(Atom::Bool(true)));
    }

    // 2026-08-06 (Slice B): unnamed products, indexing, and membership.

    #[test]
    fn test_tuple_evaluates_to_product() {
        let t = Expr::Tuple(vec![Expr::Decimal(1), Expr::Decimal(2), Expr::Decimal(3)]);
        assert_eq!(
            eval1(&t),
            Value::product(vec![Value::int(1), Value::int(2), Value::int(3)])
        );
    }

    #[test]
    fn test_list_evaluates_to_product() {
        let l = Expr::List(vec![Expr::Bool(true), Expr::Decimal(7)]);
        assert_eq!(
            eval1(&l),
            Value::product(vec![Value::bool(true), Value::int(7)])
        );
    }

    #[test]
    fn test_index_product_element() {
        let l = Expr::List(vec![
            Expr::Decimal(10),
            Expr::Decimal(20),
            Expr::Decimal(30),
        ]);
        let idx = Expr::Index(Box::new(l), Box::new(Expr::Decimal(1)));
        assert_eq!(eval1(&idx).as_i64(), Some(20));
    }

    #[test]
    fn test_index_product_out_of_bounds_errors() {
        let l = Expr::List(vec![Expr::Decimal(10)]);
        let idx = Expr::Index(Box::new(l), Box::new(Expr::Decimal(5)));
        let err = eval1_err(&idx);
        assert!(err.contains("index"), "got: {err}");
    }

    #[test]
    fn test_index_negative_errors() {
        let l = Expr::List(vec![Expr::Decimal(10)]);
        let idx = Expr::Index(Box::new(l), Box::new(Expr::Decimal(-1)));
        assert!(eval1_err(&idx).contains("negative"));
    }

    #[test]
    fn test_index_bits_byte() {
        let s = Expr::Quoted(b"abc".to_vec());
        let idx = Expr::Index(Box::new(s), Box::new(Expr::Decimal(1)));
        assert_eq!(eval1(&idx), Value::int(i64::from(b'b')));
    }

    #[test]
    fn test_enum_construct_match_interpret() {
        // 2026-08-26 (Track B): tuple-variant construction + match through
        // the interpreter — the reference semantics for backends.
        let src = r#"
enum Res {
    Ok(Int),
    Err(String),
};

defn make(i: Int) -> Res {
  term Ok(i);
}

defn go() -> Int {
  let r = make(5);
  term match r {
    Ok(v) => v,
    Err(_) => 0 - 1,
  };
}
"#;
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let items = p.parse_program().unwrap();
        let mut interp = crate::interpreter::Interpreter::new();
        interp.load_program(&items);
        let out = interp.call_function("go", &[]).unwrap();
        assert_eq!(out, crate::interpreter::Value::int(5), "got {:?}", out);
    }

    #[test]
    fn test_enum_unit_variant_construct_interpret() {
        // Zero-payload variants construct with zero args (SPEC §8.3).
        let src = r#"
enum Option {
    Some(Int),
    None,
};

defn get(o: Option) -> Int {
  term match o {
    Some(v) => v,
    None => 0 - 1,
  };
}

defn go() -> Int {
  term get(None()) + get(Some(42));
}
"#;
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let items = p.parse_program().unwrap();
        let mut interp = crate::interpreter::Interpreter::new();
        interp.load_program(&items);
        let out = interp.call_function("go", &[]).unwrap();
        assert_eq!(out, crate::interpreter::Value::int(41), "got {:?}", out);
    }

    #[test]
    fn test_enum_multi_payload_construct_match_interpret() {
        // 2026-08-26 (Track B): SPEC §8.3 — multi-payload variants store a
        // Tuple payload; both bindings extract positionally.
        let src = r#"
enum Reg {
    RegisterOk(String, Int),
    Failed(Int),
};

defn describe(r: Reg) -> Int {
  term match r {
    RegisterOk(name, count) => count,
    Failed(code) => 0 - code,
  };
}

defn go() -> Int {
  term describe(RegisterOk("sensor-a", 42)) + describe(Failed(9)) * 100;
}
"#;
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let items = p.parse_program().unwrap();
        let mut interp = crate::interpreter::Interpreter::new();
        interp.load_program(&items);
        let out = interp.call_function("go", &[]).unwrap();
        assert_eq!(
            out,
            crate::interpreter::Value::int(42 - 900),
            "got {:?}",
            out
        );
    }

    #[test]
    fn test_element_assign_writes_bound_product() {
        // 2026-08-25 (Plan 3.6): `buf[i] = v` on a let-bound list — was a
        // silent no-op, now a real read-modify-write.
        let mut heap = VirtualHeap::new();
        let mut bindings: HashMap<String, Value> = HashMap::new();
        bindings.insert(
            "buf".to_string(),
            Value::product(vec![
                Value::Atom(Atom::Int(1)),
                Value::Atom(Atom::Int(2)),
                Value::Atom(Atom::Int(3)),
            ]),
        );
        let assign = Statement::Assign(
            Expr::Index(
                Box::new(Expr::Identifier("buf".to_string())),
                Box::new(Expr::Decimal(1)),
            ),
            Expr::Decimal(42),
        );
        eval_statement(&assign, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        let read = Expr::Index(
            Box::new(Expr::Identifier("buf".to_string())),
            Box::new(Expr::Decimal(1)),
        );
        assert_eq!(
            eval_expr(&read, &mut heap, &mut bindings, &HashMap::new()).unwrap(),
            Value::Atom(Atom::Int(42))
        );
        // other lanes untouched
        let read0 = Expr::Index(
            Box::new(Expr::Identifier("buf".to_string())),
            Box::new(Expr::Decimal(0)),
        );
        assert_eq!(
            eval_expr(&read0, &mut heap, &mut bindings, &HashMap::new()).unwrap(),
            Value::Atom(Atom::Int(1))
        );
    }

    #[test]
    fn test_element_assign_out_of_bounds_errors() {
        let mut heap = VirtualHeap::new();
        let mut bindings: HashMap<String, Value> = HashMap::new();
        bindings.insert(
            "buf".to_string(),
            Value::product(vec![Value::Atom(Atom::Int(7))]),
        );
        let assign = Statement::Assign(
            Expr::Index(
                Box::new(Expr::Identifier("buf".to_string())),
                Box::new(Expr::Decimal(3)),
            ),
            Expr::Decimal(1),
        );
        let err = eval_statement(&assign, &mut heap, &mut bindings, &HashMap::new())
            .unwrap_err()
            .to_string();
        assert!(err.contains("out of bounds"), "got: {err}");
    }

    #[test]
    fn test_foreach_range_inclusive_accumulates() {
        // 2026-08-07 (Phase 7): `foreach(i in 0..=5) acc = acc + i` (SPEC
        // §11.4 counted iteration) accumulates 0+1+2+3+4+5 = 15.
        let mut heap = VirtualHeap::new();
        let mut bindings: HashMap<String, Value> = HashMap::new();
        bindings.insert("acc".to_string(), Value::Atom(Atom::Int(0)));
        let foreach = Statement::Foreach {
            item: "i".to_string(),
            list: Box::new(Expr::Range {
                start: Box::new(Expr::Decimal(0)),
                end: Box::new(Expr::Decimal(5)),
                inclusive: true,
            }),
            body: vec![Statement::Assign(
                Expr::Identifier("acc".to_string()),
                Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(Expr::Identifier("acc".to_string())),
                    Box::new(Expr::Identifier("i".to_string())),
                ),
            )],
            modifiers: vec![],
        };
        eval_statement(&foreach, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(bindings.get("acc").and_then(|v| v.as_i64()), Some(15));
    }

    #[test]
    fn test_foreach_range_exclusive_stops_short() {
        // `0..5` excludes the end — 0+1+2+3+4 = 10.
        let mut heap = VirtualHeap::new();
        let mut bindings: HashMap<String, Value> = HashMap::new();
        bindings.insert("acc".to_string(), Value::Atom(Atom::Int(0)));
        let foreach = Statement::Foreach {
            item: "i".to_string(),
            list: Box::new(Expr::Range {
                start: Box::new(Expr::Decimal(0)),
                end: Box::new(Expr::Decimal(5)),
                inclusive: false,
            }),
            body: vec![Statement::Assign(
                Expr::Identifier("acc".to_string()),
                Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(Expr::Identifier("acc".to_string())),
                    Box::new(Expr::Identifier("i".to_string())),
                ),
            )],
            modifiers: vec![],
        };
        eval_statement(&foreach, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(bindings.get("acc").and_then(|v| v.as_i64()), Some(10));
    }

    #[test]
    fn test_foreach_break_exits_early() {
        // 2026-08-17 (foreach break): `foreach i in 0..100 { when i == 3 { acc =
        // 42; break; } }` stops at i==3 — acc is 42, and the loop does NOT run
        // to 100 (a counter proves it).
        let mut heap = VirtualHeap::new();
        let mut bindings: HashMap<String, Value> = HashMap::new();
        bindings.insert("acc".to_string(), Value::Atom(Atom::Int(0)));
        bindings.insert("seen_last".to_string(), Value::Atom(Atom::Int(-1)));
        let foreach = Statement::Foreach {
            item: "i".to_string(),
            list: Box::new(Expr::Range {
                start: Box::new(Expr::Decimal(0)),
                end: Box::new(Expr::Decimal(100)),
                inclusive: false,
            }),
            body: vec![
                Statement::Guarded(
                    Expr::BinaryOp(
                        BinaryOpKind::Eq,
                        Box::new(Expr::Identifier("i".to_string())),
                        Box::new(Expr::Decimal(3)),
                    ),
                    vec![
                        Statement::Assign(Expr::Identifier("acc".to_string()), Expr::Decimal(42)),
                        Statement::Break,
                    ],
                ),
                Statement::Assign(
                    Expr::Identifier("seen_last".to_string()),
                    Expr::Identifier("i".to_string()),
                ),
            ],
            modifiers: vec![],
        };
        eval_statement(&foreach, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(bindings.get("acc").and_then(|v| v.as_i64()), Some(42));
        // Break fired at i==3, so `seen_last` (set after the if each iteration)
        // is the LAST value seen before the break — 2 — proving the loop did
        // NOT continue past i==3 to 100.
        assert_eq!(bindings.get("seen_last").and_then(|v| v.as_i64()), Some(2));
    }

    #[test]
    fn foreach_char_preserves_width_and_truncated_fallback() {
        for ch in ['A', 'é', '水', '🦀'] {
            let bytes = ch.to_string();
            assert_eq!(foreach_char(bytes.as_bytes()), (ch, bytes.len()));
        }
        assert_eq!(foreach_char(&[0xe0]), ('à', 1));
        assert_eq!(foreach_char(&[0xf7, 0xbf, 0xbf, 0xbf]), ('?', 4));
    }

    #[test]
    fn exclusive_minimum_is_empty_and_restores_the_item() {
        let mut bindings = HashMap::from([("i".to_owned(), Value::int(42))]);
        let stmt = Statement::Foreach {
            item: "i".into(),
            list: Box::new(Expr::Range {
                start: Box::new(Expr::Decimal(i64::MIN)),
                end: Box::new(Expr::Decimal(i64::MIN)),
                inclusive: false,
            }),
            body: vec![Statement::Trap],
            modifiers: vec![],
        };
        eval_statement(
            &stmt,
            &mut VirtualHeap::new(),
            &mut bindings,
            &HashMap::new(),
        )
        .unwrap();
        assert_eq!(bindings["i"].as_i64(), Some(42));
    }

    #[test]
    fn test_foreach_over_empty_range_skips() {
        let mut heap = VirtualHeap::new();
        let mut bindings: HashMap<String, Value> = HashMap::new();
        bindings.insert("acc".to_string(), Value::Atom(Atom::Int(7)));
        let foreach = Statement::Foreach {
            item: "i".to_string(),
            list: Box::new(Expr::Range {
                start: Box::new(Expr::Decimal(5)),
                end: Box::new(Expr::Decimal(0)),
                inclusive: false,
            }),
            body: vec![Statement::Assign(
                Expr::Identifier("acc".to_string()),
                Expr::Decimal(0),
            )],
            modifiers: vec![],
        };
        eval_statement(&foreach, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(bindings.get("acc").and_then(|v| v.as_i64()), Some(7));
    }

    #[test]
    fn test_foreach_over_product_iterates_elements() {
        // A collection iterable (a list) binds each element in turn — the
        // reference for `foreach(item in items)`.
        let mut heap = VirtualHeap::new();
        let mut bindings: HashMap<String, Value> = HashMap::new();
        bindings.insert("acc".to_string(), Value::Atom(Atom::Int(0)));
        let foreach = Statement::Foreach {
            item: "x".to_string(),
            list: Box::new(Expr::List(vec![
                Expr::Decimal(1),
                Expr::Decimal(2),
                Expr::Decimal(3),
            ])),
            body: vec![Statement::Assign(
                Expr::Identifier("acc".to_string()),
                Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(Expr::Identifier("acc".to_string())),
                    Box::new(Expr::Identifier("x".to_string())),
                ),
            )],
            modifiers: vec![],
        };
        eval_statement(&foreach, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(bindings.get("acc").and_then(|v| v.as_i64()), Some(6));
    }

    #[test]
    fn test_foreach_over_string_iterates_chars() {
        // 2026-08-14 (String unification): `foreach c in str` on a `String`
        // operand iterates UTF8 CODEPOINTS as Char values, not raw bytes
        // (SPEC §17.2 String → Char). Multibyte: "hé" is 0x68 0xC3 0xA9 0x65
        // (3 bytes, 2 chars).
        let mut heap = VirtualHeap::new();
        let mut bindings: HashMap<String, Value> = HashMap::new();
        bindings.insert("acc".to_string(), Value::Atom(Atom::Int(0)));
        let foreach = Statement::Foreach {
            item: "c".to_string(),
            list: Box::new(Expr::Quoted("hé".as_bytes().to_vec())),
            body: vec![Statement::Assign(
                Expr::Identifier("acc".to_string()),
                Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(Expr::Identifier("acc".to_string())),
                    Box::new(Expr::Decimal(1)),
                ),
            )],
            modifiers: vec![],
        };
        eval_statement(&foreach, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(bindings.get("acc").and_then(|v| v.as_i64()), Some(2));
    }

    #[test]
    fn test_foreach_over_string_accumulates_codepoints() {
        // The item is a Char carrying the codepoint value, not the byte.
        let mut heap = VirtualHeap::new();
        let mut bindings: HashMap<String, Value> = HashMap::new();
        bindings.insert("acc".to_string(), Value::Atom(Atom::Int(0)));
        let foreach = Statement::Foreach {
            item: "c".to_string(),
            list: Box::new(Expr::Quoted("é".as_bytes().to_vec())),
            body: vec![Statement::Assign(
                Expr::Identifier("acc".to_string()),
                Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(Expr::Identifier("acc".to_string())),
                    Box::new(Expr::Cast(
                        Box::new(Expr::Identifier("c".to_string())),
                        crate::ast::Type::int(),
                    )),
                ),
            )],
            modifiers: vec![],
        };
        eval_statement(&foreach, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(bindings.get("acc").and_then(|v| v.as_i64()), Some(0xE9));
    }

    #[test]
    fn test_index_non_indexable_errors() {
        let idx = Expr::Index(Box::new(Expr::Decimal(42)), Box::new(Expr::Decimal(0)));
        assert!(eval1_err(&idx).contains("indexable"));
    }

    #[test]
    fn test_mask_index_bits_selects_true_positions() {
        // 2026-08-07 (Phase 7): `data[mask]` — a Bool-vector index selects
        // the bytes at the true positions (SPEC §16.5).
        let data = Expr::Quoted(b"\x01\x02\x03\x04\x05".to_vec());
        let mask = Expr::List(vec![
            Expr::Bool(true),
            Expr::Bool(false),
            Expr::Bool(true),
            Expr::Bool(false),
            Expr::Bool(true),
        ]);
        let idx = Expr::Index(Box::new(data), Box::new(mask));
        assert_eq!(eval1(&idx), Value::bits(vec![0x01, 0x03, 0x05]));
    }

    #[test]
    fn test_mask_index_all_false_yields_empty() {
        let data = Expr::Quoted(b"abc".to_vec());
        let mask = Expr::List(vec![
            Expr::Bool(false),
            Expr::Bool(false),
            Expr::Bool(false),
        ]);
        let idx = Expr::Index(Box::new(data), Box::new(mask));
        assert_eq!(eval1(&idx), Value::bits(vec![]));
    }

    #[test]
    fn test_mask_index_longer_than_data_truncates() {
        // A mask longer than the data truncates (the mask governs), matching
        // the runtime helper.
        let data = Expr::Quoted(b"ab".to_vec());
        let mask = Expr::List(vec![Expr::Bool(true), Expr::Bool(false), Expr::Bool(true)]);
        let idx = Expr::Index(Box::new(data), Box::new(mask));
        assert_eq!(eval1(&idx), Value::bits(vec![b'a']));
    }

    #[test]
    fn test_mask_index_non_bits_source_errors() {
        // The mask path requires a byte-buffer source, mirroring the
        // typechecker/codegen boundary (Data only).
        let data = Expr::Decimal(42);
        let mask = Expr::List(vec![Expr::Bool(true)]);
        let idx = Expr::Index(Box::new(data), Box::new(mask));
        assert!(
            eval1_err(&idx).contains("byte data"),
            "got: {}",
            eval1_err(&idx)
        );
    }

    #[test]
    fn test_mask_index_mixed_mask_is_not_a_mask() {
        // A list with a non-Bool element is NOT a mask — it falls to the
        // scalar path and errors on the non-integer index.
        let data = Expr::Quoted(b"abc".to_vec());
        let mask = Expr::List(vec![Expr::Bool(true), Expr::Decimal(7)]);
        let idx = Expr::Index(Box::new(data), Box::new(mask));
        assert!(eval1_err(&idx).contains("integer index"));
    }

    #[test]
    fn test_mask_index_product_selects_fields() {
        // 2026-08-07 (Phase 7): a Boolean mask over a product (a typed
        // vector) yields a new product of the selected fields — the
        // interpreter reference for `Int[N][mask]` → `List<Int>`.
        let v = Expr::List(vec![
            Expr::Decimal(10),
            Expr::Decimal(20),
            Expr::Decimal(30),
        ]);
        let mask = Expr::List(vec![Expr::Bool(true), Expr::Bool(false), Expr::Bool(true)]);
        let idx = Expr::Index(Box::new(v), Box::new(mask));
        match eval1(&idx) {
            Value::Product { fields, .. } => {
                let vals: Vec<i64> = fields.iter().map(|f| f.as_i64().unwrap()).collect();
                assert_eq!(vals, vec![10, 30]);
            }
            other => panic!("expected a product, got {:?}", other),
        }
    }

    #[test]
    fn test_is_type_int_atom_membership() {
        let e = Expr::IsType(Box::new(Expr::Decimal(42)), Type::int());
        assert_eq!(eval1(&e), Value::Atom(Atom::Bool(true)));
    }

    #[test]
    fn test_is_type_float_atom_rejects_int_type() {
        let e = Expr::IsType(Box::new(Expr::Float(1.5)), Type::int());
        assert_eq!(eval1(&e), Value::Atom(Atom::Bool(false)));
    }

    #[test]
    fn test_print_dispatches_bool_and_char() {
        // Print# is the convenience intrinsic: Bool prints true/false, Char
        // prints the character. Both must dispatch without error and reach the
        // installed output sink instead of polluting the test process stdout
        // (which can interleave with the test harness's own output).
        struct Capture(std::cell::RefCell<String>);
        impl crate::host::OutputSink for Capture {
            fn write_text(&self, text: &str) -> Result<(), String> {
                self.0.borrow_mut().push_str(text);
                Ok(())
            }
        }
        let sink = Rc::new(Capture(std::cell::RefCell::new(String::new())));
        let previous = crate::host::install_output_sink(Some(sink.clone()));
        let mut heap = VirtualHeap::new();
        let r = execute_intrinsic("Print#", &[Value::Atom(Atom::Bool(true))], &mut heap).unwrap();
        assert_eq!(r.as_i64(), Some(0));
        let r = execute_intrinsic("Print#", &[Value::Atom(Atom::Char('A'))], &mut heap).unwrap();
        assert_eq!(r.as_i64(), Some(0));
        let _ = crate::host::install_output_sink(previous);
        assert_eq!(sink.0.borrow().as_str(), "trueA");
    }

    // 2026-08-06 (Slice C): match with patterns, guards, exhaustiveness.

    fn arm(pattern: Pattern, guard: Option<Expr>, body: i64) -> MatchArm {
        MatchArm {
            pattern,
            guard,
            body: Box::new(Expr::Decimal(body)),
        }
    }

    // 2026-08-22 (spec-conformance plan Phase 3, SPEC §8.4): typed
    // bindings of a structural sum dispatch on the value's dynamic shape.
    #[test]
    fn test_match_typed_binding_dispatches_on_member_shape() {
        let int_arm = MatchArm {
            pattern: Pattern::TypedBinding("n".into(), Box::new(Type::int())),
            guard: None,
            body: Box::new(Expr::Identifier("n".into())),
        };
        let str_arm = MatchArm {
            pattern: Pattern::TypedBinding("s".into(), Box::new(Type::string())),
            guard: None,
            body: Box::new(Expr::Decimal(7)),
        };
        let m_int = Expr::Match(Box::new(Expr::Decimal(42)), vec![int_arm.clone(), str_arm]);
        assert_eq!(eval1(&m_int).as_i64(), Some(42));

        let m_str = Expr::Match(
            Box::new(Expr::Quoted(b"hey".to_vec())),
            vec![
                MatchArm {
                    pattern: Pattern::TypedBinding("x".into(), Box::new(Type::int())),
                    guard: None,
                    body: Box::new(Expr::Decimal(1)),
                },
                MatchArm {
                    pattern: Pattern::TypedBinding("s".into(), Box::new(Type::string())),
                    guard: None,
                    body: Box::new(Expr::Decimal(7)),
                },
            ],
        );
        assert_eq!(eval1(&m_str).as_i64(), Some(7));
        let _ = int_arm;
    }

    #[test]
    fn test_match_literal_selects_arm() {
        let m = Expr::Match(
            Box::new(Expr::Decimal(0)),
            vec![
                arm(Pattern::Literal(Expr::Decimal(0)), None, 10),
                arm(Pattern::Wildcard, None, 99),
            ],
        );
        assert_eq!(eval1(&m).as_i64(), Some(10));
    }

    #[test]
    fn test_match_wildcard_fallback() {
        let m = Expr::Match(
            Box::new(Expr::Decimal(5)),
            vec![
                arm(Pattern::Literal(Expr::Decimal(0)), None, 10),
                arm(Pattern::Wildcard, None, 99),
            ],
        );
        assert_eq!(eval1(&m).as_i64(), Some(99));
    }

    #[test]
    fn test_match_guard_false_skips_arm() {
        let m = Expr::Match(
            Box::new(Expr::Decimal(5)),
            vec![
                arm(
                    Pattern::Literal(Expr::Decimal(5)),
                    Some(Expr::Bool(false)),
                    10,
                ),
                arm(Pattern::Wildcard, None, 99),
            ],
        );
        assert_eq!(eval1(&m).as_i64(), Some(99));
    }

    #[test]
    fn test_match_binding_in_body() {
        let m = Expr::Match(
            Box::new(Expr::Decimal(42)),
            vec![MatchArm {
                pattern: Pattern::Binding("x".into()),
                guard: None,
                body: Box::new(Expr::Identifier("x".into())),
            }],
        );
        assert_eq!(eval1(&m).as_i64(), Some(42));
    }

    #[test]
    fn test_match_binding_in_guard() {
        // `x when x > 5 => x` — the guard sees the pattern binding.
        let gt = Expr::BinaryOp(
            BinaryOpKind::Gt,
            Box::new(Expr::Identifier("x".into())),
            Box::new(Expr::Decimal(5)),
        );
        let m = Expr::Match(
            Box::new(Expr::Decimal(10)),
            vec![MatchArm {
                pattern: Pattern::Binding("x".into()),
                guard: Some(gt),
                body: Box::new(Expr::Identifier("x".into())),
            }],
        );
        assert_eq!(eval1(&m).as_i64(), Some(10));
    }

    #[test]
    fn test_match_binding_guard_fails_then_fallback() {
        // x when x > 5 fails for x = 3; wildcard picks up.
        let gt = Expr::BinaryOp(
            BinaryOpKind::Gt,
            Box::new(Expr::Identifier("x".into())),
            Box::new(Expr::Decimal(5)),
        );
        let m = Expr::Match(
            Box::new(Expr::Decimal(3)),
            vec![
                MatchArm {
                    pattern: Pattern::Binding("x".into()),
                    guard: Some(gt),
                    body: Box::new(Expr::Decimal(10)),
                },
                arm(Pattern::Wildcard, None, 99),
            ],
        );
        assert_eq!(eval1(&m).as_i64(), Some(99));
    }

    #[test]
    fn test_match_tuple_pattern_binds_fields() {
        let scrut = Expr::List(vec![Expr::Decimal(1), Expr::Decimal(2)]);
        let m = Expr::Match(
            Box::new(scrut),
            vec![MatchArm {
                pattern: Pattern::Tuple(vec![
                    Pattern::Literal(Expr::Decimal(1)),
                    Pattern::Binding("y".into()),
                ]),
                guard: None,
                body: Box::new(Expr::Identifier("y".into())),
            }],
        );
        assert_eq!(eval1(&m).as_i64(), Some(2));
    }

    #[test]
    fn test_match_range_half_open() {
        // 1..5 is [1, 5): 3 matches, 5 does not.
        let m = |n: i64| {
            Expr::Match(
                Box::new(Expr::Decimal(n)),
                vec![
                    arm(Pattern::Range(Expr::Decimal(1), Expr::Decimal(5)), None, 7),
                    arm(Pattern::Wildcard, None, 0),
                ],
            )
        };
        assert_eq!(eval1(&m(3)).as_i64(), Some(7));
        assert_eq!(eval1(&m(1)).as_i64(), Some(7));
        assert_eq!(eval1(&m(5)).as_i64(), Some(0));
    }

    #[test]
    fn test_match_range_inclusive() {
        // 2026-08-06 (Phase 7): 1..=5 is [1, 5]: 3 and 5 match, 6 does not.
        let m = |n: i64| {
            Expr::Match(
                Box::new(Expr::Decimal(n)),
                vec![
                    arm(
                        Pattern::RangeInclusive(Expr::Decimal(1), Expr::Decimal(5)),
                        None,
                        7,
                    ),
                    arm(Pattern::Wildcard, None, 0),
                ],
            )
        };
        assert_eq!(eval1(&m(3)).as_i64(), Some(7));
        assert_eq!(eval1(&m(5)).as_i64(), Some(7));
        assert_eq!(eval1(&m(6)).as_i64(), Some(0));
    }

    #[test]
    fn test_match_enum_variant_over_sum() {
        let scrut = Value::Sum {
            name: "Foo".into(),
            payload: std::rc::Rc::new(vec![Value::int(1), Value::int(2)]),
        };
        let m = Expr::Match(
            Box::new(Expr::Identifier("scrut".into())),
            vec![MatchArm {
                pattern: Pattern::EnumVariant(
                    "Foo".into(),
                    vec![Pattern::Wildcard, Pattern::Literal(Expr::Decimal(2))],
                ),
                guard: None,
                body: Box::new(Expr::Decimal(88)),
            }],
        );
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        bindings.insert("scrut".into(), scrut);
        let r = eval_expr(&m, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(r.as_i64(), Some(88));
    }

    #[test]
    fn test_match_non_exhaustive_errors() {
        let m = Expr::Match(
            Box::new(Expr::Decimal(5)),
            vec![arm(Pattern::Literal(Expr::Decimal(0)), None, 10)],
        );
        let err = eval1_err(&m);
        assert!(err.contains("non-exhaustive"), "got: {err}");
    }

    #[test]
    fn test_match_empty_arms_errors() {
        let m = Expr::Match(Box::new(Expr::Decimal(1)), vec![]);
        assert!(eval1_err(&m).contains("non-exhaustive"));
    }

    // 2026-08-06 (Slice D): struct literals, field access, method calls.

    fn person() -> Expr {
        Expr::StructLiteral {
            type_name: "Person".into(),
            fields: vec![
                ("name".into(), Expr::Quoted(b"ada".to_vec())),
                ("age".into(), Expr::Decimal(36)),
            ],
            specs: Vec::new(),
        }
    }

    #[test]
    fn test_struct_literal_is_named_product() {
        let r = eval1(&person());
        match r {
            Value::Product { fields, names } => {
                assert_eq!(
                    fields.as_slice(),
                    &[Value::bits(b"ada".to_vec()), Value::int(36)]
                );
                assert_eq!(
                    names.as_ref().map(|n| n.as_ref()),
                    Some(&vec!["name".to_string(), "age".to_string()])
                );
            }
            other => panic!("expected Product, got {other:?}"),
        }
    }

    #[test]
    fn test_field_access_on_struct_literal() {
        let f = Expr::Field(Box::new(person()), "age".into());
        assert_eq!(eval1(&f).as_i64(), Some(36));
    }

    #[test]
    fn test_field_access_on_binding() {
        let f = Expr::Field(Box::new(Expr::Identifier("p".into())), "age".into());
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        bindings.insert(
            "p".into(),
            Value::named_product(vec![Value::int(36)], vec!["age".into()]),
        );
        let r = eval_expr(&f, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(r.as_i64(), Some(36));
    }

    #[test]
    #[ignore = "opt-in timing for nested product reads"]
    fn measure_nested_field_access() {
        let mut heap = VirtualHeap::new();
        let functions = HashMap::new();
        let read = Expr::Field(
            Box::new(Expr::Field(
                Box::new(Expr::Identifier("p".into())),
                "inner".into(),
            )),
            "0".into(),
        );
        let mut measure = |width| {
            let inner = Value::Product {
                fields: std::rc::Rc::new(vec![Value::int(42); width]),
                names: None,
            };
            let mut bindings = HashMap::from([(
                "p".into(),
                Value::named_product(vec![inner], vec!["inner".into()]),
            )]);
            let start = std::time::Instant::now();
            for _ in 0..4096 {
                assert_eq!(
                    eval_expr(&read, &mut heap, &mut bindings, &functions)
                        .unwrap()
                        .as_i64(),
                    Some(42)
                );
            }
            eprintln!("nested-field width={width} elapsed={:?}", start.elapsed());
        };
        measure(2);
        measure(128);
    }

    #[test]
    fn test_field_access_nested_on_binding() {
        let read = Expr::Field(
            Box::new(Expr::Field(
                Box::new(Expr::Identifier("p".into())),
                "inner".into(),
            )),
            "age".into(),
        );
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        bindings.insert(
            "p".into(),
            Value::named_product(
                vec![Value::named_product(
                    vec![Value::int(36)],
                    vec!["age".into()],
                )],
                vec!["inner".into()],
            ),
        );
        let r = eval_expr(&read, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(r.as_i64(), Some(36));
    }

    #[test]
    fn nested_field_access_respects_fuel_and_rebinding() {
        use crate::interpreter::{ExecutionLimits, fuel_remaining, install_execution_limits};
        let read = Expr::Field(
            Box::new(Expr::Field(
                Box::new(Expr::Identifier("p".into())),
                "inner".into(),
            )),
            "age".into(),
        );
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        for (steps, names, expected) in [
            (1, ["age", "other"], None),
            (2, ["other", "age"], Some(9)),
            (2, ["age", "other"], Some(7)),
        ] {
            let inner = Value::named_product(
                vec![Value::int(7), Value::int(9)],
                names.map(String::from).into(),
            );
            bindings.insert(
                "p".into(),
                Value::named_product(vec![inner], vec!["inner".into()]),
            );
            let old = install_execution_limits(Some(ExecutionLimits {
                fuel_steps: steps,
                max_call_depth: 4,
            }));
            let result = eval_expr(&read, &mut heap, &mut bindings, &HashMap::new());
            let remaining = fuel_remaining();
            install_execution_limits(old);
            assert_eq!(remaining, Some(0));
            match expected {
                Some(n) => assert_eq!(result.unwrap().as_i64(), Some(n)),
                None => assert!(matches!(
                    result,
                    Err(RuntimeError::FuelExhausted { limit: 1 })
                )),
            }
        }
    }

    #[test]
    fn indexed_field_access_reads_live_binding() {
        let read = Expr::Field(
            Box::new(Expr::Index(
                Box::new(Expr::Identifier("rows".into())),
                Box::new(Expr::Identifier("i".into())),
            )),
            "value".into(),
        );
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        bindings.insert("i".into(), Value::int(1));
        bindings.insert(
            "rows".into(),
            Value::Product {
                fields: std::rc::Rc::new(vec![
                    Value::named_product(vec![Value::int(36)], vec!["value".into()]),
                    Value::named_product(vec![Value::int(41)], vec!["value".into()]),
                ]),
                names: None,
            },
        );
        let functions = HashMap::new();
        assert_eq!(
            eval_expr(&read, &mut heap, &mut bindings, &functions)
                .unwrap()
                .as_i64(),
            Some(41)
        );
        let Some(Value::Product { fields, .. }) = bindings.get_mut("rows") else {
            panic!("expected rows product");
        };
        let Some(Value::Product { fields: row, .. }) = std::rc::Rc::make_mut(fields).get_mut(1)
        else {
            panic!("expected second row product");
        };
        std::rc::Rc::make_mut(row)[0] = Value::int(99);
        assert_eq!(
            eval_expr(&read, &mut heap, &mut bindings, &functions)
                .unwrap()
                .as_i64(),
            Some(99)
        );
    }

    #[test]
    fn indexed_field_access_respects_fuel() {
        use crate::interpreter::{ExecutionLimits, fuel_remaining, install_execution_limits};
        let read = Expr::Field(
            Box::new(Expr::Index(
                Box::new(Expr::Identifier("rows".into())),
                Box::new(Expr::Identifier("i".into())),
            )),
            "value".into(),
        );
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        bindings.insert("i".into(), Value::int(1));
        bindings.insert(
            "rows".into(),
            Value::Product {
                fields: std::rc::Rc::new(vec![
                    Value::named_product(vec![Value::int(36)], vec!["value".into()]),
                    Value::named_product(vec![Value::int(41)], vec!["value".into()]),
                ]),
                names: None,
            },
        );
        let old = install_execution_limits(Some(ExecutionLimits {
            // One outer expression + one index projection; the outer field
            // projection is the selected leaf, matching the nested-field test.
            fuel_steps: 2,
            max_call_depth: 4,
        }));
        let result = eval_expr(&read, &mut heap, &mut bindings, &HashMap::new());
        let remaining = fuel_remaining();
        install_execution_limits(old);
        assert_eq!(remaining, Some(0));
        assert_eq!(result.unwrap().as_i64(), Some(41));
    }

    #[test]
    fn reflect_length_on_bound_list_avoids_container_clone() {
        let reflect = Expr::Reflect(
            Box::new(Expr::Identifier("rows".into())),
            "Length".into(),
            ReflectKind::Runtime,
        );
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        bindings.insert(
            "rows".into(),
            Value::Product {
                fields: std::rc::Rc::new((0..32).map(Value::int).collect()),
                names: None,
            },
        );
        let result = eval_expr(&reflect, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(result.as_i64(), Some(32));
    }

    #[test]
    fn test_field_access_on_binding_reflects_field_mutation() {
        let read = Expr::Field(Box::new(Expr::Identifier("p".into())), "age".into());
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        bindings.insert(
            "p".into(),
            Value::named_product(vec![Value::int(36)], vec!["age".into()]),
        );
        let functions = HashMap::new();
        assert_eq!(
            eval_expr(&read, &mut heap, &mut bindings, &functions)
                .unwrap()
                .as_i64(),
            Some(36)
        );
        let Some(Value::Product { fields, .. }) = bindings.get_mut("p") else {
            panic!("expected product binding");
        };
        std::rc::Rc::make_mut(fields)[0] = Value::int(41);
        assert_eq!(
            eval_expr(&read, &mut heap, &mut bindings, &functions)
                .unwrap()
                .as_i64(),
            Some(41)
        );
    }

    #[test]
    fn test_field_access_named_product_reordered_fields() {
        let read = Expr::Field(Box::new(Expr::Identifier("p".into())), "age".into());
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        let functions = HashMap::new();

        bindings.insert(
            "p".into(),
            Value::named_product(
                vec![Value::int(36), Value::int(99)],
                vec!["age".into(), "name".into()],
            ),
        );
        let r = eval_expr(&read, &mut heap, &mut bindings, &functions).unwrap();
        assert_eq!(r.as_i64(), Some(36));

        bindings.insert(
            "p".into(),
            Value::named_product(
                vec![Value::int(99), Value::int(41)],
                vec!["name".into(), "age".into()],
            ),
        );
        let r = eval_expr(&read, &mut heap, &mut bindings, &functions).unwrap();
        assert_eq!(r.as_i64(), Some(41));
        bindings.insert(
            "p".into(),
            Value::named_product(vec![Value::int(99)], vec!["name".into()]),
        );
        let err = eval_expr(&read, &mut heap, &mut bindings, &functions).unwrap_err();
        assert!(format!("{err:?}").contains("field"), "{err:?}");
        bindings.insert(
            "p".into(),
            Value::named_product(vec![Value::int(17)], vec!["age".into()]),
        );
        assert_eq!(
            eval_expr(&read, &mut heap, &mut bindings, &functions)
                .unwrap()
                .as_i64(),
            Some(17)
        );
    }

    #[test]
    #[ignore = "opt-in measurement: named field index lookup vs receiver evaluation"]
    fn measure_named_field_index_lookup_vs_receiver_eval() {
        use std::hint::black_box;
        use std::time::Instant;

        const ROUNDS: usize = 6;
        const ITERS: usize = 1_024;

        let functions = HashMap::new();
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        let elapsed_ns = |run: &mut dyn FnMut()| {
            let started = Instant::now();
            for _ in 0..ITERS {
                run();
            }
            started.elapsed().as_nanos()
        };
        let measure_case = |product: &Value,
                            expr: &Expr,
                            field: &str,
                            heap: &mut VirtualHeap,
                            bindings: &mut HashMap<String, Value>| {
            let mut control_ns = 0u128;
            let mut direct_ns = 0u128;
            let mut alloc_ns = 0u128;
            let mut eval_ns = 0u128;
            let mut run_control = || {
                black_box(product);
                black_box(field);
            };
            let mut run_direct = || {
                black_box(product_field_index(black_box(product), black_box(field)).unwrap());
            };
            let mut run_alloc = || {
                black_box((*product).clone());
            };
            let mut run_eval = || {
                black_box(
                    eval_expr(black_box(expr), &mut *heap, &mut *bindings, &functions).unwrap(),
                );
            };
            for round in 0..ROUNDS {
                if round % 2 == 0 {
                    control_ns += elapsed_ns(&mut run_control);
                    direct_ns += elapsed_ns(&mut run_direct);
                    alloc_ns += elapsed_ns(&mut run_alloc);
                    eval_ns += elapsed_ns(&mut run_eval);
                } else {
                    eval_ns += elapsed_ns(&mut run_eval);
                    alloc_ns += elapsed_ns(&mut run_alloc);
                    direct_ns += elapsed_ns(&mut run_direct);
                    control_ns += elapsed_ns(&mut run_control);
                }
            }
            (control_ns, direct_ns, alloc_ns, eval_ns)
        };
        let mut report = Vec::new();

        for field_count in [2usize, 32usize] {
            let mut fields: Vec<_> = (0..field_count)
                .map(|ordinal| Value::int(10_000 + ordinal as i64))
                .collect();
            let mut names: Vec<_> = (0..field_count)
                .map(|ordinal| format!("f{ordinal}"))
                .collect();
            fields.reverse();
            names.reverse();
            let product = Value::named_product(fields, names);
            bindings.insert("p".into(), product.clone());

            [0usize, field_count - 1].into_iter().for_each(|ordinal| {
                let field = format!("f{ordinal}");
                let expected_index = field_count - 1 - ordinal;
                let expected_value = 10_000 + ordinal as i64;
                let expr = Expr::Field(Box::new(Expr::Identifier("p".into())), field.clone());

                let index = product_field_index(&product, &field).unwrap();
                assert_eq!(index, expected_index, "n={field_count} field={field}");
                let value = eval_expr(&expr, &mut heap, &mut bindings, &functions).unwrap();
                assert_eq!(
                    value.as_i64(),
                    Some(expected_value),
                    "n={field_count} field={field}"
                );
                let (control_ns, direct_ns, alloc_ns, eval_ns) =
                    measure_case(&product, &expr, &field, &mut heap, &mut bindings);
                report.push((field_count, index, control_ns, direct_ns, alloc_ns, eval_ns));
            });
        }

        for (field_count, index, control_ns, direct_ns, alloc_ns, eval_ns) in report {
            eprintln!(
                "named-field measurement: n={field_count} index={index} runs={} control={control_ns}ns lookup_raw={direct_ns}ns lookup_net={}ns alloc_raw={alloc_ns}ns alloc_net={}ns eval_raw={eval_ns}ns eval_net={}ns",
                ROUNDS * ITERS,
                direct_ns.saturating_sub(control_ns),
                alloc_ns.saturating_sub(control_ns),
                eval_ns.saturating_sub(control_ns)
            );
        }
    }

    #[test]
    fn test_field_access_unknown_field_errors() {
        let f = Expr::Field(Box::new(person()), "height".into());
        let err = eval1_err(&f);
        assert!(err.contains("field"), "got: {err}");
    }

    #[test]
    fn test_field_access_non_struct_errors() {
        let f = Expr::Field(Box::new(Expr::Decimal(5)), "x".into());
        assert!(eval1_err(&f).contains("struct"));
    }

    #[test]
    fn test_method_call_intrinsic_dispatches_with_receiver() {
        let m = Expr::MethodCall(Box::new(Expr::Decimal(-7)), "Abs#".into(), vec![], None);
        assert_eq!(eval1(&m).as_i64(), Some(7));
    }

    #[test]
    fn test_method_call_binding_lookup() {
        let m = Expr::MethodCall(Box::new(Expr::Decimal(5)), "foo".into(), vec![], None);
        assert_eq!(eval1(&m), Value::Void);
        let m2 = Expr::MethodCall(Box::new(Expr::Decimal(5)), "seven".into(), vec![], None);
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        bindings.insert("seven".into(), Value::int(7));
        let r = eval_expr(&m2, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(r.as_i64(), Some(7));
    }

    // 2026-08-06 (Slice E): closures.

    fn inc_by_one() -> Expr {
        Expr::Lambda(
            vec!["x".into()],
            Box::new(Expr::BinaryOp(
                BinaryOpKind::Add,
                Box::new(Expr::Identifier("x".into())),
                Box::new(Expr::Decimal(1)),
            )),
        )
    }

    #[test]
    fn test_lambda_is_closure_value() {
        assert!(matches!(eval1(&inc_by_one()), Value::Closure { .. }));
    }

    #[test]
    fn test_closure_applies_via_call() {
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        bindings.insert("f".into(), eval1(&inc_by_one()));
        let call = Expr::Call("f".into(), vec![Expr::Decimal(41)], None);
        let r = eval_expr(&call, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(r.as_i64(), Some(42));
    }

    #[test]
    fn atomic_add_at_rmw_the_binding_in_place() {
        // 2026-10-01 (plan 2026-10-01-atomic-element-rmw.md A1): reference
        // semantics — the RMW lands in the BINDING (the same store the
        // `buf[i] = v` path mutates), and the old value returns.
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        bindings.insert(
            "total".to_string(),
            Value::product(vec![Value::int(0), Value::int(0)]),
        );
        let call = Expr::Call(
            "AtomicAddAt#".into(),
            vec![
                Expr::Identifier("total".into()),
                Expr::Decimal(0),
                Expr::Decimal(5),
            ],
            None,
        );
        let old = eval_expr(&call, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(old.as_i64(), Some(0), "first add returns the old value");
        let old2 = eval_expr(&call, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(
            old2.as_i64(),
            Some(5),
            "second add returns the accumulated value"
        );
        match bindings.get("total") {
            Some(Value::Product { fields, .. }) => {
                assert_eq!(fields[0].as_i64(), Some(10), "the binding holds the sum");
            }
            other => panic!("binding shape {:?}", other.is_some()),
        }
        // 2026-10-01: the family expansion — Sub.
        let sub = Expr::Call(
            "AtomicSubAt#".into(),
            vec![
                Expr::Identifier("total".into()),
                Expr::Decimal(0),
                Expr::Decimal(3),
            ],
            None,
        );
        let old3 = eval_expr(&sub, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(old3.as_i64(), Some(10), "sub returns the pre-value");
        match bindings.get("total") {
            Some(Value::Product { fields, .. }) => {
                assert_eq!(fields[0].as_i64(), Some(7), "10 - 3");
            }
            other => panic!("binding shape {:?}", other.is_some()),
        }
        // 2026-10-01: Xchg — store-return-old.
        let xchg = Expr::Call(
            "AtomicXchgAt#".into(),
            vec![
                Expr::Identifier("total".into()),
                Expr::Decimal(0),
                Expr::Decimal(99),
            ],
            None,
        );
        let old4 = eval_expr(&xchg, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(old4.as_i64(), Some(7), "xchg returns the pre-value");
        match bindings.get("total") {
            Some(Value::Product { fields, .. }) => {
                assert_eq!(fields[0].as_i64(), Some(99), "the slot holds the new value");
            }
            other => panic!("binding shape {:?}", other.is_some()),
        }
        // A non-variable target is a loud contract error.
    }

    /// 2026-10-01: the compare-exchange — swap iff equal, ALWAYS
    /// returns old (the pointer-family contract, element-addressed).
    #[test]
    fn atomic_cas_at_swaps_iff_equal() {
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        bindings.insert(
            "total".to_string(),
            Value::product(vec![Value::int(99), Value::int(0)]),
        );
        // A miss does not write; it still returns the current value.
        let cas_miss = Expr::Call(
            "AtomicCasAt#".into(),
            vec![
                Expr::Identifier("total".into()),
                Expr::Decimal(0),
                Expr::Decimal(5),
                Expr::Decimal(50),
            ],
            None,
        );
        let old5 = eval_expr(&cas_miss, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(
            old5.as_i64(),
            Some(99),
            "the miss still returns the current"
        );
        match bindings.get("total") {
            Some(Value::Product { fields, .. }) => {
                assert_eq!(fields[0].as_i64(), Some(99), "a miss does not write");
            }
            other => panic!("binding shape {:?}", other.is_some()),
        }
        let cas_hit = Expr::Call(
            "AtomicCasAt#".into(),
            vec![
                Expr::Identifier("total".into()),
                Expr::Decimal(0),
                Expr::Decimal(99),
                Expr::Decimal(0),
            ],
            None,
        );
        let old6 = eval_expr(&cas_hit, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(old6.as_i64(), Some(99), "the hit returns the pre-value");
        match bindings.get("total") {
            Some(Value::Product { fields, .. }) => {
                assert_eq!(fields[0].as_i64(), Some(0), "the hit writes the new value");
            }
            other => panic!("binding shape {:?}", other.is_some()),
        }
        // A non-variable target is a loud contract error.
        let bad = Expr::Call(
            "AtomicAddAt#".into(),
            vec![
                Expr::Index(
                    Box::new(Expr::Identifier("total".into())),
                    Box::new(Expr::Decimal(0)),
                ),
                Expr::Decimal(0),
                Expr::Decimal(1),
            ],
            None,
        );
        assert!(eval_expr(&bad, &mut heap, &mut bindings, &HashMap::new()).is_err());
    }

    #[test]
    fn test_closure_captures_outer_binding() {
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        bindings.insert("k".into(), Value::int(5));
        // (x) => x + k  — k is captured from the enclosing scope.
        let lam = Expr::Lambda(
            vec!["x".into()],
            Box::new(Expr::BinaryOp(
                BinaryOpKind::Add,
                Box::new(Expr::Identifier("x".into())),
                Box::new(Expr::Identifier("k".into())),
            )),
        );
        let f = eval_expr(&lam, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        bindings.insert("f".into(), f);
        let call = Expr::Call("f".into(), vec![Expr::Decimal(1)], None);
        assert_eq!(
            eval_expr(&call, &mut heap, &mut bindings, &HashMap::new())
                .unwrap()
                .as_i64(),
            Some(6)
        );
    }

    #[test]
    fn test_closure_arity_mismatch_errors() {
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        bindings.insert("f".into(), eval1(&inc_by_one()));
        let call = Expr::Call("f".into(), vec![Expr::Decimal(1), Expr::Decimal(2)], None);
        let err = eval_expr(&call, &mut heap, &mut bindings, &HashMap::new())
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("arguments"), "got: {err}");
    }

    #[test]
    fn test_closure_call_unbound_name_errors() {
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        let call = Expr::Call("missing".into(), vec![], None);
        let err = eval_expr(&call, &mut heap, &mut bindings, &HashMap::new())
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("undefined function"), "got: {err}");
    }

    #[test]
    fn test_nested_closure_currying() {
        // (x) => (y) => x + y ; f(2)(3) = 5
        let inner = Expr::Lambda(
            vec!["y".into()],
            Box::new(Expr::BinaryOp(
                BinaryOpKind::Add,
                Box::new(Expr::Identifier("x".into())),
                Box::new(Expr::Identifier("y".into())),
            )),
        );
        let outer = Expr::Lambda(vec!["x".into()], Box::new(inner));
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        bindings.insert("f".into(), eval1(&outer));
        let call1 = Expr::Call("f".into(), vec![Expr::Decimal(2)], None);
        let g = eval_expr(&call1, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert!(matches!(g, Value::Closure { .. }));
        bindings.insert("g".into(), g);
        let call2 = Expr::Call("g".into(), vec![Expr::Decimal(3)], None);
        assert_eq!(
            eval_expr(&call2, &mut heap, &mut bindings, &HashMap::new())
                .unwrap()
                .as_i64(),
            Some(5)
        );
    }

    #[test]
    fn test_closure_reentrant_applications() {
        // Applying the same closure twice with different args must not leak
        // state between applications.
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        bindings.insert("f".into(), eval1(&inc_by_one()));
        let c1 = Expr::Call("f".into(), vec![Expr::Decimal(1)], None);
        assert_eq!(
            eval_expr(&c1, &mut heap, &mut bindings, &HashMap::new())
                .unwrap()
                .as_i64(),
            Some(2)
        );
        let c2 = Expr::Call("f".into(), vec![Expr::Decimal(100)], None);
        assert_eq!(
            eval_expr(&c2, &mut heap, &mut bindings, &HashMap::new())
                .unwrap()
                .as_i64(),
            Some(101)
        );
    }

    // 2026-08-06 (fix): user-defined functions apply through the registry.

    fn term_fn(name: &str, params: Vec<&str>, body: Expr) -> crate::interpreter::FunctionDef {
        let mut def = crate::interpreter::FunctionDef {
            name: name.to_string(),
            parameters: params.into_iter().map(|p| p.to_string()).collect(),
            param_types: Vec::new(),
            return_type: None,
            body: vec![Statement::Term(Some(body))],
            contract: None,
            kind: crate::interpreter::FnKind::Defn,
            binding_deps: std::sync::Arc::new(Vec::new()),
        };
        def.refresh_binding_deps();
        def
    }

    #[test]
    fn test_user_function_call_applies() {
        // `defn my_add(a, b) { term a + b; }` — a call applies it.
        let add = Expr::BinaryOp(
            BinaryOpKind::Add,
            Box::new(Expr::Identifier("a".into())),
            Box::new(Expr::Identifier("b".into())),
        );
        let mut functions = HashMap::new();
        functions.insert("my_add".into(), term_fn("my_add", vec!["a", "b"], add));
        let call = Expr::Call(
            "my_add".into(),
            vec![Expr::Decimal(2), Expr::Decimal(3)],
            None,
        );
        let r = eval_expr(
            &call,
            &mut VirtualHeap::new(),
            &mut HashMap::new(),
            &functions,
        )
        .unwrap();
        assert_eq!(r.as_i64(), Some(5));
    }

    #[test]
    fn test_it_receiver_placement_call_order() {
        // `a.g(1, it)` parses to `g(1, a)` — receiver last. pin the runtime
        // argument order with `g(x, y) = x * 10 + y`: g(1, 7) = 17.
        let body = Expr::BinaryOp(
            BinaryOpKind::Add,
            Box::new(Expr::BinaryOp(
                BinaryOpKind::Mul,
                Box::new(Expr::Identifier("x".into())),
                Box::new(Expr::Decimal(10)),
            )),
            Box::new(Expr::Identifier("y".into())),
        );
        let mut functions = HashMap::new();
        functions.insert("g".into(), term_fn("g", vec!["x", "y"], body));
        let call = Expr::Call("g".into(), vec![Expr::Decimal(1), Expr::Decimal(7)], None);
        let r = eval_expr(
            &call,
            &mut VirtualHeap::new(),
            &mut HashMap::new(),
            &functions,
        )
        .unwrap();
        assert_eq!(r.as_i64(), Some(17));
    }

    #[test]
    fn test_user_function_reads_caller_state_dynamically() {
        // The defn body reads `k` from the CALLER's bindings (dynamic scoping),
        // not a captured snapshot.
        let body = Expr::BinaryOp(
            BinaryOpKind::Add,
            Box::new(Expr::Identifier("x".into())),
            Box::new(Expr::Identifier("k".into())),
        );
        let mut functions = HashMap::new();
        functions.insert("add_k".into(), term_fn("add_k", vec!["x"], body));
        let call = Expr::Call("add_k".into(), vec![Expr::Decimal(5)], None);
        let mut bindings = HashMap::new();
        bindings.insert("k".into(), Value::int(10));
        let r = eval_expr(&call, &mut VirtualHeap::new(), &mut bindings, &functions).unwrap();
        assert_eq!(r.as_i64(), Some(15));
    }

    #[test]
    fn test_user_function_arity_mismatch_errors() {
        let mut functions = HashMap::new();
        functions.insert(
            "f".into(),
            term_fn("f", vec!["x"], Expr::Identifier("x".into())),
        );
        let call = Expr::Call("f".into(), vec![Expr::Decimal(1), Expr::Decimal(2)], None);
        let err = eval_expr(
            &call,
            &mut VirtualHeap::new(),
            &mut HashMap::new(),
            &functions,
        )
        .err()
        .unwrap()
        .to_string();
        assert!(err.contains("arguments"), "got: {err}");
    }

    // 2026-08-06 (Slice F): slicing.

    fn slice_expr(array: Expr, start: Option<i64>, end: Option<i64>, stride: Option<i64>) -> Expr {
        let bound = |v: i64| Some(Box::new(Expr::Decimal(v)));
        Expr::Slice {
            array: Box::new(array),
            start: start.and_then(bound),
            end: end.and_then(bound),
            stride: stride.and_then(bound),
        }
    }

    fn abcdef() -> Expr {
        Expr::Quoted(b"abcdef".to_vec())
    }

    fn sliced_bytes(r: Value) -> Vec<u8> {
        match r {
            Value::Bits(b) => b.to_vec(),
            other => panic!("expected Bits, got {other:?}"),
        }
    }

    #[test]
    fn test_slice_string_range() {
        let r = eval1(&slice_expr(abcdef(), Some(1), Some(3), None));
        assert_eq!(sliced_bytes(r), b"bc".to_vec());
    }

    #[test]
    fn test_slice_string_open_bounds() {
        let r = eval1(&slice_expr(abcdef(), None, Some(3), None));
        assert_eq!(sliced_bytes(r), b"abc".to_vec());
        let r = eval1(&slice_expr(abcdef(), Some(3), None, None));
        assert_eq!(sliced_bytes(r), b"def".to_vec());
    }

    #[test]
    fn test_slice_string_positive_stride() {
        let r = eval1(&slice_expr(abcdef(), None, None, Some(2)));
        assert_eq!(sliced_bytes(r), b"ace".to_vec());
    }

    #[test]
    fn test_slice_string_reverse() {
        let r = eval1(&slice_expr(abcdef(), None, None, Some(-1)));
        assert_eq!(sliced_bytes(r), b"fedcba".to_vec());
    }

    #[test]
    fn test_slice_string_negative_index() {
        let r = eval1(&slice_expr(abcdef(), Some(-2), None, None));
        assert_eq!(sliced_bytes(r), b"ef".to_vec());
    }

    #[test]
    fn test_slice_string_bounds_clamp() {
        let r = eval1(&slice_expr(abcdef(), Some(0), Some(100), None));
        assert_eq!(sliced_bytes(r), b"abcdef".to_vec());
        let r = eval1(&slice_expr(abcdef(), Some(100), None, None));
        assert_eq!(sliced_bytes(r), b"".to_vec());
    }

    #[test]
    fn test_slice_list_product() {
        let l = Expr::List(vec![
            Expr::Decimal(10),
            Expr::Decimal(20),
            Expr::Decimal(30),
        ]);
        let r = eval1(&slice_expr(l, Some(1), None, None));
        assert_eq!(r, Value::product(vec![Value::int(20), Value::int(30)]));
    }

    #[test]
    fn test_slice_stride_zero_errors() {
        let e = slice_expr(abcdef(), None, None, Some(0));
        let err = eval1_err(&e);
        assert!(err.contains("stride"), "got: {err}");
    }

    #[test]
    fn test_slice_non_sliceable_errors() {
        let e = slice_expr(Expr::Decimal(5), Some(0), Some(1), None);
        assert!(eval1_err(&e).contains("sliceable"));
    }

    // 2026-08-06 (Slice G): reflection value-side.

    #[test]
    fn test_reflect_len_on_product_is_field_count() {
        let r = Expr::Reflect(Box::new(person()), "Length".into(), ReflectKind::Runtime);
        assert_eq!(eval1(&r).as_i64(), Some(2));
    }

    #[test]
    fn test_reflect_size_on_product_is_field_count() {
        let r = Expr::Reflect(Box::new(person()), "Size".into(), ReflectKind::CompileTime);
        assert_eq!(eval1(&r).as_i64(), Some(2));
    }

    #[test]
    fn test_reflect_size_vs_bytes_split() {
        // 2026-08-14 (§6a.1 item 8): `::Size` on a scalar is the shape (1),
        // `::Bytes` on a Bits value is the byte length — they were wrongly
        // grouped before.
        let size_r = Expr::Reflect(
            Box::new(Expr::Quoted(b"abc".to_vec())),
            "Size".into(),
            ReflectKind::CompileTime,
        );
        assert_eq!(
            eval1(&size_r).as_i64(),
            Some(1),
            "::Size on a scalar is its shape (1)"
        );
        let bytes_r = Expr::Reflect(
            Box::new(Expr::Quoted(b"abc".to_vec())),
            "Bytes".into(),
            ReflectKind::CompileTime,
        );
        assert_eq!(
            eval1(&bytes_r).as_i64(),
            Some(3),
            "::Bytes on a Bits value is its byte length"
        );
    }

    #[test]
    fn test_reflect_bytes_on_string_is_byte_length() {
        let r = Expr::Reflect(
            Box::new(Expr::Quoted(b"abc".to_vec())),
            "Bytes".into(),
            ReflectKind::CompileTime,
        );
        assert_eq!(eval1(&r).as_i64(), Some(3));
    }

    #[test]
    fn test_reflect_element_on_string_is_char_category() {
        // 2026-08-14 (String unification): `s::Element` on a String value is
        // the Char category code (3) — a `String` operand iterates chars.
        let r = Expr::Reflect(
            Box::new(Expr::Quoted("hi".as_bytes().to_vec())),
            "Element".into(),
            ReflectKind::CompileTime,
        );
        assert_eq!(eval1(&r).as_i64(), Some(3));
    }

    #[test]
    fn test_reflect_element_on_range_is_int_category() {
        // A Range iterates Int counters — `Element` folds to 0 (Int).
        let r = Expr::Reflect(
            Box::new(Expr::Range {
                start: Box::new(Expr::Decimal(0)),
                end: Box::new(Expr::Decimal(3)),
                inclusive: false,
            }),
            "Element".into(),
            ReflectKind::CompileTime,
        );
        assert_eq!(eval1(&r).as_i64(), Some(0));
    }

    #[test]
    fn test_reflect_absolute_is_removed() {
        // 2026-08-14 (boundary plan, SPEC §17.3): `::Absolute` was removed —
        // abs is the `Abs#` intrinsic, not a reflection target. At the eval
        // level (no typechecker), the unhandled target returns Void.
        let r = Expr::Reflect(
            Box::new(Expr::Decimal(-7)),
            "Absolute".into(),
            ReflectKind::Runtime,
        );
        assert_eq!(eval1(&r), Value::Void);
    }

    #[test]
    fn test_reflect_type_on_sum_is_sum_category() {
        let r = Expr::Reflect(
            Box::new(Expr::Identifier("c".into())),
            "Type".into(),
            ReflectKind::CompileTime,
        );
        let mut heap = VirtualHeap::new();
        let mut bindings = HashMap::new();
        bindings.insert("c".into(), Value::sum("Some".into(), vec![Value::int(1)]));
        let out = eval_expr(&r, &mut heap, &mut bindings, &HashMap::new()).unwrap();
        assert_eq!(out.as_i64(), Some(6));
    }

    #[test]
    fn test_reflect_type_on_int_atom_is_category() {
        let r = Expr::Reflect(
            Box::new(Expr::Decimal(5)),
            "Type".into(),
            ReflectKind::CompileTime,
        );
        let out = eval1(&r);
        assert_eq!(out.as_i64(), Some(0));
    }

    #[test]
    fn test_reflect_unknown_target_is_void() {
        let r = Expr::Reflect(
            Box::new(Expr::Decimal(5)),
            "Bogus".into(),
            ReflectKind::Runtime,
        );
        assert_eq!(eval1(&r), Value::Void);
    }
}

// ── 2026-08-22 (spec-conformance plan Phase 5b): dyn dispatch ────────────

#[test]
fn dyn_member_call_dispatches_to_impl_with_self_receiver() {
    let src = r#"
trait Greeter {
    defn greet(me: Self, times: Int) -> Int;
};
// SPEC §8.6: the ASSERTION on the type is what admits the coercion.
type Dog: Greeter { base: Int; };
impl Dog {
    defn greet(me: Dog, times: Int) -> Int { term me.base * 100 + times; }
};
let g: dyn Greeter = Dog { base: 7 };
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut interp = crate::interpreter::Interpreter::new();
    interp.load_program(&items);

    // Execute the top-level lets in order to build the dyn binding.
    // Execute the top-level lets through the interpreter itself.
    for item in &items {
        if let TopLevel::Statement(stmt) = item {
            interp.exec_stmt(stmt).unwrap();
        }
    }
    let g_val = interp.state.get("g").cloned().expect("g bound");
    match &g_val {
        Value::Dyn {
            concrete,
            trait_name,
            ..
        } => {
            assert_eq!(concrete, "Dog");
            assert_eq!(trait_name, "Greeter");
        }
        other => panic!("expected dyn value, got {:?}", describe_value(other)),
    }
    // g.greet(3): receiver threaded → 7*100+3 = 703. Run through the real
    // statement path so dispatch, coercion, and scoping are all exercised.
    let tokens2 = crate::lexer::tokenize("let r: Int = g.greet(3);").unwrap();
    let mut p2 = crate::parser::Parser::new(tokens2, "let r: Int = g.greet(3);");
    let stmts = p2.parse_program().unwrap();
    for item in &stmts {
        if let TopLevel::Statement(st) = item {
            // Seed the interpreter's state with the dyn binding so the
            // statement sees `g`.
            interp.exec_stmt(st).unwrap();
        }
    }
    assert_eq!(interp.state.get("r").and_then(|v| v.as_i64()), Some(703));
}

// ── 2026-08-22 (spec-conformance Phase 7b): obj ports end-to-end ─────────

#[test]
fn spec_object_ports_example_runs() {
    let src = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/object_ports.bv"
    ))
    .unwrap();
    let tokens = crate::lexer::tokenize(&src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, &src);
    let items = p.parse_program().unwrap();
    let mut interp = crate::interpreter::Interpreter::new();
    interp.load_program(&items);

    // Drive the node body statement-by-statement with a persistent scope.
    let node_body: Vec<Statement> = items
        .iter()
        .find_map(|i| match i {
            TopLevel::Transaction(t) if t.name == "run" => Some(t.body.clone()),
            _ => None,
        })
        .expect("node run present");

    let mut bindings: HashMap<String, Value> = HashMap::new();
    let mut results: Vec<Value> = Vec::new();
    for stmt in &node_body {
        let _ = eval_statement(stmt, &mut interp.heap, &mut bindings, &interp.functions);
    }
    let first = bindings
        .get("first")
        .and_then(|v| v.as_i64())
        .expect("first hit bound");
    assert_eq!(first, 90, "first hit: 100 - damage.amount 10");
    let second = bindings
        .get("second")
        .and_then(|v| v.as_i64())
        .expect("second hit bound");
    assert_eq!(second, 80, "second hit sees mutated health");

    // The instance identity: died fired with the LAST health (80).
    let e = bindings.get("e").cloned().expect("instance bound");
    if let Value::Instance { fields, .. } = &e {
        let f = fields.borrow();
        let health = f.get("health").and_then(|v| v.as_i64());
        assert_eq!(health, Some(80), "slot write-back persists");
        if let Some(Value::EventQ(q)) = f.get("died") {
            let slot = q.borrow();
            assert!(slot.ready, "fired port is Ready");
            assert_eq!(
                slot.payload.as_ref().and_then(|p| p.as_i64()),
                Some(80),
                "last fired event observable through the shared slot"
            );
        } else {
            panic!("died port missing");
        }
        // Wiring shares storage: the input port still holds the Damage event.
        if let Some(Value::EventQ(q)) = f.get("damage") {
            let slot = q.borrow();
            assert!(slot.ready);
            match &slot.payload {
                Some(Value::Product { fields, names }) => {
                    let idx = names
                        .as_ref()
                        .and_then(|ns| ns.iter().position(|n| n == "amount"));
                    assert_eq!(idx, Some(0));
                    assert_eq!(fields[0].as_i64(), Some(10));
                }
                other => panic!("damage payload shape {:?}", other.is_some()),
            }
        } else {
            panic!("damage port missing");
        }
    } else {
        panic!("expected instance");
    }
}

// ── 2026-08-26 (async Phase B): concurrent acceptance example ───────────

#[test]
fn async_phase_b_example_runs() {
    // docs/plans/2026-08-26-async-phase-b.md acceptance: the concurrent
    // program runs — one await interleaves BOTH tasks; the consumer's
    // blocked read is woken by the producer's port fire.
    let src = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/async-events.bv"
    ))
    .unwrap();
    let tokens = crate::lexer::tokenize(&src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, &src);
    let items = p.parse_program().unwrap();
    let mut interp = crate::interpreter::Interpreter::new();
    interp.load_program(&items);

    let node_body: Vec<Statement> = items
        .iter()
        .find_map(|i| match i {
            TopLevel::Transaction(t) if t.name == "run" => Some(t.body.clone()),
            _ => None,
        })
        .expect("node run present");

    let mut bindings: HashMap<String, Value> = HashMap::new();
    for stmt in &node_body {
        let _ = eval_statement(stmt, &mut interp.heap, &mut bindings, &interp.functions);
    }
    assert_eq!(
        bindings.get("v").and_then(|v| v.as_i64()),
        Some(7),
        "await(consume) sees the producer's fired payload"
    );
    assert_eq!(
        bindings.get("produced").and_then(|v| v.as_i64()),
        Some(1),
        "producer completed through the same scheduler"
    );
    // Both tasks reached Done; nothing left schedulable.
    let snapshot = crate::interpreter::task_table_snapshot().unwrap();
    assert!(
        snapshot
            .values()
            .all(|e| e.status == crate::interpreter::TaskStatus::Done),
        "every spawned task finished: {snapshot:?}"
    );
}

// ── 2026-08-26 (async Phase D): compiled-twin interpreter parity ────────
// examples/async-events-compiled.bv is the SAME program with observable
// output (acc = consume(7) + produce(1)*10 = 17). The reference interpreter
// must derive the identical wake path on this file that the native target
// proves via tests/async_compiled_events_test.rs — one semantics, two
// backends (AGENTS golden rule 5).
#[test]
fn async_phase_d_compiled_twin_interpreter_parity() {
    let src = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/async-events-compiled.bv"
    ))
    .unwrap();
    let tokens = crate::lexer::tokenize(&src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, &src);
    let items = p.parse_program().unwrap();
    let mut interp = crate::interpreter::Interpreter::new();
    interp.load_program(&items);

    let node_body: Vec<Statement> = items
        .iter()
        .find_map(|i| match i {
            TopLevel::Transaction(t) if t.name == "run" => Some(t.body.clone()),
            _ => None,
        })
        .expect("node run present");

    // Seed the node-local binding map with the evaluated top-level
    // initializers (`i = 0`, `acc = 0`) — plain `x = ...` assigns bind into
    // the statement-level map, exactly as the reactor driver's per-firing
    // frame does.
    let mut bindings: HashMap<String, Value> = HashMap::new();
    for item in &items {
        if let TopLevel::Statement(s) = item {
            if let Statement::Let {
                name,
                expr: Some(e),
                ..
            } = s.as_ref()
            {
                if let Ok(v) = eval_expr(e, &mut interp.heap, &mut bindings, &interp.functions) {
                    bindings.insert(name.clone(), v);
                }
            }
        }
    }
    for stmt in &node_body {
        let _ = eval_statement(stmt, &mut interp.heap, &mut bindings, &interp.functions);
    }
    // acc is a top-level field: the node body's assignments land in
    // interpreter state, not local bindings. The plain driver adds nothing
    // further because i==1 makes every later firing fail the precondition.
    assert_eq!(
        bindings.get("acc").and_then(|v| v.as_i64()),
        Some(17),
        "reference derives 17 identically to the compiled binary"
    );
}

// ── 2026-08-26 (async Phase D): `^Ready` gate parity ────────────────────
// examples/async-ready-gate.bv observes the wake transition through top-level
// reflection. acc = !before(1) + after(10) = 11 on the reference too.
#[test]
fn async_phase_d_ready_gate_interpreter_parity() {
    let src = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/async-ready-gate.bv"
    ))
    .unwrap();
    let tokens = crate::lexer::tokenize(&src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, &src);
    let items = p.parse_program().unwrap();
    let mut interp = crate::interpreter::Interpreter::new();
    interp.load_program(&items);

    let node_body: Vec<Statement> = items
        .iter()
        .find_map(|i| match i {
            TopLevel::Transaction(t) if t.name == "run" => Some(t.body.clone()),
            _ => None,
        })
        .expect("node run present");

    let mut bindings: HashMap<String, Value> = HashMap::new();
    for item in &items {
        if let TopLevel::Statement(s) = item {
            if let Statement::Let {
                name,
                expr: Some(e),
                ..
            } = s.as_ref()
            {
                if let Ok(v) = eval_expr(e, &mut interp.heap, &mut bindings, &interp.functions) {
                    bindings.insert(name.clone(), v);
                }
            }
        }
    }
    for stmt in &node_body {
        let _ = eval_statement(stmt, &mut interp.heap, &mut bindings, &interp.functions);
    }
    assert_eq!(
        bindings.get("acc").and_then(|v| v.as_i64()),
        Some(11),
        "reference gate sees false→true identically"
    );
}

// ── 2026-10-16 (term-semantics plan §1): P-gated bare `term;` ─────────────

mod pgated_term {
    use super::*;
    use crate::interpreter::Interpreter;

    fn parse(src: &str) -> Vec<crate::ast::TopLevel> {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut p = crate::parser::Parser::new(tokens, src);
        p.parse_program().expect("parse")
    }

    fn assign(name: &str, v: i64) -> Statement {
        Statement::Assign(Expr::Identifier(name.into()), Expr::Decimal(v))
    }

    fn probe_eq(v: i64) -> Expr {
        Expr::BinaryOp(
            BinaryOpKind::Eq,
            Box::new(Expr::Identifier("probe".into())),
            Box::new(Expr::Decimal(v)),
        )
    }

    fn run_lowered(body: &[Statement], post: &Expr) -> (Result<Value, RuntimeError>, i64) {
        let mut b: HashMap<String, Value> =
            HashMap::from([("probe".into(), Value::Atom(Atom::Int(0)))]);
        let r = eval_block(
            &lower_bare_terms(body, post),
            &mut VirtualHeap::new(),
            &mut b,
            &HashMap::new(),
        );
        let probe = match b.get("probe") {
            Some(Value::Atom(Atom::Int(n))) => *n,
            other => panic!("probe mutated oddly: {other:?}"),
        };
        (r, probe)
    }

    /// Lowering shape: bare term → guarded by post; value term untouched;
    /// no post → unconditional void return; recurses into `when`.
    #[test]
    fn lowering_shapes() {
        let id_post = Expr::Identifier("done".into());
        let g = lower_bare_terms(&[Statement::Term(None)], &id_post);
        match &g[0] {
            Statement::Guarded(c, body) => {
                assert!(matches!(c, Expr::Identifier(n) if n == "done"));
                match &body[0] {
                    Statement::Term(Some(Expr::Block(b))) => assert!(b.is_empty()),
                    other => panic!("expected void term, got {other:?}"),
                }
            }
            other => panic!("expected Guarded, got {other:?}"),
        }
        let plain = lower_bare_terms(&[Statement::Term(None)], &Expr::Bool(true));
        match &plain[0] {
            Statement::Term(Some(Expr::Block(b))) => assert!(b.is_empty()),
            other => panic!("expected unconditional void term, got {other:?}"),
        }
        let mixed = lower_bare_terms(
            &[
                Statement::Term(Some(Expr::Decimal(1))),
                Statement::Guarded(Expr::Bool(true), vec![Statement::Term(None)]),
            ],
            &Expr::Bool(true),
        );
        assert!(matches!(&mixed[0], Statement::Term(Some(Expr::Decimal(_)))));
        match &mixed[1] {
            Statement::Guarded(_, inner) => {
                assert!(matches!(&inner[0], Statement::Term(Some(_))))
            }
            other => panic!("expected recursed Guarded, got {other:?}"),
        }
    }

    /// The divergence (BUGS.md): a bare `term;` under a guard with the post
    /// MET returns — statements after it never run.
    #[test]
    fn bare_term_returns_when_post_met() {
        let body = vec![
            assign("probe", 1),
            Statement::Term(None),
            assign("probe", 9),
        ];
        let (r, probe) = run_lowered(&body, &probe_eq(1));
        assert!(matches!(r, Err(RuntimeError::TermReturn(_))), "returns");
        assert_eq!(probe, 1, "post met at the term site — tail never ran");
    }

    /// Post UNMET at the bare term: the body CONTINUES past the guard.
    #[test]
    fn bare_term_continues_when_post_unmet() {
        let body = vec![
            assign("probe", 1),
            Statement::Term(None),
            assign("probe", 9),
        ];
        let (r, probe) = run_lowered(&body, &probe_eq(9));
        assert!(r.is_ok(), "continues, body completes: {r:?}");
        assert_eq!(probe, 9, "unmet post — tail ran");
    }

    /// End to end through the registry: a txn's bare term stops the firing
    /// when the post is met (the old no-op livelocked — probe=9 kept the
    /// post unmet forever).
    #[test]
    fn txn_bare_term_stops_firing_when_post_met() {
        let src = "let probe: Int = 0;\n\
                   txn step() [true][probe == 1] { probe = 1; term; probe = 9; };\n";
        let items = parse(src);
        let mut interp = Interpreter::new();
        interp.load_program(&items);
        for item in &items {
            if let crate::ast::TopLevel::Statement(s) = item {
                interp.exec_stmt(s).expect("seed state");
            }
        }
        interp
            .call_function("step", &[])
            .expect("completes — no livelock");
        let probe = interp
            .eval_expr(&Expr::Identifier("probe".into()))
            .expect("probe reads");
        assert_eq!(probe.as_i64(), Some(1), "term returned before the tail");
    }

    /// End to end: a defn's bare term with an unmet post continues (the
    /// other half of the divergence — backend used to early-return
    /// unconditionally, the interpreter used to continue unconditionally).
    #[test]
    fn defn_bare_term_continues_when_post_unmet() {
        let src = "let probe: Int = 0;\n\
                   defn f(x: Int) [true][x > 0] { probe = 1; term; probe = 9; };\n";
        let items = parse(src);
        let mut interp = Interpreter::new();
        interp.load_program(&items);
        for item in &items {
            if let crate::ast::TopLevel::Statement(s) = item {
                interp.exec_stmt(s).expect("seed state");
            }
        }
        interp
            .call_function("f", &[Value::Atom(Atom::Int(5))])
            .expect("f(5)");
        let probe = interp
            .eval_expr(&Expr::Identifier("probe".into()))
            .expect("probe reads");
        assert_eq!(probe.as_i64(), Some(1), "P met (5 > 0) — returned early");
        interp
            .call_function("f", &[Value::Atom(Atom::Int(-1))])
            .expect("f(-1)");
        let probe = interp
            .eval_expr(&Expr::Identifier("probe".into()))
            .expect("probe reads");
        assert_eq!(
            probe.as_i64(),
            Some(9),
            "P unmet (-1 > 0 false) — continued"
        );
    }
}

// ── 2026-10-16 (tails plan §2): defn-body tails in the reference ──────────
#[cfg(test)]
mod tail_expr {
    use super::*;
    use crate::interpreter::Interpreter;

    fn parse(src: &str) -> Vec<crate::ast::TopLevel> {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut p = crate::parser::Parser::new(tokens, src);
        p.parse_program().expect("parse")
    }

    /// A defn-body tail returns its value unconditionally (TermReturn).
    #[test]
    fn defn_tail_returns_value() {
        let items = parse("defn double(x: Int) -> Int { x * 2 };");
        let mut interp = Interpreter::new();
        interp.load_program(&items);
        let v = interp
            .call_function("double", &[Value::Atom(Atom::Int(21))])
            .expect("call");
        assert_eq!(v, Value::Atom(Atom::Int(42)));
    }

    /// A Void tail in a `-> Void` defn — the trailing call's value (Void)
    /// is the body's value (Rust `()` discipline: void tails are legal).
    #[test]
    fn void_defn_void_tail_ok() {
        let items = parse("defn inner() -> Void { term; }\ndefn nudge() -> Void { inner() };");
        let mut interp = Interpreter::new();
        interp.load_program(&items);
        let v = interp.call_function("nudge", &[]).expect("call");
        assert_eq!(v, Value::Void);
    }

    /// Statements AFTER nothing: the tail is last — statements before it
    /// still run (a tail is not an early jump).
    #[test]
    fn tail_runs_preceding_statements() {
        let items = parse("defn f(x: Int) -> Int {\n    let y: Int = x + 1;\n    y * 3\n};");
        let mut interp = Interpreter::new();
        interp.load_program(&items);
        let v = interp
            .call_function("f", &[Value::Atom(Atom::Int(1))])
            .expect("call");
        assert_eq!(v, Value::Atom(Atom::Int(6)));
    }

    /// A match tail (json-shaped) — the arm's value is the defn's value.
    #[test]
    fn match_tail_returns_arm_value() {
        let items = parse("defn pick(x: Int) -> Int { match x { 0 => 7, _ => 9 } };");
        let mut interp = Interpreter::new();
        interp.load_program(&items);
        assert_eq!(
            interp
                .call_function("pick", &[Value::Atom(Atom::Int(0))])
                .unwrap(),
            Value::Atom(Atom::Int(7))
        );
        assert_eq!(
            interp
                .call_function("pick", &[Value::Atom(Atom::Int(5))])
                .unwrap(),
            Value::Atom(Atom::Int(9))
        );
    }
}
