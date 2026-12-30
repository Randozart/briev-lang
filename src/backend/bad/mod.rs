// ── .bad backend — Briev Assembly Dialect ─────────────────────────────
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
// 2026-09-21 (bad-dialect plan): entry point for the .bad dialect. A .bad
// program is pure assembly — it never enters the .bv pipeline (no lexer,
// typecheck, or reactor); this backend parses, proves contracts, lowers
// through the config registries, and emits target assembly text.
//
// Public surface:
// - `generate(source, target_triple)` → target .s text
// - `compile_to_object(source, triple, out_path)` → assembles via the
//   platform assembler path (same `as` the .bv backend uses)
//
// To undo: delete src/backend/bad/ + the two config files, revert
// `BackendKind::Bad`, the targets.dbvl row, and the parser/AST modules.

pub mod comptime;
pub mod contracts;
pub mod lint;
pub mod lower;
pub mod notices;
pub mod portability;
pub mod registry;
pub mod symbolic;

pub use lint::UnusedValue;

use crate::ast::bad::BadProgram;
use crate::parser::bad::parse_bad;

/// Load both registries once per compilation.
pub fn registries() -> (registry::BadIsa, registry::BadRegisters) {
    (registry::BadIsa::load(), registry::BadRegisters::load())
}

/// Allocate script temporaries before the ordinary assembler sees the program.
/// Authored labels keep the strict parser and existing symbolic lowering.
fn standalone(
    source: &str,
    target: &str,
    isa: &registry::BadIsa,
    regs: &registry::BadRegisters,
) -> Result<BadProgram, String> {
    let family = target.split('-').next().unwrap_or(target);
    let abi = regs.abi_args(family);
    if let Some((script, pins)) = crate::parser::bad::script::standalone(source, target, &abi, regs)?
    {
        let allocated =
            crate::backend::bld::alloc::allocate_script(script, isa, regs, family, Some(&pins))?;
        check_script_leaves(&allocated)?;
        return Ok(allocated);
    }
    parse_bad(source).map_err(|e| format!("bad: line {}: {}", e.line, e.message))
}

/// A spilled leaf could use a callee-saved scratch without preserving it.
/// Keep such bodies inline until the allocator saves its reload scratches.
fn check_script_leaves(program: &BadProgram) -> Result<(), String> {
    use crate::ast::bad::{BadBodyItem, BadTopLevel};
    for item in &program.items {
        let BadTopLevel::Label(label) = item else { continue };
        let Some(name) = label.name.strip_prefix("__bad_fn_") else { continue };
        let spilled = label.body.iter().any(|op| {
            matches!(op, BadBodyItem::Instr(i) if matches!(i.mnemonic.as_str(), "storeoff" | "loadoff"))
        });
        if spilled {
            return Err(format!("CALL to {name} needs a spill frame. Reduce live values or use INLINE"));
        }
    }
    Ok(())
}

/// Lower a .bad source to target assembly text.
///
/// `family` is the target-triple first component (x86_64, aarch64,
/// riscv64) — the same family extraction asm-lowering.dbvl uses.
pub fn generate(source: &str, target_triple: &str) -> Result<String, String> {
    generate_with(source, target_triple, false, None, true)
}

/// `--trace-lowering`: stderr note per instruction — which exception
/// fired / which form picked / where registers landed. `friendly`
/// selects the default alias sheet; `--raw` passes false.
pub fn generate_with(
    source: &str,
    target_triple: &str,
    trace: bool,
    base_dir: Option<&std::path::Path>,
    friendly: bool,
) -> Result<String, String> {
    let (asm, _) = generate_with_notices(source, target_triple, trace, base_dir, friendly)?;
    Ok(asm)
}

/// `generate_with` plus the W-tier notices collected during lowering
/// (the predicted probable errors, acknowledged and unacknowledged).
/// Callers that want the notices — the CLI, the tests — use this.
pub fn generate_with_notices(
    source: &str,
    target_triple: &str,
    trace: bool,
    base_dir: Option<&std::path::Path>,
    friendly: bool,
) -> Result<(String, Vec<notices::Notice>), String> {
    let (isa, regs) = registries();
    let program = standalone(source, target_triple, &isa, &regs)?;
    let family = target_triple.split('-').next().unwrap_or(target_triple);
    let mut lowerer = lower::Lowerer::new(&isa, &regs, family)
        .with_trace(trace)
        .with_friendly(friendly)
        .with_base_dir(base_dir.map(|p| p.to_path_buf()));
    let asm = lowerer.run(&program)?;
    let notices = lowerer.notices().to_vec();
    Ok((asm, notices))
}

/// `--warn-unused-values`: lower and return the defined-but-never-read
/// symbolic values alongside the assembly. `warn_unused` enables the
/// lint; without it the vector is empty.
pub fn generate_with_lints(
    source: &str,
    target_triple: &str,
    trace: bool,
    base_dir: Option<&std::path::Path>,
    friendly: bool,
    warn_unused: bool,
) -> Result<(String, Vec<UnusedValue>), String> {
    generate_configured(
        source,
        target_triple,
        AssemblyOptions {
            trace,
            base_dir,
            friendly,
            warn_unused,
            scratch: "auto",
            reserve: None,
        },
    )
}

/// Options for standalone assembly. Reservations name portable registers.
pub struct AssemblyOptions<'a> {
    pub trace: bool,
    pub base_dir: Option<&'a std::path::Path>,
    pub friendly: bool,
    pub warn_unused: bool,
    pub scratch: &'a str,
    pub reserve: Option<&'a str>,
}

pub fn generate_configured(
    source: &str,
    target_triple: &str,
    options: AssemblyOptions<'_>,
) -> Result<(String, Vec<UnusedValue>), String> {
    let AssemblyOptions {
        trace,
        base_dir,
        friendly,
        warn_unused,
        scratch,
        reserve,
    } = options;
    let (isa, regs) = registries();
    let program = standalone(source, target_triple, &isa, &regs)?;
    let family = target_triple.split('-').next().unwrap_or(target_triple);
    let mut lowerer = lower::Lowerer::new(&isa, &regs, family)
        .with_trace(trace)
        .with_friendly(friendly)
        .with_base_dir(base_dir.map(|p| p.to_path_buf()))
        .with_warn_unused(warn_unused);
    lowerer.restrict_scratch(scratch, reserve)?;
    let asm = lowerer.run(&program)?;
    let unused = lowerer.unused_values().to_vec();
    Ok((asm, unused))
}

/// Request bundle for `generate_bad_fn` — six inputs, one struct (the
/// analysis tools cap functions at five params).
pub struct BadFnReq<'a> {
    pub body: &'a str,
    pub target_triple: &'a str,
    pub param_env: std::collections::HashMap<String, lower::Bound>,
    pub bootstrap: bool,
    pub name: &'a str,
    pub base_dir: Option<std::path::PathBuf>,
}

/// 2026-09-21: Compile a `bad fn` body from `.bv` — wrap the body
/// in an entry label, append `ret`, parse as a .bad program, and lower
/// with pre-bound parameter registers.
///
/// `bootstrap` (2026-09-22): the body is the authored machine entry —
/// parsed VERBATIM (no `_entry:` wrap, no auto-`ret`). The author owns
/// the vector table, `.text.start`, sp/.bss setup, and the handoff
/// (`call main` / park / jump).
pub fn generate_bad_fn(req: BadFnReq<'_>) -> Result<String, String> {
    let program = prepare_bad_source(req.body, req.name, req.bootstrap)?;
    let (isa, regs) = registries();
    let family = req
        .target_triple
        .split('-')
        .next()
        .unwrap_or(req.target_triple);
    lower::Lowerer::new(&isa, &regs, family)
        .with_base_dir(req.base_dir)
        .with_param_env(req.param_env)
        .run(&program)
}

/// Source wrapping for `generate_bad_fn`: bootstrap bodies parse VERBATIM
/// (entry label auto-exported); ordinary fn bodies get a global entry
/// label named after the fn, leading `import` lines hoisted above it, and
/// an auto-`ret` when the body does not end with one.
fn prepare_bad_source(body: &str, name: &str, bootstrap: bool) -> Result<BadProgram, String> {
    if bootstrap {
        // The authored machine entry: the body MUST declare a label with
        // the bootstrap fn name — it IS the machine entry symbol.
        let mut with_export = format!(".global {name}\n");
        with_export.push_str(body.trim());
        with_export.push('\n');
        return parse_bad(&with_export)
            .map_err(|e| format!("bootstrap bad body: line {}: {}", e.line, e.message));
    }
    // Leading `import` lines (prepended .bv-top-level .bad imports) must
    // come BEFORE the `_entry:` label — an import directive closes the
    // current owner, so a label after it would orphan the following
    // instructions.
    let mut imports = String::new();
    let rest: Vec<&str> = body
        .trim()
        .lines()
        .skip_while(|l| {
            let t = l.trim();
            if t.starts_with("import ") {
                imports.push_str(l);
                imports.push('\n');
                true
            } else {
                false
            }
        })
        .collect();
    let mut wrapped = imports;
    // The entry label is the FN NAME (not a generic `_entry`) so the
    // LLVM-side `declare @<name>` resolves the symbol at link — and it
    // must be GLOBAL (the .bv caller lives in another translation unit).
    wrapped.push_str(&format!(".global {name}\n{name}:\n"));
    wrapped.push_str(&rest.join("\n"));
    // Auto-append `ret` if the body doesn't already end with one.
    let last_line = rest.last().unwrap_or(&"").trim();
    if last_line != "ret" && !last_line.ends_with("ret") {
        wrapped.push_str("\nret");
    }
    wrapped.push('\n');
    parse_bad(&wrapped).map_err(|e| format!("bad fn body: line {}: {}", e.line, e.message))
}

/// 2026-10-01 (bad-ptx-family plan M3, `2026-10-01-bad-ptx-family.md`):
/// compile a `bad<ptx> fn` body into a GPU kernel unit. The family wraps
/// the lowered body in the lane's kernel ABI — verified facts:
/// ONE `.param .b64` (the state pointer, `briev_dev_cuda.c:414`) and the
/// entry name is hardcoded `main` (the drivers' pName). The wrapper also
/// pre-declares the family-reserved temps the ISA rows may reference
/// (`%p1` pred, `%rt1` u32 — the PTX analogue of x86 rows' physical
/// `%rax`; PTX has no undeclared physical registers). Geometry
/// directives (`.blockthreads`/`.sharedbytes`) travel with the unit.
/// Blob: cubin via `ptx::compile_cubin` when ptxas is available, else
/// the PTX text itself (the lane's existing JIT-text fallback).
#[derive(Debug)]
pub struct BadKernel {
    pub blob: Vec<u8>,
    pub block_threads: Option<u32>,
    pub shared_bytes: Option<u32>,
    /// The full PTX text (diagnostics + the text fallback blob).
    pub ptx_text: String,
}

pub struct BadKernelReq<'a> {
    /// The `bad<ptx> fn` body (raw text between the braces).
    pub body: &'a str,
    /// The (single) state-pointer parameter name.
    pub param: &'a str,
    /// Root for `import` resolution.
    pub base_dir: Option<std::path::PathBuf>,
}

pub fn generate_bad_kernel(req: BadKernelReq<'_>) -> Result<BadKernel, String> {
    // Leading `import` lines hoist above everything, same rule as
    // `prepare_bad_source`: an import closes the current owner, so a
    // directive after it would orphan the following lines.
    let mut imports = String::new();
    let rest: Vec<&str> = req
        .body
        .trim()
        .lines()
        .skip_while(|l| {
            let t = l.trim();
            if t.starts_with("import ") {
                imports.push_str(l);
                imports.push('\n');
                true
            } else {
                false
            }
        })
        .collect();
    let mut src = imports;
    src.push_str(&rest.join("\n"));
    src.push('\n');
    let program =
        parse_bad(&src).map_err(|e| format!("bad ptx fn body: line {}: {}", e.line, e.message))?;
    let (isa, regs) = registries();
    let mut env = std::collections::HashMap::new();
    env.insert(
        req.param.to_string(),
        lower::Bound::Token("%rd1".to_string()),
    );
    let mut lw = lower::Lowerer::new(&isa, &regs, "ptx").with_param_env(env);
    if let Some(d) = &req.base_dir {
        lw = lw.with_base_dir(Some(d.clone()));
    }
    let text = lw.run(&program)?;
    let (block_threads, shared_bytes) = lw.kernel_geometry();
    // Register declarations come from the `declare` row (bad-registers
    // .dbvl) — PTX virtual registers must be declared; GAS families
    // declare nothing. The family-reserved temps the ISA rows reference
    // (%p1 pred, %rt1 u32) are declared there too.
    let mut decls = String::new();
    for line in regs.declare_lines("ptx") {
        decls.push_str("    ");
        decls.push_str(&line);
        decls.push('\n');
    }
    let ptx = format!(
        ".version 8.0\n.target sm_86\n.address_size 64\n.visible .entry main (.param .b64 {})\n{{\n{}    ld.param.b64 %rd1, [{}];\n{}\n    ret;\n}}\n",
        req.param, decls, req.param, text
    );
    let blob =
        crate::backend::ptx::assemble_cubin(&ptx, 0)?.unwrap_or_else(|| ptx.as_bytes().to_vec());
    Ok(BadKernel {
        blob,
        block_threads,
        shared_bytes,
        ptx_text: ptx,
    })
}

/// Whether the cross toolchain for `family` is installed — the cross_as
/// bin, or (thumb/arm) clang's integrated assembler fallback.
pub fn toolchain_available(family: &str) -> bool {
    let (isa, regs) = registries();
    let _ = isa;
    let via_bin = regs
        .cross_as(family)
        .and_then(|as_bin| {
            std::process::Command::new(as_bin)
                .arg("--version")
                .output()
                .ok()
                .map(|o| o.status.success())
        })
        .unwrap_or(false);
    if via_bin {
        return true;
    }
    if family.starts_with("thumb") || family.starts_with("arm") {
        return clang_available();
    }
    false
}

/// Whether the family has the full assemble → link → run toolchain used by
/// the native cross tests. `toolchain_available` only proves the assembler is
/// present; CI runners often have clang's integrated assembler but neither the
/// cross linker nor QEMU. Those tests are documented as conditional on the
/// full toolchain, so skip rather than fail with a misleading link error.
#[cfg(test)]
fn cross_run_available(family: &str) -> bool {
    if !toolchain_available(family) {
        return false;
    }
    let (_, regs) = registries();
    let ld_ok = regs.cross_ld(family).is_some_and(|ld| {
        std::process::Command::new(ld)
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    });
    let qemu_ok = std::process::Command::new(format!("qemu-{family}"))
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    ld_ok && qemu_ok
}

/// Assemble emitted text to an object file via the platform assembler.
/// The toolchain comes from the `cross_as` row per family. For thumb/arm
/// bare-metal targets, clang's integrated assembler is the fallback when
/// the prefixed binutils (`arm-none-eabi-as`) is not installed — the
/// dialect degrades to a documented clang path, never a silent pass.
/// `triple` is the FULL target triple (not just the family): riscv64
/// bare-metal (`-none`) needs `-mabi=lp64` soft-float to match the .bv
/// side's default, while hosted (`-linux`) stays lp64d.
pub fn assemble(text: &str, triple: &str, out_path: &std::path::Path) -> Result<(), String> {
    let family = triple.split('-').next().unwrap_or(triple);
    let (_, regs) = registries();
    let as_bin = regs.cross_as(family).ok_or_else(|| {
        format!("no cross_as row for target `{family}` - add one to bad-registers.dbvl")
    })?;
    let flags = as_flags(family, triple);
    let s_path = out_path.with_extension("s");
    std::fs::write(&s_path, text)
        .map_err(|e| format!("cannot write '{}': {}", s_path.display(), e))?;
    // Preferred toolchain: the cross_as bin. If it is not installed, a
    // thumb/arm family falls back to clang's integrated assembler.
    if !bin_responsive(&as_bin) {
        if (family.starts_with("thumb") || family.starts_with("arm")) && clang_available() {
            return clang_assemble(triple, &s_path, out_path);
        }
        return Err(format!(
            "cannot run `{as_bin}` for `{family}` - install the cross binutils, or \
             (thumb/arm) clang's integrated assembler"
        ));
    }
    run_as(&as_bin, &flags, &s_path, out_path, family)
}

/// Assembler flags per family — the full triple only matters for riscv64
/// bare-metal (`-mabi=lp64` soft-float matches the .bv side's default;
/// hosted `-linux` stays lp64d).
fn as_flags(family: &str, triple: &str) -> Vec<&'static str> {
    match family {
        "x86_64" => vec!["--64"],
        "riscv64" if !triple.contains("linux") => vec!["-mabi=lp64"],
        _ => vec![],
    }
}

/// Whether the named tool runs (`--version` probe).
fn bin_responsive(bin: &str) -> bool {
    std::process::Command::new(bin)
        .arg("--version")
        .output()
        .ok()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Run the cross assembler over the emitted `.s`.
fn run_as(
    bin: &str,
    flags: &[&str],
    s_path: &std::path::Path,
    out_path: &std::path::Path,
    family: &str,
) -> Result<(), String> {
    let status = std::process::Command::new(bin)
        .args(flags)
        .arg(s_path)
        .arg("-o")
        .arg(out_path)
        .status()
        .map_err(|e| format!("cannot run `{bin}`: {e} - is binutils installed?"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "assembler rejected the emitted code for `{family}` - inspect {} for the \
             exact instruction",
            s_path.display()
        ))
    }
}

fn clang_available() -> bool {
    bin_responsive("clang")
}

/// Assemble bare-metal thumb/arm with clang's integrated assembler.
fn clang_assemble(
    triple: &str,
    s_path: &std::path::Path,
    out_path: &std::path::Path,
) -> Result<(), String> {
    let family = triple.split('-').next().unwrap_or(triple);
    let status = std::process::Command::new("clang")
        .arg(format!("--target={triple}"))
        .arg("-mcpu=cortex-m3")
        .arg("-c")
        .arg(s_path)
        .arg("-o")
        .arg(out_path)
        .status()
        .map_err(|e| format!("cannot run clang for `{family}`: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "clang rejected the emitted code for `{family}` - inspect {} for the \
             exact instruction",
            s_path.display()
        ))
    }
}

#[cfg(test)]
fn test_dir(tag: &str) -> std::path::PathBuf {
    // Under target/ — gitignored, cargo-cleanable, and immune to /tmp
    // pressure from other sessions.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/bad-test")
        .join(format!("{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn lower_ok(src: &str, triple: &str) -> String {
        generate(src, triple).unwrap_or_else(|e| panic!("generate failed: {}", e))
    }

    // ── bad<ptx> kernel units (2026-10-01, bad-ptx-family plan M3) ──

    pub(super) fn kernel(body: &str) -> BadKernel {
        generate_bad_kernel(BadKernelReq {
            body,
            param: "state",
            base_dir: None,
        })
        .unwrap_or_else(|e| panic!("kernel generate failed: {}", e))
    }

    /// The wrapper pins the lane ABI — ONE `.param .b64` (the state
    /// pointer, `briev_dev_cuda.c:414`), entry name hardcoded `main`
    /// (the drivers' pName), family-reserved temps declared. Core ops
    /// lower through the `ptx:` ISA rows with the per-line `;` suffix
    /// the generic splitter does not emit; `ptx:` exception rows flow
    /// the same pipeline. Registers land through the bad-registers
    /// tokens (`%rd<N>`); immediates carry the (empty) ptx prefix.
    #[test]
    fn ptx_kernel_lowers_core_ops_abi_and_exceptions() {
        let k = kernel(
            "start:\n    mov r2, 8\n    rdtid r3\n    add r2, r2, r3\n    target\n    \
             ptx: mul.lo.u64 %rd2, %rd2, 4\n    end target\n    store r2, r1\n    jmp start\n",
        );
        let x = &k.ptx_text;
        assert!(
            x.contains(".visible .entry main (.param .b64 state)"),
            "{x}"
        );
        assert!(x.contains("ld.param.b64 %rd1, [state];"), "{x}");
        assert!(x.contains(".reg .pred %p1;"), "{x}");
        // mov imm: shared form + empty imm prefix + suffix `;`.
        assert!(x.contains("mov.u64 %rd2, 8;"), "{x}");
        // rdtid: reserved temp + widen.
        assert!(x.contains("mov.u32 %rt1, %tid.x;"), "{x}");
        assert!(x.contains("cvt.u64.u32 %rd3, %rt1;"), "{x}");
        // exception row: raw text, same suffix.
        assert!(x.contains("mul.lo.u64 %rd2, %rd2, 4;"), "{x}");
        // store: dialect value-then-address order preserved.
        assert!(x.contains("st.global.u64 [%rd1], %rd2;"), "{x}");
        // jmp: label operand literal, `bra` + suffix.
        assert!(x.contains("bra start;"), "{x}");
        assert!(x.contains("start:"), "{x}");
        // The wrapper's own ret closes the entry.
        assert!(x.trim_end().ends_with("}"), "{x}");
        // Blob: cubin when ptxas is present, else the PTX text itself —
        // both are valid desc images (the lane's JIT-text fallback).
        assert!(
            k.blob.starts_with(b"\x7fELF") || k.blob.starts_with(b".version"),
            "blob must be cubin or PTX text"
        );
    }

    /// 2026-10-01 (bad-site-blocks plan §2): the M3 leak regression —
    /// geometry directives consumed in pass 1 leaked verbatim into the
    /// emitted PTX, ptxas rejected the unknown directive, and the bridge
    /// silently fell back to PTX text. With ptxas available the unit
    /// must be a real cubin.
    #[test]
    fn ptx_unit_with_geometry_compiles_to_cubin() {
        let k = kernel(
            ".blockthreads 64\nstart:\n    mov r2, 0\n    zextb r3, r2\n    sextb r3, r3\n    zexth r4, r3\n    sexth r4, r4\n",
        );
        assert!(k.ptx_text.contains("shr.s64 %rd4, %rd4, 48"));
        let ptxas = std::process::Command::new("ptxas")
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if ptxas {
            assert!(
                k.blob.starts_with(b"\x7fELF"),
                "ptxas present: the unit must be a cubin (len {})",
                k.blob.len()
            );
        } else {
            assert!(k.blob.starts_with(b".version"));
        }
    }

    /// Geometry directives ride the unit into the bridge; duplicates
    /// and non-u32 payloads are loud.
    #[test]
    fn ptx_kernel_geometry_directives() {
        let k = kernel(".blockthreads 128\n.sharedbytes 2048\nentry:\n    mov r2, 0\n");
        assert_eq!(k.block_threads, Some(128));
        assert_eq!(k.shared_bytes, Some(2048));
        let dup = generate_bad_kernel(BadKernelReq {
            body: ".blockthreads 1\n.blockthreads 2\nentry:\n    mov r2, 0\n",
            param: "state",
            base_dir: None,
        });
        assert!(dup.is_err(), "duplicate directive must error");
        let bad = generate_bad_kernel(BadKernelReq {
            body: ".blockthreads many\nentry:\n    mov r2, 0\n",
            param: "state",
            base_dir: None,
        });
        assert!(bad.is_err(), "non-u32 payload must error");
    }

    /// A geometry directive is ptx-family-only — on a GAS family it is
    /// meaningless text to that assembler: loud error, never silent.
    #[test]
    fn geometry_directive_rejected_off_family() {
        let src =
            "section .text\nglobal _start\n.blockthreads 128\n_start:\n    mov r0, 42\n    ret\n";
        let err = generate(src, "x86_64").unwrap_err();
        assert!(err.contains("ptx-family kernel directive"), "{err}");
    }

    /// A universal op with no `ptx:` row errors loudly (capability
    /// doctrine) — e.g. `halt` (no GPU meaning).
    #[test]
    fn missing_ptx_row_is_loud() {
        let err = generate_bad_kernel(BadKernelReq {
            body: "    halt\n",
            param: "state",
            base_dir: None,
        })
        .unwrap_err();
        assert!(
            err.to_lowercase().contains("ptx"),
            "error must name the family: {err}"
        );
    }

    /// `bad<ptx> fn` parses the explicit target marker (D26
    /// disclosure); a plain `bad fn` keeps `target: None`.
    #[test]
    fn bad_target_marker_parses() {
        use crate::ast::top::TopLevel;
        let parse = |src: &str| {
            let tokens = crate::lexer::tokenize(src).expect("lex");
            let mut p = crate::parser::Parser::new(tokens, src);
            p.parse_program().expect("parse")
        };
        let program = parse("bad<ptx> scale(state: Ptr) -> Int [true] { mov r2, 0 }\n");
        match program.first() {
            Some(TopLevel::BadFn(bf)) => {
                assert_eq!(bf.target.as_deref(), Some("ptx"), "marker");
                assert_eq!(bf.name, "scale");
            }
            other => panic!("expected BadFn, got {other:?}"),
        }
        let plain = parse("bad addem(a: Int, b: Int) -> Int [true] { Add r0, r5, r4 }\n");
        match plain.first() {
            Some(TopLevel::BadFn(bf)) => assert_eq!(bf.target, None, "no marker"),
            other => panic!("expected BadFn, got {other:?}"),
        }
    }

    const THREE_WAY: &str = "section .text\nglobal _start\n_start:\n    mov r0, 42\n    ret\n";

    #[test]
    fn hello_world_end_to_end_x86_64() {
        // SysV write(fd=rdi, buf=rsi, len=rdx): portable syscall routes
        // the operands per target.
        let src = "section .text\nglobal _start\n_start:\n    addr r4, msg\n    mov r5, 1\n    \
                   mov r2, 16\n    syscall write, r5, r4, r2\n    syscall exit, r5, r4, r5\n\n\
                   section .data\nmsg: .asciz \"ok\\n\"\n";
        let asm = lower_ok(src, "x86_64-unknown-linux-gnu");
        assert!(asm.contains("leaq msg(%rip), %rsi"), "{}", asm);
        assert!(asm.contains("syscall"), "{}", asm);
        let joined = asm.replace('\n', "; ");
        assert!(
            joined.contains("movq $1, %rax; syscall"),
            "number loads last: {}",
            asm
        );
        assert!(asm.contains(".asciz \"ok\\n\""));
    }

    #[test]
    fn same_source_lowers_to_three_targets() {
        let x86 = lower_ok(THREE_WAY, "x86_64-unknown-linux-gnu");
        let arm = lower_ok(THREE_WAY, "aarch64-linux-gnu");
        let riscv = lower_ok(THREE_WAY, "riscv64-unknown-linux-gnu");
        assert!(x86.contains("movq $42, %rax"), "{}", x86);
        // 2026-10-08 (BILLD M7): the aarch64 mov row split reg|imm — a
        // constant operand rides the literal pool, which assembles for
        // EVERY constant (the old shared form mis-assembled for
        // unencodable immediates like 0x09000030).
        assert!(arm.contains("ldr x0, =42"), "{}", arm);
        assert!(riscv.contains("li a0, 42"), "{}", riscv);
    }

    fn engine_stdlib(triple: &str, src: &str) -> Result<String, String> {
        generate_with(
            src,
            triple,
            false,
            Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))),
            true,
        )
    }

    #[test]
    fn engine_stdlib_verbs_inline() {
        let src = "import \"std/bad/engine.bad\"\n_start:\n    DisableInterrupts\n    \
                   WriteControlReg 0, 1\n    ReadControlReg(0, r1)\n    Park\n";
        let x86 = engine_stdlib("x86_64", src).unwrap();
        assert!(x86.contains("cli"), "{x86}");
        assert!(x86.contains("movq $1, %rax"), "{x86}");
        assert!(x86.contains("movq %rax, %cr0"), "{x86}");
        assert!(x86.contains("movq %cr0"), "{x86}");
        assert!(x86.contains("hlt"), "{x86}");

        let rv = engine_stdlib(
            "riscv64",
            "import \"std/bad/engine.bad\"\n_start:\n    WriteControlReg 768, 8\n",
        )
        .unwrap();
        assert!(rv.contains("li t2, 8"), "{rv}");
        assert!(rv.contains("csrw 768, t2"), "{rv}");
    }

    #[test]
    fn raw_engine_defn_call_keeps_its_arity_form() {
        let src = "import \"std/bad/engine.bad\"\n_start:\n    ReadControlReg 0, r1\n    ret\n";
        let x86 = engine_stdlib("x86_64", src).unwrap();
        assert!(x86.contains("movq %cr0, %rcx"), "{x86}");
    }

    #[test]
    fn engine_stdlib_gap_is_loud() {
        let err = engine_stdlib(
            "aarch64",
            "import \"std/bad/engine.bad\"\n_start:\n    DisableInterrupts\n",
        )
        .expect_err("aarch64 interrupt control has no verified row yet");
        assert!(err.contains("aarch64"), "{err}");
        assert!(err.contains("row"), "{err}");
    }

    #[test]
    fn declarations_pin_is_file_scoped() {
        let src = "declarations {\n    uart: r2\n}\n_start:\n    uart = 0x10000000\n    \
                   Store(66, uart)\n    halt\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("movq $268435456, %rdx"), "{x86}");
        assert!(x86.contains("movq $66"), "{x86}");
        assert!(x86.contains("(%rdx)"), "{x86}");
        assert!(!x86.contains("pushq"), "{x86}");
    }

    #[test]
    fn declarations_extern_fn_is_a_callable_signature() {
        // An extern fn declares a C-ABI signature for a raw label /
        // external symbol; a symbolic `call` stages its arguments and
        // emits a real `call`.
        let src = "declarations {\n    extern fn helper(a: Int, b: Int) -> Int\n}\n\
                   bootstrap Entry {\n    let r = helper(1, 2)\n    halt\n}\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("call helper"), "{x86}");
        assert!(x86.contains("movq $1"), "{x86}");
        assert!(x86.contains("movq $2"), "{x86}");
    }

    #[test]
    fn declarations_extern_fn_arity_is_checked() {
        let err = generate(
            "declarations {\n    extern fn helper(a: Int) -> Int\n}\n\
             bootstrap Entry {\n    let r = helper(1, 2)\n    halt\n}\n",
            "x86_64",
        )
        .expect_err("extern arity mismatch");
        assert!(err.contains("takes 1 argument"), "{err}");
    }

    #[test]
    fn declarations_extern_data_is_addressable() {
        let src = "declarations {\n    extern data ticks\n}\n_start:\n    \
                   let p = addr(ticks)\n    halt\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("leaq ticks(%rip)"), "{x86}");
    }

    #[test]
    fn declarations_stack_reserves_bss() {
        let src = "declarations {\n    stack 4K\n}\n_start:\n    halt\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains(".section .bss"), "{x86}");
        assert!(x86.contains("__bad_stack:"), "{x86}");
        assert!(x86.contains(".zero 4096"), "{x86}");
        assert!(x86.contains("__bad_stack_top:"), "{x86}");
    }

    #[test]
    fn declarations_stack_rejects_zero() {
        let err = generate(
            "declarations {\n    stack 0\n}\n_start:\n    halt\n",
            "x86_64",
        )
        .expect_err("zero stack");
        assert!(err.contains("greater than zero"), "{err}");
    }

    #[test]
    fn declarations_extern_bad_shape_is_loud() {
        let err = generate("declarations {\n    extern foo\n}\n", "x86_64")
            .expect_err("malformed extern");
        assert!(
            err.contains("extern fn") && err.contains("extern data"),
            "{err}"
        );
    }

    fn lint(src: &str, warn: bool) -> Vec<UnusedValue> {
        generate_with_lints(src, "x86_64", false, None, true, warn)
            .unwrap_or_else(|e| panic!("{e}"))
            .1
    }

    #[test]
    fn unused_value_is_reported() {
        let src = "_start:\n    let vgaa = 0xB8000\n    halt\n";
        let unused = lint(src, true);
        assert_eq!(unused.len(), 1, "{unused:?}");
        assert_eq!(unused[0].name, "vgaa");
        assert_eq!(unused[0].line, 2);
    }

    #[test]
    fn used_value_is_not_reported() {
        let src = "_start:\n    let vga = 0xB8000\n    let c = 66\n    store c, vga\n    halt\n";
        assert!(lint(src, true).is_empty());
    }

    #[test]
    fn underscore_prefixed_value_is_not_reported() {
        let src = "_start:\n    let _scratch = 1\n    halt\n";
        assert!(lint(src, true).is_empty());
    }

    #[test]
    fn unused_lint_is_off_without_the_flag() {
        let src = "_start:\n    let vgaa = 0xB8000\n    halt\n";
        assert!(lint(src, false).is_empty());
    }

    #[test]
    fn unused_inline_defn_param_is_reported() {
        let src = "defn ignore(x: Int) {\n    halt\n}\nbootstrap E {\n    ignore(1)\n}\n";
        let unused = lint(src, true);
        assert!(unused.iter().any(|u| u.name == "x"), "{unused:?}");
    }

    #[test]
    fn fixed_arguments_route_cycles_after_consuming_number_register() {
        for (target, args, expected) in [
            (
                "x86_64",
                "r4, r5, r0",
                "movq %rax, %rdx\nmovq %rsi, %rax\nmovq %rdi, %rsi\nmovq %rax, %rdi\nmovq $1, %rax",
            ),
            (
                "aarch64",
                "x1, x2, x0",
                "mov x8, x1\nmov x1, x2\nmov x2, x0\nmov x0, x8\nmov x8, #64",
            ),
            (
                "riscv64",
                "a1, a0, a7",
                "mv a2, a7\nmv a7, a1\nmv a1, a0\nmv a0, a7\nli a7, 64",
            ),
            ("riscv64", "r1, r2, r2", "mv a0, a1\nmv a1, a2\nli a7, 64"),
        ] {
            let asm = lower_ok(&format!("f:\n    syscall write, {args}\n    ret\n"), target);
            assert!(asm.contains(expected), "{asm}");
        }
    }

    #[test]
    fn port_io_consumes_both_widths_before_overwrite() {
        for (op, expected) in [
            (
                "outb r2, r0",
                "xchgb %al, %dl\nmovb %ah, %dh\noutb %al, %dx",
            ),
            ("outb rdx, port", "xchgb %al, %dl\nmovb %ah, %dh"),
            ("outb rcx, rax", "movw %ax, %dx\nmovb %cl, %al"),
            ("outb r0, r0", "movw %ax, %dx\noutb %al, %dx"),
            ("inb rax, rdx", "movw %ax, %dx\ninb %dx, %al\nmovb %al, %dl"),
        ] {
            let asm = lower_ok(
                &format!("alias port = r0\nf:\n    {op}\n    ret\n"),
                "x86_64",
            );
            assert!(asm.contains(expected), "{asm}");
        }
    }

    #[test]
    fn tied_scalar_arithmetic_keeps_source_order_and_restores_left() {
        for op in ["add", "sub", "mul", "div"] {
            let src = format!("f:\n    f{op} f1, f0, xmm1\n    ret\n");
            let asm = lower_ok(&src, "x86_64");
            let expected = format!(
                "movlhps %xmm0, %xmm1\n{op}sd %xmm1, %xmm0\nmovsd %xmm0, %xmm1\nmovhlps %xmm1, %xmm0"
            );
            assert!(asm.contains(&expected), "{asm}");
            let equal = lower_ok(&src.replace("f0", "f1"), "x86_64");
            assert!(
                !equal.contains("movlhps") && equal.contains(&format!("{op}sd %xmm1, %xmm1")),
                "{equal}"
            );
        }
        let arm = lower_ok("f:\n    fsub f1, f0, f1\n    ret\n", "aarch64");
        assert!(arm.contains("fsub d1, d0, d1"), "{arm}");
    }

    #[test]
    fn scalar_and_thread_instructions_do_not_grant_vector_capabilities() {
        let (isa, regs) = registries();
        assert_eq!(regs.resolve("f0", "x86_64"), Some("%xmm0"));
        assert!(isa.lookup("rdtid", "ptx").is_some());
        assert!(isa.lookup("rdtid", "x86_64").is_none());
        for target in ["x86_64", "aarch64", "riscv64", "ptx"] {
            assert!(regs.resolve("v0", target).is_none());
            assert!(isa.lookup("vadd", target).is_none());
        }
    }

    #[test]
    fn outb_lowers_to_x86_port_io() {
        let src = "_start:\n    let port = 0x3F8\n    let c = 65\n    outb c, port\n    halt\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("outb %al, %dx"), "{x86}");
    }

    #[test]
    fn outb_is_a_loud_capability_error_off_x86() {
        let err = generate(
            "_start:\n    let port = 0x3F8\n    let c = 65\n    outb c, port\n    halt\n",
            "riscv64",
        )
        .expect_err("outb is x86-only");
        assert!(err.contains("riscv64") && err.contains("outb"), "{err}");
    }

    #[test]
    fn x86_multiboot_example_lowers() {
        let src = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/bad/boot_plus_x86.bad"
        ));
        let x86 = generate(src, "x86_64").unwrap_or_else(|e| panic!("{e}"));
        assert!(x86.contains("0x1BADB002"), "{x86}");
        assert!(
            x86.contains("ljmp $0x08, $_start64") || x86.contains("ljmp $0x8"),
            "{x86}"
        );
        assert!(x86.contains("outb %al, %dx"), "{x86}");
        assert!(x86.contains("gdt_desc:"), "{x86}");
    }

    #[test]
    fn raw_boundary_copy_in_out_and_pin() {
        let src = "_start:\n    raw clobbers r5 {\n        mov r5, 42\n    }\n    \
                   let x = r5\n    x += 1\n    r6 = x\n    halt\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("movq $42, %rdi"), "{x86}");
        assert!(x86.contains("addq $1"), "{x86}");
        assert!(x86.contains("hlt"), "{x86}");
        assert!(!x86.contains("pushq"), "{x86}");

        let pin = "_start:\n    let p = pin r5\n    p = 7\n    halt\n";
        let x86 = lower_ok(pin, "x86_64");
        assert!(x86.contains("movq $7, %rdi"), "{x86}");
        assert!(!x86.contains("pushq"), "{x86}");
    }

    #[test]
    fn raw_clobbers_are_reserved() {
        let src = "_start:\n    mov x, 1\n    raw clobbers r3 {\n        mov r3, 2\n    }\n    \
                   x += 1\n    halt\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("movq $2, %rbx"), "{x86}");
        assert!(x86.contains("addq $1"), "{x86}");
    }

    #[test]
    fn raw_clobbers_reject_a_visible_undeclared_destination() {
        let src = "_start:\n    let x = 1\n    raw clobbers r3 {\n        mov r1, 42\n    }\n    \
                   x += 1\n    r5 = x\n    halt\n";
        let err = generate(src, "x86_64").expect_err("undeclared destination");
        assert!(
            err.contains("writes `r1`") && err.contains("clobbers"),
            "{err}"
        );

        let declared = src.replace("clobbers r3", "clobbers rcx");
        let x86 = lower_ok(&declared, "x86_64");
        assert!(x86.contains("movq $42, %rcx"), "{x86}");
    }

    #[test]
    fn raw_clobbers_exclude_read_only_operands() {
        let src = "_start:\n    raw clobbers r3 {\n        mov r3, r1\n    }\n    halt\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("movq %rcx, %rbx"), "{x86}");
    }

    #[test]
    fn raw_clobbers_include_implicit_isa_effects() {
        let src = "_start:\n    raw clobbers r5 {\n        div r5, r6, 2\n    }\n    halt\n";
        let err = generate(src, "x86_64").expect_err("implicit register effects");
        assert!(err.contains("writes `r0`"), "{err}");

        let declared = src.replace("clobbers r5", "clobbers r5, r0, r1, r2");
        let x86 = lower_ok(&declared, "x86_64");
        assert!(x86.contains("idivq %rcx"), "{x86}");
    }

    #[test]
    fn raw_clobbers_check_the_selected_portable_site_row() {
        let src = "_start:\n    raw clobbers r3 {\n        target\n        mov r1, 42\n\
                   x86_64: nop\n        end target\n    }\n    halt\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("nop") && !x86.contains("$42"), "{x86}");

        let braced = src.replace("target\n", "target {\n").replace("end target {", "}");
        assert_eq!(lower_ok(&braced, "x86_64"), x86);
        let err = generate(src, "aarch64").expect_err("undeclared destination in fallback row");
        assert!(err.contains("writes `r1`"), "{err}");
    }

    #[test]
    fn boundary_register_must_exist() {
        let err =
            generate("_start:\n    let x = pin r99\n", "x86_64").expect_err("missing register");
        assert!(err.contains("r99"), "{err}");
    }

    #[test]
    fn symbolic_addr_and_label_as_address() {
        let src = "call defn use_ptr(p: Ptr) -> Int {\n    return 0\n}\n\
                   bootstrap Entry {\n    let a = addr(banner)\n    \
                   let b = use_ptr(banner)\n    halt\n}\n\
                   data {\n    banner: .asciz \"ok\\n\"\n}\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("leaq banner(%rip)"), "{x86}");
        assert!(x86.contains("call use_ptr"), "{x86}");
    }

    #[test]
    fn fn_calls_stage_abi_and_return() {
        let src = "call defn add(a: Int, b: Int) -> Int {\n    return a + b\n}\n\
                   bootstrap Entry {\n    let x = add(2, 3)\n    halt\n}\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("add:"), "{x86}");
        assert!(x86.contains("call add"), "{x86}");
        assert!(x86.contains("movq $2, %rdi"), "{x86}");
        assert!(x86.contains("movq $3, %rsi"), "{x86}");
        assert!(x86.contains("ret"), "{x86}");
    }

    #[test]
    fn fn_calls_another_fn_and_loop_body() {
        let src = "call defn inc(a: Int) -> Int {\n    return a + 1\n}\n\
                   call defn twice(a: Int) -> Int {\n    return inc(inc(a))\n}\n\
                   bootstrap Entry {\n    let x = twice(1)\n    halt\n}\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("call inc"), "{x86}");
        assert!(x86.contains("call twice"), "{x86}");
        assert!(x86.contains("ret"), "{x86}");
    }

    #[test]
    fn fn_uart_puts_shape_lowers() {
        let src = "call defn uart_puts(base: Ptr, msg: Ptr) -> Int {\n    let p = msg\n    \
                   loop {\n        let ch = Load(p)\n        when ch == 0: break\n        \
                   Store(ch, base)\n        p += 1\n    }\n    return 0\n}\n\
                   bootstrap Entry {\n    let r = uart_puts(0x10000000, 0x1000)\n    halt\n}\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("uart_puts:"), "{x86}");
        assert!(x86.contains("call uart_puts"), "{x86}");
        assert!(x86.contains("movq (%"), "{x86}");
        assert!(x86.contains("jmp"), "{x86}");
    }

    #[test]
    fn fn_void_auto_returns_and_accepts_engine_verbs() {
        let src = "call defn stop() {\n    DisableInterrupts\n    halt\n}\n\
                   bootstrap Entry {\n    stop()\n}\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("stop:"), "{x86}");
        assert!(x86.contains("call stop"), "{x86}");
        assert!(x86.contains("cli"), "{x86}");
        assert!(x86.contains("hlt"), "{x86}");
        assert!(x86.contains("ret"), "{x86}");
    }

    #[test]
    fn non_void_fn_without_return_is_loud() {
        let src = "call defn bad(a: Int) -> Int {\n    mov x, a\n}\n";
        let err = generate(src, "x86_64").expect_err("missing return");
        assert!(err.contains("no `return`"), "{err}");
    }

    #[test]
    fn return_outside_fn_is_loud() {
        let src = "_start:\n    return 1\n";
        let err = generate(src, "x86_64").expect_err("return in a label");
        assert!(err.contains("only legal inside a `call defn`"), "{err}");
    }

    #[test]
    fn boot_checklist_inline_puts_lowers_stack_free() {
        let src = "defn uart_puts(base: Ptr, msg: Ptr) {\n    let p = msg\n    \
                   loop {\n        let ch = Load(p)\n        when ch == 0: break\n        \
                   Store(ch, base)\n        p += 1\n    }\n}\n\
                   bootstrap Reset_Handler {\n    DisableInterrupts\n    \
                   uart_puts(0x10000000, banner)\n    halt\n}\n\
                   data {\n    banner: .asciz \"ok\\n\"\n}\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("leaq banner(%rip)"), "{x86}");
        assert!(x86.contains("cli"), "{x86}");
        assert!(x86.contains("hlt"), "{x86}");
        assert!(!x86.contains("call uart_puts"), "{x86}");
        assert!(!x86.contains("uart_puts:"), "{x86}");
        assert!(!x86.contains("pushq"), "{x86}");
    }

    #[test]
    fn inline_defn_expands_without_a_call() {
        let src = "defn grant_pmp() {\n    WriteControlReg(944, -1)\n    \
                   WriteControlReg(928, 15)\n}\n\
                   bootstrap Entry {\n    grant_pmp()\n    halt\n}\n";
        let rv = lower_ok(src, "riscv64");
        assert!(rv.contains("csrw 944,") && rv.contains("csrw 928,"), "{rv}");
        assert!(rv.contains(", -1") && rv.contains(", 15"), "{rv}");
        assert!(!rv.contains("call grant_pmp"), "{rv}");
        assert!(!rv.contains("grant_pmp:"), "{rv}");
        let err = generate(src, "x86_64").unwrap_err();
        assert!(err.contains("944") && err.contains("928"), "{err}");
    }

    #[test]
    fn trailing_break_fuses_into_the_back_edge() {
        // A loop whose last statement is `when cond: break` is bottom-tested:
        // one inverted conditional back-edge, no unconditional `jmp`.
        let src = "_start:\n    let n = 0\n    loop {\n        n += 1\n        \
                   when n == 10: break\n    }\n    halt\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("jne L_start__lpe"), "{x86}");
        assert!(!x86.contains("jmp L_start__lpe"), "{x86}");
        assert!(!x86.contains("je L_start__lpend"), "{x86}");
    }

    #[test]
    fn inline_defn_params_and_locals_expand() {
        let src = "defn blink(base: Ptr) {\n    let c = 66\n    loop {\n        \
                   when c > 68: break\n        Store(c, base)\n        c += 1\n    }\n}\n\
                   bootstrap Entry {\n    blink(0xB8000)\n    halt\n}\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("movq $753664"), "{x86}");
        assert!(x86.contains("movq $66"), "{x86}");
        assert!(!x86.contains("call blink"), "{x86}");
    }

    #[test]
    fn fn_keyword_is_rejected_with_fix() {
        let err = generate("fn foo() {\n    halt\n}\n", "x86_64").expect_err("fn removed");
        assert!(err.contains("`defn name(params)"), "{err}");
        assert!(err.contains("call defn"), "{err}");
    }

    #[test]
    fn inline_defn_return_is_rejected() {
        let err = generate(
            "defn bad() {\n    return\n}\nbootstrap Entry {\n    bad()\n}\n",
            "x86_64",
        )
        .expect_err("inline return");
        assert!(err.contains("only legal inside a `call defn`"), "{err}");
    }

    #[test]
    fn bootstrap_emits_entry_and_lowers_body() {
        let src = "bootstrap Reset_Handler {\n    mov x, 1\n    x += 1\n    halt\n}\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains(".global Reset_Handler"), "{x86}");
        assert!(x86.contains("Reset_Handler:"), "{x86}");
        assert!(x86.contains("movq $1"), "{x86}");
        assert!(x86.contains("addq $1"), "{x86}");
        assert!(x86.contains("hlt"), "{x86}");
    }

    #[test]
    fn duplicate_bootstrap_is_loud() {
        let src = "bootstrap A {\n    halt\n}\nbootstrap B {\n    halt\n}\n";
        let err = generate(src, "x86_64").expect_err("two bootstraps");
        assert!(err.contains("at most ONE"), "{err}");
    }

    #[test]
    fn data_block_infers_sections() {
        let src = "data {\n    banner: .asciz \"ok\\n\"\n    ticks: .quad 0\n}\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains(".section .rodata"), "{x86}");
        assert!(x86.contains("banner: .asciz \"ok\\n\""), "{x86}");
        assert!(x86.contains(".section .data"), "{x86}");
        assert!(x86.contains("ticks: .quad 0"), "{x86}");
    }

    #[test]
    fn data_block_explicit_section_wins() {
        let src = "data {\n    section .custom\n    blob: .byte 1, 2\n}\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains(".section .custom"), "{x86}");
        assert!(x86.contains("blob: .byte 1, 2"), "{x86}");
    }

    #[test]
    fn symbolic_label_lowers_through_the_allocator() {
        let src = "_start:\n    mov vga, 0xB8000\n    mov c, 66\n    loop {\n        \
                   when c > 68: break\n        store c, vga\n        vga += 2\n        \
                   c += 1\n    }\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("movq $753664"), "{x86}");
        assert!(x86.contains("movq $66"), "{x86}");
        assert!(x86.contains("cmpq $68"), "{x86}");
        assert!(x86.contains("jmp"), "{x86}");
        // No frame, no temp/copy: the parity fixes landed.
        assert!(!x86.contains("pushq"), "{x86}");
        assert!(x86.contains("addq $2"), "{x86}");
        assert!(x86.contains("addq $1"), "{x86}");
        assert!(x86.contains("jg L_start__lpend"), "{x86}");
    }

    #[test]
    fn symbolic_park_matches_stdlib_name() {
        let src = "_start:\n    Park\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("cli"), "{x86}");
        assert!(x86.contains("hlt"), "{x86}");
    }

    #[test]
    fn profile_import_supplies_constants_and_steps() {
        let src = "import \"std/bad/profiles/rv64-qemu-virt.bad\"\n\
                   defn banner(base: Ptr) {\n    uart_init(base)\n    uart_putc(base, 66)\n}\n\
                   bootstrap Entry {\n    banner(UART0)\n    halt\n}\n";
        let x86 = generate_with(
            src,
            "x86_64",
            false,
            Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))),
            true,
        )
        .unwrap();
        // 0x10000000 + 0x30 materializes into a register, then stores 0x101.
        assert!(x86.contains("movq $268435456"), "{x86}");
        assert!(x86.contains("movq $66"), "{x86}");
    }

    #[test]
    fn symbolic_body_allows_raw_zero_ops_and_engine_verbs() {
        let src = "_start:\n    mov x, 1\n    DisableInterrupts\n    halt\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("cli"), "{x86}");
        assert!(x86.contains("hlt"), "{x86}");
    }

    #[test]
    fn symbolic_while_lowers() {
        let src = "_start:\n    mov n, 3\n    while n > 0 {\n        n -= 1\n    }\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("cmpq $0"), "{x86}");
        assert!(x86.contains("subq $1"), "{x86}");
        assert!(x86.contains("jmp"), "{x86}");
    }

    #[test]
    fn else_is_rejected() {
        let src =
            "_start:\n    when 1 {\n        mov x, 1\n    } else {\n        mov x, 2\n    }\n";
        let err = generate(src, "x86_64").expect_err("`.bad` has no else");
        assert!(err.contains("no `else`"), "{err}");
    }

    #[test]
    fn symbolic_body_rejects_raw_instructions() {
        let src = "_start:\n    mov x, 1\n    mov r0, 1\n";
        let err = generate(src, "x86_64").expect_err("raw instruction in symbolic body");
        assert!(err.contains("physical register destination"), "{err}");
    }

    #[test]
    fn local_keyword_labels_scope_and_hygiene() {
        // `local loop:` scopes to the enclosing global label; plain
        // references resolve to the scoped symbol.
        let src = "section .text\nglobal _start\n_start:\n    jmp loop\nlocal loop:\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("L_start__loop:"), "{x86}");
        assert!(x86.contains("jmp L_start__loop"), "{x86}");
        assert!(!x86.contains("jmp loop"), "{x86}");

        // Defn locals stay hygienic per expansion.
        let src = "defn f\n    jmp done\nlocal done:\n    ret\n\
                   _start:\n    f\n    f\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("Lf__1__done:"), "{x86}");
        assert!(x86.contains("Lf__2__done:"), "{x86}");
        assert!(x86.contains("jmp Lf__1__done"), "{x86}");
        assert!(x86.contains("jmp Lf__2__done"), "{x86}");
    }

    #[test]
    fn local_label_outside_owner_is_loud() {
        let err = generate("local loop:\n    ret\n", "x86_64")
            .expect_err("local label outside an owner must be loud");
        assert!(err.contains("outside any label"), "{err}");
        assert!(err.contains("local name:"), "{err}");
    }

    #[test]
    fn real_register_spellings_resolve_per_target() {
        let x86 = lower_ok(
            "_start:\n    mov rax, 1\n    mov rdi, 2\n    ret\n",
            "x86_64",
        );
        assert!(x86.contains("movq $1, %rax"), "{x86}");
        assert!(x86.contains("movq $2, %rdi"), "{x86}");

        let arm = lower_ok("_start:\n    mov x0, 1\n    ret\n", "aarch64");
        assert!(arm.contains("ldr x0, =1"), "{arm}");

        let rv = lower_ok("_start:\n    mov a0, 1\n    ret\n", "riscv64");
        assert!(rv.contains("li a0, 1"), "{rv}");
    }

    #[test]
    fn real_register_on_wrong_target_is_loud() {
        let err = generate("_start:\n    mov rax, 1\n    ret\n", "aarch64")
            .expect_err("x86_64 register on aarch64 must be loud");
        assert!(err.contains("target-specific register"), "{err}");
        assert!(err.contains("x86_64"), "{err}");
    }

    #[test]
    fn template_self_moves_are_elided_but_raw_blocks_are_verbatim() {
        // Template-generated copy-then-op sequences drop the dead copy
        // when destination == source. Raw blocks bypass the filter.
        let asm = lower_ok(
            "_start:\n    add r0, r0, 1\n    sub r1, r1, 2\n    ret\n",
            "x86_64",
        );
        assert!(!asm.lines().any(|l| l.trim() == "movq %rax, %rax"), "{asm}");
        assert!(!asm.lines().any(|l| l.trim() == "movq %rcx, %rcx"), "{asm}");

        let raw = lower_ok(
            "_start:\n    ret\nraw x86_64\n    movq %rax, %rax\nend raw\n",
            "x86_64",
        );
        assert!(raw.lines().any(|l| l.trim() == "movq %rax, %rax"), "{raw}");
    }

    #[test]
    fn site_row_swaps_only_on_matching_target() {
        // 2026-10-01 (bad-site-blocks plan): the retired attached
        // exception, rewritten as a site — one row lowers per family,
        // and the default row validates through the core pipeline.
        let src = "_start:\n    target\n    add r0, r0, 1\n    \
                   x86_64: lea r0, [r1 + 1]\n    end target\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("leal") || x86.contains("lea"), "{}", x86);
        assert!(!x86.contains("addl") && !x86.contains("addq"), "{}", x86);
        let arm = lower_ok(src, "aarch64");
        assert!(arm.contains("add x0, x0, #1"), "{}", arm);
        assert!(!arm.contains("lea"), "{}", arm);
    }

    #[test]
    fn site_without_default_is_a_loud_capability_error() {
        let src = "_start:\n    target\n    ptx: bar.sync 0\n    end target\n    ret\n";
        let err = generate(src, "x86_64").unwrap_err();
        assert!(
            err.contains("no `x86_64:` row and no default") && err.contains("ptx"),
            "{err}"
        );
        // The matching family lowers it.
        let ptx = lower_ok(src, "ptx");
        assert!(ptx.contains("bar.sync 0;"), "{ptx}");
    }

    #[test]
    fn site_inside_a_defn_sequence_lowers_with_param_binding() {
        let src = "defn poke v\n    target\n    x86_64: movq $7, v\n    end target\n\n\
                   _start:\n    poke r2\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("movq $7,"), "{x86}");
    }

    #[test]
    fn sequence_defn_expands_with_param_binding() {
        let src = "defn push2 a, b\n    push a\n    push b\n\n_start:\n    push2 r0, r3\n    \
                   ret\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("pushq %rax"), "{}", x86);
        assert!(x86.contains("pushq %rbx"), "{}", x86);
    }

    #[test]
    fn branch_defn_picks_target_row_then_default() {
        // Offset access composes through add (core load/store take register
        // addresses; see bad-dialect.md "MVP scope").
        let src = "defn store_pair x, addr\n    target {\n    default: store x, addr; add r2, addr, 8; \
                   store x, r2\n    x86_64: movq [addr], x\n    }\n\n_start:\n    store_pair r0, \
                   r1\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(
            x86.contains("movq [%rcx], %rax"),
            "raw target row expected: {}",
            x86
        );
        assert!(!x86.contains("sd "), "{}", x86);
        let arm = lower_ok(src, "aarch64");
        assert!(arm.contains("str x0, [x1]"), "{}", arm);
        assert!(arm.contains("add x2, x1, #8"), "{}", arm);
        assert!(arm.contains("str x0, [x2]"), "{}", arm);
    }

    #[test]
    fn riscv_imm_form_picks_li_over_mv() {
        let riscv = lower_ok(
            "_start:\n    mov r0, 7\n    mov r0, r1\n    ret\n",
            "riscv64",
        );
        assert!(riscv.contains("li a0, 7"), "{}", riscv);
        assert!(riscv.contains("mv a0, a1"), "{}", riscv);
    }

    #[test]
    fn illegal_imm_materializes_through_scratch() {
        // aarch64 mul has no immediate form (marked `|-` in bad-isa.dbvl);
        // the assembler-plus path materializes it through x10, outside the
        // row's own x9 scratch.
        let arm = lower_ok("_start:\n    mul r0, r1, 3\n    ret\n", "aarch64");
        assert!(arm.contains("ldr x10, =3"), "{}", arm);
        assert!(arm.contains("mul x0, x1, x10"), "{}", arm);
        // The same op on x86_64 works (imulq takes immediates).
        lower_ok("_start:\n    mul r0, r1, 3\n    ret\n", "x86_64");
    }

    #[test]
    fn store_immediate_materializes_per_target() {
        let src = "_start:\n    store 66, r0\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("movq $66, %r11"), "{}", x86);
        assert!(x86.contains("movq %r11, (%rax)"), "{}", x86);
        let arm = lower_ok(src, "aarch64");
        assert!(arm.contains("ldr x10, =66"), "{}", arm);
        assert!(arm.contains("str x10, [x0]"), "{}", arm);
        let rv = lower_ok(src, "riscv64");
        assert!(rv.contains("li t2, 66"), "{}", rv);
        assert!(rv.contains("sd t2, 0(a0)"), "{}", rv);
        let thumb = lower_ok(src, "thumbv7m");
        assert!(thumb.contains("ldr r12, =66"), "{}", thumb);
        assert!(thumb.contains("str r12, [r0]"), "{}", thumb);
    }

    #[test]
    fn immediate_address_and_two_immediates_materialize() {
        // Address immediate: only the address rides a scratch.
        let arm_addr = lower_ok("_start:\n    store r0, 0x1000\n    ret\n", "aarch64");
        assert!(arm_addr.contains("ldr x10, =4096"), "{}", arm_addr);
        assert!(arm_addr.contains("str x0, [x10]"), "{}", arm_addr);

        // Two immediates: value in scratch 1, address in scratch 2.
        let arm_both = lower_ok("_start:\n    store 66, 0x1000\n    ret\n", "aarch64");
        assert!(arm_both.contains("ldr x10, =66"), "{}", arm_both);
        assert!(arm_both.contains("ldr x11, =4096"), "{}", arm_both);
        assert!(arm_both.contains("str x10, [x11]"), "{}", arm_both);

        // Scratch 1 is the value register: the address takes scratch 2.
        let arm_pick2 = lower_ok("_start:\n    store r10, 0x1000\n    ret\n", "aarch64");
        assert!(arm_pick2.contains("ldr x11, =4096"), "{}", arm_pick2);
        assert!(arm_pick2.contains("str x10, [x11]"), "{}", arm_pick2);
    }

    #[test]
    fn symbol_in_non_sym_op_is_rejected_with_fix() {
        let err = generate(
            "_start:\n    mov r0, msg\n    ret\n\n\
                            section .data\nmsg: .asciz \"x\"\n",
            "x86_64",
        )
        .unwrap_err();
        assert!(err.contains("addr d, msg"), "{}", err);
    }

    #[test]
    fn unmapped_register_is_a_loud_error() {
        // r14/r15 do not exist on x86_64 (16 GPRs).
        let err = generate("_start:\n    mov r14, r0\n    ret\n", "x86_64").unwrap_err();
        assert!(err.contains("r14"), "{}", err);
        // Same register is fine on aarch64.
        lower_ok("_start:\n    mov r14, r0\n    ret\n", "aarch64");
    }

    #[test]
    fn unknown_mnemonic_names_known_ops() {
        let err = generate("_start:\n    frobnicate r0\n", "x86_64").unwrap_err();
        assert!(
            err.contains("frobnicate") && err.contains("not a core op"),
            "{}",
            err
        );
    }

    #[test]
    fn arity_mismatch_is_rejected() {
        let err = generate("_start:\n    mov r0\n", "x86_64").unwrap_err();
        assert!(err.contains("takes 2 operand(s), got 1"), "{}", err);
    }

    #[test]
    fn preservation_requires_evidence_from_the_body() {
        let direct = "_start: [r10 preserved]\n    mov r10, 5\n    ret\n";
        let err = generate(direct, "x86_64").unwrap_err();
        assert!(err.contains("not restored"), "{err}");
        let alias = "alias output = r10\n_start: [r10 preserved]\n    mov output, 5\n    ret\n";
        let err = generate(alias, "x86_64").unwrap_err();
        assert!(err.contains("not restored"), "{err}");
        for body in [
            "nop\n    ret",
            "push r10\n    mov r10, 5\n    pop r10\n    ret",
            "push2 r10, r0\n    mov r10, 5\n    pop2 r0, r10\n    ret",
        ] {
            let source = format!("_start: [r10 preserved]\n    {body}\n");
            let asm = lower_ok(&source, "x86_64");
            assert!(asm.contains("entry value reaches the return"), "{asm}");
        }
    }

    #[test]
    fn preservation_does_not_count_saves_without_checking_effects() {
        let ok = "_start: [r0 preserved]\n    push r0\n    mov r0, 1\n    pop r0\n    ret\n";
        lower_ok(ok, "x86_64");
        for body in [
            "mov r0, 1\n    ret",
            "push r0\n    mov r0, 1\n    ret\n    pop r0",
            "push2 r0, r1\n    mov r0, 1\n    pop2 r0, r1\n    ret",
            "push r0\n    store r1, sp\n    pop r0\n    ret",
            "push r0\n    mov r0, 1\n    jmp .done\n    pop r0\n.done:\n    ret",
        ] {
            let source = format!("_start: [r0 preserved]\n    {body}\n");
            let err = generate(&source, "x86_64").unwrap_err();
            assert!(err.contains("unproven") && err.contains("push r0"), "{err}");
        }
    }

    #[test]
    fn valid_contract_checks_register_existence() {
        lower_ok("_start: [r0 valid]\n    ret\n", "x86_64");
        let err = generate("_start: [r14 valid]\n    ret\n", "x86_64").unwrap_err();
        assert!(err.contains("does not exist"), "{}", err);
    }

    #[test]
    fn defn_recursion_is_cycle_guarded() {
        let err = generate("defn a x\n    a x\n\n_start:\n    a r0\n", "x86_64").unwrap_err();
        assert!(
            err.contains("expansion depth") || err.contains("recursive"),
            "{}",
            err
        );
    }

    #[test]
    fn alias_resolves_through_register_table() {
        let asm = lower_ok(
            "alias out = r0\n_start:\n    mov out, 9\n    ret\n",
            "x86_64",
        );
        assert!(asm.contains("movq $9, %rax"), "{}", asm);
    }

    #[test]
    fn assemble_produces_object_file() {
        let asm = lower_ok(THREE_WAY, "x86_64");
        let out = test_dir("assemble").join("t.o");
        assemble(&asm, "x86_64", &out).expect("assemble failed");
        let bytes = std::fs::read(&out).unwrap();
        std::fs::remove_file(&out).ok();
        assert_eq!(&bytes[..4], b"\x7fELF");
    }
}

#[cfg(test)]
mod appgrade_tests {
    use super::tests::lower_ok;
    use super::*;

    #[test]
    fn signed_and_unsigned_branch_families() {
        let src = "loop:\n    jlt r0, r1, loop\n    jhs r0, r1, loop\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("jl loop"), "{}", x86);
        assert!(x86.contains("jae loop"), "{}", x86);
        let arm = lower_ok(src, "aarch64");
        assert!(
            arm.contains("b.lt loop") && arm.contains("b.hs loop"),
            "{}",
            arm
        );
        let riscv = lower_ok(src, "riscv64");
        assert!(riscv.contains("blt a0, a1, loop"), "{}", riscv);
        assert!(riscv.contains("bgeu a0, a1, loop"), "{}", riscv);
    }

    #[test]
    fn indexed_branch_respects_source_and_both_successors() {
        let src = ".const TOP 63\nf:\n    jset r10, TOP, .yes\n    ret\n.yes:\n    ret\n";
        let rv = lower_ok(src, "riscv64");
        assert!(rv.contains("slli t3, t2, (63-63)"), "{rv}");
        let busy = "f:\n    jclear r0, 7, .yes\n    mov r0, r10\n    ret\n.yes:\n    mov r0, r11\n    ret\n";
        assert!(
            generate(busy, "riscv64")
                .unwrap_err()
                .contains("no free materialization")
        );
        let ptx = super::tests::kernel("start:\n    jset r0, 63, start\n    jclear r1, 0, start\n");
        assert!(ptx.ptx_text.contains("bfe.u64 %bit64, %rd0, 63, 1"));
    }

    #[test]
    fn equality_migration_keeps_both_inputs_and_zero_uses_no_scratch() {
        for (old, fix) in [
            ("jz r0, 7, L", "jeq r0, 7, L"),
            ("jnz r0, 0, L", "jnz r0, L"),
            ("jnz r0, r1, L", "jne r0, r1, L"),
            ("JumpIfZero r0, 0, L", "jz r0, L"),
        ] {
            let src = format!("alias JumpIfZero = jz\nL:\n    {old}\n");
            let err = generate(&src, "riscv64").unwrap_err();
            assert!(err.contains(&format!("use `{fix}`")), "{err}");
        }
        let src = "L:\n    jz r10, L\n    jnz r11, L\n    ret\n";
        let rv = lower_ok(src, "riscv64");
        assert!(
            rv.contains("beq t2, zero, L") && rv.contains("bne t3, zero, L"),
            "{rv}"
        );
        assert!(!rv.contains("li "), "{rv}");
        assert!(generate("L:\n    jeq r0, L\n", "x86_64").is_err());
    }

    #[test]
    fn riscv_branch_immediates_preserve_inputs_and_order() {
        // r8 is t0. The old immediate templates overwrote it before comparison.
        for (op, branch) in [
            ("jeq", "beq t0, t2"),
            ("jne", "bne t0, t2"),
            ("jlt", "blt t0, t2"),
            ("jle", "ble t0, t2"),
            ("jgt", "bgt t0, t2"),
            ("jge", "bge t0, t2"),
            ("jlo", "bltu t0, t2"),
            ("jls", "bgeu t2, t0"),
            ("jhi", "bltu t2, t0"),
            ("jhs", "bgeu t0, t2"),
        ] {
            let src = format!("l:\n    {op} r8, 3, l\n    ret\n");
            let asm = lower_ok(&src, "riscv64");
            assert!(
                asm.contains(&format!("li t2, 3\n{branch}, l")),
                "{op}: {asm}"
            );
        }
    }

    #[test]
    fn riscv_branch_immediates_respect_scratch_aliases() {
        for (input, reg, scratch) in [
            ("r0", "a0", "t2"),
            ("r10", "t2", "t3"),
            ("t2", "t2", "t3"),
            ("value", "t2", "t3"),
            ("r11", "t3", "t2"),
        ] {
            let src = format!("alias value = r10\nl:\n    jeq {input}, 0, l\n    ret\n");
            let asm = lower_ok(&src, "riscv64");
            let expected = format!("li {scratch}, 0\nbeq {reg}, {scratch}, l");
            assert!(asm.contains(&expected), "{input}: {asm}");
        }
    }

    #[test]
    fn branch_materialization_proves_only_a_fixed_frame() {
        let src = "f: [frame: 0]\n    jeq r10, 3, .done\n.done:\n    ret\n";
        let asm = lower_ok(src, "riscv64");
        assert!(asm.contains("li t3, 3"), "{asm}");
        let preserve = src.replace("frame: 0", "r11 preserved");
        let err = generate(&preserve, "riscv64").unwrap_err();
        assert!(err.contains("outside the straight-line proof"), "{err}");
        let skip = src.replace(".done:\n", "    push r0\n    pop r0\n.done:\n");
        let err = generate(&skip, "riscv64").unwrap_err();
        assert!(err.contains("stack effects"), "{err}");
    }

    #[test]
    fn scratch_liveness_follows_both_edges_and_aliases() {
        for tail in [
            "    mov r0, saved\n.done:\n    ret",
            "    ret\n.done:\n    mov r0, t2\n    ret",
            "    ret\n.done:\n    jmp read\nread:\n    mov r0, r10\n    ret",
        ] {
            let src = format!("alias saved = r10\nf:\n    jeq r0, 3, .done\n{tail}\n");
            let asm = lower_ok(&src, "riscv64");
            assert!(asm.contains("li t3, 3\nbeq a0, t3"), "{asm}");
        }
    }

    #[test]
    fn scratch_liveness_reaches_loop_header_and_stops_at_overwrite() {
        let src = "f:\n.loop:\n    add r0, r0, r10\n    jne r0, 3, .loop\n    ret\n";
        assert!(lower_ok(src, "riscv64").contains("li t3, 3"));
        let src = "f:\n    mul r0, r1, 5\n    mov r10, 4\n    add r0, r10, r11\n    ret\n";
        assert!(lower_ok(src, "riscv64").contains("li t2, 5"));
    }

    #[test]
    fn scratch_liveness_rejects_split_pressure_and_opaque_transfers() {
        for tail in [
            "    mov r0, r10\n    ret\n.done:\n    mov r0, r11\n    ret",
            "    ret\n.done:\n    jmp unknown",
        ] {
            let src = format!("f:\n    jeq r0, 3, .done\n{tail}\n");
            let error = generate(&src, "riscv64").unwrap_err();
            assert!(
                error.contains("no free materialization")
                    && error.contains("r10")
                    && error.contains("r11"),
                "{error}"
            );
        }
    }

    #[test]
    fn scratch_liveness_distinguishes_expansions_and_constant_arguments() {
        let src = ".const K 3\ndefn scale x\n    mul r0, r1, x\n\nf:\n    scale K\n    mov r0, r10\n    mov r11, 9\n    scale K\n    mov r0, r11\n    ret\n";
        let asm = lower_ok(src, "riscv64");
        assert!(asm.contains("li t3, 3\nmul a0, a1, t3"), "{asm}");
        assert!(asm.contains("li t2, 3\nmul a0, a1, t2"), "{asm}");
    }

    #[test]
    fn scratch_liveness_preserves_store_addresses_and_dividends() {
        let src = "f:\n    mod r0, r8, 3\n    stb 7, r8\n    sth 5, r8\n    ret\n";
        let asm = lower_ok(src, "riscv64");
        assert!(asm.contains("rem a0, t0, t2"), "{asm}");
        assert!(asm.contains("sb t2, 0(t0)"), "{asm}");
        assert!(asm.contains("sh t2, 0(t0)"), "{asm}");
        let asm = lower_ok("f:\n    stb 3, r9\n    mov r0, x10\n    ret\n", "aarch64");
        assert!(asm.contains("strb w11, [x9]"), "{asm}");
        let asm = lower_ok("f:\n    sth 3, r12\n    ret\n", "thumbv7m");
        assert!(asm.contains("strh r3, [r12]"), "{asm}");
    }

    #[test]
    fn scratch_liveness_preserves_call_inputs_and_fences_unknown_code() {
        let src = "f:\n    mul r0, r1, 5\n    call consume\n    ret\nconsume:\n    mov r0, r10\n    ret\n";
        assert!(lower_ok(src, "riscv64").contains("li t3, 5"));
        let src =
            "f:\n    mul r0, r1, 5\n    target\n    nop\n    riscv64: nop\n    end target\n    ret\n";
        let err = generate(src, "riscv64").unwrap_err();
        assert!(err.contains("no free materialization"), "{err}");
        assert!(lower_ok(src, "aarch64").contains("ldr x10, =5"));
    }

    #[test]
    fn fixed_counts_preserve_value_and_count_until_consumed() {
        for (src, expected) in [
            (
                "shl r1, r2, r0",
                "movq %rdx, %r11\nmovq %rax, %rcx\nshlq %cl, %r11\nmovq %r11, %rcx",
            ),
            (
                "shr r4, rcx, r4",
                "movq %rcx, %r11\nmovq %rsi, %rcx\nshrq %cl, %r11\nmovq %r11, %rsi",
            ),
            (
                "sar count, 17, r1",
                "movq $17, %r11\nsarq %cl, %r11\nmovq %r11, %rcx",
            ),
            ("shl r1, 17, 3", "movq $17, %rcx\nshlq $3, %rcx"),
            ("shr r1, rcx, count", "f:\nshrq %cl, %rcx"),
            ("sar r1, r0, r9", "sarq %cl, %r10\nmovq %r10, %rcx"),
        ] {
            let asm = lower_ok(
                &format!("alias count = r1\nf:\n    {src}\n    ret\n"),
                "x86_64",
            );
            assert!(asm.contains(expected), "{src}: {asm}");
        }
    }

    #[test]
    fn high_products_commute_before_staging_remaining_literals() {
        for (src, expected) in [
            ("mulhi r2, r1, rax", "f:\nimulq %rcx"),
            ("mulhiu r4, r1, 9", "movq $9, %rax\nmulq %rcx"),
            ("mulhi r4, 9, r0", "movq $9, %r11\nimulq %r11"),
            ("mulhiu r4, 6, 9", "movq $6, %r11\nmovq $9, %rax\nmulq %r11"),
        ] {
            let asm = lower_ok(&format!("f:\n    {src}\n    ret\n"), "x86_64");
            assert!(asm.contains(expected), "{src}: {asm}");
        }
    }

    #[test]
    fn count_shift_reuses_only_a_dead_value_input_under_pressure() {
        let src = "f:\n    shl r1, r8, r9\n    mov r0, r1\n    ret\n";
        let asm = lower_ok(src, "x86_64");
        assert!(
            asm.contains("movq %r11, %rcx\nshlq %cl, %r10\nmovq %r10, %rcx"),
            "{asm}"
        );
        let live = src.replace("mov r0, r1", "mov r0, r8");
        let err = generate(&live, "x86_64").unwrap_err();
        assert!(err.contains("no free materialization"), "{err}");
    }

    #[test]
    fn staged_results_and_product_inputs_respect_live_scratch() {
        for op in ["shl r1, r2, r0", "mulhi r2, r0, 7"] {
            let src = format!("f:\n    {op}\n    mov r0, r9\n    ret\n");
            let asm = lower_ok(&src, "x86_64");
            assert!(asm.contains("%r10"), "{asm}");
            let blocked = src.replace("mov r0, r9", "add r0, r9, r8");
            let err = generate(&blocked, "x86_64").unwrap_err();
            assert!(err.contains("no free materialization"), "{err}");
        }
        let store = lower_ok("f:\n    store 7, r1\n    ret\n", "x86_64");
        assert!(
            store.contains("movq $7, %r11\nmovq %r11, (%rcx)"),
            "{store}"
        );
    }

    #[test]
    fn logic_and_shift_ops() {
        let src = "s:\n    and r0, r1, 15\n    xor r2, r2, r2\n    shl r3, r3, 4\n    \
                   shl r4, r4, r5\n    not r6, r7\n    neg r8, r9\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("andq $15, %rax"), "{}", x86);
        assert!(x86.contains("shlq $4, %rbx"), "{}", x86);
        let joined = x86.replace('\n', "; ");
        assert!(
            joined.contains("movq %rdi, %rcx; shlq %cl"),
            "variable shift uses %cl: {}",
            x86
        );
        assert!(x86.contains("notq %r8"), "{}", x86);
        let riscv = lower_ok(src, "riscv64");
        assert!(riscv.contains("andi a0, a1, 15"), "{}", riscv);
        assert!(riscv.contains("slli a3, a3, 4"), "{}", riscv);
        assert!(riscv.contains("xori a6, a7, -1"), "{}", riscv);
    }

    #[test]
    fn destructive_templates_preserve_inputs() {
        for (op, native) in [
            ("xor", "xorq"),
            ("and", "andq"),
            ("or", "orq"),
            ("mul", "imulq"),
        ] {
            let asm = lower_ok(&format!("t:\n    {op} r1, r2, r1\n    ret\n"), "x86_64");
            assert!(asm.contains(&format!("{native} %rdx, %rcx")), "{asm}");
            assert!(!asm.contains("movq"), "{asm}");
        }
        let alias = lower_ok(
            "alias out = r1\nt:\n    xor out, r2, r1\n    sextb r0, out\n    ret\n",
            "x86_64",
        );
        assert!(alias.contains("xorq %rdx, %rcx"));
        assert!(alias.contains("movsbq %cl, %rax"));
        let src = "t:\n    sub r1, r2, r1\n    ret\n";
        assert!(generate(src, "x86_64").unwrap_err().contains("right input"));
        assert!(lower_ok(src, "aarch64").contains("sub x1, x2, x1"));
        let asm = lower_ok(
            "t:\n    xor r1, r2, r0\n    and r1, r1, 7\n    sltu r2, r0, r1\n    ret\n",
            "x86_64",
        );
        assert!(asm.contains("movq %rdx, %rcx"));
        assert!(asm.contains("andq $7, %rcx"));
        assert!(!asm.contains("xorq %rax, %rax"));
    }

    #[test]
    fn extension_width_and_signedness() {
        let named = lower_ok(
            "t:\n    sextb sample, 255\n    zexth result, sample\n    ret\n",
            "x86_64",
        );
        assert!(
            named.contains("movsbq") && named.contains("movzwq"),
            "{named}"
        );
        let mixed = generate("t:\n    sextb sample, r1\n    ret\n", "x86_64").unwrap_err();
        assert!(mixed.contains("physical register"), "{mixed}");
        let src =
            "t:\n    zextb r0, r1\n    sextb r0, r0\n    zexth r0, r1\n    sexth r0, r0\n    ret\n";
        for (target, parts) in [
            (
                "x86_64",
                ["movzbq %cl", "movsbq %al", "movzwq %cx", "movswq %ax"],
            ),
            ("aarch64", ["uxtb w0", "sxtb x0", "uxth w0", "sxth x0"]),
            ("thumbv7m", ["uxtb r0", "sxtb r0", "uxth r0", "sxth r0"]),
            (
                "riscv64",
                [
                    "andi a0, a1, 255",
                    "srai a0, a0, 56",
                    "srli a0, a0, 48",
                    "srai a0, a0, 48",
                ],
            ),
        ] {
            let asm = lower_ok(src, target);
            assert!(
                parts.iter().all(|part| asm.contains(part)),
                "{target}: {asm}"
            );
        }
    }

    #[test]
    fn fixed_inputs_protect_divisors_before_implicit_writes() {
        for (op, name, physical) in [
            ("div", "r0", "%rax"),
            ("div", "rdx", "%rdx"),
            ("div", "den", "%rdx"),
            ("mod", "r0", "%rax"),
            ("mod", "rdx", "%rdx"),
            ("mod", "den", "%rdx"),
        ] {
            let src = format!("alias den = r2\nf:\n    {op} r4, r1, {name}\n    ret\n");
            let asm = lower_ok(&src, "x86_64");
            let expected = format!("movq {physical}, %r11\nmovq %rcx, %rax\ncqto\nidivq %r11");
            assert!(asm.contains(&expected), "{src}: {asm}");
        }
        for op in ["div", "mod"] {
            let src = format!("f:\n    {op} r4, r1, 5\n    ret\n");
            let asm = lower_ok(&src, "x86_64");
            assert!(
                asm.contains("movq %rcx, %rax\nmovq $5, %rcx\ncqto\nidivq %rcx"),
                "{asm}"
            );
        }
    }

    #[test]
    fn fixed_inputs_respect_liveness_and_leave_safe_registers_alone() {
        let src = "f:\n    div r4, r1, r2\n    mov r0, r9\n    ret\n";
        let asm = lower_ok(src, "x86_64");
        assert!(asm.contains("movq %rdx, %r10"), "{asm}");
        let safe = lower_ok("f:\n    div r4, r0, r1\n    ret\n", "x86_64");
        assert!(safe.starts_with("f:\ncqto\nidivq %rcx"), "{safe}");
        let reuse = lower_ok(
            "f:\n    mod r8, r9, r2\n    mov r0, r8\n    ret\n",
            "x86_64",
        );
        assert!(
            reuse.contains("movq %rdx, %r10\nmovq %r11, %rax"),
            "{reuse}"
        );
        let literal = lower_ok("f:\n    div r4, 17, r1\n    ret\n", "x86_64");
        assert!(
            literal.contains("movq $17, %rax\ncqto\nidivq %rcx"),
            "{literal}"
        );
        let blocked = src.replace("mov r0, r9", "add r0, r9, r8");
        let err = generate(&blocked, "x86_64").unwrap_err();
        assert!(err.contains("no free materialization"), "{err}");
    }

    #[test]
    fn math_ops_mod_mulhi_slt() {
        // x86 has a distinct immediate template. RV64 and AArch64 use
        // the shared materializer for a constant divisor.
        let src = "m:\n    mod r0, r1, r2\n    mulhi r3, r4, r5\n    slt r6, r7, 7\n    \
                   sltu r8, r9, r10\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        let joined = x86.replace('\n', "; ");
        assert!(
            joined.contains("movq %rdx, %r10; movq %rcx, %rax; cqto; idivq %r10; movq %rdx, %rax"),
            "{}",
            x86
        );
        assert!(
            joined.contains("cmpq $7, %r9; setl %al; movzbq %al, %r8"),
            "{}",
            x86
        );
        let arm = lower_ok(src, "aarch64");
        let aj = arm.replace('\n', "; ");
        assert!(
            aj.contains("sdiv x0, x1, x2; msub x0, x0, x2, x1"),
            "{}",
            arm
        );
        assert!(arm.contains("smulh x3, x4, x5"), "{}", arm);
        assert!(arm.contains("cset x6, lt"), "{}", arm);
        let riscv = lower_ok(src, "riscv64");
        assert!(riscv.contains("rem a0, a1, a2"), "{}", riscv);
        assert!(riscv.contains("mulh a3, a4, a5"), "{}", riscv);
        assert!(riscv.contains("slti a6, a7, 7"), "{}", riscv);
    }

    #[test]
    fn remainder_quotient_preserves_aliases_and_materialized_inputs() {
        for (target, operation, expected) in [
            (
                "aarch64",
                "mod r0, r9, r2",
                "sdiv x0, x9, x2\nmsub x0, x0, x2, x9",
            ),
            (
                "aarch64",
                "mod r1, r1, 5",
                "ldr x10, =5\nsdiv x11, x1, x10\nmsub x1, x11, x10, x1",
            ),
            ("aarch64", "mod r10, r10, r1", "sdiv x11, x10, x1"),
            (
                "thumbv7m",
                "mod r2, r1, r2",
                "sdiv r12, r1, r2\nmls r2, r12, r2, r1",
            ),
            (
                "thumbv7m",
                "mod r1, r1, r2",
                "sdiv r12, r1, r2\nmls r1, r12, r2, r1",
            ),
        ] {
            let asm = lower_ok(&format!("f:\n    {operation}\n    ret\n"), target);
            assert!(asm.contains(expected), "{asm}");
        }
    }

    #[test]
    fn implicit_temporaries_follow_successor_liveness() {
        for (target, op, expected) in [
            ("aarch64", "fmov f0, 1.5", "adrp x11, .Lfloat_0"),
            ("riscv64", "fmov f0, 1.5", "lla t3, .Lfloat_0"),
            ("riscv64", "writecr 768, 8", "li t3, 8\ncsrw 768, t3"),
            ("riscv64", "fjz f0, f1, .out", "feq.d t3, fa0, fa1"),
        ] {
            let src = format!("f:\n    {op}\n    nop\n.out:\n    mov r0, r10\n    ret\n");
            let asm = lower_ok(&src, target);
            assert!(asm.contains(expected), "{asm}");
        }
        let src = "f:\n    fjlt f0, f1, .out\n    mov r0, r11\n    ret\n.out:\n    mov r0, r10\n    ret\n";
        let err = generate(src, "riscv64").unwrap_err();
        assert!(err.contains("no free materialization"), "{err}");
    }

    #[test]
    fn aarch64_mod_imm_materializes_through_scratch() {
        let arm = lower_ok("m:\n    mod r0, r1, 10\n    ret\n", "aarch64");
        assert!(arm.contains("ldr x10, =10"), "{}", arm);
        // The distinct output holds the quotient; the divisor stays x10.
        assert!(arm.contains("sdiv x0, x1, x10"), "{}", arm);
        assert!(arm.contains("msub x0, x0, x10, x1"), "{}", arm);
    }

    #[test]
    fn subwidth_memory_and_width_tokens() {
        let src = "w:\n    ldb r0, r1\n    ldub r2, r1\n    ldh r3, r1\n    stb r4, r1\n    \
                   sth r5, r1\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("movsbq (%rcx), %rax"), "{}", x86);
        assert!(
            x86.contains("movb %sil, (%rcx)"),
            "stb uses r4.w8=%sil: {}",
            x86
        );
        assert!(x86.contains("movw %di, (%rcx)"), "{}", x86);
        let arm = lower_ok(src, "aarch64");
        assert!(
            arm.contains("ldrsb w0, [x1]"),
            "aarch64 byte loads write a w-register: {}",
            arm
        );
        assert!(arm.contains("strb w4, [x1]"), "{}", arm);
        assert!(arm.contains("strh w5, [x1]"), "{}", arm);
        let riscv = lower_ok(src, "riscv64");
        assert!(
            riscv.contains("lb a0, 0(a1)") && riscv.contains("sb a4, 0(a1)"),
            "{}",
            riscv
        );
    }

    #[test]
    fn loadoff_storeoff_and_bare_disp_ref() {
        let src = "o:\n    loadoff r0, r1, 8\n    storeoff r2, r1, 16\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(
            x86.contains("movq 8(%rcx), %rax"),
            "bare $N! strips the $ prefix: {}",
            x86
        );
        assert!(x86.contains("movq %rdx, 16(%rcx)"), "{}", x86);
        let arm = lower_ok(src, "aarch64");
        assert!(
            arm.contains("ldr x0, [x1, #8]") && arm.contains("str x2, [x1, #16]"),
            "{}",
            arm
        );
        let riscv = lower_ok(src, "riscv64");
        assert!(
            riscv.contains("ld a0, 8(a1)") && riscv.contains("sd a2, 16(a1)"),
            "{}",
            riscv
        );
    }

    #[test]
    fn push2_pop2_first_param_is_higher_address() {
        let src = "s:\n    push2 r0, r1\n    pop2 r0, r1\n    ret\n";
        let arm = lower_ok(src, "aarch64");
        assert!(arm.contains("stp x1, x0, [sp, #-16]!"), "{}", arm);
        assert!(arm.contains("ldp x1, x0, [sp], #16"), "{}", arm);
        let x86 = lower_ok(src, "x86_64");
        assert!(
            x86.contains("pushq %rax") && x86.contains("pushq %rcx"),
            "{}",
            x86
        );
        assert!(
            x86.contains("popq %rcx") && x86.contains("popq %rax"),
            "{}",
            x86
        );
    }

    #[test]
    fn fp_sign_edits_use_an_available_integer_temporary() {
        let src = "f:\n    fneg f0, f0\n    fabs f1, f0\n    mov r0, r9\n    ret\n";
        let asm = lower_ok(src, "x86_64");
        assert!(asm.contains("btcq $(63), %r10"), "{asm}");
        assert!(asm.contains("btrq $(63), %r10"), "{asm}");
        assert!(!asm.contains("$<63>"));
    }

    #[test]
    fn fp_ops_and_register_classes() {
        let src = "f:\n    fadd f0, f1, f2\n    fneg f3, f4\n    fmul f5, f0, f1\n    \
                   itof f6, r0\n    ftoi r1, f6\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        let joined = x86.replace('\n', "; ");
        assert!(
            joined.contains("movsd %xmm1, %xmm0; addsd %xmm2, %xmm0"),
            "{}",
            x86
        );
        assert!(x86.contains("cvtsi2sdq %rax, %xmm6"), "{}", x86);
        let arm = lower_ok(src, "aarch64");
        assert!(arm.contains("fadd d0, d1, d2"), "{}", arm);
        assert!(arm.contains("scvtf d6, x0"), "{}", arm);
        let riscv = lower_ok(src, "riscv64");
        assert!(riscv.contains("fadd.d fa0, fa1, fa2"), "{}", riscv);
        assert!(riscv.contains("fcvt.d.l fa6, a0"), "{}", riscv);
    }

    #[test]
    fn fp_branch_family_mirrors_j() {
        let src = "fl:\n    fjlt f0, f1, fl\n    fjge f2, f3, fl\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        let joined = x86.replace('\n', "; ");
        assert!(joined.contains("ucomisd %xmm1, %xmm0; jb fl"), "{}", x86);
        let arm = lower_ok(src, "aarch64");
        let joined = arm.replace('\n', "; ");
        assert!(joined.contains("fcmp d0, d1; b.mi fl"), "{}", arm);
        let riscv = lower_ok(src, "riscv64");
        let rj = riscv.replace('\n', "; ");
        assert!(
            rj.contains("flt.d t2, fa0, fa1; bne t2, zero, fl"),
            "{}",
            riscv
        );
        assert!(
            rj.contains("fle.d t2, fa3, fa2; bne t2, zero, fl"),
            "{}",
            riscv
        );
    }

    #[test]
    fn floating_register_preservation_requires_body_evidence() {
        let ok = "g: [f8 preserved]\n    fmov f0, f1\n    ret\n";
        lower_ok(ok, "aarch64");
        let bad = "g: [f8 preserved]\n    fmov f8, f0\n    ret\n";
        let err = generate(bad, "aarch64").unwrap_err();
        assert!(err.contains("not restored"), "{err}");
    }
}

#[cfg(test)]
mod phase_b_tests {
    use super::tests::lower_ok;
    use super::*;

    #[test]
    fn const_directive_feeds_expressions() {
        let src = ".const MAX_ROWS 64\n.const LIMIT MAX_ROWS * 4 - 1\n\
                   _start:\n    mov r0, LIMIT\n    mov r1, MAX_ROWS >> 2\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("movq $255, %rax"), "{}", x86);
        assert!(x86.contains("movq $16, %rcx"), "{}", x86);
    }

    #[test]
    fn const_cycle_is_a_loud_error() {
        let src = ".const A B + 1\n.const B A + 1\n_start:\n    mov r0, A\n    ret\n";
        let err = generate(src, "x86_64").unwrap_err();
        assert!(err.contains("const cycle"), "{}", err);
    }

    #[test]
    fn struct_layout_computes_field_offsets() {
        let src = ".const RIDE_SIZE 12\n.struct Ride\n.field excitement, 8\n.field \
                   nausea, RIDE_SIZE - 8\n.field level, 1\n.end\n\
                   _start:\n    loadoff r0, r1, Ride.nausea\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        // excitement: 0 (size 8) → nausea at 8 (size 4) → level at 12.
        assert!(x86.contains("movq 8(%rcx), %rax"), "{}", x86);
    }

    #[test]
    fn struct_size_const_lands() {
        let src = ".struct P\n.field x, 4\n.field y, 4\n.end\n.const HALF P.size / 2\n\
                   _start:\n    mov r0, HALF\n    ret\n";
        let asm = lower_ok(src, "x86_64");
        assert!(asm.contains("movq $4, %rax"), "{}", asm);
    }

    #[test]
    fn expr_operands_evaluate_at_use() {
        let src = ".const BASE 4096\n_start:\n    mov r0, BASE + 16\n    loadoff r1, r2, \
                   BASE / 2\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("movq $4112, %rax"), "{}", x86);
        assert!(x86.contains("movq 2048(%rdx), %rcx"), "{}", x86);
    }

    #[test]
    fn register_param_inside_expr_is_a_type_error() {
        let src = "defn f x\n    mov r0, x + 1\n    ret\n\n_start:\n    f r3\n    ret\n";
        let err = generate(src, "x86_64").unwrap_err();
        assert!(err.contains("REGISTER"), "{}", err);
    }

    #[test]
    fn local_labels_scope_and_resolve() {
        let src = "foo:\n.loop:\n    jne r0, 1, .loop\n    ret\n\nbar:\n.loop:\n    jne \
                   r1, 1, .loop\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("Lfoo__loop:"), "{}", x86);
        assert!(x86.contains("jne Lfoo__loop"), "{}", x86);
        assert!(x86.contains("Lbar__loop:"), "{}", x86);
        assert!(x86.contains("jne Lbar__loop"), "{}", x86);
        assert!(!x86.contains(".loop"), "{}", x86);
    }

    #[test]
    fn word_relocation_passes_through() {
        let src = "section .text\nglobal _start\n_start:\n    ret\n\nsection .data\n\
                   table: .word _start\n     .word 42\n";
        let asm = lower_ok(src, "x86_64");
        assert!(asm.contains("table: .word _start"), "{}", asm);
        assert!(asm.contains(".word 42"), "{}", asm);
    }
}

#[cfg(test)]
mod phase_c_tests {
    use super::tests::lower_ok;
    use super::*;

    #[test]
    fn abi_args_map_per_target() {
        let (_, regs) = registries();
        let x86 = regs.abi_args("x86_64");
        assert_eq!(x86, vec!["r5", "r4", "r2", "r1", "r6", "r7"]);
        assert_eq!(regs.abi_args("aarch64")[0], "r0");
        assert_eq!(regs.abi_args("riscv64")[0], "r0");
        assert_eq!(regs.push_width("x86_64"), 8);
        assert_eq!(regs.push_width("aarch64"), 16);
    }

    #[test]
    fn export_validates_label_existence_and_emits_global() {
        let ok = "section .text\nglobal _start\nexport add_one\n\nadd_one: [r0 \
                  valid]\n    add r0, r0, 1\n    ret\n\n_start:\n    ret\n";
        let asm = lower_ok(ok, "x86_64");
        assert!(asm.contains(".global add_one"), "{}", asm);
        let err = generate("export nope\n\n_start:\n    ret\n", "x86_64").unwrap_err();
        assert!(err.contains("names no label"), "{}", err);
    }

    #[test]
    fn frame_contract_tracks_push_pop_discipline() {
        let ok = "fn: [frame: 32]\n    push2 r0, r1\n    pop2 r1, r0\n    ret\n";
        lower_ok(ok, "x86_64");
        // Unbalanced: net displacement at the end.
        let bad = "fn: [frame: 32]\n    push2 r0, r1\n    ret\n";
        let err = generate(bad, "x86_64").unwrap_err();
        assert!(err.contains("net sp displacement"), "{}", err);
        // High-water bound.
        let big = "fn: [frame: 8]\n    push2 r0, r1\n    pop2 r1, r0\n    ret\n";
        let err = generate(big, "x86_64").unwrap_err();
        assert!(err.contains("stacks up to 16 bytes"), "{}", err);
    }

    #[test]
    fn body_contract_checks_the_selected_site_row() {
        let source =
            "f: [frame: 0]\n    target\n    nop\n    x86_64: subq $8, rsp\n    end target\n    ret\n";
        let err = generate(source, "x86_64").expect_err("raw stack effects are unknown");
        assert!(
            err.contains("unproven") && err.contains("unknown register and stack effects"),
            "{err}"
        );
        lower_ok(source, "aarch64");

        let portable = source.replace("    nop", "    sub sp, sp, 16");
        let err = generate(&portable, "aarch64").expect_err("default row changes the stack");
        assert!(err.contains("stacks up to 16 bytes"), "{err}");
        let balanced = portable
            .replace("[frame: 0]", "[frame: 16]")
            .replace("    end target\n", "    end target\n    add sp, sp, 16\n");
        lower_ok(&balanced, "aarch64");

        let validity = source.replace("[frame: 0]", "[r0 valid]");
        assert!(lower_ok(&validity, "x86_64").contains("[r0 valid] proven"));
        let preserved = source.replace("[frame: 0]", "[r10 preserved]");
        let err = generate(&preserved, "x86_64").expect_err("raw register effects are unknown");
        assert!(err.contains("unproven"), "{err}");
        let default = lower_ok(&preserved, "aarch64");
        assert!(
            default.contains("entry value reaches the return"),
            "{default}"
        );
        let destructive = preserved.replace("    nop", "    mov r10, 1");
        assert!(
            generate(&destructive, "aarch64")
                .unwrap_err()
                .contains("not restored")
        );
    }

    #[test]
    fn frame_contract_demands_call_alignment() {
        let ok = "fn: [frame: 16]\n    push2 r0, r1\n    call other\n    pop2 r1, r0\n    \
                  ret\n\nother:\n    ret\n";
        lower_ok(ok, "x86_64");
        let bad = "fn: [frame: 16]\n    push r0\n    call other\n    pop r0\n    ret\n\n\
                   other:\n    ret\n";
        let err = generate(bad, "x86_64").unwrap_err();
        assert!(err.contains("16-aligned"), "{}", err);
    }
}

#[cfg(test)]

fn branch_target_of(line: &str) -> Option<String> {
    let head = line.split_whitespace().next()?;
    let branches = ["jmp", "je", "jne", "b", "b.eq", "b.ne", "j", "beq", "bne"];
    if branches.iter().any(|m| head.starts_with(m)) {
        line.split_whitespace().last().map(String::from)
    } else {
        None
    }
}

/// Label -> referenced-labels adjacency, parsed from emitted asm. The
/// cross-target equivalence proof: lowering is semantics-preserving, so
/// every target's control-flow graph must match.
#[cfg(test)]
fn branch_graph(asm: &str) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    let mut current = String::new();
    for line in asm.lines() {
        let line = line.trim();
        if let Some(name) = line.strip_suffix(':') {
            if !line.starts_with('L') || line.contains("__") {
                current = name.to_string();
                out.push((current.clone(), Vec::new()));
            }
            continue;
        }
        if !current.is_empty() {
            if let Some(target) = branch_target_of(line) {
                out.last_mut().unwrap().1.push(target);
            }
        }
    }
    out
}

mod phase_d_tests {
    use super::*;
    const STDLIB: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/std/bad/string.bad"));

    fn assert_all_syms(asm: &str, triple: &str, syms: &[&str]) {
        for sym in syms {
            assert!(asm.contains(sym), "{triple} missing {sym}: {asm}");
        }
    }

    #[test]
    fn stdlib_lowers_to_all_three_targets() {
        for triple in ["x86_64", "aarch64", "riscv64"] {
            let asm = generate(STDLIB, triple)
                .unwrap_or_else(|e| panic!("stdlib failed on {triple}: {e}"));
            assert_all_syms(&asm, triple, &["memcpy:", "memset:", "strlen:", "strcmp:"]);
        }
    }

    #[test]
    fn thumb_lowers_to_cortex_m_and_assembles_via_clang() {
        // 2026-09-22 (bootstrap-bad plan): thumb/arm rows in the ISA +
        // register configs. If clang is installed, the emitted thumb-2
        // text must actually assemble — the dialect's hardware-verification
        // doctrine, degraded to a documented skip when clang is absent.
        let src = "section .text\nglobal _start\n_start:\n    mov r0, 1\n    \
                   add r1, r0, r0\n    jeq r1, r0, .done\n    mov r2, 99\n    \
                   .done:\n    halt\n";
        let asm = generate(src, "thumbv7m-none-eabi").unwrap();
        assert!(asm.contains("ldr r0, =1"), "{asm}");
        assert!(asm.contains("adds r1, r0, r0"), "{asm}");
        assert!(asm.contains("beq"), "{asm}");
        assert!(asm.contains("wfi"), "{asm}");
        if toolchain_available("thumbv7m") {
            let out = test_dir("thumb").join("t.o");
            assemble(&asm, "thumbv7m", &out).expect("thumb assemble failed");
            std::fs::remove_file(&out).ok();
        }
    }

    #[test]
    fn thumb_missing_fpu_and_syscall_are_loud_errors() {
        // Cortex-M3 has no FPU and no OS — the FP class and syscall have
        // NO thumb row. A loud capability error, never a silent pass.
        let err = generate("t:\n    fmov f0, 1.5\n    ret\n", "thumbv7m").unwrap_err();
        assert!(err.contains("no `thumbv7m` lowering"), "{err}");
        let err = generate("t:\n    syscall write, r0, r1, r2\n", "thumbv7m").unwrap_err();
        assert!(err.contains("no `thumbv7m` lowering"), "{err}");
    }

    #[test]
    fn stdlib_assembles_on_host() {
        let asm = generate(STDLIB, "x86_64").unwrap();
        let out = test_dir("stdlib").join("t.o");
        assemble(&asm, "x86_64", &out).expect("stdlib assemble failed");
        std::fs::remove_file(&out).ok();
    }

    #[test]
    fn import_expands_at_the_import_line() {
        let dir = test_dir("import");
        let lib = dir.join("lib.bad");
        std::fs::write(&lib, "defn double_it x\n    add r0, x, x\n    ret\n").unwrap();
        let main_src = "import \"lib.bad\"\n\n_start:\n    double_it r5\n    ret\n";
        let asm = generate_with(main_src, "x86_64", false, Some(&dir), true).unwrap();
        std::fs::remove_file(&lib).ok();
        std::fs::remove_dir(&dir).ok();
        // `add r0, x, x` with x = r5 rides the x86 lea imm-form row.
        assert!(asm.contains("leaq (%rdi, %rdi), %rax"), "{}", asm);
        // The defn is inlined, NOT emitted as a label.
        assert!(!asm.contains("double_it:"), "{}", asm);
    }

    #[test]
    fn import_cycles_terminate_idempotently() {
        // A cycle is not an error: re-import is a no-op (diamond-safe),
        // depth is capped at 16 for pathological graphs.
        let dir = test_dir("cycle");
        std::fs::write(dir.join("a.bad"), "import \"b.bad\"\n.const V 1\n").unwrap();
        std::fs::write(dir.join("b.bad"), "import \"a.bad\"\n").unwrap();
        let src = "import \"a.bad\"\n\n_start:\n    mov r0, V\n    ret\n";
        let asm = generate_with(src, "x86_64", false, Some(&dir), true).unwrap();
        std::fs::remove_file(dir.join("a.bad")).ok();
        std::fs::remove_file(dir.join("b.bad")).ok();
        std::fs::remove_dir(&dir).ok();
        assert!(asm.contains("movq $1, %rax"), "{}", asm);
    }

    #[test]
    fn duplicate_labels_across_imports_are_loud() {
        let dir = test_dir("dup");
        std::fs::write(dir.join("l.bad"), "dup:\n    ret\n").unwrap();
        let src = "import \"l.bad\"\n\ndup:\n    ret\n";
        let err = generate_with(src, "x86_64", false, Some(&dir), true).unwrap_err();
        std::fs::remove_file(dir.join("l.bad")).ok();
        std::fs::remove_dir(&dir).ok();
        assert!(err.contains("declared twice"), "{}", err);
    }

    #[test]
    fn cross_target_branch_graph_is_identical() {
        let src = "_start:\n    jeq r0, 1, .exit\n    jmp .mid\n.mid:\n    jlt r1, 2, .exit\n    \
                   ret\n.exit:\n    ret\n";
        let g1 = branch_graph(&generate(src, "x86_64").unwrap());
        let g2 = branch_graph(&generate(src, "aarch64").unwrap());
        let g3 = branch_graph(&generate(src, "riscv64").unwrap());
        assert_eq!(g1, g2, "x86 vs aarch64 branch graph");
        assert_eq!(g2, g3, "aarch64 vs riscv branch graph");
    }
}

#[test]
fn sym_op_with_immediate_last_operand_is_rejected() {
    let err = generate(
        "section .text\nglobal _start\n_start:\n    addr r5, 1\n    ret\n",
        "x86_64",
    )
    .unwrap_err();
    assert!(
        err.contains("label or symbol") && err.contains("mov` for values"),
        "{}",
        err
    );
}

#[cfg(test)]
mod hardening_tests {
    use super::*;

    const HELLO: &str = "section .text\nglobal _start\n_start:\n    mov r5, 1\n    addr \
                         r4, msg\n    mov r2, 6\n    syscall write, r5, r4, r2\n    mov \
                         r5, 0\n    mov r4, 0\n    mov r3, 0\n    syscall exit, r5, r4, \
                         r3\n\nsection .data\nmsg: .asciz \"cross\\n\"\n";

    /// Run a linked binary under the family's emulator; returns stdout.
    fn run_under_qemu(bin: &std::path::Path, family: &str) -> Result<String, String> {
        let qemu = format!("qemu-{family}");
        let sysroot = format!("/usr/{family}-linux-gnu");
        let mut cmd = std::process::Command::new(&qemu);
        if std::path::Path::new(&sysroot).is_dir() {
            cmd.arg("-L").arg(&sysroot);
        }
        let out = cmd.arg(bin).output().map_err(|e| format!("qemu: {e}"))?;
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    }

    #[test]
    fn hello_cross_verifies_on_installed_targets() {
        for family in ["x86_64", "aarch64", "riscv64"] {
            if !cross_run_available(family) {
                eprintln!("skip: {family} cross link/run toolchain not installed");
                continue;
            }
            let asm = generate(HELLO, &format!("{family}-linux-gnu"))
                .unwrap_or_else(|e| panic!("{family} generate: {e}"));
            let dir = test_dir(&format!("cross_{family}"));
            let o = dir.join("hello.o");
            assemble(&asm, family, &o).unwrap_or_else(|e| panic!("{family} assemble: {e}"));
            let (_, regs) = registries();
            let ld = regs.cross_ld(family).unwrap();
            let bin = dir.join("hello");
            let st = std::process::Command::new(ld)
                .arg(&o)
                .arg("-o")
                .arg(&bin)
                .status()
                .expect("ld");
            assert!(st.success(), "{family} link failed");
            let stdout = run_under_qemu(&bin, family).unwrap_or_else(|e| panic!("{family}: {e}"));
            assert_eq!(stdout, "cross\n", "{family} output");
            std::fs::remove_dir_all(&dir).ok();
        }
    }
}

#[cfg(test)]
mod phase3_hardening_tests {
    use super::tests::lower_ok;
    use super::*;

    #[test]
    fn fmov_imm_pools_on_x86_and_riscv() {
        let src = "f:\n    fmov f0, 1.5\n    fmov f1, 1.5\n    fmov f2, 2.25\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        // Dedup by value: one pool entry for the two 1.5s.
        assert!(x86.contains("movsd .Lfloat_0(%rip), %xmm0"), "{}", x86);
        assert!(x86.contains("movsd .Lfloat_0(%rip), %xmm1"), "{}", x86);
        assert!(x86.contains("movsd .Lfloat_1(%rip), %xmm2"), "{}", x86);
        assert!(x86.contains(".Lfloat_0:\n.double 1.5"), "{}", x86);
        assert!(x86.contains(".Lfloat_1:\n.double 2.25"), "{}", x86);
        let riscv = lower_ok(src, "riscv64");
        let joined = riscv.replace('\n', "; ");
        assert!(
            joined.contains("la t2, .Lfloat_0; fld fa0, 0(t2)"),
            "{}",
            riscv
        );
    }

    #[test]
    fn fmov_imm_pools_on_aarch64_via_adrp() {
        let asm = lower_ok("f:\n    fmov f0, 1.5\n    ret\n", "aarch64");
        let joined = asm.replace('\n', "; ");
        assert!(joined.contains("adrp x10, .Lfloat_0"), "{}", asm);
        assert!(joined.contains("ldr d0, [x10]"), "{}", asm);
        assert!(asm.contains(".double 1.5"), "{}", asm);
    }

    #[test]
    fn float_literals_cross_assemble_and_run_where_toolchains_exist() {
        let src = "section .text\nglobal _start\n_start:\n    fmov f0, 1.5\n    fmov f1, \
                   2.25\n    fadd f2, f0, f1\n    addr r4, out\n    fstore f2, r4\n    addr \
                   r9, out\n    mov r5, 1\n    mov r2, 8\n    syscall write, r5, r9, r2\n    \
                   syscall exit, r5, r4, r4\n\nsection .data\nbuf: .zero 8\nout: .double \
                   0\n";
        for family in ["x86_64", "aarch64", "riscv64"] {
            fp_cross_verify(src, family);
        }
    }

    /// Generate → assemble → link → run one program on one target under
    /// qemu; asserts the stored f64 bit pattern of 1.5 + 2.25.
    fn fp_cross_verify(src: &str, family: &str) {
        if !cross_run_available(family) {
            eprintln!("skip: {family} cross link/run toolchain not installed");
            return;
        }
        let asm = generate(src, &format!("{family}-linux-gnu"))
            .unwrap_or_else(|e| panic!("{family}: {e}"));
        let dir = test_dir(&format!("fp_{family}"));
        let o = dir.join("fp.o");
        assemble(&asm, family, &o).unwrap_or_else(|e| panic!("{family} assemble: {e}"));
        let (_, regs) = registries();
        let bin = dir.join("fp");
        let mut ld_cmd = std::process::Command::new(regs.cross_ld(family).unwrap());
        for flag in regs.cross_ld_flags(family) {
            ld_cmd.arg(flag);
        }
        let st = ld_cmd.arg(&o).arg("-o").arg(&bin).status().expect("ld");
        assert!(st.success(), "{family} link failed");
        let stdout = std::process::Command::new(format!("qemu-{family}"))
            .arg(&bin)
            .output()
            .map(|o| o.stdout)
            .unwrap_or_else(|e| panic!("{family} qemu: {e}"));
        assert_eq!(stdout, 3.75f64.to_bits().to_le_bytes(), "{family} fp math");
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod phase4_hardening_tests {
    use super::tests::lower_ok;
    use super::*;

    #[test]
    fn frame_tracks_direct_sp_arithmetic() {
        let ok = "fn: [frame: 48]\n    sub sp, sp, 32\n    add sp, sp, 32\n    ret\n";
        lower_ok(ok, "x86_64");
        let unbalanced = "fn: [frame: 48]\n    sub sp, sp, 32\n    ret\n";
        let err = generate(unbalanced, "x86_64").unwrap_err();
        assert!(err.contains("net sp displacement -32"), "{}", err);
        let over = "fn: [frame: 16]\n    sub sp, sp, 32\n    add sp, sp, 32\n    ret\n";
        let err = generate(over, "x86_64").unwrap_err();
        assert!(err.contains("stacks up to 32 bytes"), "{}", err);
    }

    #[test]
    fn stack_arg_base_row_per_target() {
        let (_, regs) = registries();
        assert_eq!(regs.abi_stack_arg_base("x86_64"), 8);
        assert_eq!(regs.abi_stack_arg_base("aarch64"), 0);
        assert_eq!(regs.abi_stack_arg_base("riscv64"), 0);
    }

    #[test]
    fn syscall_number_lookup_per_target() {
        let (_, regs) = registries();
        assert_eq!(regs.syscall_number("x86_64", "write"), Some(1));
        assert_eq!(regs.syscall_number("aarch64", "write"), Some(64));
        assert_eq!(regs.syscall_number("riscv64", "write"), Some(64));
        assert_eq!(regs.syscall_number("x86_64", "nope"), None);
    }

    #[test]
    fn unknown_syscall_name_is_loud_with_known_list() {
        let err = generate(
            "_start:\n    mov r5, 1\n    syscall frobnicate, r5, r5, r5\n    ret\n",
            "x86_64",
        )
        .unwrap_err();
        assert!(
            err.contains("frobnicate") && err.contains("known:"),
            "{}",
            err
        );
    }
}

#[cfg(test)]
mod arg_tests {
    use super::tests::lower_ok;
    use super::*;

    #[test]
    fn arg_routes_register_window_per_target() {
        // Arg 1-6 on x86_64 = r5,r4,r2,r1,r6,r7; arg 1-8 on arm/riscv.
        let src = "f:\n    arg r9, 1\n    arg r8, 6\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        let joined = x86.replace('\n', "; ");
        assert!(
            joined.contains("movq %rdi, %r11") && joined.contains("movq %r9, %r10"),
            "{}",
            x86
        );
        let arm = lower_ok(src, "aarch64");
        let joined = arm.replace('\n', "; ");
        assert!(
            joined.contains("mov x9, x0") && joined.contains("mov x8, x5"),
            "{}",
            arm
        );
    }

    #[test]
    fn arg_routes_stack_window_beyond_reg_args() {
        // Arg 7 on x86_64 = stack (base 8); arg 7 on aarch64 = still a
        // register (8 reg args); arg 9 on aarch64 = stack (base 0).
        let src = "f:\n    arg r9, 7\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("movq 8(%rsp), %r11"), "{}", x86);
        let arm = lower_ok(src, "aarch64");
        assert!(arm.contains("mov x9, x6"), "{}", arm);
        let src9 = "f:\n    arg r9, 9\n    ret\n";
        let arm = lower_ok(src9, "aarch64");
        assert!(arm.contains("ldr x9, [sp, #0]"), "{}", arm);
    }

    #[test]
    fn arg_index_must_be_constant() {
        let err = generate("_start:\n    arg r0, r1\n    ret\n", "x86_64").unwrap_err();
        assert!(err.contains("must be a constant"), "{}", err);
    }
}

#[cfg(test)]
mod hygiene_tests {
    use super::tests::lower_ok;
    use super::*;

    #[test]
    fn local_labels_inside_defns_are_hygienic_across_calls() {
        // ChargeGuest-style defn invoked twice — the same .full label
        // must materialize twice without collision.
        let src = "defn twice x\n.loop:\n    sub x, x, 1\n    jne x, 1, .loop\n\n\
                   _start:\n    twice r3\n    twice r4\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("Ltwice__1__loop:"), "{}", x86);
        assert!(x86.contains("Ltwice__2__loop:"), "{}", x86);
        assert_eq!(
            x86.matches("Ltwice__1__loop").count(),
            2,
            "label + branch ref"
        );
        assert_eq!(x86.matches("Ltwice__2__loop").count(), 2, "{}", x86);
    }

    #[test]
    fn local_labels_are_illegal_in_branch_defns() {
        let err = generate("defn f x\n    target {\n    default: nop\n.name:\n}\n", "x86_64").unwrap_err();
        assert!(err.contains("local label"), "{}", err);
    }
}

#[cfg(test)]
mod alias_tests {
    use super::tests::lower_ok;
    use super::*;

    #[test]
    fn friendly_sheet_loads_by_default() {
        let asm = lower_ok("t:\n    Move r0, 1\n    Return\n", "x86_64");
        assert!(asm.contains("movq $1, %rax"), "{}", asm);
        assert!(asm.contains("ret"), "{}", asm);
    }

    #[test]
    fn raw_mode_skips_the_sheet() {
        let (_, regs) = registries();
        let _ = regs;
        let err = generate_with("t:\n    Move r0, 1\n", "x86_64", false, None, false).unwrap_err();
        assert!(
            err.contains("Move") && err.contains("not a core op"),
            "{}",
            err
        );
        // Raw names work in both modes.
        lower_ok("t:\n    mov r0, 1\n", "x86_64");
        lower_ok("t:\n    mov r0, 1\n", "x86_64");
    }

    #[test]
    fn user_alias_overrides_the_sheet() {
        let src = "alias Jump = jeq

_start:
    Jump r0, r1, .done
.done:
    jmp .done
";
        let asm = lower_ok(src, "x86_64");
        // Jump = jeq: compare-and-branch (3 operands) wins over jmp;
        // line breaks in the output join with "; " in the assertion.
        let joined = asm.replace('\n', "; ");
        assert!(
            joined.contains("cmpq %rcx, %rax; je L_start__done"),
            "{}",
            asm
        );
    }

    #[test]
    fn label_aliases_resolve_at_emission_and_reference() {
        let src = "alias entry = _start\n\nentry:\n    Jump entry\n";
        let asm = lower_ok(src, "x86_64");
        assert!(asm.contains("_start:"), "{}", asm);
        assert!(asm.contains("jmp _start"), "{}", asm);
        assert!(!asm.contains("entry:"), "{}", asm);
    }

    #[test]
    fn branch_exception_bodies_use_friendly_names() {
        let src = "defn f x\n    target {\n    default: Move x, 0\n    x86_64: Xor x, x, x\n    }\n\n\
                   _start:\n    f r3\n    ret\n";
        let x86 = lower_ok(src, "x86_64");
        assert!(x86.contains("xor %rbx, %rbx, %rbx"), "{}", x86);
        let arm = lower_ok(src, "aarch64");
        assert!(arm.contains("ldr x3, =0"), "{}", arm);
    }
}

// ── W-tier notices (2026-09-22, acknowledge tier) ────────────────────
mod notices_tests {
    use super::*;
    use crate::backend::bad::notices::Notice;

    fn notices(src: &str, triple: &str) -> Vec<Notice> {
        generate_with_notices(src, triple, false, None, true)
            .unwrap()
            .1
    }

    #[test]
    fn old_pool_registers_no_longer_trigger_collision_notices() {
        for (target, reg) in [("aarch64", "r9"), ("riscv64", "r8")] {
            let src =
                format!("f:\n    mov {reg}, 42\n    fmov f0, 1.5\n    mov r0, {reg}\n    ret\n");
            assert!(codes(&src, target).is_empty());
        }
    }

    fn codes(src: &str, triple: &str) -> Vec<String> {
        notices(src, triple)
            .iter()
            .map(|n| n.code.to_string())
            .collect()
    }

    #[test]
    fn w1_fires_on_caller_saved_live_across_call() {
        let c = codes("t:\n    mov r5, 1\n    call f\n    ret\n", "x86_64");
        assert!(c.contains(&"W1".to_string()), "{c:?}");
    }

    #[test]
    fn w1_silent_for_callee_saved() {
        let c = codes("t:\n    mov r10, 1\n    call f\n    ret\n", "x86_64");
        assert!(!c.contains(&"W1".to_string()), "{c:?}");
    }

    #[test]
    fn w3_fires_on_ret_with_sp_delta() {
        let c = codes("t:\n    push r0\n    ret\n", "x86_64");
        assert!(c.contains(&"W3".to_string()), "{c:?}");
    }

    #[test]
    fn w5_fires_on_defn_inlined_ret() {
        let c = codes("defn f x\n    ret\n\nt:\n    call f\n", "x86_64");
        assert!(c.contains(&"W5".to_string()), "{c:?}");
    }

    #[test]
    fn ack_suppresses_and_records() {
        let n = notices("t:\n    mov r5, 1\n    ^ W1 call f\n    ret\n", "x86_64");
        let w1 = n
            .iter()
            .find(|x| x.code == "W1")
            .expect("W1 recorded (never silent)");
        assert!(w1.acknowledged, "{w1:?}");
        let n = notices("t:\n    mov r5, 1\n    ^ call f\n    ret\n", "x86_64");
        let w1 = n.iter().find(|x| x.code == "W1").expect("bare ^ acks");
        assert!(w1.acknowledged, "{w1:?}");
    }

    #[test]
    fn ack_on_wrong_line_does_not_suppress() {
        // `^` (Instr scope) on the mov line does NOT cover the call's W1.
        let n = notices("t:\n    ^ mov r5, 1\n    call f\n    ret\n", "x86_64");
        let w1 = n.iter().find(|x| x.code == "W1").expect("W1 still fires");
        assert!(!w1.acknowledged, "{w1:?}");
    }

    #[test]
    fn line_ack_propagates_across_segments() {
        let n = notices("t:\n    ^^ mov r5, 1; call f\n    ret\n", "x86_64");
        let w1 = n.iter().find(|x| x.code == "W1").expect("W1 recorded");
        assert!(w1.acknowledged, "{w1:?}");
    }

    #[test]
    fn stale_named_ack_is_a_loud_error() {
        let err = generate("t:\n    ^ W9 mov r5, 1\n    ret\n", "x86_64").unwrap_err();
        assert!(err.contains("stale"), "{err}");
    }

    #[test]
    fn stale_ack_not_for_unfired_bare_ack() {
        // Bare `^` (no names) never goes stale — it acknowledges whatever fires.
        let n = notices("t:\n    ^ mov r5, 1\n    ret\n", "x86_64");
        assert!(n.is_empty(), "{n:?}");
    }

    #[test]
    fn w2_fires_on_branch_path_imbalance() {
        let c = codes(
            "defn f x
    target {
    default: push r0
    x86_64: pop r0
    }

t:\n    call f
",
            "x86_64",
        );
        assert!(c.contains(&"W2".to_string()), "{c:?}");
    }
}

// ── bootstrap bad (2026-09-22) ────────────────────────────────────────
mod bootstrap_bad_tests {
    use super::*;

    #[test]
    fn bootstrap_parses_verbatim_and_exports_entry() {
        // The body is the authored entry — no _entry: wrap, no auto-ret,
        // and the bootstrap name is auto-exported for the linker.
        let body = "section .isr_vector\nsp_slot: .word 0x2007C000\n\
                    reset_v: .word Reset_Handler + 1\n\
                    section .text.start\nReset_Handler:\n    mov r0, 1\n    halt\n";
        let asm = generate_bad_fn(BadFnReq {
            body,
            target_triple: "thumbv7m-none-eabi",
            param_env: std::collections::HashMap::new(),
            bootstrap: true,
            name: "Reset_Handler",
            base_dir: None,
        })
        .unwrap();
        assert!(asm.contains(".global Reset_Handler"), "{asm}");
        assert!(asm.contains(".isr_vector"), "{asm}");
        assert!(asm.contains("Reset_Handler:"), "{asm}");
        // The author's halt is NOT rewritten to ret — verbatim.
        assert!(asm.contains("wfi"), "{asm}");
    }

    #[test]
    fn regular_bad_fn_still_wraps_and_appends_ret() {
        // The wrap uses the FN NAME (global) so the LLVM declare @add
        // resolves; the auto-ret appends for the return path.
        let asm = generate_bad_fn(BadFnReq {
            body: "add r0, r1, r2\n",
            target_triple: "x86_64",
            param_env: std::collections::HashMap::new(),
            bootstrap: false,
            name: "add",
            base_dir: None,
        })
        .unwrap();
        assert!(asm.contains(".global add"), "{asm}");
        assert!(asm.contains("add:"), "{asm}");
        assert!(asm.contains("ret"), "{asm}");
    }
}

// ── CSR ops + rv64 bootstrap (2026-09-22) ─────────────────────────────
mod csr_tests {
    use super::*;

    #[test]
    fn csr_ops_lower_on_riscv64_and_error_elsewhere() {
        let asm = generate(
            "t:\n    csrw mtvec, r0\n    csrr r1, mcause\n    mret\n",
            "riscv64-unknown-none",
        )
        .unwrap();
        assert!(asm.contains("csrw mtvec, a0"), "{asm}");
        assert!(asm.contains("csrr a1, mcause"), "{asm}");
        assert!(asm.contains("mret"), "{asm}");
        // No CSR on x86_64 — loud capability error, never silent.
        let err = generate("t:\n    csrw mtvec, r0\n", "x86_64").unwrap_err();
        assert!(err.contains("no `x86_64` lowering"), "{err}");
    }

    #[test]
    fn riscv64_bare_assembles_soft_float() {
        // The bad .o must match the .bv side's soft-float ABI (clang's
        // riscv64-unknown-none default); hosted linux keeps lp64d.
        if toolchain_available("riscv64") {
            let src = "t:\n    mov r0, -1\n    csrw pmpaddr0, r0\n    halt\n";
            let asm = generate(src, "riscv64-unknown-none").unwrap();
            let out = test_dir("csr").join("t.o");
            assemble(&asm, "riscv64-unknown-none", &out).expect("assemble failed");
            let obj = std::fs::read(&out).unwrap();
            std::fs::remove_file(&out).ok();
            assert!(
                obj.windows(4).any(|w| w == &[0x7f, b'E', b'L', b'F']),
                "ELF magic"
            );
        }
    }
}

// ── raw binary extraction (2026-09-22, --raw-bin) ─────────────────────
mod raw_bin_tests {
    use super::*;

    #[test]
    fn objcopy_extracts_flat_image_from_linked_elf() {
        // The raw image must start with the code (mov $42, %rax; hlt),
        // not the ELF header — the boot-sector contract.
        let src = "section .text\nglobal _start\n_start:\n    mov r0, 42\n    halt\n";
        let asm = generate(src, "x86_64").unwrap();
        let dir = test_dir("rawbin");
        let o = dir.join("t.o");
        assemble(&asm, "x86_64", &o).expect("assemble");
        let bin = dir.join("t");
        let status = std::process::Command::new("ld")
            .arg(&o)
            .arg("-o")
            .arg(&bin)
            .status()
            .expect("ld");
        assert!(status.success());
        let raw = dir.join("t.bin");
        let oc = if std::process::Command::new("llvm-objcopy")
            .arg("--version")
            .output()
            .ok()
            .map(|o| o.status.success())
            .unwrap_or(false)
        {
            "llvm-objcopy"
        } else {
            "objcopy"
        };
        let status = std::process::Command::new(oc)
            .arg("-O")
            .arg("binary")
            .arg(&bin)
            .arg(&raw)
            .status()
            .expect("objcopy");
        assert!(status.success());
        let img = std::fs::read(&raw).unwrap();
        // movl $42, %eax = 48 c7 c0 2a 00 00 00; hlt = f4
        assert!(
            img.starts_with(&[0x48, 0xc7, 0xc0, 0x2a]),
            "{:02x?}",
            &img[..8]
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}

// ── raw blocks + int (2026-09-22, raw-blocks plan) ────────────────────
mod raw_block_tests {
    use super::*;

    #[test]
    fn raw_block_emits_on_matching_family_and_skips_otherwise() {
        let src = "raw x86_64\n    .code32\n    cli\n    movl $0x1000, %eax\nend raw\n";
        let asm = generate(src, "x86_64-unknown-linux-gnu").unwrap();
        assert!(asm.contains(".code32"), "{asm}");
        assert!(asm.contains("movl $0x1000, %eax"), "{asm}");
        // Not emitted for another family.
        let asm = generate(src, "aarch64-unknown-linux-gnu").unwrap();
        assert!(!asm.contains(".code32"), "{asm}");
    }

    #[test]
    fn raw_block_allows_directives_that_exception_rows_reject() {
        // The multiboot failure mode: .code32 in an exception row was an
        // unknown-mnemonic error. A raw block passes it verbatim.
        let asm = generate(
            "raw x86_64\n    .code32\n    cli\n    .code64\nend raw\n",
            "x86_64-unknown-linux-gnu",
        )
        .unwrap();
        assert!(asm.contains(".code32"), "{asm}");
        assert!(asm.contains(".code64"), "{asm}");
    }

    #[test]
    fn int_op_lowers_on_x86_and_errors_elsewhere() {
        let asm = generate("t:\n    int 0x10\n    ret\n", "x86_64-unknown-linux-gnu").unwrap();
        assert!(asm.contains("int $16"), "{asm}");
        let err = generate("t:\n    int 0x10\n    ret\n", "aarch64-unknown-linux-gnu").unwrap_err();
        assert!(err.contains("no `aarch64` lowering"), "{err}");
    }
}

// ── named raw blocks (2026-09-22, per-arch stdlib boot entries) ───────
mod named_raw_block_tests {
    use super::*;

    #[test]
    fn named_raw_block_emits_label_and_is_callable() {
        let src = "raw riscv64 uart_init\n    li a2, 0x10000000\nend raw\n\
                   _start:\n    call uart_init\n    halt\n";
        let asm = generate(src, "riscv64-unknown-none").unwrap();
        assert!(asm.contains("uart_init:"), "{asm}");
        assert!(asm.contains("li a2, 0x10000000"), "{asm}");
        assert!(asm.contains("call uart_init"), "{asm}");
    }

    #[test]
    fn two_families_one_name_no_collision() {
        let src = "raw riscv64 uart_init\n    li a2, 1\nend raw\n\
                   raw thumbv7m uart_init\n    ldr r2, =2\nend raw\n\
                   _start:\n    call uart_init\n    halt\n";
        let rv = generate(src, "riscv64-unknown-none").unwrap();
        assert!(rv.contains("li a2, 1"), "riscv block only: {rv}");
        assert!(!rv.contains("ldr r2, =2"), "{rv}");
        let th = generate(src, "thumbv7m-none-eabi").unwrap();
        assert!(th.contains("ldr r2, =2"), "thumb block only: {th}");
        assert!(!th.contains("li a2, 1"), "{th}");
    }

    #[test]
    fn anonymous_raw_block_still_works() {
        let asm = generate(
            "raw x86_64\n    .code32\n    cli\nend raw\n",
            "x86_64-unknown-linux-gnu",
        )
        .unwrap();
        assert!(asm.contains(".code32"), "{asm}");
    }
}

// ── Interpretation B (2026-09-22): .bv typed calls to .bad primitives ─
mod interpretation_b_tests {
    use super::*;

    #[test]
    fn bad_fn_label_is_global_fn_name() {
        // The wrap uses the fn NAME (global) so the LLVM declare @name
        // resolves across translation units.
        let asm = generate_bad_fn(BadFnReq {
            body: "call putc\n",
            target_triple: "riscv64",
            param_env: std::collections::HashMap::new(),
            bootstrap: false,
            name: "boot_putc",
            base_dir: None,
        })
        .unwrap();
        assert!(asm.contains(".global boot_putc"), "{asm}");
        assert!(asm.contains("boot_putc:"), "{asm}");
    }

    #[test]
    fn imports_land_before_entry_label() {
        // A prepended .bad import must come BEFORE the fn label — an
        // import directive closes the current owner, orphaning the body.
        // Use a real empty import file so resolution succeeds.
        let dir = test_dir("ib");
        std::fs::write(dir.join("arch.bad"), "\n").ok();
        let body = "import \"arch.bad\"\ncall putc\n";
        let asm = generate_bad_fn(BadFnReq {
            body,
            target_triple: "riscv64",
            param_env: std::collections::HashMap::new(),
            bootstrap: false,
            name: "boot_putc",
            base_dir: Some(dir.clone()),
        })
        .unwrap();
        let label_idx = asm.find("boot_putc:").unwrap_or(usize::MAX);
        assert!(asm.contains(".global boot_putc"), "{asm}");
        assert!(asm.contains("call putc"), "{asm}");
        assert!(
            label_idx < asm.find("call putc").unwrap_or(usize::MAX),
            "{asm}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}

// ── load_sectors disk abstraction (2026-09-22, universal completion) ──
mod disk_tests {
    use super::*;

    #[test]
    fn load_image_defn_lowers_with_portable_copy_loop() {
        // load_image is a defn — invoked at INSTRUCTION POSITION (like
        // ChargeGuest), not via `call`. It INLINES its copy loop.
        let src = "import \"std/bad/disk.bad\"\n\
                   _start:\n    load_image r4, r5, r6\n    halt\n";
        let asm = generate(src, "riscv64-unknown-none").unwrap();
        assert!(asm.contains("lbu"), "{asm}");
        assert!(asm.contains("sb a4, 0(a5)"), "copy store: {asm}");
        assert!(asm.contains("bge"), "loop branch: {asm}");
    }

    #[test]
    fn read_sectors_is_x86_real_mode_raw() {
        let src = "raw x86_64 read_sectors\n    .code16\n    int $0x13\nend raw\n\
                   _start:\n    call read_sectors\n    halt\n";
        let asm = generate(src, "x86_64-unknown-linux-gnu").unwrap();
        assert!(asm.contains("read_sectors:"), "{asm}");
        assert!(asm.contains(".code16"), "{asm}");
        // Family-gated: no read_sectors label on riscv (the block emits
        // only for x86_64). Symbol resolution is the linker's job, not
        // generate()'s.
        let asm = generate(src, "riscv64-unknown-none").unwrap();
        assert!(!asm.contains("read_sectors:"), "{asm}");
    }
}
