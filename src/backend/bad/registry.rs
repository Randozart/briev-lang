// ── .bad config registries — bad-isa.dbvl + bad-registers.dbvl ────────
//
// The counsel contract layer: inert identity attributes, checked by counsel-check.
use counsel::{post, pre};
//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
// 2026-09-21 (bad-dialect plan): baked-in registries for the .bad dialect.
// All target knowledge lives in these two config files (data, never Rust);
// the lowerer only interprets rows. Row shapes are documented at the top
// of each config file.
//
// To undo: delete this module with the rest of src/backend/bad/.

use std::collections::HashMap;

/// One core-ISA lowering for one target.
///
/// Immediate handling (`imm`):
/// - `Shared` — no `|` in the row: the reg form takes immediates too
///   (`movq $1, %rax`, `mov x0, #42`).
/// - `Form(t)` — `|t`: a distinct immediate form (`mv|li`, `add|addi`).
/// - `Illegal` — `|-`: the hardware has no immediate form; an immediate
///   operand is a loud capability error (`mul` on aarch64/riscv64).
#[derive(Debug, Clone)]
pub enum ImmHandling {
    Shared,
    Form(String),
    Illegal,
}

#[derive(Debug, Clone, Copy)]
pub enum InputOrder {
    Independent,
    Commute,
    Ordered,
    /// The right input must survive writes to these fixed registers.
    ProtectRight(u8, u8),
    /// Commutative product with one implicit accumulator input.
    Accumulate(u8),
    /// The variable count is loaded after writing the destination.
    Count(u8),
    /// A numeric selector is separate from the value operand.
    Value(usize),
    Parallel([u8; 4]),
    Pair([u8; 2]),
    Tied,
}

/// The concrete form selected for one lowered instruction. This is the
/// single selection decision shared by the lowerer and the Portability
/// Ledger, so a reported default cannot drift from emitted code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoweringForm {
    /// The register form, including a shared spelling that also accepts
    /// immediate operands.
    Reg,
    /// A distinct immediate-form template.
    Imm,
    /// No immediate form exists: the lowerer materializes each immediate
    /// through a configured scratch register, then emits the register form.
    Materialize,
}

impl LoweringForm {
    pub fn label(self) -> &'static str {
        match self {
            LoweringForm::Reg => "register form",
            LoweringForm::Imm => "immediate form",
            LoweringForm::Materialize => {
                "materialize immediate through scratch, then register form"
            }
        }
    }
}

/// A selected template plus the form classification that picked it.
#[derive(Debug, Clone, Copy)]
pub struct LoweringSelection<'a> {
    pub form: LoweringForm,
    pub template: &'a str,
}

#[derive(Debug, Clone)]
pub struct BadIsaLowering {
    pub operands: Vec<String>,
    pub order: InputOrder,
    pub target: String,
    pub reg_form: String,
    pub alternate: Option<String>,
    pub imm: ImmHandling,
}

impl BadIsaLowering {
    /// Select the lowering form exactly as the strict lowerer does.
    pub fn select(&self, has_imm: bool) -> LoweringSelection<'_> {
        if !has_imm {
            return LoweringSelection {
                form: LoweringForm::Reg,
                template: &self.reg_form,
            };
        }
        match &self.imm {
            ImmHandling::Shared => LoweringSelection {
                form: LoweringForm::Reg,
                template: &self.reg_form,
            },
            ImmHandling::Form(template) => LoweringSelection {
                form: LoweringForm::Imm,
                template,
            },
            ImmHandling::Illegal => LoweringSelection {
                form: LoweringForm::Materialize,
                template: &self.reg_form,
            },
        }
    }

    /// Human-readable immediate policy from the same enum.
    pub fn immediate_policy(&self) -> &'static str {
        match self.imm {
            ImmHandling::Shared => "shared register/immediate form",
            ImmHandling::Form(_) => "distinct immediate form",
            ImmHandling::Illegal => "no immediate form; scratch materialization",
        }
    }
}

/// Control successors of a portable operation, independent of target spelling.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Flow {
    #[default]
    Next,
    Branch,
    Jump,
    Call,
    Return,
    Opaque,
}

impl Flow {
    pub fn label(self) -> &'static str {
        match self {
            Self::Next => "next",
            Self::Branch => "branch",
            Self::Jump => "jump",
            Self::Call => "call",
            Self::Return => "return",
            Self::Opaque => "opaque",
        }
    }
}

/// Operand roles for one op: which operands it defines / reads. Indices
/// are 0-based operand positions (`d1,u2` in config = def[0], use[1]).
/// The register allocator reads these instead of hardcoding op names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpRoles {
    pub defs: Vec<usize>,
    pub uses: Vec<usize>,
    pub unary_int: bool,
    pub flow: Flow,
}

#[derive(Debug, Clone)]
pub struct BadIsaOp {
    pub comparison: Option<String>,
    pub arity: usize,
    pub lowerings: Vec<BadIsaLowering>,
    /// Rows marked `"sym"` take a label/symbol operand — unresolvable
    /// names there substitute verbatim; everywhere else an unresolvable
    /// name is a loud error (the `movq msg, %rdi` loads-memory footgun).
    pub sym: bool,
    /// Operand roles (`"roles d1,u2,u3"`). `None` = the row author has not
    /// declared roles; a symbolic use carrying a virtual is then a loud
    /// error (raw code in physical registers still works).
    pub roles: Option<OpRoles>,
    /// Physical registers the row's template writes besides its operand
    /// destinations (`"clobbers r0, r1"`). The allocator keeps values and
    /// spill scratches out of these.
    pub clobbers: Vec<String>,
}

/// config/bad-isa.dbvl — the portable core ISA. `Op: "<arity>";
/// "target:[operands] reg-form|imm-form"; ...` (quoted mode).
#[derive(Debug, Clone)]
pub struct BadIsa {
    ops: HashMap<String, BadIsaOp>,
}

impl BadIsa {
    pub fn load() -> Self {
        let content = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/config/bad-isa.dbvl"));
        let db = crate::dbriev::config_db::ConfigDb::from_quoted_str(content)
            .unwrap_or_else(|e| panic!("config/bad-isa.dbvl parse error: {}", e));
        let mut ops = HashMap::new();
        for key in db.keys() {
            let Some(arity) = db
                .field_string(&key, 0)
                .and_then(|s| s.parse::<usize>().ok())
            else {
                continue;
            };
            let (lowerings, sym, roles, clobbers) = parse_isa_row(&db, &key);
            ops.insert(
                key.clone(),
                BadIsaOp {
                    comparison: db
                        .field_string(&key, 1)
                        .and_then(|s| s.strip_prefix("compare ").map(str::to_owned)),
                    arity,
                    lowerings,
                    sym,
                    roles,
                    clobbers,
                },
            );
        }
        BadIsa { ops }
    }

    /// The lowering for `op` on `family`, or None (unknown op OR no row for
    /// this target — the caller distinguishes for diagnostics).
    pub fn lookup(&self, op: &str, family: &str) -> Option<&BadIsaLowering> {
        self.ops
            .get(op)?
            .lowerings
            .iter()
            .find(|l| family.starts_with(l.target.as_str()))
    }

    /// Whether the op is a core ISA mnemonic at all (vs a defn call or typo).
    pub fn is_core(&self, op: &str) -> bool {
        self.ops.contains_key(op)
    }

    /// The two-value counterpart of a zero predicate, for migration diagnostics.
    pub fn comparison(&self, op: &str) -> Option<&str> {
        self.ops.get(op)?.comparison.as_deref()
    }

    pub fn arity(&self, op: &str) -> Option<usize> {
        self.ops.get(op).map(|o| o.arity)
    }

    /// Whether the op takes a label/symbol operand (branch targets,
    /// address-of). Unresolvable names substitute verbatim there.
    pub fn is_sym(&self, op: &str) -> bool {
        self.ops.get(op).map(|o| o.sym).unwrap_or(false)
    }

    /// Sorted core mnemonics — for diagnostics.
    pub fn known_ops(&self) -> Vec<String> {
        let mut v: Vec<String> = self.ops.keys().cloned().collect();
        v.sort();
        v
    }

    /// Sorted core descriptors for read-only projections such as the
    /// Portability Ledger. Callers must not rely on HashMap iteration.
    pub fn descriptors(&self) -> Vec<(&str, &BadIsaOp)> {
        let mut v: Vec<(&str, &BadIsaOp)> = self
            .ops
            .iter()
            .map(|(key, op)| (key.as_str(), op))
            .collect();
        v.sort_by_key(|(key, _)| *key);
        v
    }

    /// Sorted target families that have at least one core lowering.
    pub fn targets(&self) -> Vec<String> {
        let mut targets: Vec<String> = self
            .ops
            .values()
            .flat_map(|op| op.lowerings.iter().map(|l| l.target.clone()))
            .collect();
        targets.sort();
        targets.dedup();
        targets
    }

    /// Operand roles for `op`, if the row declares them.
    pub fn roles(&self, op: &str) -> Option<&OpRoles> {
        self.ops.get(op)?.roles.as_ref()
    }

    /// Physical registers `op`'s templates clobber (portable names).
    pub fn clobbers(&self, op: &str) -> &[String] {
        self.ops
            .get(op)
            .map(|o| o.clobbers.as_slice())
            .unwrap_or(&[])
    }
}

/// Parse portable register indices for fixed-destination copy groups.
fn register_group<const N: usize>(indices: &str) -> [u8; N] {
    indices
        .split(',')
        .map(|s| s.parse().expect("register index"))
        .collect::<Vec<_>>()
        .try_into()
        .expect("wrong number of fixed registers")
}

/// Keep operand positions aligned with source arity even on register-only rows.
fn parse_signature<'a>(
    forms: &'a str,
    key: &str,
    target: &str,
    db: &crate::dbriev::config_db::ConfigDb,
) -> (Vec<String>, &'a str) {
    let (signature, forms) = forms
        .strip_prefix('[')
        .and_then(|s| s.split_once("] "))
        .unwrap_or_else(|| panic!("missing operand signature for {key}/{target}"));
    let operands: Vec<_> = signature.split_whitespace().map(str::to_owned).collect();
    assert_eq!(
        operands.len(),
        db.field_string(key, 0).unwrap().parse::<usize>().unwrap(),
        "{key}/{target} signature"
    );
    (operands, forms)
}

/// One ISA row: fields 1.. are `"target:[operands] reg-form|imm-form"` lowerings; a
/// trailing `"sym"` marks ops that take a label/symbol operand;
/// `"roles d1,u2,…"` declares operand roles; `"clobbers r0, r1"`
/// declares physical scratch the templates write.
fn parse_isa_row(
    db: &crate::dbriev::config_db::ConfigDb,
    key: &str,
) -> (Vec<BadIsaLowering>, bool, Option<OpRoles>, Vec<String>) {
    let mut lowerings = Vec::new();
    let mut sym = false;
    let mut roles: Option<OpRoles> = None;
    let mut clobbers = Vec::new();
    let mut idx = 1;
    while let Some(field) = db.field_string(key, idx) {
        if field == "sym" {
            sym = true;
            idx += 1;
            continue;
        }
        if field == "roles" || field.starts_with("roles ") {
            roles = Some(parse_roles(key, field.strip_prefix("roles").unwrap_or("")));
            idx += 1;
            continue;
        }
        if field == "clobbers" || field.starts_with("clobbers ") {
            clobbers.extend(
                split_list(field.strip_prefix("clobbers").unwrap_or("")).map(str::to_string),
            );
            idx += 1;
            continue;
        }
        // Split the target prefix on the FIRST colon; the optional imm
        // form on the LAST `|` (`-` = immediates illegal on this target).
        if let Some((target, forms)) = field.split_once(':') {
            let (operands, forms) = parse_signature(forms, key, target, db);
            let (order, forms) = match forms.split_once(' ') {
                Some(("@tied", tail)) => (InputOrder::Tied, tail),
                Some((tag, tail)) if tag.starts_with("@parallel=") => (
                    InputOrder::Parallel(register_group(&tag["@parallel=".len()..])),
                    tail,
                ),
                Some((tag, tail)) if tag.starts_with("@pair=") => (
                    InputOrder::Pair(register_group(&tag["@pair=".len()..])),
                    tail,
                ),
                Some(("@commute", tail)) => (InputOrder::Commute, tail),
                Some(("@ordered", tail)) => (InputOrder::Ordered, tail),
                Some((tag, tail)) if tag.starts_with("@accumulate=") => (
                    InputOrder::Accumulate(
                        tag["@accumulate=".len()..].parse().expect("register index"),
                    ),
                    tail,
                ),
                Some((tag, tail)) if tag.starts_with("@value=") => (
                    InputOrder::Value(tag["@value=".len()..].parse().expect("operand index")),
                    tail,
                ),
                Some((tag, tail)) if tag.starts_with("@count=") => (
                    InputOrder::Count(tag["@count=".len()..].parse().expect("register index")),
                    tail,
                ),
                Some((tag, tail)) if tag.starts_with("@protect-right=") => {
                    let (a, b) = tag["@protect-right=".len()..]
                        .split_once(',')
                        .expect("@protect-right requires two portable integer register indices");
                    (
                        InputOrder::ProtectRight(
                            a.parse().expect("register index"),
                            b.parse().expect("register index"),
                        ),
                        tail,
                    )
                }
                _ => (InputOrder::Independent, forms),
            };
            let (reg_form, imm) = match forms.rsplit_once('|') {
                Some((r, "-")) => (r.to_string(), ImmHandling::Illegal),
                Some((r, i)) => (r.to_string(), ImmHandling::Form(i.to_string())),
                None => (forms.to_string(), ImmHandling::Shared),
            };
            let (reg_form, alternate) = match reg_form.split_once('~') {
                Some((normal, tied)) => (normal.to_owned(), Some(tied.to_owned())),
                None => (reg_form, None),
            };
            lowerings.push(BadIsaLowering {
                operands,
                alternate,
                order,
                target: target.trim().to_string(),
                reg_form,
                imm,
            });
        }
        idx += 1;
    }
    (lowerings, sym, roles, clobbers)
}

/// ` d1,u2,u3` → `OpRoles { defs: [0], uses: [1, 2] }`.
fn parse_roles(key: &str, rest: &str) -> OpRoles {
    let mut roles = OpRoles::default();
    for tok in split_list(rest) {
        let flow = match tok {
            "branch" => Some(Flow::Branch),
            "jump" => Some(Flow::Jump),
            "call" => Some(Flow::Call),
            "return" => Some(Flow::Return),
            "opaque" => Some(Flow::Opaque),
            _ => None,
        };
        if let Some(flow) = flow {
            assert_eq!(roles.flow, Flow::Next, "{key}: conflicting control roles");
            roles.flow = flow;
            continue;
        }
        if tok == "unary-int" {
            roles.unary_int = true;
            continue;
        }
        let (kind, num) = tok.split_at(1);
        let n: usize = num.parse().unwrap_or_else(|_| {
            panic!("config/bad-isa.dbvl `{key}`: bad role `{tok}` (want dN or uN)")
        });
        if n == 0 {
            panic!("config/bad-isa.dbvl `{key}`: role `{tok}` is 1-based, got 0");
        }
        match kind {
            "d" => roles.defs.push(n - 1),
            "u" => roles.uses.push(n - 1),
            _ => panic!("config/bad-isa.dbvl `{key}`: role `{tok}` (want dN or uN)"),
        }
    }
    if roles.unary_int {
        assert!(
            roles.defs == [0] && roles.uses == [1],
            "{key}: unary-int requires d1,u2"
        );
    }
    roles
}

fn split_list(rest: &str) -> impl Iterator<Item = &str> {
    rest.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty())
}

/// One register/scalar row: fields are `"target:token:prop"` (register
/// rows) or `"target:value"` (imm/comment rows).
fn parse_register_row(
    db: &crate::dbriev::config_db::ConfigDb,
    key: &str,
) -> (Vec<BadRegEntry>, Vec<(String, String)>) {
    parse_row(db, key, false)
}

/// Scalar rows (`imm`, `comment`, ...) carry `"target:value"` fields;
/// register rows carry `"target:token[:prop]"`.
fn parse_row(
    db: &crate::dbriev::config_db::ConfigDb,
    key: &str,
    is_scalar: bool,
) -> (Vec<BadRegEntry>, Vec<(String, String)>) {
    let mut entries = Vec::new();
    let mut pairs = Vec::new();
    let mut idx = 0;
    while let Some(field) = db.field_string(key, idx) {
        if let Some((target, rest)) = field.split_once(':') {
            let target = target.trim().to_string();
            match rest.split_once(':') {
                Some((token, prop)) => entries.push(BadRegEntry {
                    target,
                    token: token.to_string(),
                    prop: parse_prop(prop.trim()),
                }),
                None if is_scalar => pairs.push((target, rest.to_string())),
                // Register rows may omit the property (`sp: "x86_64:%rsp"`).
                None => entries.push(BadRegEntry {
                    target,
                    token: rest.to_string(),
                    prop: RegProp::None,
                }),
            }
        }
        idx += 1;
    }
    (entries, pairs)
}

/// The proof-relevant property of one portable register on one target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegProp {
    Caller,
    Callee,
    ReadOnly,
    None,
}

#[derive(Debug, Clone)]
pub struct BadRegEntry {
    pub target: String,
    pub token: String,
    pub prop: RegProp,
}

/// One target-specific spelling of a portable register (`rax` → `r0`,
/// `xmm0` → `f0`, `eax` → `r0` with width 32). Built from the same rows
/// as the portable map — no second source of truth.
#[derive(Debug, Clone)]
pub struct RegAliasEntry {
    pub target: String,
    pub canonical: String,
    /// `None` = full-width spelling (`rax`, `x0`); `Some(w)` = the
    /// width-qualified row (`.w8`/`.w16`/`.w32`; 255 = aarch64 `wN`).
    pub width: Option<u8>,
}

/// config/bad-registers.dbvl — portable register mapping + per-target
/// scalar rows (`imm` prefix, `comment` prefix).
#[derive(Debug, Clone)]
pub struct BadRegisters {
    regs: HashMap<String, Vec<BadRegEntry>>,
    /// Reverse index: source spelling (no `%`) → portable register(s).
    aliases: HashMap<String, Vec<RegAliasEntry>>,
    scalars: HashMap<String, Vec<(String, String)>>,
}

impl BadRegisters {
    pub fn load() -> Self {
        let content = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/config/bad-registers.dbvl"
        ));
        let db = crate::dbriev::config_db::ConfigDb::from_quoted_str(content)
            .unwrap_or_else(|e| panic!("config/bad-registers.dbvl parse error: {}", e));
        let mut regs = HashMap::new();
        let mut scalars = HashMap::new();
        // Every scalar-shaped row must be listed here — an unlisted row
        // silently empties its accessor (the sp/classification bug class).
        const SCALAR_ROWS: &[&str] = &[
            "imm",
            "comment",
            "declare",
            "abi_args",
            // 2026-10-08 (BILLD M3): listed — the row and the accessor
            // both existed, but the unlisted key parsed as a register row
            // and `abi_args_fp()` silently returned empty (the compile.rs
            // `f{idx}` fallback masked it).
            "abi_args_fp",
            "push_width",
            "dynamic_linker",
            "cross_as",
            "cross_ld",
            "cross_ld_flags",
            "syscall_nums",
            "float_literal",
            "abi_stack_arg_base",
            "abi_reg_args",
            "scratch_int",
            "scratch_int2",
        ];
        for key in db.keys() {
            let is_scalar = SCALAR_ROWS.contains(&key.as_str());
            let (entries, pairs) = parse_row(&db, &key, is_scalar);
            if is_scalar {
                scalars.insert(key, pairs);
            } else {
                regs.insert(key, entries);
            }
        }
        // Reverse target spellings: `%rax` → r0, `eax` → r0.w32,
        // `xmm0` → f0. Identity spellings (`r0` on thumb) are skipped —
        // the canonical name already means the right thing.
        let mut aliases: HashMap<String, Vec<RegAliasEntry>> = HashMap::new();
        for (key, entries) in &regs {
            let (canonical, width) = match key.split_once(".w") {
                Some((base, w)) => {
                    let width: Option<u8> = if w.is_empty() {
                        Some(255)
                    } else {
                        w.parse::<u8>().ok()
                    };
                    (base, width)
                }
                None => (key.as_str(), None),
            };
            for entry in entries {
                // PTX rows name virtual registers directly (`%rd2`) and
                // the raw-substitution pass already leaves them alone.
                if entry.target == "ptx" {
                    continue;
                }
                // Width-specific spellings (`eax`, `al`, `w0`) need
                // width-aware instruction selection; they ride the
                // `$N.w8` template refs instead for now. Only full-width
                // real names are accepted as source aliases.
                if width.is_some() {
                    continue;
                }
                let alias = entry.token.trim_start_matches('%').to_string();
                // Never let a target token shadow a canonical portable
                // name (`r14` is a canonical row even though x86_64's
                // %r14 maps to r12).
                if alias.is_empty() || alias == canonical || regs.contains_key(&alias) {
                    continue;
                }
                aliases.entry(alias).or_default().push(RegAliasEntry {
                    target: entry.target.clone(),
                    canonical: canonical.to_string(),
                    width,
                });
            }
        }
        BadRegisters {
            regs,
            aliases,
            scalars,
        }
    }

    /// Resolve a target-specific spelling (`rax`, `x0`, `eax`, `xmm0`)
    /// to its portable register and width. Prefers the full-width
    /// spelling when both exist (`x0` beats the `.w32` alias row).
    pub fn resolve_alias(&self, name: &str, family: &str) -> Option<(String, Option<u8>)> {
        let entries: Vec<&RegAliasEntry> = self
            .aliases
            .get(name)?
            .iter()
            .filter(|e| family.starts_with(e.target.as_str()))
            .collect();
        let pick = entries
            .iter()
            .find(|e| e.width.is_none())
            .or_else(|| entries.iter().find(|e| e.width == Some(255)))
            .or_else(|| entries.first())?;
        Some((pick.canonical.clone(), pick.width))
    }

    /// Assembler token for a target-specific spelling (`rax`, `eax`,
    /// `x0`, `w0`, `xmm0`) on `family`, or None when the family does not
    /// have it. The returned token is width-correct (`%eax` for `eax`,
    /// `w0` for `w0`).
    pub fn resolve_real(&self, name: &str, family: &str) -> Option<&str> {
        if let Some((canonical, width)) = self.resolve_alias(name, family) {
            return match width {
                Some(w) => self.resolve_w(&canonical, family, w),
                None => self.resolve(&canonical, family),
            };
        }
        // 2026-12-07 (BUGS #1): a portable name (`sp`) is not an alias key
        // (the alias table holds TARGET spellings: `rsp` → `sp`), so the
        // alias lookup misses on a name that has a spelling. Fall back to
        // the direct portable-name resolution. Undo: delete this arm; the
        // caller must pass a target spelling.
        if self.exists(name, family) {
            return self.resolve(name, family);
        }
        None
    }

    /// Every target that knows this target-specific spelling — for the
    /// "register exists only on X" diagnostic.
    pub fn alias_targets(&self, name: &str) -> Vec<String> {
        let mut v: Vec<String> = self
            .aliases
            .get(name)
            .map(|es| es.iter().map(|e| e.target.clone()).collect())
            .unwrap_or_default();
        v.sort();
        v.dedup();
        v
    }

    // Installed only after parsing and allocating a standalone script.
    // The link register must never enter the portable allocation pool.
    pub(super) fn script_link(&mut self, family: &str, token: &str) {
        self.regs.insert(
            "r_link".into(),
            vec![BadRegEntry {
                target: family.into(),
                token: token.into(),
                prop: RegProp::None,
            }],
        );
    }

    /// The assembler token for portable register `reg` on `family`.
    pub fn resolve(&self, reg: &str, family: &str) -> Option<&str> {
        self.regs
            .get(reg)?
            .iter()
            .find(|e| family.starts_with(e.target.as_str()))
            .map(|e| e.token.as_str())
    }

    /// Width-qualified resolution: the `$N.w8`-style template refs. Looks
    /// up the `.wN` row first (x86 %al, aarch64 w0, ...), falling back to
    /// the base row (riscv stores low bits of the full register).
    pub fn resolve_w(&self, reg: &str, family: &str, width: u8) -> Option<&str> {
        // Width 255 = the bare `.w` token (aarch64 `w1` — the 32-bit NAME
        // register AArch64 byte/half loads require, distinct from `.w32`'s
        // `x1`).
        let key = if width == 255 {
            format!("{reg}.w")
        } else {
            format!("{reg}.w{width}")
        };
        let wide = self
            .regs
            .get(&key)?
            .iter()
            .find(|e| family.starts_with(e.target.as_str()))
            .map(|e| e.token.as_str());
        wide.or_else(|| self.resolve(reg, family))
    }

    /// The proof property for `reg` on `family`.
    pub fn property(&self, reg: &str, family: &str) -> Option<RegProp> {
        self.regs
            .get(reg)?
            .iter()
            .find(|e| family.starts_with(e.target.as_str()))
            .map(|e| e.prop)
    }

    /// Whether the register exists on `family` at all.
    /// Is `name` a register spelling or portable name on ANY family — the
    /// target-independent half of the physreg argument check (2026-12-07,
    /// BUGS #3): the typechecker consults it so a name unknown on every
    /// target is a diagnostic with a span, never an emitter abort. The
    /// target-specific half (known on another family, not this one) stays
    /// in the emitter, which is the only place that knows the triple.
    pub fn any_family_knows(&self, name: &str) -> bool {
        self.regs.contains_key(name) || self.aliases.contains_key(name)
    }

    /// 2026-12-07 (BUGS #3): the `Asm#` raw-mode clobber-list grammar, shared
    /// by the typechecker (diagnostic with a span) and the raw-asm emitter
    /// (lowering). A token is an ASCII alphanumeric/underscore spelling
    /// (`rax`, `x0`); `%`, braces and empty entries are rejected with the
    /// what/why/fix text.
    pub fn parse_clobber_list(text: &str) -> Result<Vec<String>, String> {
        let clobbers: Vec<String> = text
            .split(',')
            .map(|c| {
                c.trim()
                    .trim_start_matches('~')
                    .trim_start_matches('{')
                    .trim_end_matches('}')
                    .trim()
                    .to_string()
            })
            .filter(|c| !c.is_empty())
            .collect();
        if clobbers.is_empty() {
            return Err(
                "an empty `clobbers:` list declares nothing - name at least one \
                 register (e.g. \"clobbers:rax,rcx\") or drop the argument"
                    .into(),
            );
        }
        if let Some(bad) = clobbers
            .iter()
            .find(|c| !c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_'))
        {
            return Err(format!(
                "`{bad}` is not a register name - write the target's own spelling \
                 (e.g. `rax`, `x0`) without `%` or braces, comma-separated"
            ));
        }
        Ok(clobbers)
    }

    /// 2026-12-07 (BUGS #3): the process-wide register table. The typechecker
    /// and the LLVM intrinsic emitter consult the SAME load — the physreg
    /// argument check and the lowering must never disagree on the register set.
    pub fn shared_table() -> &'static BadRegisters {
        static TABLE: std::sync::OnceLock<BadRegisters> = std::sync::OnceLock::new();
        TABLE.get_or_init(BadRegisters::load)
    }

    pub fn exists(&self, reg: &str, family: &str) -> bool {
        self.resolve(reg, family).is_some()
    }

    /// Sorted portable register rows (including width views and FP
    /// registers) with their per-target tokens/properties. Deterministic
    /// for ledger projection; callers must not use the returned keys as
    /// a map.
    pub fn register_rows(&self) -> Vec<(&str, &[BadRegEntry])> {
        let mut rows: Vec<(&str, &[BadRegEntry])> = self
            .regs
            .iter()
            .map(|(key, entries)| (key.as_str(), entries.as_slice()))
            .collect();
        rows.sort_by(|(a, _), (b, _)| natural_reg_key(a).cmp(&natural_reg_key(b)));
        rows
    }

    /// Sorted target families that appear in register rows.
    pub fn register_targets(&self) -> Vec<String> {
        let mut targets: Vec<String> = self
            .regs
            .values()
            .flat_map(|entries| entries.iter().map(|e| e.target.clone()))
            .collect();
        targets.sort();
        targets.dedup();
        targets
    }

    /// Every target this register maps to — diagnostics for unmapped regs.
    pub fn known_targets(&self, reg: &str) -> Vec<String> {
        self.regs
            .get(reg)
            .map(|es| es.iter().map(|e| e.target.clone()).collect())
            .unwrap_or_default()
    }

    fn scalar(&self, key: &str, family: &str) -> Option<&str> {
        self.scalars
            .get(key)?
            .iter()
            .find(|(t, _)| family.starts_with(t.as_str()))
            .map(|(_, v)| v.as_str())
    }

    /// C-ABI argument-register order (portable names) per target.
    pub fn abi_args(&self, family: &str) -> Vec<String> {
        self.scalar("abi_args", family)
            .map(|s| s.split(',').map(|x| x.trim().to_string()).collect())
            .unwrap_or_default()
    }

    /// The portable float-arg registers in C-ABI order. Empty entries
    /// filtered (the thumb `abi_args_fp: "thumb:"` row means "no FPU arg
    /// registers", not one empty name).
    pub fn abi_args_fp(&self, family: &str) -> Vec<String> {
        self.scalar("abi_args_fp", family)
            .map(|s| {
                s.split(',')
                    .map(|x| x.trim().to_string())
                    .filter(|x| !x.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Primary integer scratch for immediate materialization. Canonical
    /// portable name (`r9` etc.) — resolved through the normal map.
    pub fn scratch_int(&self, family: &str) -> Option<&str> {
        self.scalar("scratch_int", family)
    }

    /// Secondary integer scratch when the primary is live or two
    /// operands need materialization.
    pub fn scratch_int2(&self, family: &str) -> Option<&str> {
        self.scalar("scratch_int2", family)
    }

    /// The portable `push` stack decrement per target.
    /// The portable `push` stack decrement per target.
    /// counsel skips bodies with &str params (outside pure-integer subset);
    /// the contract (result == 8 || result == 16) is accurate and honest.
    #[post(term == 8 || term == 16)]
    pub fn push_width(&self, family: &str) -> i64 {
        self.scalar("push_width", family)
            .and_then(|s| s.parse().ok())
            .unwrap_or(16)
    }

    /// The dynamic-linker path for --with-libc runs.
    pub fn dynamic_linker(&self, family: &str) -> Option<&'static str> {
        self.scalar("dynamic_linker", family).map(leak_static)
    }

    /// The assembler binary for `family` (host `as` for x86_64, prefixed
    /// cross-binutils for the others).
    pub fn cross_as(&self, family: &str) -> Option<&'static str> {
        self.scalar("cross_as", family).map(leak_static)
    }

    /// The linker binary for `family`.
    pub fn cross_ld(&self, family: &str) -> Option<&'static str> {
        self.scalar("cross_ld", family).map(leak_static)
    }

    /// Extra linker flags for `family` (riscv64: --no-relax — relaxation
    /// produces gp-relative addressing no freestanding crt initializes).
    pub fn cross_ld_flags(&self, family: &str) -> Vec<&'static str> {
        self.scalar("cross_ld_flags", family)
            .map(|s| s.split(',').map(leak_static).collect())
            .unwrap_or_default()
    }

    /// How float literals materialize: `pool` (a `.rodata` block of
    /// `.double` entries) or `literal` (GAS `=` literal pools).
    pub fn float_literal(&self, family: &str) -> &'static str {
        match self.scalar("float_literal", family) {
            Some(m) => leak_static(m),
            None => "pool",
        }
    }

    /// How many arguments arrive in registers (the abi_args order).
    pub fn abi_reg_args(&self, family: &str) -> usize {
        self.scalar("abi_reg_args", family)
            .and_then(|s| s.parse().ok())
            .unwrap_or(6)
    }

    /// Byte offset of the first stack-passed argument at entry.
    pub fn abi_stack_arg_base(&self, family: &str) -> i64 {
        self.scalar("abi_stack_arg_base", family)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0)
    }

    /// Kernel-call number for a NAME on `family` (`write` → 1 on x86_64,
    /// 64 on aarch64). Unknown name = None (caller raises loudly).
    pub fn syscall_number(&self, family: &str, name: &str) -> Option<i64> {
        self.scalar("syscall_nums", family)?
            .split(',')
            .find_map(|pair| {
                let (n, v) = pair.split_once('=')?;
                (n.trim() == name).then(|| v.trim().parse().ok())?
            })
    }

    /// Every syscall name known for `family` — diagnostics.
    pub fn known_syscalls(&self, family: &str) -> Vec<String> {
        self.scalar("syscall_nums", family)
            .map(|s| {
                let mut v: Vec<String> = s
                    .split(',')
                    .filter_map(|p| p.split_once('=').map(|(n, _)| n.trim().to_string()))
                    .collect();
                v.sort();
                v
            })
            .unwrap_or_default()
    }

    /// Immediate-literal prefix per target (`$` / `#` / empty).
    pub fn imm_prefix(&self, family: &str) -> &'static str {
        match self.scalar("imm", family) {
            Some(p) => leak_static(p),
            None => "",
        }
    }

    /// GAS comment prefix per target.
    /// 2026-10-01 (bad-ptx-family plan M3 fix): the per-family register
    /// declaration lines for the kernel wrapper (PTX virtual registers
    /// must be declared; GAS families need none). `;`-split, trimmed.
    pub fn declare_lines(&self, family: &str) -> Vec<String> {
        // The `;` row separator is eaten by the split — PTX wants it
        // back on every declaration line.
        self.scalar("declare", family)
            .map(|s| {
                s.split(';')
                    .filter(|p| !p.trim().is_empty())
                    .map(|p| format!("{};", p.trim()))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn comment_prefix(&self, family: &str) -> &'static str {
        match self.scalar("comment", family) {
            Some(p) => leak_static(p),
            None => "#",
        }
    }
}

/// Portable register display order: each `rN` followed by its width views,
/// then `sp`, `pc`, and `f0`..`f15`. Lexicographic sorting would put r10
/// before r2.
fn natural_reg_key(name: &str) -> (u8, u32, u8, String) {
    let (base, width) = match name.split_once(".w") {
        Some((base, suffix)) if suffix.is_empty() => (base, 255),
        Some((base, suffix)) => (base, suffix.parse::<u8>().unwrap_or(254)),
        None => (name, 0),
    };
    let (class, index) = register_class_rank(base);
    (class, index, width, name.to_string())
}

fn register_class_rank(base: &str) -> (u8, u32) {
    if let Some(rest) = base.strip_prefix('r') {
        return (0, rest.parse::<u32>().unwrap_or(u32::MAX));
    }
    if base == "sp" {
        return (1, 0);
    }
    if base == "pc" {
        return (2, 0);
    }
    if let Some(rest) = base.strip_prefix('f') {
        return (3, rest.parse::<u32>().unwrap_or(u32::MAX));
    }
    (4, 0)
}

fn parse_prop(s: &str) -> RegProp {
    match s {
        "caller" => RegProp::Caller,
        "callee" => RegProp::Callee,
        "ro" => RegProp::ReadOnly,
        _ => RegProp::None,
    }
}

/// Scalar values are compile-time-baked config rows; the strings live for
/// the program's whole life. Promoting to 'static avoids threading a
/// lifetime through every call site for data that outlives everything.
fn leak_static(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

// Private addressing forms inherit the core row's register spelling and
// width. Install them only after the parser claims a standalone script.
impl BadIsa {
    pub(super) fn install_memory(&mut self, family: &str) {
        if self.is_core("__mem_load_off") {
            return;
        }
        for op in ["load", "store", "ldub", "lduh", "lduw", "stb", "sth", "stw"] {
            let (base, offset, class) = match family {
                "x86_64" => ("($2)", "$3!($2)", "s32"),
                "aarch64" => ("[$2]", "[$2, $3]", "int"),
                "riscv64" => ("0($2)", "$3($2)", "s12"),
                _ => return,
            };
            let form = self.lookup(op, family).unwrap().clone();
            let template = &form.reg_form;
            self.memory_form((op, &form), "off", class, template.replace(base, offset));
            if op.starts_with('s') {
                continue;
            }
            self.indexed_loads(op, &form, base);
        }
    }

    fn indexed_loads(&mut self, op: &str, form: &BadIsaLowering, base: &str) {
        let template = &form.reg_form;
        let family = form.target.as_str();
        for scale in [1u32, 2, 4, 8] {
            let (addr, args) = match family {
                "x86_64" => (format!("$4!($2,$3,{scale})"), "g s32"),
                "aarch64" if scale == 1 => ("[$2, $3]".into(), "g"),
                "aarch64" => (format!("[$2, $3, lsl #{}]", scale.trailing_zeros()), "g"),
                _ => continue,
            };
            self.memory_form(
                (op, form),
                &format!("idx{scale}"),
                args,
                template.replace(base, &addr),
            );
        }
    }

    fn memory_form(
        &mut self,
        (op, original): (&str, &BadIsaLowering),
        suffix: &str,
        extra: &str,
        template: String,
    ) {
        let mut row = self.ops[op].clone();
        let mut form = original.clone();
        form.operands = format!("g base {extra}")
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        form.reg_form = template;
        form.imm = ImmHandling::Shared;
        form.alternate = None;
        form.order = InputOrder::Independent;
        row.arity = form.operands.len();
        row.lowerings = vec![form];
        if extra.starts_with('g') {
            row.roles.as_mut().unwrap().uses.push(2);
        }
        self.ops.insert(format!("__mem_{op}_{suffix}"), row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_isa_loads_addr_sym_marker() {
        let isa = BadIsa::load();
        assert!(isa.is_core("addr"), "addr row missing");
        assert_eq!(isa.arity("addr"), Some(2));
        assert!(isa.is_sym("addr"), "addr row must carry the sym marker");
        assert!(isa.is_sym("jmp") && isa.is_sym("jz") && isa.is_sym("jnz") && isa.is_sym("call"));
        assert!(!isa.is_sym("mov"));
        let l = isa.lookup("addr", "x86_64").expect("addr x86_64 lowering");
        assert!(l.reg_form.contains("leaq"));
    }

    #[test]
    fn isa_roles_and_clobbers_load() {
        let isa = BadIsa::load();
        let defs = |op: &str| isa.roles(op).map(|r| r.defs.clone()).unwrap_or_default();
        let uses = |op: &str| isa.roles(op).map(|r| r.uses.clone()).unwrap_or_default();
        // mov dst, src — def[0], use[1]
        assert_eq!(defs("mov"), vec![0]);
        assert_eq!(uses("mov"), vec![1]);
        // add dst, a, b — def[0], uses[1,2]
        assert_eq!(defs("add"), vec![0]);
        assert_eq!(uses("add"), vec![1, 2]);
        // store value, addr — no defs, both uses
        assert!(defs("store").is_empty());
        assert_eq!(uses("store"), vec![0, 1]);
        // jeq a, b, label — two uses (the label is neither)
        for op in ["jz", "jnz"] {
            assert_eq!(uses(op), vec![0]);
            assert_eq!(uses(isa.comparison(op).unwrap()), vec![0, 1]);
        }
        // inb port, dst — use[0], def[1] (a non-leading destination)
        assert_eq!(defs("inb"), vec![1]);
        assert_eq!(uses("inb"), vec![0]);
        // no-operand ops still declare (empty) roles = known.
        assert_eq!(
            isa.roles("ret"),
            Some(&OpRoles {
                flow: Flow::Return,
                ..OpRoles::default()
            })
        );
        assert_eq!(isa.roles("jz").unwrap().flow, Flow::Branch);
        assert_eq!(isa.roles("jmp").unwrap().flow, Flow::Jump);
        assert_eq!(isa.roles("not-an-op"), None);
        // div's templates clobber %rax/%rcx/%rdx (portable r0/r1/r2).
        for r in ["r0", "r1", "r2"] {
            assert!(
                isa.clobbers("div").iter().any(|c| c == r),
                "div clobbers {r}"
            );
        }
        assert!(isa.clobbers("mov").is_empty());
    }

    #[test]
    fn bad_registers_load() {
        let regs = BadRegisters::load();
        assert_eq!(regs.resolve("r0", "x86_64"), Some("%rax"));
        assert_eq!(
            regs.resolve("r14", "x86_64"),
            None,
            "r14 has no x86_64 slot"
        );
        assert_eq!(regs.resolve("r14", "aarch64"), Some("x14"));
        assert_eq!(regs.property("r10", "x86_64"), Some(RegProp::Callee));
        assert_eq!(regs.property("r0", "x86_64"), Some(RegProp::Caller));
        assert_eq!(regs.imm_prefix("x86_64"), "$");
        assert_eq!(regs.imm_prefix("aarch64"), "#");
        assert_eq!(regs.imm_prefix("riscv64"), "");
    }

    /// 2026-12-07 (BUGS #1): `resolve_real` must accept BOTH target spellings
    /// (`rsp` → `%rsp`) and portable names (`sp` → `%rsp`): before this fix
    /// it only looked the argument up in the alias table (target spellings),
    /// so a portable name resolved to None while `resolve` answered Some.
    #[test]
    fn resolve_real_accepts_portable_names() {
        let regs = BadRegisters::load();
        assert_eq!(
            regs.resolve_real("rsp", "x86_64"),
            regs.resolve("sp", "x86_64"),
            "target spelling and portable name must agree"
        );
        assert_eq!(regs.resolve_real("sp", "x86_64"), Some("%rsp"));
        assert_eq!(regs.resolve("sp", "x86_64"), Some("%rsp"));
        assert_eq!(
            regs.resolve_real("sp", "aarch64"),
            regs.resolve("sp", "aarch64")
        );
        assert!(
            regs.resolve_real("definitely-not-a-register", "x86_64")
                .is_none(),
            "unknown names must still miss"
        );
    }

    /// 2026-10-08 (BILLD M3): the `abi_args_fp` row must reach the
    /// accessor — an unlisted scalar row parses as a register row and
    /// empties the accessor silently.
    #[test]
    fn abi_args_fp_scalar_row_loads() {
        let regs = BadRegisters::load();
        let fp = regs.abi_args_fp("x86_64");
        assert_eq!(fp.first().map(String::as_str), Some("f0"), "{fp:?}");
        assert_eq!(
            regs.abi_args_fp("aarch64").first().map(String::as_str),
            Some("f0")
        );
        assert!(
            regs.abi_args_fp("thumb").is_empty(),
            "thumb has no FPU arg row"
        );
    }
}
