// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Post-codegen verification of the module the compiler is about to hand to the
//! linker.
//!
//! 2026-11-18 (plan `docs/plans/2026-11-18-compiler-diagnostics-ir-verification.md`):
//! before this, `brievc build --llvm` wrote the `.ll` and returned **0** even when
//! LLVM could not parse it, and a normal build surfaced only
//! `clang failed to compile '<file>.bv'` with the real diagnostic unattributed on
//! stderr. Two codegen bugs in one session (the f16 store, the loop-carried Float)
//! were invisible for exactly that reason: a compile step that reports success on a
//! module the toolchain rejects.
//!
//! The check is one `opt -passes=verify` invocation (falling back to
//! `clang -x ir -c`), on the host target only. Its verdict is about
//! **well-formedness**, not correctness: a module that types-checks can still
//! compute the wrong number, so this never substitutes for an arithmetic or
//! differential gate.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Outcome of verifying one emitted module.
pub enum IrVerify {
    /// The module is well-formed, or no verifier is installed on this host.
    Ok {
        /// False when neither `opt` nor `clang` could be spawned.
        ran: bool,
    },
    /// The module is invalid. The payload is a ready-to-print diagnostic.
    Invalid(String),
}

/// Who rejected the module when Briev's own pre-check did: LLVM never saw it.
const OWN_CHECK: &str = "Briev's emitted-module check";

/// Verify `ir` as an LLVM module.
///
/// `source_label` names the program in the message (the author's file).
/// `artifact_hint` is where the caller will leave the `.ll` so the author has a
/// reproducer; it is only mentioned, never created here.
pub fn verify_llvm_ir(ir: &str, source_label: &str, artifact_hint: &str) -> IrVerify {
    // Cheap textual pre-check that needs no toolchain: a call target with no
    // `define` and no `declare` is invalid IR whatever LLVM thinks, and it is the
    // one class whose cause is always "codegen emitted a call to something the
    // program never defined". It catches the case that motivated this module —
    // `call ptr @str_to_c(ptr …)` from a protocol binding whose function was never
    // imported — without touching legitimate modules that DECLARE a protocol and
    // define its bindings elsewhere (they emit no casts, hence no calls).
    if let Some(msg) = undefined_call_targets(ir) {
        return IrVerify::Invalid(render(OWN_CHECK, &msg, ir, source_label, artifact_hint));
    }
    // The companion check the toolchain does not perform: LLVM 23 accepts a call
    // whose arguments do not match the callee's parameter list (and accepts a
    // wrong argument count), so `opt -passes=verify` alone would ship the bug.
    // See `mismatched_call_signatures` for the measurement and for issue #133.
    if let Some(msg) = mismatched_call_signatures(ir) {
        return IrVerify::Invalid(render(OWN_CHECK, &msg, ir, source_label, artifact_hint));
    }
    // The companion check for operand typing: a declared operand type that
    // contradicts the register's own definition is invalid IR on every target,
    // and on a target where the widths coincide it is a silently mistyped value
    // (issue #119; PR #164's `store ptr <i32>`). See `mistyped_operands`.
    if let Some(msg) = mistyped_operands(ir) {
        return IrVerify::Invalid(render(OWN_CHECK, &msg, ir, source_label, artifact_hint));
    }
    // A per-run temp file: the verifier wants a path, and the module is the
    // thing under test, so it must be the exact bytes we are about to ship.
    let named = temp_path();
    if std::fs::write(&named, ir).is_err() {
        return IrVerify::Ok { ran: false };
    }
    let verdict = run_verifier(&named);
    let _ = std::fs::remove_file(&named);
    match verdict {
        None => IrVerify::Ok { ran: false },
        Some(None) => IrVerify::Ok { ran: true },
        Some(Some(stderr)) => {
            IrVerify::Invalid(render("LLVM", &stderr, ir, source_label, artifact_hint))
        }
    }
}

fn temp_path() -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!(
        "briev-ir-verify-{}-{}.ll",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    p
}

/// `None` = no verifier could be spawned (skip). `Some(None)` = valid.
/// `Some(Some(stderr))` = invalid, with the tool's own text.
fn run_verifier(path: &Path) -> Option<Option<String>> {
    // `opt -passes=verify` is the pure verifier: it parses, verifies and does no
    // codegen, so its message is about the module and nothing else.
    if let Ok(out) = Command::new("opt")
        .args(["-passes=verify", "-disable-output"])
        .arg(path)
        .output()
    {
        if out.status.success() {
            return Some(None);
        }
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        if !stderr.is_empty() {
            return Some(Some(stderr));
        }
    }
    // Fallback: clang's IR front end (the parser the build path already uses).
    if let Ok(out) = Command::new("clang")
        .args(["-Wno-override-module", "-x", "ir", "-c"])
        .arg(path)
        .arg("-o")
        .arg(path.with_extension("o"))
        .output()
    {
        let _ = std::fs::remove_file(path.with_extension("o"));
        if out.status.success() {
            return Some(None);
        }
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        if !stderr.is_empty() {
            return Some(Some(stderr));
        }
    }
    None
}

/// Turn the tool's stderr into the house-style block: what, why (with the
/// offending line), a note that this is the compiler's fault, and how to report.
fn render(
    objector: &str,
    stderr: &str,
    ir: &str,
    source_label: &str,
    artifact_hint: &str,
) -> String {
    let (line_no, cause) = first_error(stderr);
    let excerpt = line_no
        .map(|n| excerpt_around(ir, n))
        .unwrap_or_else(|| String::from("(line number not reported)"));
    let trace = definition_trace(ir, &cause, line_no);
    // Name the enclosing function: the registers are local to it, and it is the
    // only "where in the program" this layer can honestly offer.
    let enclosing = function_range(ir, line_no)
        .map(|(start, _)| start - 1)
        .and_then(|idx| ir.lines().nth(idx))
        .map(|l| l.trim().to_string())
        .filter(|l| l.starts_with("define "));
    let in_fn = enclosing
        .map(|l| format!("        the instruction is in: {l}\n"))
        .unwrap_or_default();
    format!(
        "the compiler produced invalid IR for '{source_label}'\n  \
         why:  {objector} rejected the module: {cause}\n{excerpt}\n{trace}{in_fn}  \
         note: this is a compiler defect, not a mistake in your program\n  \
         fix:  the module is kept at '{artifact_hint}' — pass it, with the smallest \
         program that reproduces it, to whoever maintains the compiler"
    )
}

/// Accept both the emitted-module checker’s `line N:` and LLVM’s file location.
fn first_error(stderr: &str) -> (Option<usize>, String) {
    for raw in stderr.lines() {
        let line = raw.trim();
        if let Some((number, _)) = line.strip_prefix("line ").and_then(|s| s.split_once(':'))
            && let Ok(n) = number.parse::<usize>()
        {
            return (Some(n), line.to_owned());
        }
        if !line.contains("error:") {
            continue;
        }
        // Both tools print `[tool: ]path:LINE:COL: error: …`, so the last two
        // numeric colon-separated fields before the message are line and column.
        // (`split(':').nth(1)` — the obvious first draft — returns the PATH for
        // `opt: /tmp/x.ll:817:33: error: …` and loses the line entirely.)
        let pos = line.find("error:").unwrap_or(0);
        let cause = line[pos + "error:".len()..].trim().to_string();
        let mut nums = line[..pos]
            .rsplit(':')
            .filter_map(|t| t.trim().parse::<usize>().ok());
        let _col = nums.next();
        let line_no = nums.next();
        return (line_no, cause);
    }
    (
        None,
        stderr
            .lines()
            .next()
            .unwrap_or("unknown")
            .trim()
            .to_string(),
    )
}

/// `Some(reason)` when the module calls a symbol it never defines or declares.
///
/// Only CALL targets are considered (`call … @name(`): a name that appears in a
/// global, a metadata node or a `getelementptr` is not a call, and treating those
/// as symbols produced false positives when this check lived at the type level
/// (two stdlib modules that DECLARE protocols and leave the bindings to the
/// importer were rejected). Emitting a call to an undefined function is always a
/// compiler defect — the definition either exists and was dropped, or never did.
fn undefined_call_targets(ir: &str) -> Option<String> {
    let mut defined: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for line in ir.lines() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix("define ") {
            if let Some(n) = rest.split('@').nth(1) {
                defined.insert(n.split('(').next().unwrap_or(n));
            }
        } else if let Some(rest) = t.strip_prefix("declare ") {
            if let Some(n) = rest.split('@').nth(1) {
                defined.insert(n.split('(').next().unwrap_or(n));
            }
        }
    }
    let mut missing: Vec<String> = Vec::new();
    for line in ir.lines() {
        let t = line.trim_start();
        if !t.contains("call ") {
            continue;
        }
        // Every `@name(` on a call line is a call target (direct calls, and the
        // symbol operand of an indirect call's declaration is never here).
        let mut rest = t;
        while let Some(at) = rest.find('@') {
            rest = &rest[at + 1..];
            let name: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.' || *c == '$')
                .collect();
            if name.is_empty() {
                continue;
            }
            let after = rest.get(name.len()..).unwrap_or("");
            if !after.starts_with('(') {
                continue; // a reference (e.g. a function pointer), not a call target
            }
            // `@llvm.*` are LLVM's own intrinsics: always available, never
            // declared in the module. Flagging them made this check reject two
            // healthy programs (`@llvm.smax.i64`, `@llvm.exp.f32`) — the
            // allowance ratchet caught it, which is exactly what it is for.
            if name.starts_with("llvm.") {
                continue;
            }
            if !defined.contains(name.as_str()) && !missing.contains(&name) {
                missing.push(name);
            }
        }
    }
    if missing.is_empty() {
        return None;
    }
    missing.sort();
    Some(format!(
        "the module calls {} with no definition or declaration",
        missing
            .iter()
            .map(|n| format!("'@{n}'"))
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

/// `Some(reason)` when a call passes arguments whose representation disagrees
/// with the callee's declared parameter list.
///
/// This is the check the external toolchain does not perform. Verified on LLVM
/// 23.1.5: `opt -passes=verify`, `llvm-as` and `clang -c` all accept
/// `define i64 @f(i64)` called as `call i64 @f(ptr %p)`, and accept a call with
/// the wrong argument COUNT. A result-type mismatch is still caught, so the
/// verifier runs — it simply stopped policing call/definition agreement. A
/// module like that compiles to a binary that passes a pointer where an integer
/// is read (issue #133: the address of a string literal was read as a
/// `StringBuilder*` and the literal's stored length came back as a pointer to
/// address 3).
///
/// Emitting such a call is always a compiler defect. The fatal instance is issue
/// #133 (a name carrying two definitions: the call site resolved against a
/// `String` signature while the module emitted the `StringBuilder` one), which is
/// repaired in the frontend — one name, one definition (SPEC §881). This layer
/// holds the invariants it can prove with no false positives: argument count and
/// representation class. See `compare_arguments` for why widths are exempt.
fn mismatched_call_signatures(ir: &str) -> Option<String> {
    let signatures = collect_signatures(ir);
    if signatures.is_empty() {
        return None;
    }
    ir.lines()
        .enumerate()
        .find_map(|(index, line)| check_call_line(index + 1, line, &signatures))
}

/// One line's call sites against the signature table. Split out so each function
/// holds a single loop (the inner work is per-call, bounded by argument count).
fn check_call_line(
    line_no: usize,
    line: &str,
    signatures: &std::collections::HashMap<String, (Vec<String>, bool)>,
) -> Option<String> {
    let trimmed = line.trim_start();
    if !trimmed.contains("call ") {
        return None;
    }
    for (name, args) in direct_call_sites(trimmed) {
        let Some((params, variadic)) = signatures.get(&name) else {
            continue; // undefined targets are a different diagnostic's job
        };
        let expected = if *variadic {
            &params[..params.len().saturating_sub(1)]
        } else {
            &params[..]
        };
        if let Some(why) = compare_arguments(line_no, &name, &args, expected, *variadic) {
            return Some(why);
        }
    }
    None
}

/// Compare one call's arguments with the callee's parameters.
///
/// Two invariants are proved here, both with zero false positives on the corpus:
///
/// 1. **Arity** — the call passes exactly as many arguments as the callee takes.
/// 2. **Representation class** — an argument is an integer-ish value, a floating
///    value, or something else, and the two sides must agree on which.
///
/// Widths are deliberately NOT compared (`i32` vs `i64`, and `ptr` vs `i64`, are
/// one class). Those aliases exist in the emitter by convention — heap handles
/// and function values cross call boundaries as `i64` while some callees declare
/// `ptr` — and both land in the same integer register, so the pair is chosen
/// deliberately rather than by mistake. They are also indistinguishable *at this
/// layer* from a real defect: issue #133 passed a `String` where a `StringBuilder`
/// handle was expected, which is `ptr` vs `i64` and crashes because the callee
/// dereferences the pointer's pointee as a struct. That defect is a name
/// collision, so it is caught in the frontend (one name, one definition), not
/// here. What this check does catch is a genuine cross-class error — an integer
/// where a floating value is read, an aggregate where a scalar is.
fn compare_arguments(
    line_no: usize,
    name: &str,
    args: &str,
    expected: &[String],
    variadic: bool,
) -> Option<String> {
    let got = top_level_arguments(args);
    if !variadic && got.len() != expected.len() {
        return Some(describe_mismatch(
            line_no,
            name,
            &format!("{} argument(s)", got.len()),
            &format!("{} parameter(s)", expected.len()),
        ));
    }
    for (position, (actual, declared)) in got.iter().zip(expected).enumerate() {
        let actual_head = type_head(actual);
        let declared_head = type_head(declared);
        let (actual_class, declared_class) = (class_of(&actual_head), class_of(&declared_head));
        if actual_class != declared_class {
            return Some(describe_mismatch(
                line_no,
                name,
                &format!("argument {position} is '{actual_head}' (a {actual_class})"),
                &format!("parameter {position} is '{declared_head}' (a {declared_class})"),
            ));
        }
    }
    None
}

/// The representation class of an LLVM type head: how the value is read, not how
/// wide it is. `i64`, `i32`, `ptr` and `i1` are all integer-class; `float`,
/// `double` and `half` are floating-class; aggregates, vectors and `void` are
/// their own class and must match exactly.
///
/// 2026-12-08: no `#[post]` here — the body compares `&str`, which is outside
/// Counsel's pure-integer subset, so a contract would be an unadmitted skip.
fn class_of(type_head: &str) -> &'static str {
    if type_head == "ptr"
        || (type_head.starts_with('i') && type_head[1..].chars().all(|c| c.is_ascii_digit()))
    {
        return "integer";
    }
    if matches!(
        type_head,
        "float" | "double" | "half" | "fp128" | "x86_fp80" | "bfloat"
    ) {
        return "floating";
    }
    "aggregate"
}

/// The words of the diagnostic: what the call passes, what the callee takes, and
/// why the two disagreeing is the compiler's defect rather than the author's.
fn describe_mismatch(line: usize, name: &str, actual: &str, declared: &str) -> String {
    format!(
        "briev:{line}:1: error: '@{name}' is called with {actual} but its definition \
         takes {declared}. The call site and the callee disagree, which means one name \
         reached codegen with two definitions (SPEC §881 permits one declaration per \
         name across modules), so a value is passed in the wrong representation"
    )
}

/// `name -> (parameter types, is variadic)` for every `define`/`declare`.
fn collect_signatures(ir: &str) -> std::collections::HashMap<String, (Vec<String>, bool)> {
    let mut signatures = std::collections::HashMap::new();
    for line in ir.lines() {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed
            .strip_prefix("define ")
            .or_else(|| trimmed.strip_prefix("declare "))
        else {
            continue;
        };
        let Some((name, params)) = split_callee(rest) else {
            continue;
        };
        let fields = top_level_arguments(&params);
        let variadic = fields.iter().any(|f| f.trim() == "...");
        signatures.insert(
            name,
            (
                fields.iter().map(|f| f.trim().to_string()).collect(),
                variadic,
            ),
        );
    }
    signatures
}

/// Every `@name(arguments)` in a line that is a direct call target.
///
/// A name followed by anything other than `(` is a reference (a function pointer
/// passed as a value, a global), not a call site.
fn direct_call_sites(line: &str) -> Vec<(String, String)> {
    let mut sites = Vec::new();
    let mut rest = line;
    while let Some(at) = rest.find('@') {
        rest = &rest[at + 1..];
        let name: String = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.' || *c == '$')
            .collect();
        if name.is_empty() || name.starts_with("llvm.") {
            continue;
        }
        let after = rest.get(name.len()..).unwrap_or("");
        if !after.starts_with('(') {
            continue;
        }
        if let Some(args) = balanced(&after[1..], '(', ')') {
            sites.push((name, args));
        }
    }
    sites
}

/// The callee name and its parameter list from the tail of a `define`/`declare`.
fn split_callee(rest: &str) -> Option<(String, String)> {
    let at = rest.find('@')?;
    let after = &rest[at + 1..];
    let name: String = after
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.' || *c == '$')
        .collect();
    if name.is_empty() {
        return None;
    }
    let tail = after.get(name.len()..)?;
    let open = tail.find('(')?;
    let params = balanced(&tail[open + 1..], '(', ')')?;
    Some((name, params))
}

/// Text up to the `close` that matches an already-consumed `open`, skipping
/// nested brackets of every kind (attribute groups like `dereferenceable(8)`,
/// aggregates like `{ i64, ptr }`, and vectors like `<4 x float>`).
fn balanced(text: &str, open: char, close: char) -> Option<String> {
    let mut depth = 1usize;
    let mut out = String::new();
    for c in text.chars() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return Some(out);
            }
        }
        out.push(c);
    }
    None
}

/// Split an argument or parameter list at its top-level commas.
fn top_level_arguments(list: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut depth = 0i32;
    let mut current = String::new();
    for c in list.chars() {
        match c {
            '(' | '<' | '{' | '[' => depth += 1,
            ')' | '>' | '}' | ']' => depth -= 1,
            ',' if depth == 0 => {
                fields.push(current.trim().to_string());
                current.clear();
                continue;
            }
            _ => {}
        }
        current.push(c);
    }
    if !current.trim().is_empty() {
        fields.push(current.trim().to_string());
    }
    fields
}

/// The representation a field names first: `i64 %x` -> `i64`, `ptr noalias %p`
/// -> `ptr`. LLVM always writes the type first, so this needs no attribute table.
fn type_head(field: &str) -> String {
    field.split_whitespace().next().unwrap_or("").to_string()
}

/// Where the registers the message names were DEFINED, one hop at a time.
///
/// The verifier reports a use (`%t36` is the wrong type here); the author needs
/// the definition (`%t36 = load i64, ptr %t20`) and ideally what that loaded from
/// (`%t20 = alloca i64`). Emitter breadcrumbs would name the Briev statement
/// itself, but they would bloat every `.ll` and skew the IR-comparison tests, so
/// this reads the module we already have: no emitter change, no risk, and most of
/// the value.
fn definition_trace(ir: &str, cause: &str, at_line: Option<usize>) -> String {
    // Registers are FUNCTION-local: `%t36` in one function has nothing to do with
    // `%t36` in another. Searching the whole module found a definition 200 lines
    // away in a different function — a confident, wrong pointer, which is worse
    // than none. Confine the search to the enclosing `define … }` body.
    let Some((lo, hi)) = function_range(ir, at_line) else {
        return String::new();
    };
    let mut out = String::new();
    let mut seen: Vec<String> = Vec::new();
    let mut frontier = registers_in(cause);
    for _hop in 0..2 {
        let mut next = Vec::new();
        for reg in frontier.clone() {
            if seen.contains(&reg) {
                continue;
            }
            seen.push(reg.clone());
            if let Some((line_no, text)) = find_definition(ir, &reg, lo, hi) {
                out.push_str(&format!(
                    "        {reg} is defined at line {line_no}: {}\n",
                    text.trim()
                ));
                // Follow the operands a load/alloca hands back.
                for operand in registers_in(&text) {
                    if operand != reg {
                        next.push(operand);
                    }
                }
            }
        }
        frontier = next;
        if frontier.is_empty() {
            break;
        }
    }
    out
}

/// The `%tN` names mentioned in a message, in order, without duplicates.
fn registers_in(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let bytes: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == '%' {
            let mut j = i + 1;
            while j < bytes.len()
                && (bytes[j].is_alphanumeric() || bytes[j] == '_' || bytes[j] == '.')
            {
                j += 1;
            }
            if j > i + 1 {
                let reg: String = bytes[i..j].iter().collect();
                if !out.contains(&reg) {
                    out.push(reg);
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

/// The line that defines `reg` (`%tN = …`), skipping uses.
fn find_definition(ir: &str, reg: &str, lo: usize, hi: usize) -> Option<(usize, String)> {
    let needle = format!("{reg} = ");
    for (idx, line) in ir.lines().enumerate() {
        let n = idx + 1;
        if n < lo || n > hi {
            continue;
        }
        if line.trim_start().starts_with(&needle) {
            return Some((n, line.to_string()));
        }
    }
    None
}

/// The 1-based line bounds of the `define …` body containing `at_line`.
/// 2027-01-02 (#356): without a containing function a local register has
/// no identity. Keep this boundary until the verifier supplies scoped values.
fn function_range(ir: &str, at_line: Option<usize>) -> Option<(usize, usize)> {
    let target = at_line?;
    let mut start = None;
    for (idx, line) in ir.lines().enumerate() {
        let line = line.trim_start();
        if line.starts_with("define ") {
            start = Some(idx + 1);
        }
        if line.starts_with('}') {
            if let Some(lo) = start.take()
                && (lo..=idx + 1).contains(&target)
            {
                return Some((lo, idx + 1));
            }
        }
    }
    None
}

/// The offending line with one line of context either side, indented, so the
/// reader sees the instruction rather than hunting the file.
fn excerpt_around(ir: &str, line_no: usize) -> String {
    let lines: Vec<&str> = ir.lines().collect();
    if line_no == 0 || line_no > lines.len() {
        return String::new();
    }
    let lo = line_no.saturating_sub(2);
    let hi = (line_no + 1).min(lines.len());
    let mut out = String::new();
    for idx in lo..hi {
        let marker = if idx + 1 == line_no { ">" } else { " " };
        out.push_str(&format!(
            "        {marker} {:>6} | {}\n",
            idx + 1,
            lines[idx].trim_end()
        ));
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "define i64 @f() {\nentry:\n  ret i64 0\n}\n";
    const BAD: &str = "define i64 @f() {\nentry:\n  %1 = add i64 0, 0\n  %2 = fadd float 0.0, %1\n  ret i64 0\n}\n";

    #[test]
    fn a_well_formed_module_passes_and_names_no_defect() {
        match verify_llvm_ir(GOOD, "ok.bv", "/tmp/ok.ll") {
            IrVerify::Ok { .. } => {}
            IrVerify::Invalid(msg) => panic!("valid IR rejected: {msg}"),
        }
    }

    #[test]
    fn an_invalid_module_is_reported_as_a_compiler_defect_with_its_line() {
        // Skips cleanly on a host without opt/clang.
        match verify_llvm_ir(BAD, "bad.bv", "/tmp/bad.ll") {
            IrVerify::Ok { ran } => {
                if ran {
                    panic!("invalid IR passed verification");
                }
            }
            IrVerify::Invalid(msg) => {
                assert!(msg.contains("invalid IR for 'bad.bv'"), "{msg}");
                assert!(
                    msg.contains("this is a compiler defect, not a mistake in your program"),
                    "the author must not be blamed: {msg}"
                );
                assert!(
                    msg.contains("/tmp/bad.ll"),
                    "the reproducer path is missing: {msg}"
                );
                // The offending instruction is quoted, not just a register name.
                assert!(msg.contains("fadd float 0.0, %1"), "{msg}");
            }
        }
    }

    #[test]
    fn the_trace_follows_a_register_to_its_definition() {
        let ir = "define i64 @f() {\nentry:\n  %t20 = alloca i64\n  %t36 = load i64, ptr %t20\n  ret i64 0\n}\n";
        let trace = definition_trace(
            ir,
            "'%t36' defined with type 'i64' but expected 'float'",
            Some(4),
        );
        assert!(trace.contains("%t36 is defined at line 4"), "{trace}");
        assert!(trace.contains("load i64, ptr %t20"), "{trace}");
        assert!(trace.contains("%t20 is defined at line 3"), "{trace}");
    }

    #[test]
    fn internal_operand_error_locates_the_correct_register_definition() {
        let ir = "define void @first() {\n  %t27 = add i64 1, 2\n  ret void\n}\n\ndefine void @second(ptr %dst) {\n  %t27 = add i64 3, 4\n  store ptr %t27, ptr %dst\n  ret void\n}\n";
        let IrVerify::Invalid(message) = verify_llvm_ir(ir, "case.bv", "case.ll") else {
            panic!("mistyped store accepted");
        };
        assert!(message.contains("@second("), "{message}");
        assert!(message.contains("%t27 is defined at line 7"), "{message}");
        assert!(message.contains("store ptr %t27"), "{message}");
        assert!(!message.contains("add i64 1, 2"), "{message}");
        for location in [None, Some(0), Some(5), Some(99)] {
            assert!(definition_trace(ir, "%t27", location).is_empty());
        }
    }

    #[test]
    fn the_trace_never_crosses_a_function_boundary() {
        // Two functions reuse %t36. The failing use is in the SECOND one, whose
        // %t36 is a load; the first one's `add` must not be reported.
        let ir = "define i64 @a() {\nentry:\n  %t36 = add i64 0, 0\n  ret i64 0\n}\ndefine i64 @b() {\nentry:\n  %t36 = load i64, ptr %p\n  ret i64 0\n}\n";
        let trace = definition_trace(ir, "error about %t36", Some(8));
        assert!(trace.contains("load i64, ptr %p"), "{trace}");
        assert!(
            !trace.contains("add i64 0, 0"),
            "wrong function's register: {trace}"
        );
    }

    #[test]
    fn registers_in_reads_names_and_ignores_stray_percent() {
        assert_eq!(registers_in("%a, %b %a 50%"), vec!["%a", "%b"]);
        assert!(registers_in("no registers").is_empty());
    }

    #[test]
    fn an_argument_of_the_wrong_representation_class_is_caught() {
        // A floating callee given an integer bit pattern reads a value that was
        // never converted — `fptosi`/`sitofp` was skipped. Nothing downstream
        // notices: the toolchain accepts the call, so the number arrives as
        // garbage. This is the class the emitted-module check owns.
        let ir = "define float @f(float %x) {\nentry:\n  ret float %x\n}\n\
                  define i32 @main() {\nentry:\n  %1 = call float @f(i64 42)\n  ret i32 0\n}\n";
        let why = mismatched_call_signatures(ir).expect("the class mismatch must be reported");
        assert!(why.contains("'@f'"), "names the callee: {why}");
        assert!(why.contains("a floating"), "names what was declared: {why}");
        assert!(
            why.contains("argument 0 is 'i64' (a integer)"),
            "names what was passed: {why}"
        );
        let full = verify_llvm_ir(ir, "repro.bv", "/tmp/repro.ll");
        let IrVerify::Invalid(rendered) = full else {
            panic!("the module must be rejected before the toolchain runs");
        };
        assert!(
            rendered.contains("Briev's emitted-module check rejected the module"),
            "the objector must be named truthfully: {rendered}"
        );
        assert!(
            !rendered.contains("LLVM rejected"),
            "LLVM accepts this module: {rendered}"
        );
    }

    #[test]
    fn integer_class_aliases_are_deliberate_and_stay_exempt() {
        // `ptr` and `i64` are one class on purpose: heap handles and function
        // values cross Briev call boundaries as i64 while the callee may declare
        // ptr, and both land in the same register. Issue #133 is `ptr`-vs-`i64`
        // too, and crashes — but for a semantic reason (a String address read as
        // a StringBuilder), which this layer cannot see. Pinning the exemption
        // here makes it a decision someone chose, so removing it is a visible
        // change rather than an accident.
        let alias = "define i64 @len(i64 %arg0) {\nentry:\n  ret i64 %arg0\n}\n\
                     define i32 @main() {\nentry:\n  %1 = call i64 @len(ptr @str.28)\n  ret i32 0\n}\n";
        assert!(
            mismatched_call_signatures(alias).is_none(),
            "the i64/ptr alias must stay exempt: {:?}",
            mismatched_call_signatures(alias)
        );
        // Width aliases are exempt for the same reason (same register class).
        let width = "define i64 @char_to_str(i64 %c) {\nentry:\n  ret i64 %c\n}\n\
                     define i32 @main() {\nentry:\n  %1 = call i64 @char_to_str(i32 65)\n  ret i32 0\n}\n";
        assert!(mismatched_call_signatures(width).is_none());
    }

    #[test]
    fn a_call_with_the_wrong_argument_count_is_caught() {
        let ir = "define i64 @f(i64 %x) {\nentry:\n  ret i64 %x\n}\ndefine i64 @g() {\nentry:\n  %r = call i64 @f()\n  ret i64 %r\n}\n";
        let why = mismatched_call_signatures(ir).expect("the arity mismatch must be reported");
        assert!(why.contains("0 argument(s)"), "{why}");
        assert!(why.contains("1 parameter(s)"), "{why}");
    }

    #[test]
    fn matching_calls_variadics_and_intrinsics_are_not_reported() {
        // Attributes do not move the type out of first position; a variadic
        // callee accepts any tail; a function pointer argument is a `ptr` on
        // both sides; intrinsics are never declared in the module.
        let ok = "declare i32 @printf(ptr, ...)\n\
                  declare ptr @str_to_c(ptr)\n\
                  define void @sink(ptr %f, i64 noundef %n) {\nentry:\n  ret void\n}\n\
                  define i32 @main() {\nentry:\n  %1 = call i32 (ptr, ...) @printf(ptr @fmt, i64 noundef 3, ptr null)\n\
                  %2 = call ptr @str_to_c(ptr %1)\n\
                  call void @sink(ptr @str_to_c, i64 noundef 2)\n\
                  %3 = call i64 @llvm.smax.i64(i64 1, i64 2)\n  ret i32 0\n}\n";
        assert!(
            mismatched_call_signatures(ok).is_none(),
            "healthy module rejected: {:?}",
            mismatched_call_signatures(ok)
        );
    }

    #[test]
    fn a_call_to_an_undefined_symbol_is_caught_without_a_toolchain() {
        let ir =
            "define i32 @main() {\nentry:\n  %1 = call ptr @str_to_c(ptr %2)\n  ret i32 0\n}\n";
        let why = undefined_call_targets(ir).expect("the missing callee must be reported");
        assert!(why.contains("@str_to_c"), "{why}");
        // A reference that is not a call (function pointer in a global) is not a
        // missing callee, and a declared one is fine.
        let ok = "declare ptr @str_to_c(ptr)\ndefine i32 @main() {\nentry:\n  %1 = call ptr @str_to_c(ptr null)\n  ret i32 0\n}\n";
        assert!(
            undefined_call_targets(ok).is_none(),
            "{:?}",
            undefined_call_targets(ok)
        );
        let indirect =
            "define i32 @main() {\nentry:\n  %f = load ptr, ptr @cmp_int\n  ret i32 0\n}\n";
        assert!(
            undefined_call_targets(indirect).is_none(),
            "a global reference is not a call"
        );
        // LLVM intrinsics need no declaration in the module.
        let intrinsic = "define i32 @main() {\nentry:\n  %1 = call i64 @llvm.smax.i64(i64 1, i64 2)\n  ret i32 0\n}\n";
        assert!(
            undefined_call_targets(intrinsic).is_none(),
            "{:?}",
            undefined_call_targets(intrinsic)
        );
    }

    #[test]
    fn the_line_number_survives_both_tool_prefixes() {
        // `opt` prefixes the tool name, `clang` does not; both end
        // `path:LINE:COL: error: …`. The first draft read the path as the line.
        let (n, cause) = first_error("opt: /tmp/x.ll:817:33: error: bad operand\n");
        assert_eq!(n, Some(817));
        assert_eq!(cause, "bad operand");
        let (n2, _) = first_error("/tmp/x.ll:12:5: error: nope\n");
        assert_eq!(n2, Some(12));
    }

    #[test]
    fn excerpt_marks_the_offending_line_and_bounds_itself() {
        let text = "a\nb\nc\nd\ne\n";
        let ex = excerpt_around(text, 3);
        assert!(ex.contains("> "), "the failing line must be marked: {ex}");
        assert!(ex.contains("c"), "{ex}");
        // Never panics past either end.
        assert!(excerpt_around(text, 1).contains('a'));
        assert!(excerpt_around(text, 99).is_empty());
        assert!(excerpt_around(text, 0).is_empty());
    }
}

// ── operand typing ─────────────────────────────────────────────────────
//
// 2026-11-24 (wave-11, S0): the third check LLVM performs that we want first.
// A textual emitter states the LLVM type of every operand inline, so a claimed
// type that contradicts the register's own definition is a defect *visible in
// the text* — and it is the shape of three bugs this codebase has shipped:
// issue #119 (`getelementptr i64, ptr %t61` from a stale name-keyed width map),
// PR #164 (`store ptr %t11` where `%t11 = trunc … to i32`), and the whole
// wasm32 width class behind them.
//
// Deliberately narrow, so it has zero false positives:
//   * only instructions whose type words carry NO aliasing convention are
//     checked — `store`, `load`, `getelementptr`, and the conversions. Call
//     arguments are excluded on purpose: `ptr`-vs-`i64` at a call boundary is a
//     documented convention (`mismatched_call_signatures` explains why), while a
//     `store ptr <i32>` is simply invalid.
//   * a register whose definition we cannot classify is SKIPPED, never guessed.
//   * constants (`42`, `null`, `undef`, `@global`, `{ … }`) are skipped.

/// Report the first instruction whose declared operand type contradicts the
/// operand register's own definition.
///
/// Scoped PER FUNCTION: `%t9` is redefined in every body of a module (register
/// names restart per function), so a module-wide table would compare one body's
/// definition against another's use. That is the same lesson as issue #119 —
/// a name is only meaningful within one body — applied to this check itself.
fn mistyped_operands(ir: &str) -> Option<String> {
    let mut defined: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut saw_a_body = false;
    for (index, line) in ir.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("define ") {
            defined.clear();
            saw_a_body = true;
            continue;
        }
        if trimmed == "}" {
            defined.clear();
            continue;
        }
        if let Some(msg) = check_operand_line(index + 1, line, &defined) {
            return Some(msg);
        }
        if let Some((reg, ty)) = defined_register(trimmed) {
            defined.insert(reg, ty);
        }
    }
    saw_a_body.then_some(()).and(None)
}

/// The value type of a single register operand, if `operand` is one.
fn register_operand(operand: &str) -> Option<&str> {
    let name = operand.trim_start_matches(',');
    if !name.starts_with('%') {
        return None;
    }
    let end = name
        .find(|c: char| !(c.is_alphanumeric() || c == '%' || c == '_' || c == '.' || c == '-'))
        .unwrap_or(name.len());
    Some(&name[..end])
}

/// Scan one type token starting at the front of `text`.
///
/// Handles the scalar spellings and the bracketed aggregates (`<{ i64, [6 x i8] }>`,
/// `{ i64, ptr }`, `[10 x i64]`) by balancing. Returns the type and the rest.
fn take_type(text: &str) -> Option<(String, &str)> {
    let text = text.trim_start();
    let first = text.chars().next()?;
    if matches!(first, '<' | '{' | '[') {
        let mut depth = 0usize;
        for (i, c) in text.char_indices() {
            match c {
                '<' | '{' | '[' => depth += 1,
                '>' | '}' | ']' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some((text[..=i].to_string(), &text[i + 1..]));
                    }
                }
                _ => {}
            }
        }
        return None;
    }
    let end = text
        .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
        .unwrap_or(text.len());
    if end == 0 {
        return None;
    }
    Some((text[..end].to_string(), &text[end..]))
}

/// The result type of an instruction body (everything after `=`), or `None` when
/// the opcode is not one this check can classify with certainty.
fn instruction_result_type(body: &str) -> Option<String> {
    let body = body.trim_start();
    let opcode = body.split_whitespace().next()?;
    // Conversions name their result after `to`, which is also how the opaque
    // pointer spelling reads (`bitcast … to ptr`).
    if matches!(
        opcode,
        "zext"
            | "trunc"
            | "sext"
            | "fptrunc"
            | "fpext"
            | "fptosi"
            | "fptoui"
            | "sitofp"
            | "uitofp"
            | "ptrtoint"
            | "inttoptr"
            | "bitcast"
            | "addrspacecast"
    ) {
        let (_, tail) = body.split_once(" to ")?;
        return take_type(tail).map(|(ty, _)| ty);
    }
    let after_opcode = skip_qualifiers(&body[opcode.len().min(body.len())..]);
    match opcode {
        // `select <condty> %c, <ty> %a, <ty> %b` returns the VALUE type, which is
        // the one after the first comma — not the condition's `i1`.
        "select" => {
            let (_, tail) = after_opcode.split_once(',')?;
            take_type(tail).map(|(ty, _)| ty)
        }
        // #263: atomicrmw returns the old value at the written operand's
        // width. The operation mnemonic and pointer precede that operand.
        "atomicrmw" => {
            let operands = split_top_level_commas(after_opcode);
            take_type(operands.get(1)?).map(|(ty, _)| ty)
        }
        // cmpxchg returns {old value, i1}; this scanner has no aggregate
        // result model for it.
        "cmpxchg" => None,
        // The element type of a vector needs the vector's shape; skip rather than
        // guess (a skipped register is never a false positive).
        "extractelement" | "shufflevector" => None,
        "alloca" => Some("ptr".to_string()),
        "getelementptr" => Some("ptr".to_string()),
        "icmp" | "fcmp" => Some("i1".to_string()),
        "extractvalue" => None,
        "call" | "callbr" => take_type(after_opcode).map(|(ty, _)| ty),
        _ => take_type(after_opcode).map(|(ty, _)| ty),
    }
}

/// The register a line defines and its result type, if the line defines one.
fn defined_register(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix('%')?;
    let (name, after) = rest.split_once(|c: char| c.is_whitespace())?;
    let body = after.trim_start().strip_prefix('=')?;
    instruction_result_type(body).map(|ty| (format!("%{name}"), ty))
}

/// Incremental harvest of DEFINED-WIDTH FACTS from partially emitted IR.
///
/// 2026-11-25 (Golden Rule 26, stage B'): the backend emits `inttoptr … to ptr`
/// at ~71 sites and only two helpers recorded what they produced, so the width
/// channel was blind to most of its own emission. Recording each site by hand is
/// the discipline that failed twice (issue #119, then #163/#164); the emitted
/// TEXT is the one record that cannot forget, because it IS the emission.
///
/// This runs the same line parser `mistyped_operands` uses, but as a producer:
/// lines are fed in as they are written, so a reader that asks mid-body sees
/// every definition already emitted — which is exactly the ordering LLVM text
/// guarantees (definitions precede uses within a function).
///
/// State: `harvested` tracks how many BYTES of body text have been consumed, and
/// `inside_body` is false between functions. Feeding the same text twice is free;
/// appending to `out` and re-harvesting costs only the new suffix. A `define`
/// line ends the previous function's harvest window (register names are only
/// meaningful inside one function — the epoch is stamped by the caller's
/// `WidthChannel`, so the caller decides what survives a body boundary).
#[derive(Default, Debug, Clone)]
pub struct HarvestState {
    /// Bytes of text already parsed. Points at a `define`/body boundary.
    harvested: usize,
    /// True while inside a function body (after a `define`, before the closing `}`).
    inside_body: bool,
}

impl HarvestState {
    pub fn new() -> Self {
        Self::default()
    }

    /// 2026-12-27: a fresh helper has no live registers from prior functions.
    /// Start immediately BEFORE its define so the ordinary epoch transition
    /// still runs. Require an append-only, complete-line module prefix.
    pub(crate) fn before_definition(module: &str) -> Self {
        debug_assert!(module.is_empty() || module.ends_with('\n'));
        Self {
            harvested: module.len(),
            inside_body: false,
        }
    }

    /// 2026-12-27: an instruction fragment belongs to the enclosing function
    /// but has its own byte offsets. Retire when all widths travel with values.
    pub(crate) fn fragment() -> Self {
        Self {
            harvested: 0,
            inside_body: true,
        }
    }

    /// Parse the not-yet-seen suffix of `text` and apply `f` to each defined
    /// register. Lines must not be split across calls: call this after a
    /// `writeln!` completes a line (the emitters' text is line-oriented).
    pub fn harvest_new(&mut self, text: &str, mut f: impl FnMut(Option<&str>, &str)) {
        // Nothing new (or the text shrank — a fresh buffer): re-sync cheaply.
        let shrank = text.len() < self.harvested;
        if shrank {
            self.harvested = 0;
        }
        // Only COMPLETE lines are parsed: a partial trailing line (the caller
        // mid-`writeln!`) must not be read half-written, so the window ends at
        // the last newline. Parsing the suffix separately keeps the deferral
        // exact — the partial line is harvested once, when it is finished.
        let new = &text[self.harvested..];
        let complete = match new.rfind('\n') {
            Some(pos) => &new[..=pos],
            None => "",
        };
        let mut definitions = 0;
        for line in complete.lines() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("define ") {
                self.inside_body = true;
                // A new function's names are NEW values: everything recorded for
                // the previous function is a claim about registers that no longer
                // exist under those names. The caller drops its facts on None.
                // (Measured leak: `decode_cont`'s `%t46 = inttoptr … to ptr`
                // crossed a define and typed `decode_width`'s `%t46 = sub i64`,
                // so a call argument went out as `ptr` against an i64 parameter.)
                f(None, "");
                continue;
            }
            if trimmed == "}" {
                self.inside_body = false;
                continue;
            }
            if self.inside_body {
                // `defined_register` expects the line WITHOUT leading whitespace
                // (`strip_prefix('%')`) — the same contract `mistyped_operands`
                // keeps by trimming first. Passing the raw indented line silently
                // harvested nothing.
                if let Some((reg, ty)) = defined_register(line.trim_start()) {
                    definitions += 1;
                    f(Some(&reg), &ty);
                }
            }
        }
        crate::compiler_work::record(|work| {
            work.calls += 1;
            work.parsed += complete.len() as u64;
            work.shrinks += u64::from(shrank);
            work.from_start += u64::from(self.harvested == 0 && !complete.is_empty());
            work.definitions += definitions;
        });
        self.harvested += complete.len();
    }
}

/// Strip the qualifier words that may precede a type: memory ordering on a
/// store/load, and the fast-math flags on an FP instruction (`fadd fast float`).
/// Skipping them is what keeps the type parser from reading `fast` as a type.
fn skip_qualifiers(mut text: &str) -> &str {
    loop {
        // Trim FIRST: slicing `word.len()` off a string that still has a leading
        // space eats the word's first letter (`" fast float"[4..]` = `"t float"`,
        // which then parses as the type `t`).
        text = text.trim_start();
        let word = text.split_whitespace().next().unwrap_or("");
        if word.is_empty() {
            return text;
        }
        if !matches!(
            word,
            "volatile"
                | "atomic"
                | "unordered"
                | "monotonic"
                | "acquire"
                | "release"
                | "acq_rel"
                | "seq_cst"
                | "fast"
                | "nnan"
                | "ninf"
                | "nsz"
                | "arcp"
                | "contract"
                | "afn"
                | "reassoc"
                | "nneg"
                | "exact"
                | "nsw"
                | "nuw"
                | "inbounds"
                | "nusw"
        ) {
            return text;
        }
        text = &text[word.len()..];
    }
}

/// Compare one line's declared operand types with the definition table.
fn check_operand_line(
    line_no: usize,
    line: &str,
    defined: &std::collections::HashMap<String, String>,
) -> Option<String> {
    let trimmed = line.trim_start();
    // Most instructions are `%res = <opcode> …`; only `store` has no result.
    let instr = match trimmed.find(" = ") {
        Some(i) => &trimmed[i + 3..],
        None => trimmed,
    };
    if let Some(rest) = instr.strip_prefix("store ") {
        let (declared, tail) = take_type(skip_qualifiers(rest))?;
        let (operand, _) = tail.trim_start().split_once(',').unwrap_or((tail, ""));
        let reg = register_operand(operand.trim())?;
        return type_mismatch(line_no, trimmed, reg, &declared, defined);
    }
    if let Some(rest) = instr.strip_prefix("inttoptr ") {
        let (declared, tail) = take_type(rest)?;
        let reg = register_operand(tail.trim_start())?;
        // 2026-12-01 (issue #194, Golden Rule 26): `inttoptr` takes an INTEGER
        // source. Since the width channel made the source width explicit, the
        // source can be spelled `ptr` — and then the opcode means nothing.
        // LLVM's own message ("invalid cast opcode for cast from 'ptr' to
        // 'ptr'") names neither the register nor the emitter; this does.
        if !is_integer_llvm_type(&declared) {
            return Some(wrong_cast_source(
                line_no,
                trimmed,
                "inttoptr",
                &declared,
                "an integer",
            ));
        }
        return type_mismatch(line_no, trimmed, reg, &declared, defined);
    }
    if let Some(rest) = instr.strip_prefix("ptrtoint ") {
        let (declared, tail) = take_type(rest)?;
        let reg = register_operand(tail.trim_start())?;
        // Symmetric arm: `ptrtoint` takes a POINTER source.
        if declared != "ptr" {
            return Some(wrong_cast_source(
                line_no,
                trimmed,
                "ptrtoint",
                &declared,
                "a pointer",
            ));
        }
        return type_mismatch(line_no, trimmed, reg, &declared, defined);
    }
    // `load <ty>, ptr %p` and `getelementptr <ty>, ptr %p, …` both take a POINTER
    // operand, whatever the element type says.
    for opcode in ["load ", "getelementptr "] {
        let Some(rest) = instr.strip_prefix(opcode) else {
            continue;
        };
        let (_, tail) = take_type(skip_qualifiers(rest))?;
        let operand = tail.trim_start().trim_start_matches(',').trim_start();
        let reg = register_operand(operand.strip_prefix("ptr ")?.trim_start())?;
        return type_mismatch(line_no, trimmed, reg, "ptr", defined);
    }
    // 2026-11-25 (P2a): calls and arithmetic, because the wasm32 debt lives
    // there too — 6 of the measured 27 failures were call-argument width
    // mismatches this function could not see, so the gate counted them without
    // ever naming a line. `call i32 @briev_getenv_int_impl(i32 …)` against a
    // `ptr` parameter or a `i64` argument to an `i32` parameter is exactly the
    // class the [B] section of BUGS.md describes.
    if let Some(rest) = instr.strip_prefix("call ") {
        return check_call_arguments(line_no, trimmed, rest, defined);
    }
    for opcode in BINARY_INT_OPS {
        let Some(rest) = instr.strip_prefix(opcode) else {
            continue;
        };
        let (declared, tail) = take_type(skip_qualifiers(rest))?;
        return check_typed_operand_pair(line_no, trimmed, &declared, tail, defined);
    }
    // `icmp <pred> <ty> %a, %b` — the predicate comes before the type.
    if let Some(rest) = instr.strip_prefix("icmp ") {
        let after_pred = rest.split_whitespace().nth(1).map(|_| {
            let mut it = rest.splitn(2, char::is_whitespace);
            it.next();
            it.next().unwrap_or("")
        })?;
        let (declared, tail) = take_type(skip_qualifiers(after_pred))?;
        return check_typed_operand_pair(line_no, trimmed, &declared, tail, defined);
    }
    None
}

/// Integer binary opcodes whose two operands are printed `<op> <ty> %a, %b`.
const BINARY_INT_OPS: [&str; 13] = [
    "add ", "sub ", "mul ", "udiv ", "sdiv ", "urem ", "srem ", "shl ", "lshr ", "ashr ", "and ",
    "or ", "xor ",
];

/// Check both operands of a `<ty> %a, %b` instruction against their definitions.
///
/// Both are declared with the SAME type in valid IR, so a register whose own
/// definition disagrees is either a wrong operand or a wrong declared width — and
/// either one is invalid IR that the target's assembler only notices when the
/// widths happen to collide.
fn check_typed_operand_pair(
    line_no: usize,
    line: &str,
    declared: &str,
    operands: &str,
    defined: &std::collections::HashMap<String, String>,
) -> Option<String> {
    let (lhs, rhs) = operands.split_once(',').unwrap_or((operands, ""));
    for operand in [lhs, rhs] {
        let Some(reg) = register_operand(operand.trim()) else {
            continue;
        };
        if let Some(msg) = type_mismatch(line_no, line, reg, declared, defined) {
            return Some(msg);
        }
    }
    None
}

/// Check every argument of a `call` against the register that defines it.
///
/// Arguments are printed `<ty> %reg` (or `<ty> <constant>`), so each one carries
/// its own declared type and can be checked without knowing the callee.
fn check_call_arguments(
    line_no: usize,
    line: &str,
    rest: &str,
    defined: &std::collections::HashMap<String, String>,
) -> Option<String> {
    let open = rest.find('(')?;
    let close = matching_paren(&rest[open..])? + open;
    let args = &rest[open + 1..close];
    for arg in split_top_level_commas(args) {
        let Some((declared, tail)) = take_type(skip_qualifiers(arg)) else {
            continue;
        };
        let Some(reg) = register_operand(tail.trim()) else {
            continue;
        };
        if let Some(msg) = type_mismatch(line_no, line, reg, &declared, defined) {
            return Some(msg);
        }
    }
    None
}

/// Offset of the `)` matching the `(` at index 0 of `text`.
fn matching_paren(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Split on commas that are not inside brackets, so `{ i64, i8 }` stays whole.
fn split_top_level_commas(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (i, c) in text.char_indices() {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&text[start..]);
    out
}

/// One register's declared-vs-defined type disagreement, rendered for the author.
fn type_mismatch(
    line_no: usize,
    line: &str,
    reg: &str,
    declared: &str,
    defined: &std::collections::HashMap<String, String>,
) -> Option<String> {
    let actual = defined.get(reg)?;
    if actual == declared {
        return None;
    }
    Some(format!(
        "line {line_no}: `{reg}` is defined as `{actual}` but this instruction uses it as \
         `{declared}`\n  the instruction is in: {line}\n  why:  a textual emitter states every \
         operand's type inline, so a declared type that contradicts the register's own \
         definition cannot be assembled — LLVM would reject the module (or, on a target where \
         the widths happen to agree, silently accept a mistyped value)\n  note: this is a \
         compiler defect, not a mistake in your program"
    ))
}

/// Is `ty` an LLVM integer spelling (`i1`, `i8`, … `i128`)?
fn is_integer_llvm_type(ty: &str) -> bool {
    ty.strip_prefix('i')
        .is_some_and(|bits| !bits.is_empty() && bits.chars().all(|c| c.is_ascii_digit()))
}

/// A cast whose SOURCE category the opcode cannot accept, rendered for the author.
///
/// 2026-12-01 (issue #194, Golden Rule 26): the width channel made a conversion's
/// source width explicit, so the source can now be spelled `ptr` — and
/// `inttoptr`/`ptrtoint` have no meaning for the wrong category. LLVM rejects the
/// module but names neither the register nor the site, and its message ("invalid
/// cast opcode for cast from 'ptr' to 'ptr'") reads like a target problem rather
/// than an emitter one. Naming both is the whole point of this check.
fn wrong_cast_source(
    line_no: usize,
    line: &str,
    opcode: &str,
    found: &str,
    wanted: &str,
) -> String {
    format!(
        "line {line_no}: `{opcode}` needs {wanted} source but this instruction casts from \
         `{found}`\n  the instruction is in: {line}\n  why:  LLVM classifies casts by the \
         source's category, so a pointer cannot be reinterpreted as a pointer handle and an \
         integer cannot be reinterpreted as a pointer — the module is rejected before it is \
         emitted\n  note: this is a compiler defect, not a mistake in your program"
    )
}

#[cfg(test)]
mod mistyped_operand_tests {
    use super::mistyped_operands;

    /// The PR #164 shape: a handle narrowed to the target word, then stored as a
    /// pointer. This is the regression the check exists to catch, and it is
    /// invisible on 64-bit hosts where the narrowing never happens.
    #[test]
    fn detects_a_narrowed_handle_stored_as_a_pointer() {
        let ir = "define void @f() {\nentry:\n  %t10 = ptrtoint ptr %x to i64\n  %t11 = trunc i64 %t10 to i32\n  store ptr %t11, ptr %slot\n  ret void\n}\n";
        let msg = mistyped_operands(ir).expect("the store must be rejected");
        assert!(msg.contains("%t11"), "{msg}");
        assert!(msg.contains("defined as `i32`"), "{msg}");
        assert!(msg.contains("uses it as `ptr`"), "{msg}");
    }

    /// The issue #119 shape: a stale width record produced
    /// `getelementptr i64, ptr %t61`. A GEP operand must be a pointer.
    #[test]
    fn detects_a_non_pointer_gep_operand() {
        let ir = "define void @f() {\nentry:\n  %t61 = add i64 0, 1\n  %g = getelementptr i64, ptr %t61, i64 0\n  ret void\n}\n";
        let msg = mistyped_operands(ir).expect("the GEP must be rejected");
        assert!(msg.contains("%t61"), "{msg}");
    }

    /// `inttoptr` declares its source width and LLVM requires an exact match.
    #[test]
    fn detects_an_inttoptr_width_mismatch() {
        let ir = "define void @f() {\nentry:\n  %a = trunc i64 %x to i32\n  %p = inttoptr i64 %a to ptr\n  ret void\n}\n";
        let msg = mistyped_operands(ir).expect("the inttoptr must be rejected");
        assert!(msg.contains("%a"), "{msg}");
    }

    /// A well-typed module passes. `ptr`-vs-`i64` at a CALL boundary is a
    /// documented convention and must not be flagged (the call check owns that
    /// question and deliberately allows it).
    #[test]
    fn accepts_a_clean_module() {
        let ir = concat!(
            "define void @f(i32 %argc, ptr %argv) {\n",
            "entry:\n",
            "  %h = call ptr @malloc(i64 8)\n",
            "  %v = ptrtoint ptr %h to i64\n",
            "  store i64 %v, ptr %slot\n",
            "  %p = inttoptr i64 %v to ptr\n",
            "  %r = call i64 @g(ptr %p, i64 %v)\n",
            "  %cond = icmp ne i64 %r, 0\n",
            "  br i1 %cond, label %a, label %b\n",
            "a:\n",
            "  ret void\n",
            "b:\n",
            "  ret void\n",
            "}\n"
        );
        assert_eq!(mistyped_operands(ir), None);
    }

    /// Register names restart per function, so a module-wide table compares one
    /// body's definition against another's use. This is the #119 lesson applied
    /// to the check itself — it was a real false positive before scoping.
    #[test]
    fn scopes_the_definition_table_per_function() {
        let ir = concat!(
            "define void @f() {\n",
            "entry:\n",
            "  %t9 = icmp ne i8 %a, 0\n",
            "  br i1 %t9, label %x, label %y\n",
            "x:\n",
            "  ret void\n",
            "y:\n",
            "  ret void\n",
            "}\n",
            "define void @g() {\n",
            "entry:\n",
            "  %t9 = add i64 %b, 1\n",
            "  store i64 %t9, ptr %slot\n",
            "  ret void\n",
            "}\n"
        );
        assert_eq!(
            mistyped_operands(ir),
            None,
            "a name reused in the next body is a different value, not a mistype"
        );
    }

    /// An instruction this check cannot classify is skipped, never guessed.
    #[test]
    fn skips_registers_it_cannot_classify() {
        // `extractvalue`'s result type needs the aggregate's field list, which this
        // check does not model — so the register is skipped rather than guessed.
        let ir = concat!(
            "define void @f() {\n",
            "entry:\n",
            "  %agg = call { i64 } @mk()\n",
            "  %odd = extractvalue { i64 } %agg, 0\n",
            "  store i64 %odd, ptr %slot\n",
            "  ret void\n",
            "}\n"
        );
        assert_eq!(mistyped_operands(ir), None);
    }

    /// A call argument whose declared type contradicts the register's own
    /// definition. Six of the measured wasm32 failures were this shape
    /// (`call i32 @briev_getenv_int_impl(i32 …)` fed an i64 register), and before
    /// this the gate could count them but never name a line.
    #[test]
    fn mistyped_operands_sees_call_argument_mismatches() {
        let ir = "define i32 @f() {\nentry:\n  %t0 = trunc i64 1 to i32\n  %t1 = call i32 @g(i64 %t0)\n  ret i32 %t1\n}\n";
        let msg = super::mistyped_operands(ir).expect("must be rejected");
        assert!(msg.contains("%t0"), "message must name the register: {msg}");
        assert!(
            msg.contains("i64"),
            "message must name the declared type: {msg}"
        );
    }

    /// Issue #194: the width channel made an `inttoptr` source width explicit,
    /// so a producer that already held a pointer could spell it `ptr`. The
    /// operand's record and the declared width then AGREED, so the type check
    /// above this one waved the instruction through and only LLVM noticed.
    #[test]
    fn detects_a_pointer_source_inttoptr() {
        let ir = "define i64 @f() {\nentry:\n  %t8 = load ptr, ptr %slot, align 8\n  %t9 = inttoptr ptr %t8 to ptr\n  %t10 = ptrtoint ptr %t9 to i64\n  ret i64 %t10\n}\n";
        let msg = mistyped_operands(ir).expect("the cast must be rejected");
        assert!(
            msg.contains("inttoptr"),
            "message must name the opcode: {msg}"
        );
        assert!(
            msg.contains("`ptr`"),
            "message must name the source type: {msg}"
        );
    }

    /// The symmetric shape: `ptrtoint` over an integer source.
    #[test]
    fn detects_an_integer_source_ptrtoint() {
        let ir = "define i64 @f() {\nentry:\n  %t8 = add i64 0, 1\n  %t9 = ptrtoint i64 %t8 to i64\n  ret i64 %t9\n}\n";
        let msg = mistyped_operands(ir).expect("the cast must be rejected");
        assert!(
            msg.contains("ptrtoint"),
            "message must name the opcode: {msg}"
        );
    }

    /// Both casts are accepted on the sources their opcodes define.
    #[test]
    fn a_well_formed_cast_pair_is_accepted() {
        let ir = "define i64 @f() {\nentry:\n  %h = ptrtoint ptr %img to i64\n  %p = inttoptr i64 %h to ptr\n  %r = ptrtoint ptr %p to i64\n  ret i64 %r\n}\n";
        assert_eq!(super::mistyped_operands(ir), None);
    }

    /// A call argument that agrees with its definition is accepted — including
    /// `ptr` arguments and constant arguments, which name no register.
    #[test]
    fn a_well_typed_call_is_accepted() {
        let ir = "define i32 @f(ptr %p) {\nentry:\n  %t0 = trunc i64 1 to i32\n  %t1 = call i32 @g(ptr %p, i32 %t0, i32 7)\n  ret i32 %t1\n}\n";
        assert_eq!(super::mistyped_operands(ir), None);
    }

    /// Arithmetic operands carry one declared type for both sides, so a register
    /// defined at another width is invalid IR the assembler only rejects when the
    /// widths happen to collide.
    #[test]
    fn mistyped_operands_sees_arithmetic_mismatches() {
        let ir = "define i32 @f() {\nentry:\n  %t0 = zext i8 1 to i32\n  %t1 = add i64 %t0, 8\n  ret i32 %t1\n}\n";
        let msg = super::mistyped_operands(ir).expect("must be rejected");
        assert!(msg.contains("%t0"), "message must name the register: {msg}");
    }

    /// `icmp` puts its predicate before the type, which is a trap for a scanner
    /// that assumes `<op> <ty>`.
    #[test]
    fn atomicrmw_result_uses_the_stored_value_type() {
        let ir = "define i64 @f(ptr %p) {\nentry:\n  %old = atomicrmw add ptr %p, i64 1 seq_cst\n  %used = add i64 %old, 1\n  ret i64 %used\n}\n";
        assert_eq!(mistyped_operands(ir), None);
        let wrong_width = ir.replace("add i64 %old", "add i32 %old");
        let message = mistyped_operands(&wrong_width).expect("wrong-width use must fail");
        assert!(message.contains("`%old` is defined as `i64`"), "{message}");
    }

    #[test]
    fn atomicrmw_handles_volatile_and_address_space_operands() {
        let instruction = "atomicrmw volatile fadd ptr addrspace(1) %p, float 1.0 syncscope(\"singlethread\") monotonic";
        assert_eq!(
            super::instruction_result_type(instruction).as_deref(),
            Some("float")
        );
    }

    #[test]
    fn cmpxchg_does_not_record_the_address_type_as_its_result() {
        let instruction = "cmpxchg ptr %p, i64 0, i64 1 seq_cst monotonic";
        assert_eq!(super::instruction_result_type(instruction), None);
    }

    #[test]
    fn mistyped_operands_reads_the_icmp_predicate() {
        let ir = "define i1 @f() {\nentry:\n  %t0 = zext i8 1 to i32\n  %t1 = icmp slt i64 %t0, 3\n  ret i1 %t1\n}\n";
        let msg = super::mistyped_operands(ir).expect("must be rejected");
        assert!(msg.contains("%t0"), "message must name the register: {msg}");
    }

    /// A well-typed arithmetic body is accepted, so the new checks do not fire on
    /// healthy IR.
    #[test]
    fn well_typed_arithmetic_is_accepted() {
        let ir = "define i32 @f() {\nentry:\n  %t0 = add i32 1, 2\n  %t1 = icmp slt i32 %t0, 3\n  %t2 = select i1 %t1, i32 %t0, i32 0\n  ret i32 %t2\n}\n";
        assert_eq!(super::mistyped_operands(ir), None);
    }
}

#[cfg(test)]
mod harvest_tests {
    use super::*;

    /// I-1: a harvested fact equals the type in the emitted text.
    #[test]
    fn harvest_reads_the_emitted_text_not_a_claim() {
        let ir =
            "define i32 @a() {\n  %t0 = inttoptr i32 %t1 to ptr\n  %t1 = load i64, ptr %t9\n}\n";
        let mut st = HarvestState::new();
        let mut got: Vec<(String, String)> = Vec::new();
        st.harvest_new(ir, |r, t| {
            if let Some(r) = r {
                got.push((r.to_string(), t.to_string()))
            }
        });
        assert_eq!(
            got,
            vec![
                ("%t0".to_string(), "ptr".to_string()),
                ("%t1".to_string(), "i64".to_string()),
            ]
        );
    }

    /// I-2: a `define` boundary closes the previous function's harvest window.
    #[test]
    fn harvest_resets_at_a_new_function() {
        let ir = "define i32 @a() {\n  %t0 = add i32 1, 2\n}\ndefine i32 @b() {\n  %t1 = add i32 3, 4\n}\n";
        let mut st = HarvestState::new();
        let mut got: Vec<(String, String)> = Vec::new();
        st.harvest_new(ir, |r, t| {
            if let Some(r) = r {
                got.push((r.to_string(), t.to_string()))
            }
        });
        // Both registers ARE harvested (they live in different functions, but the
        // channel's epoch — not the harvester — is what scopes a name). What the
        // boundary guarantees is that globals/top-level lines between functions
        // are never parsed as definitions.
        assert!(got.contains(&("%t0".to_string(), "i32".to_string())));
        assert!(got.contains(&("%t1".to_string(), "i32".to_string())));
    }

    /// I-3: harvest is incremental — a second call parses only the new suffix.
    #[test]
    fn harvest_is_incremental_and_does_not_rescan() {
        let mut st = HarvestState::new();
        let mut count = 0usize;
        let mut count_defs = 0usize;
        st.harvest_new("define i32 @a() {\n%t0 = add i32 1, 2\n", |r, _| {
            if r.is_some() {
                count += 1
            } else {
                count_defs += 1
            }
        });
        assert_eq!(count, 1);
        assert_eq!(count_defs, 1, "the define itself signalled one boundary");
        // Feed the SAME text again: nothing new is parsed, nothing double-counted.
        st.harvest_new("define i32 @a() {\n%t0 = add i32 1, 2\n", |r, _| {
            if r.is_some() {
                count += 1
            } else {
                count_defs += 1
            }
        });
        assert_eq!(count, 1, "re-harvesting unchanged text must be a no-op");
        assert_eq!(count_defs, 1);
        // Append: only the new definition is parsed.
        st.harvest_new(
            "define i32 @a() {\n%t0 = add i32 1, 2\n%t1 = load i64, ptr %t0\n",
            |r, _| {
                if r.is_some() {
                    count += 1
                } else {
                    count_defs += 1
                }
            },
        );
        assert_eq!(count, 2, "appended suffix is the only thing parsed");
        assert_eq!(count_defs, 1, "the same define is not re-signalled");
    }

    /// Top-level and declaration lines between functions are not misparsed.
    #[test]
    fn harvest_ignores_lines_outside_function_bodies() {
        let ir = "@g = global i64 5\ndeclare i32 @f(i32)\ndefine i32 @a() {\n  %t0 = call i32 @f(i32 1)\n}\n";
        let mut st = HarvestState::new();
        let mut got: Vec<(String, String)> = Vec::new();
        st.harvest_new(ir, |r, t| {
            if let Some(r) = r {
                got.push((r.to_string(), t.to_string()))
            }
        });
        assert_eq!(got.len(), 1, "only the in-body definition counts");
        assert_eq!(got[0].0, "%t0");
    }

    /// A partial trailing line is re-parsed once complete (never half-parsed).
    #[test]
    fn a_partial_line_is_deferred_until_complete() {
        let mut st = HarvestState::new();
        let mut got: Vec<(String, String)> = Vec::new();
        st.harvest_new("define i32 @a() {\n  %t0 = add i32 1,", |r, t| {
            if let Some(r) = r {
                got.push((r.to_string(), t.to_string()))
            }
        });
        assert!(got.is_empty(), "no complete line, nothing harvested");
        st.harvest_new("define i32 @a() {\n  %t0 = add i32 1, 2\n", |r, t| {
            if let Some(r) = r {
                got.push((r.to_string(), t.to_string()))
            }
        });
        assert_eq!(got.len(), 1, "the completed line is parsed exactly once");
    }
}
