// ── .bad Portability Ledger ──────────────────────────────────────────
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
// 2026-12-23 (bad-portability-ledger plan): one compiler-backed view of
// the .bad portability contract. Concrete lowerings come from
// config/bad-isa.dbvl, register bindings from config/bad-registers.dbvl,
// and semantic/target facts from config/bad-portability.dbvl. The
// renderer is deterministic so a generated docs file can be checked
// against the compiler with a doc-sync test.
//
// The ledger reports strict default lowering only. It does not advertise
// an optimizer or apply declared rewrites: the emitted target assembly is
// the selected config recipe.

use super::registry::{
    BadIsa, BadIsaLowering, BadIsaOp, BadRegisters, ImmHandling, InputOrder, LoweringForm, RegProp,
};
use crate::dbriev::config_db::ConfigDb;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

pub const LEDGER_SCHEMA: &str = "bad-portability-ledger/v1";
pub const REGENERATE_COMMAND: &str =
    "brievc bad --portability > docs/architecture/bad-portability-ledger.md";
const PORTABILITY_CONFIG: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/config/bad-portability.dbvl"
));

/// The complete, deterministic Portability Ledger.
#[derive(Debug, Clone, Serialize)]
pub struct PortabilityLedger {
    pub schema: String,
    pub regenerate: String,
    pub strict_default: bool,
    pub external_optimizer: Option<String>,
    pub policy: Vec<String>,
    pub targets: Vec<TargetInfo>,
    pub ops: Vec<OpInfo>,
    pub registers: Vec<RegisterInfo>,
    pub availability_gaps: Vec<AvailabilityGap>,
    pub declared_rewrites: Vec<OpNote>,
    pub caveats: Vec<OpNote>,
}

/// One target family's current lowering, allocator and ABI policy.
#[derive(Debug, Clone, Serialize)]
pub struct TargetInfo {
    pub family: String,
    pub word_bits: u32,
    pub allocator: String,
    pub backend: String,
    pub evidence: String,
    pub assembler: Option<String>,
    pub linker: Option<String>,
    pub linker_flags: Vec<String>,
    pub imm_prefix: String,
    pub push_width: i64,
    pub scratch_int: Option<String>,
    pub scratch_int2: Option<String>,
    pub abi_args: Vec<String>,
    pub abi_args_fp: Vec<String>,
    pub abi_reg_args: usize,
    pub abi_stack_arg_base: i64,
    pub float_literal: String,
}

/// One `.bad` core operation and its per-target lowerings.
#[derive(Debug, Clone, Serialize)]
pub struct OpInfo {
    pub op: String,
    pub category: String,
    pub contract: String,
    pub flags: String,
    pub arity: usize,
    pub sym: bool,
    /// Operand roles in 1-based config notation, or `None` when the op
    /// declares no roles and cannot carry symbolic virtuals.
    pub roles: Option<RolesInfo>,
    pub roles_text: String,
    pub clobbers: Vec<String>,
    pub targets: Vec<String>,
    pub general_routine: bool,
    pub lowerings: Vec<LoweringInfo>,
    pub caveats: Vec<String>,
    pub rewrites: Vec<String>,
}

/// Operand roles using the same 1-based indices as `config/bad-isa.dbvl`.
#[derive(Debug, Clone, Serialize)]
pub struct RolesInfo {
    pub defs: Vec<usize>,
    pub uses: Vec<usize>,
    pub unary_int: bool,
    pub flow: &'static str,
}

/// One emitted-template pair for a specific operation and target.
#[derive(Debug, Clone, Serialize)]
pub struct LoweringInfo {
    pub operands: Vec<String>,
    pub target: String,
    pub input_order: String,
    pub register_form: String,
    pub immediate_policy: String,
    pub immediate_form: Option<String>,
    pub selected_immediate_template: String,
    pub materializes_immediate: bool,
    pub materialize_scratch: Vec<String>,
    pub register_instructions: usize,
    pub immediate_instructions: Option<usize>,
    pub expansion: String,
}

/// A portable register row with its target bindings.
#[derive(Debug, Clone, Serialize)]
pub struct RegisterInfo {
    pub register: String,
    pub base: String,
    pub class: String,
    pub width: Option<u32>,
    pub bindings: Vec<RegisterBinding>,
}

/// One target spelling of a portable register.
#[derive(Debug, Clone, Serialize)]
pub struct RegisterBinding {
    pub target: String,
    pub token: String,
    pub property: String,
}

/// Targets on which an operation has no lowering row.
#[derive(Debug, Clone, Serialize)]
pub struct AvailabilityGap {
    pub op: String,
    pub missing: Vec<String>,
}

/// A caveat or declared (inactive) rewrite attached to an operation.
#[derive(Debug, Clone, Serialize)]
pub struct OpNote {
    pub op: String,
    pub note: String,
}

#[derive(Debug, Clone)]
struct TargetMeta {
    word_bits: u32,
    allocator: String,
    backend: String,
    evidence: String,
}

#[derive(Debug, Clone)]
struct OpMeta {
    category: String,
    contract: String,
    flags: String,
    caveats: Vec<String>,
    rewrites: Vec<String>,
}

impl PortabilityLedger {
    /// Load and validate the ledger from the compiler's built-in config.
    pub fn load() -> Result<Self, String> {
        let isa = BadIsa::load();
        let regs = BadRegisters::load();
        Self::from_sources(&isa, &regs, PORTABILITY_CONFIG)
    }

    /// Load the ledger and optionally narrow it to one target triple/family.
    pub fn load_filtered(target: Option<&str>) -> Result<Self, String> {
        let ledger = Self::load()?;
        match target {
            Some(t) => ledger.filtered(t),
            None => Ok(ledger),
        }
    }

    /// Build the ledger from explicit registries and metadata source. The
    /// source must come from `config/bad-portability.dbvl`.
    fn from_sources(isa: &BadIsa, regs: &BadRegisters, source: &str) -> Result<Self, String> {
        let db = ConfigDb::from_quoted_str(source)
            .map_err(|e| format!("config/bad-portability.dbvl parse error: {e}"))?;
        let (policy, op_meta, target_meta) = parse_metadata(&db)?;
        validate_coverage(isa, regs, &op_meta, &target_meta)?;

        let target_families = collect_target_families(isa, regs);
        let mut targets: Vec<TargetInfo> = target_families
            .iter()
            .map(|family| {
                let meta = &target_meta[family];
                target_info(family, meta, regs)
            })
            .collect();
        targets.sort_by(|a, b| target_sort_key(&a.family).cmp(&target_sort_key(&b.family)));

        let target_by_family: BTreeMap<&str, &TargetInfo> =
            targets.iter().map(|t| (t.family.as_str(), t)).collect();
        let all_target_names: Vec<String> = targets.iter().map(|t| t.family.clone()).collect();

        let mut ops = Vec::with_capacity(isa.descriptors().len());
        for (name, op) in isa.descriptors() {
            let meta = &op_meta[name];
            ops.push(build_op_info(
                name,
                op,
                meta,
                &target_by_family,
                &all_target_names,
            ));
        }
        let registers = build_register_rows(regs);
        let availability_gaps = compute_availability_gaps(&ops, &targets);
        let (declared_rewrites, caveats) = collect_notes(&ops);

        Ok(PortabilityLedger {
            schema: LEDGER_SCHEMA.to_string(),
            regenerate: REGENERATE_COMMAND.to_string(),
            strict_default: true,
            external_optimizer: None,
            policy,
            targets,
            ops,
            registers,
            availability_gaps,
            declared_rewrites,
            caveats,
        })
    }

    /// Narrow the ledger to targets matching a CLI triple or family. Target
    /// matching uses the same `family.starts_with(row_target)` rule as the
    /// lowerer and register resolver.
    pub fn filtered(mut self, target: &str) -> Result<Self, String> {
        let family = target_family(target);
        if family.is_empty() {
            return Err(
                "bad --portability: --target needs a triple or family (e.g. x86_64, aarch64, \
                 riscv64, thumb, ptx)"
                    .into(),
            );
        }
        let known: Vec<String> = self.targets.iter().map(|t| t.family.clone()).collect();
        let selected: Vec<TargetInfo> = self
            .targets
            .iter()
            .filter(|t| family.starts_with(&t.family))
            .cloned()
            .collect();
        if selected.is_empty() {
            return Err(format!(
                "bad --portability: unknown target `{target}` - known target families: {}",
                known.join(", ")
            ));
        }

        for op in &mut self.ops {
            op.lowerings.retain(|l| family.starts_with(&l.target));
            if op.general_routine {
                op.targets = selected.iter().map(|t| t.family.clone()).collect();
            } else {
                op.targets = lowering_targets(&op.lowerings);
            }
        }
        for row in &mut self.registers {
            row.bindings.retain(|b| family.starts_with(&b.target));
        }
        self.registers.retain(|r| !r.bindings.is_empty());
        self.targets = selected;
        self.availability_gaps = compute_availability_gaps(&self.ops, &self.targets);
        Ok(self)
    }

    /// Deterministic JSON rendering for tooling and tests.
    pub fn to_json_pretty(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self)
            .map_err(|e| format!("bad --portability: cannot serialize ledger JSON: {e}"))
    }

    /// Deterministic Markdown rendering for the committed architecture doc.
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        render_header(&mut out, self);
        render_policy(&mut out, self);
        render_targets(&mut out, self);
        render_registers(&mut out, self);
        render_addressing(&mut out, self);
        render_operations(&mut out, self);
        render_lowerings(&mut out, self);
        render_gaps(&mut out, self);
        render_notes(&mut out, self);
        out
    }
}

fn parse_metadata(
    db: &ConfigDb,
) -> Result<
    (
        Vec<String>,
        BTreeMap<String, OpMeta>,
        BTreeMap<String, TargetMeta>,
    ),
    String,
> {
    let mut seen = BTreeSet::new();
    let mut policy = Vec::new();
    let mut op_meta = BTreeMap::new();
    let mut target_meta = BTreeMap::new();

    for key in db.keys() {
        let normalized = key.to_ascii_lowercase();
        if !seen.insert(normalized.clone()) {
            return Err(format!(
                "config/bad-portability.dbvl: duplicate key `{key}` - each row must appear once"
            ));
        }
        if normalized == "policy" {
            policy = parse_policy(db, &key)?;
            continue;
        }
        if let Some(family) = normalized.strip_prefix("target_") {
            let meta = parse_target_meta(db, &key)?;
            target_meta.insert(family.to_string(), meta);
            continue;
        }
        let meta = parse_op_meta(db, &key, &normalized)?;
        op_meta.insert(normalized, meta);
    }

    if policy.is_empty() {
        return Err(
            "config/bad-portability.dbvl: missing `policy` row - add the strict selection \
             policy fields"
                .into(),
        );
    }
    Ok((policy, op_meta, target_meta))
}

fn parse_policy(db: &ConfigDb, key: &str) -> Result<Vec<String>, String> {
    let mut policy = Vec::new();
    let mut idx = 0;
    while let Some(field) = db.field_string(key, idx) {
        if field.trim().is_empty() {
            return Err(format!(
                "config/bad-portability.dbvl `{key}`: empty policy field at position {idx} - \
                 remove it or fill in the rule"
            ));
        }
        policy.push(field.to_string());
        idx += 1;
    }
    Ok(policy)
}

enum OpField {
    Category(String),
    Contract(String),
    Flags(String),
    Caution(String),
    Rewrite(String),
}

fn classify_op_field(key: &str, field: &str) -> Result<OpField, String> {
    let Some((name, value)) = field.split_once(' ') else {
        return Err(unknown_op_field(key, field));
    };
    let value = value.trim().to_string();
    match name {
        "category" => Ok(OpField::Category(value)),
        "contract" => Ok(OpField::Contract(value)),
        "flags" => Ok(OpField::Flags(value)),
        "caution" => Ok(OpField::Caution(value)),
        "rewrite" => Ok(OpField::Rewrite(value)),
        _ => Err(unknown_op_field(key, field)),
    }
}

fn unknown_op_field(key: &str, field: &str) -> String {
    format!(
        "config/bad-portability.dbvl `{key}`: unknown field `{field}` - use \
         `category ...`, `contract ...`, `flags ...`, `caution ...` or `rewrite ...`"
    )
}

fn parse_op_meta(db: &ConfigDb, key: &str, op: &str) -> Result<OpMeta, String> {
    let mut category: Option<String> = None;
    let mut contract: Option<String> = None;
    let mut flags: Option<String> = None;
    let mut caveats = Vec::new();
    let mut rewrites = Vec::new();
    let mut idx = 0;
    while let Some(field) = db.field_string(key, idx) {
        match classify_op_field(key, field)? {
            OpField::Category(v) => set_once(&mut category, &v, key, "category")?,
            OpField::Contract(v) => set_once(&mut contract, &v, key, "contract")?,
            OpField::Flags(v) => set_once(&mut flags, &v, key, "flags")?,
            OpField::Caution(v) => caveats.push(v),
            OpField::Rewrite(v) => rewrites.push(v),
        }
        idx += 1;
    }
    let category = category.ok_or_else(|| missing_op_field(key, op, "category ..."))?;
    let contract = contract.ok_or_else(|| missing_op_field(key, op, "contract ..."))?;
    let flags = flags.ok_or_else(|| missing_op_field(key, op, "flags ..."))?;
    Ok(OpMeta {
        category,
        contract,
        flags,
        caveats,
        rewrites,
    })
}

fn missing_op_field(key: &str, op: &str, field: &str) -> String {
    format!("config/bad-portability.dbvl `{key}`: missing `{field}` field for op `{op}`")
}

fn set_once(slot: &mut Option<String>, value: &str, key: &str, field: &str) -> Result<(), String> {
    if slot.is_some() {
        return Err(format!(
            "config/bad-portability.dbvl `{key}`: duplicate `{field}` field - keep one"
        ));
    }
    *slot = Some(value.trim().to_string());
    Ok(())
}

enum TargetField {
    WordBits(String),
    Allocator(String),
    Backend(String),
    Evidence(String),
}

fn classify_target_field(key: &str, field: &str) -> Result<TargetField, String> {
    let Some((name, value)) = field.split_once(' ') else {
        return Err(unknown_target_field(key, field));
    };
    let value = value.trim().to_string();
    match name {
        "word_bits" => Ok(TargetField::WordBits(value)),
        "allocator" => Ok(TargetField::Allocator(value)),
        "backend" => Ok(TargetField::Backend(value)),
        "evidence" => Ok(TargetField::Evidence(value)),
        _ => Err(unknown_target_field(key, field)),
    }
}

fn unknown_target_field(key: &str, field: &str) -> String {
    format!(
        "config/bad-portability.dbvl `{key}`: unknown target field `{field}` - use \
         `word_bits N`, `allocator ...`, `backend ...` or `evidence ...`"
    )
}

fn parse_target_meta(db: &ConfigDb, key: &str) -> Result<TargetMeta, String> {
    let mut word_bits: Option<u32> = None;
    let mut allocator: Option<String> = None;
    let mut backend: Option<String> = None;
    let mut evidence: Option<String> = None;
    let mut idx = 0;
    while let Some(field) = db.field_string(key, idx) {
        match classify_target_field(key, field)? {
            TargetField::WordBits(v) => {
                if word_bits.is_some() {
                    return Err(format!(
                        "config/bad-portability.dbvl `{key}`: duplicate `word_bits` field"
                    ));
                }
                word_bits = Some(parse_word_bits(key, &v)?);
            }
            TargetField::Allocator(v) => set_once(&mut allocator, &v, key, "allocator")?,
            TargetField::Backend(v) => set_once(&mut backend, &v, key, "backend")?,
            TargetField::Evidence(v) => set_once(&mut evidence, &v, key, "evidence")?,
        }
        idx += 1;
    }
    Ok(TargetMeta {
        word_bits: word_bits.ok_or_else(|| {
            format!("config/bad-portability.dbvl `{key}`: missing `word_bits N` field")
        })?,
        allocator: allocator.ok_or_else(|| {
            format!("config/bad-portability.dbvl `{key}`: missing `allocator ...` field")
        })?,
        backend: backend.ok_or_else(|| {
            format!("config/bad-portability.dbvl `{key}`: missing `backend ...` field")
        })?,
        evidence: evidence.ok_or_else(|| {
            format!("config/bad-portability.dbvl `{key}`: missing `evidence ...` field")
        })?,
    })
}

fn parse_word_bits(key: &str, value: &str) -> Result<u32, String> {
    let bits: u32 = value.parse().map_err(|_| {
        format!(
            "config/bad-portability.dbvl `{key}`: word_bits `{value}` is not a positive integer"
        )
    })?;
    if bits == 0 {
        return Err(format!(
            "config/bad-portability.dbvl `{key}`: word_bits must be positive"
        ));
    }
    Ok(bits)
}

fn validate_coverage(
    isa: &BadIsa,
    regs: &BadRegisters,
    op_meta: &BTreeMap<String, OpMeta>,
    target_meta: &BTreeMap<String, TargetMeta>,
) -> Result<(), String> {
    let core_ops: BTreeSet<String> = isa
        .descriptors()
        .iter()
        .map(|(name, _)| name.to_ascii_lowercase())
        .collect();
    if core_ops.is_empty() {
        return Err(
            "config/bad-isa.dbvl: no core operations loaded - the portability ledger needs a \
             non-empty core ISA"
                .into(),
        );
    }
    for op in &core_ops {
        if !op_meta.contains_key(op) {
            return Err(format!(
                "config/bad-portability.dbvl: missing metadata for core op `{op}` - add \
                 `{op}: \"category ...\"; \"contract ...\"; \"flags ...\";`"
            ));
        }
    }
    for op in op_meta.keys() {
        if !core_ops.contains(op) {
            return Err(format!(
                "config/bad-portability.dbvl: metadata row `{op}` names no core .bad op - \
                 remove it or add the operation to config/bad-isa.dbvl"
            ));
        }
    }

    let target_families = collect_target_families(isa, regs);
    if target_families.is_empty() {
        return Err(
            "bad portability: no lowering or register target families loaded - check \
             config/bad-isa.dbvl and config/bad-registers.dbvl"
                .into(),
        );
    }
    for family in &target_families {
        if !target_meta.contains_key(family) {
            return Err(format!(
                "config/bad-portability.dbvl: missing `target_{family}` row - add word_bits, \
                 allocator, backend and evidence for that target"
            ));
        }
    }
    for family in target_meta.keys() {
        if !target_families.contains(family) {
            return Err(format!(
                "config/bad-portability.dbvl: `target_{family}` has no lowering or register \
                 rows - remove it or add the target to the registries"
            ));
        }
    }
    if regs.register_rows().is_empty() {
        return Err(
            "config/bad-registers.dbvl: no register rows loaded - the portability ledger \
             cannot describe register bindings"
                .into(),
        );
    }
    Ok(())
}

fn collect_target_families(isa: &BadIsa, regs: &BadRegisters) -> BTreeSet<String> {
    let mut families: BTreeSet<String> = isa
        .targets()
        .into_iter()
        .map(|f| f.to_ascii_lowercase())
        .collect();
    families.extend(
        regs.register_targets()
            .into_iter()
            .map(|f| f.to_ascii_lowercase()),
    );
    families
}

fn target_info(family: &str, meta: &TargetMeta, regs: &BadRegisters) -> TargetInfo {
    TargetInfo {
        family: family.to_string(),
        word_bits: meta.word_bits,
        allocator: meta.allocator.clone(),
        backend: meta.backend.clone(),
        evidence: meta.evidence.clone(),
        assembler: regs.cross_as(family).map(str::to_string),
        linker: regs.cross_ld(family).map(str::to_string),
        linker_flags: regs
            .cross_ld_flags(family)
            .into_iter()
            .map(str::to_string)
            .collect(),
        imm_prefix: regs.imm_prefix(family).to_string(),
        push_width: regs.push_width(family),
        scratch_int: regs.scratch_int(family).map(str::to_string),
        scratch_int2: regs.scratch_int2(family).map(str::to_string),
        abi_args: regs.abi_args(family),
        abi_args_fp: regs.abi_args_fp(family),
        abi_reg_args: regs.abi_reg_args(family),
        abi_stack_arg_base: regs.abi_stack_arg_base(family),
        float_literal: regs.float_literal(family).to_string(),
    }
}

fn build_op_info(
    name: &str,
    op: &BadIsaOp,
    meta: &OpMeta,
    target_by_family: &BTreeMap<&str, &TargetInfo>,
    all_targets: &[String],
) -> OpInfo {
    let general_routine = name == "arg";
    let mut lowerings: Vec<LoweringInfo> = op
        .lowerings
        .iter()
        .map(|lowering| {
            let target = target_by_family.get(lowering.target.as_str()).copied();
            lowering_info(lowering, target)
        })
        .collect();
    lowerings.sort_by(|a, b| target_sort_key(&a.target).cmp(&target_sort_key(&b.target)));

    let targets = if general_routine {
        all_targets.to_vec()
    } else {
        lowering_targets(&lowerings)
    };
    let roles = op.roles.as_ref().map(|r| RolesInfo {
        defs: r.defs.iter().map(|idx| idx + 1).collect(),
        uses: r.uses.iter().map(|idx| idx + 1).collect(),
        unary_int: r.unary_int,
        flow: r.flow.label(),
    });
    let roles_text = roles_text(op);
    OpInfo {
        op: name.to_string(),
        category: meta.category.clone(),
        contract: meta.contract.clone(),
        flags: meta.flags.clone(),
        arity: op.arity,
        sym: op.sym,
        roles,
        roles_text,
        clobbers: op.clobbers.clone(),
        targets,
        general_routine,
        lowerings,
        caveats: meta.caveats.clone(),
        rewrites: meta.rewrites.clone(),
    }
}

fn lowering_info(lowering: &BadIsaLowering, target: Option<&TargetInfo>) -> LoweringInfo {
    let reg_select = lowering.select(false);
    let imm_select = lowering.select(true);
    let materializes_immediate = imm_select.form == LoweringForm::Materialize;
    let materialize_scratch = if materializes_immediate {
        target.map(target_scratches).unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut immediate_policy = lowering.immediate_policy().to_string();
    if materializes_immediate && !materialize_scratch.is_empty() {
        let _ = write!(
            immediate_policy,
            " via {} then {}",
            materialize_scratch
                .first()
                .map(String::as_str)
                .unwrap_or("(none)"),
            materialize_scratch
                .get(1)
                .map(String::as_str)
                .unwrap_or("(none)")
        );
    }
    let immediate_form = match &lowering.imm {
        ImmHandling::Form(template) => Some(template.clone()),
        _ => None,
    };
    let register_instructions = instruction_count(&reg_select.template);
    let immediate_instructions = match &lowering.imm {
        ImmHandling::Shared => Some(register_instructions),
        ImmHandling::Form(template) => Some(instruction_count(template)),
        ImmHandling::Illegal => None,
    };
    let mut expansion = expansion_summary(lowering, register_instructions, immediate_instructions);
    if let InputOrder::ProtectRight(a, b) = lowering.order {
        let _ = write!(expansion, " plus a copy if input 3 is r{a} or r{b}");
        immediate_policy = "distinct immediate form for operand 3 only".into();
    }
    if let InputOrder::Count(r) = lowering.order {
        let _ = write!(
            expansion,
            " (operand 3 selects form, output conflicts with r{r} or the variable count may add a result copy)"
        );
    }
    if let InputOrder::Accumulate(r) = lowering.order {
        immediate_policy = format!("commute into r{r} when possible, otherwise {immediate_policy}");
        expansion = format!(
            "register {register_instructions} instructions plus one copy only if operand 3 remains literal after commutation"
        );
    }
    if let Some(alternate) = &lowering.alternate {
        let _ = write!(expansion, " (overlap alternative: {alternate})");
    }
    if let InputOrder::Parallel([_, _, _, n]) = lowering.order {
        let _ = write!(
            expansion,
            " (parallel copies, omit identities, break cycles via r{n} before loading the number)"
        );
    }
    LoweringInfo {
        target: lowering.target.clone(),
        input_order: input_order_label(lowering.order),
        operands: lowering.operands.clone(),
        register_form: lowering.reg_form.clone(),
        immediate_policy,
        immediate_form,
        selected_immediate_template: imm_select.template.to_string(),
        materializes_immediate,
        materialize_scratch,
        register_instructions,
        immediate_instructions,
        expansion,
    }
}

fn target_scratches(target: &TargetInfo) -> Vec<String> {
    let mut scratches = Vec::new();
    if let Some(s) = &target.scratch_int {
        scratches.push(s.clone());
    }
    if let Some(s) = &target.scratch_int2 {
        scratches.push(s.clone());
    }
    scratches
}

fn build_register_rows(regs: &BadRegisters) -> Vec<RegisterInfo> {
    regs.register_rows()
        .into_iter()
        .map(|(name, entries)| {
            let mut bindings: Vec<RegisterBinding> = entries
                .iter()
                .map(|entry| RegisterBinding {
                    target: entry.target.clone(),
                    token: entry.token.clone(),
                    property: property_label(entry.prop).to_string(),
                })
                .collect();
            bindings.sort_by(|a, b| target_sort_key(&a.target).cmp(&target_sort_key(&b.target)));
            let (base, width) = split_register_name(name);
            RegisterInfo {
                register: name.to_string(),
                class: register_class(&base).to_string(),
                base,
                width,
                bindings,
            }
        })
        .collect()
}

fn split_register_name(name: &str) -> (String, Option<u32>) {
    match name.split_once(".w") {
        Some((base, suffix)) if suffix.is_empty() => (base.to_string(), None),
        Some((base, suffix)) => (base.to_string(), suffix.parse().ok()),
        None => (name.to_string(), None),
    }
}

fn register_class(base: &str) -> &'static str {
    if base.len() > 1 && base.starts_with('r') && base[1..].chars().all(|c| c.is_ascii_digit()) {
        return "integer";
    }
    if base.len() > 1 && base.starts_with('f') && base[1..].chars().all(|c| c.is_ascii_digit()) {
        return "float";
    }
    if base == "sp" || base == "pc" {
        return "special";
    }
    "other"
}

fn lowering_targets(lowerings: &[LoweringInfo]) -> Vec<String> {
    let mut targets: Vec<String> = lowerings.iter().map(|l| l.target.clone()).collect();
    targets.sort_by(|a, b| target_sort_key(a).cmp(&target_sort_key(b)));
    targets.dedup();
    targets
}

fn compute_availability_gaps(ops: &[OpInfo], targets: &[TargetInfo]) -> Vec<AvailabilityGap> {
    let mut gaps = Vec::new();
    for op in ops {
        if op.general_routine {
            continue;
        }
        let missing: Vec<String> = targets
            .iter()
            .filter(|t| !op.lowerings.iter().any(|l| t.family.starts_with(&l.target)))
            .map(|t| t.family.clone())
            .collect();
        if !missing.is_empty() {
            gaps.push(AvailabilityGap {
                op: op.op.clone(),
                missing,
            });
        }
    }
    gaps
}

fn collect_notes(ops: &[OpInfo]) -> (Vec<OpNote>, Vec<OpNote>) {
    let mut rewrites = Vec::new();
    let mut caveats = Vec::new();
    for op in ops {
        for note in &op.rewrites {
            rewrites.push(OpNote {
                op: op.op.clone(),
                note: note.clone(),
            });
        }
        for note in &op.caveats {
            caveats.push(OpNote {
                op: op.op.clone(),
                note: note.clone(),
            });
        }
    }
    (rewrites, caveats)
}

fn target_family(target: &str) -> String {
    target
        .trim()
        .split('-')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

fn target_sort_key(family: &str) -> (u8, String) {
    let rank = match family {
        "x86_64" => 0,
        "aarch64" => 1,
        "riscv64" => 2,
        "thumb" => 3,
        "ptx" => 4,
        _ => 9,
    };
    (rank, family.to_string())
}

fn input_order_label(order: InputOrder) -> String {
    match order {
        InputOrder::Independent => "independent".into(),
        InputOrder::Tied => "@tied".into(),
        InputOrder::Parallel([a, b, c, n]) => format!("@parallel={a},{b},{c},{n}"),
        InputOrder::Pair([a, b]) => format!("@pair={a},{b}"),
        InputOrder::Value(n) => format!("@value={n}"),
        InputOrder::Count(r) => format!("@count={r}"),
        InputOrder::Accumulate(r) => format!("@accumulate={r}"),
        InputOrder::Commute => "@commute".into(),
        InputOrder::Ordered => "@ordered".into(),
        InputOrder::ProtectRight(a, b) => format!("@protect-right={a},{b}"),
    }
}

fn property_label(prop: RegProp) -> &'static str {
    match prop {
        RegProp::Caller => "caller",
        RegProp::Callee => "callee",
        RegProp::ReadOnly => "ro",
        RegProp::None => "",
    }
}

fn roles_text(op: &BadIsaOp) -> String {
    let mut parts = Vec::new();
    if let Some(roles) = &op.roles {
        parts.extend(roles.defs.iter().map(|i| format!("d{}", i + 1)));
        parts.extend(roles.uses.iter().map(|i| format!("u{}", i + 1)));
        if roles.flow != super::registry::Flow::Next {
            parts.push(roles.flow.label().to_string());
        }
        if roles.unary_int {
            parts.push("unary-int".to_string());
        }
    }
    if op.sym {
        parts.push("sym".to_string());
    }
    if parts.is_empty() {
        "none".to_string()
    } else {
        parts.join(", ")
    }
}

fn instruction_count(template: &str) -> usize {
    template
        .split(';')
        .filter(|part| !part.trim().is_empty())
        .count()
}

fn expansion_summary(
    lowering: &BadIsaLowering,
    register_instructions: usize,
    immediate_instructions: Option<usize>,
) -> String {
    match &lowering.imm {
        ImmHandling::Shared => format!(
            "{} for both forms",
            instruction_label(register_instructions)
        ),
        ImmHandling::Form(_) => format!(
            "register {}, immediate {}",
            instruction_label(register_instructions),
            instruction_label(immediate_instructions.unwrap_or(0))
        ),
        ImmHandling::Illegal => format!(
            "register {} plus one materialization move per immediate operand",
            instruction_label(register_instructions)
        ),
    }
}

fn instruction_label(count: usize) -> String {
    if count == 1 {
        "1 instruction".to_string()
    } else {
        format!("{count} instructions")
    }
}

// ── Markdown rendering ──────────────────────────────────────────────

fn render_header(out: &mut String, ledger: &PortabilityLedger) {
    let _ = writeln!(out, "# .bad Portability Ledger\n");
    let _ = writeln!(
        out,
        "> Generated, compiler-backed reference for the `.bad` portable assembly dialect.\n\
         > Do not edit this file by hand. Regenerate with:\n\
         >\n\
         > ```sh\n\
         > {}\n\
         > ```\n\
         >\n\
         > A target-specific view is available with\n\
         > `brievc bad --portability --target <triple>`; the same data is machine-readable\n\
         > with `--format json`.\n",
        ledger.regenerate
    );
    let _ = writeln!(out, "## Contract\n");
    let _ = writeln!(
        out,
        "This ledger documents **strict default lowering** (`brievc bad` with no optimizer). \
         Every row is derived at build time from `config/bad-isa.dbvl`, \
         `config/bad-registers.dbvl` and `config/bad-portability.dbvl`; the compiler validates \
         the same data before lowering, so this table and emitted assembly share one selection \
         rule.\n"
    );
    let _ = writeln!(
        out,
        "- A missing target row, feature, register or immediate constraint is a compile error. \
         `.bad` never silently falls back to another target, remaps a register, or substitutes \
         an unlisted instruction.\n\
         - Default selection is deterministic: the config recipe shown here is emitted. \
         Declared rewrites are recorded as intent only and are **not** applied.\n\
         - No external optimizing adapter is enabled. `--optimizer=llvm` is not a real option \
         until a verified `.bad → LLVM IR` lowering exists.\n"
    );
}

fn render_policy(out: &mut String, ledger: &PortabilityLedger) {
    let _ = writeln!(out, "## Strict default selection policy\n");
    for rule in &ledger.policy {
        let _ = writeln!(out, "- {}", md_text(rule));
    }
    let _ = writeln!(out);
}

fn render_targets(out: &mut String, ledger: &PortabilityLedger) {
    let _ = writeln!(out, "## Targets\n");
    let _ = writeln!(
        out,
        "CPU assemblers and linkers encode and relax the emitted machine assembly; they are \
         not general optimizing compilers. On PTX targets, final SASS is produced by `ptxas` \
         and is outside the `.bad` contract. The allocator columns are current policy, not a \
         claim of measured optimality.\n"
    );
    let _ = writeln!(
        out,
        "| Target | Word bits | Assembler | Linker | Allocator policy | Evidence |"
    );
    let _ = writeln!(out, "|---|---:|---|---|---|---|");
    for target in &ledger.targets {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} |",
            md_code(&target.family),
            target.word_bits,
            code_or_none(target.assembler.as_deref()),
            linker_cell(target),
            md_text(&target.allocator),
            md_text(&target.evidence)
        );
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "### Backend boundary per target\n");
    for target in &ledger.targets {
        let _ = writeln!(
            out,
            "- **{}** — {}",
            target.family,
            md_text(&target.backend)
        );
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "### Scratch, ABI and literal policy\n");
    let _ = writeln!(
        out,
        "| Target | Imm prefix | Push width | Scratch int | Scratch int2 | ABI reg args | ABI stack base | ABI integer args | ABI FP args | Float literal |"
    );
    let _ = writeln!(out, "|---|---|---:|---|---|---:|---:|---|---|---|");
    for target in &ledger.targets {
        let _ = writeln!(out, "{}", target_abi_row(target));
    }
    let _ = writeln!(out);
}

fn target_abi_row(t: &TargetInfo) -> String {
    let imm = if t.imm_prefix.is_empty() {
        "(none)".to_string()
    } else {
        md_code(&t.imm_prefix)
    };
    format!(
        "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
        md_code(&t.family),
        imm,
        t.push_width,
        code_or_none(t.scratch_int.as_deref()),
        code_or_none(t.scratch_int2.as_deref()),
        t.abi_reg_args,
        t.abi_stack_arg_base,
        list_or_none(&t.abi_args),
        list_or_none(&t.abi_args_fp),
        md_code(&t.float_literal),
    )
}

fn linker_cell(target: &TargetInfo) -> String {
    match &target.linker {
        None => "(none)".to_string(),
        Some(linker) if target.linker_flags.is_empty() => md_code(linker),
        Some(linker) => format!(
            "{} ({})",
            md_code(linker),
            target
                .linker_flags
                .iter()
                .map(|f| md_text(f))
                .collect::<Vec<_>>()
                .join(" ")
        ),
    }
}

fn code_or_none(value: Option<&str>) -> String {
    match value {
        Some(v) if !v.is_empty() => md_code(v),
        _ => "(none)".to_string(),
    }
}

fn list_or_none(items: &[String]) -> String {
    if items.is_empty() {
        "(none)".to_string()
    } else {
        items
            .iter()
            .map(|i| md_code(i))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn render_registers(out: &mut String, ledger: &PortabilityLedger) {
    let _ = writeln!(out, "## Portable register bindings\n");
    let _ = writeln!(
        out,
        "Portable names `r0`–`r25`, `sp`, `pc` and `f0`–`f15` map through \
         `config/bad-registers.dbvl`. Width views (`.w8`, `.w16`, `.w32` and bare `.w`) are \
         template references; source-level target spellings resolve through the alias table. \
         Properties are `caller` (caller-saved), `callee` (callee-saved) and `ro` (read-only). \
         A dash means the register does not exist on that target; referencing it there is a \
         compile error, never a silent remap.\n"
    );
    let headers: Vec<String> = ledger.targets.iter().map(|t| md_code(&t.family)).collect();
    let _ = writeln!(out, "| Register | {} |", headers.join(" | "));
    let _ = writeln!(out, "|---|{}", "---|".repeat(ledger.targets.len()));
    for row in &ledger.registers {
        let cells: Vec<String> = ledger
            .targets
            .iter()
            .map(|target| register_cell(row, &target.family))
            .collect();
        let _ = writeln!(
            out,
            "| {} | {} |",
            md_code(&row.register),
            cells.join(" | ")
        );
    }
    let _ = writeln!(out);
}

fn register_cell(row: &RegisterInfo, target_family: &str) -> String {
    let Some(binding) = row
        .bindings
        .iter()
        .find(|b| target_family.starts_with(&b.target))
    else {
        return "—".to_string();
    };
    if binding.property.is_empty() {
        md_code(&binding.token)
    } else {
        format!("{} ({})", md_code(&binding.token), binding.property)
    }
}

fn render_addressing(out: &mut String, _ledger: &PortabilityLedger) {
    let _ = writeln!(out, "## Addressing and allocation\n");
    let _ = writeln!(out, "### Addressing\n");
    let _ = writeln!(
        out,
        "Strict core instructions use explicit addressing. \
         Addresses are integer values built with ordinary arithmetic, then consumed by \
         `load`/`store` (address in operand 2) or `loadoff`/`storeoff` (base plus an immediate \
         displacement). `addr` materialises the address of a symbol. Sub-word loads and stores \
         (`ldb`, `ldub`, `ldh`, `lduh`, `lduw`, `stb`, `sth`, `stw`) select their width from the operation row. \
         Displacements and alignment are target-owned and unchecked; no allocator chooses an \
         addressing mode for strict code.\n\n\
         Linux scripts fold encodable constant byte offsets into loads and stores. \
         x86_64 loads can combine base, index times 1/2/4/8 and signed 32-bit displacement. \
         AArch64 loads accept an unscaled or element-scaled index without displacement. \
         RV64 uses shifts and adds with signed 12-bit displacement. Indexed stores form \
         the base separately to keep at most two register inputs per instruction. \
         Inspect the emitted assembly for fallback arithmetic.\n"
    );
    let _ = writeln!(out, "### Symbolic allocator\n");
    let _ = writeln!(
        out,
        "The assembly+ allocator uses the portable register window only:\n\n\
         - Integer pool: portable `r0`–`r15` rows that exist on the target.\n\
         - Linux scalar script entry also admits mapped r16–r25. Pinned locations are excluded \
         for the entire transfer interval and never used as reload scratches.\n\
         - Float pool: portable `f0`–`f15` rows that exist on the target.\n\
         - `r0` and `f0` are excluded as return registers; parameters reserved by the recipe \
         and registers named in an operation's `clobbers` are excluded.\n\
         - Configured integer materialization registers are excluded from homes and spill scratches.\n\
         - Up to two spill scratches per class are reserved from the callee-saved tail.\n\
         - When a class runs out of registers, values spill to frame slots; a requirement that \
         needs a scratch but leaves none is a compile error.\n\
         - No target-only architectural register is picked automatically. Adding a register \
         binding is a `config/bad-registers.dbvl` change, not an implicit allocator choice.\n\n\
         The allocator places symbolic values into the portable window and expands spills \
         around the strict recipe; it does not select a different instruction or target \
         lowering.\n"
    );
}

fn render_operations(out: &mut String, ledger: &PortabilityLedger) {
    let _ = writeln!(out, "## Core operation semantics\n");
    let _ = writeln!(
        out,
        "Every row below is a core `.bad` operation. `Targets` lists the target families with \
         a lowering row in `bad-isa.dbvl`; `arg` is a general ABI routine rather than a \
         per-target template. `Roles` use the 1-based config spelling (`d1` defines operand 1, \
         `u2` reads operand 2); `sym` marks label/symbol operands.\n"
    );
    let _ = writeln!(
        out,
        "| Op | Category | Arity | Targets | Roles / annotations | Clobbers | Contract | Flags |"
    );
    let _ = writeln!(out, "|---|---|---:|---|---|---|---|---|");
    for op in &ledger.ops {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} | {} | {} |",
            md_code(&op.op),
            md_text(&op.category),
            op.arity,
            op_targets_cell(op),
            md_text(&op.roles_text),
            op_clobbers_cell(op),
            md_text(&op.contract),
            md_text(&op.flags)
        );
    }
    let _ = writeln!(out);
}

fn op_targets_cell(op: &OpInfo) -> String {
    if op.general_routine {
        return "all (general ABI routine)".to_string();
    }
    if op.targets.is_empty() {
        return "none".to_string();
    }
    op.targets
        .iter()
        .map(|t| md_code(t))
        .collect::<Vec<_>>()
        .join(", ")
}

fn op_clobbers_cell(op: &OpInfo) -> String {
    if op.clobbers.is_empty() {
        return "none".to_string();
    }
    op.clobbers
        .iter()
        .map(|c| md_code(c))
        .collect::<Vec<_>>()
        .join(", ")
}

fn render_lowerings(out: &mut String, ledger: &PortabilityLedger) {
    let _ = writeln!(out, "## Per-target lowerings\n");
    let _ = writeln!(
        out,
        "Operand slots follow source order. A slash separates alternatives. See SPEC §20.1 for encoding limits. `Register form` is the template emitted when no operand is an immediate. \
         `Immediate policy` shows what happens when at least one operand is an immediate: a \
         shared spelling, a distinct immediate template, or scratch materialisation. Templates \
         use `$1`–`$N` operand slots and `;` separates emitted instructions. `arg` has no \
         per-target template; it is a general ABI routine over the target scratch/ABI scalars \
         above.\n"
    );
    let _ = writeln!(
        out,
        "| Op | Target | Operands | Input order | Register form | Immediate policy | Selected immediate template | Expansion |"
    );
    let _ = writeln!(out, "|---|---|---|---|---|---|---|---|");
    for op in &ledger.ops {
        for lowering in &op.lowerings {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} | {} | {} | {} |",
                md_code(&op.op),
                md_code(&lowering.target),
                md_code(&lowering.operands.join(" ")),
                md_text(&lowering.input_order),
                md_code(&lowering.register_form),
                md_text(&lowering.immediate_policy),
                imm_template_cell(lowering),
                md_text(&lowering.expansion)
            );
        }
    }
    let _ = writeln!(out);
}

fn imm_template_cell(lowering: &LoweringInfo) -> String {
    if lowering.materializes_immediate {
        return "register form after materialization".to_string();
    }
    if lowering.immediate_form.is_none() {
        return "same as register form".to_string();
    }
    md_code(&lowering.selected_immediate_template)
}

fn render_gaps(out: &mut String, ledger: &PortabilityLedger) {
    let _ = writeln!(out, "## Availability gaps\n");
    let _ = writeln!(
        out,
        "`arg` is omitted because it routes through target ABI scalars rather than a per-target \
         ISA row. Every other op absent from a target is a compile error when used on that \
         target.\n"
    );
    if ledger.availability_gaps.is_empty() {
        let _ = writeln!(out, "No availability gaps in the selected target set.\n");
        return;
    }
    let _ = writeln!(out, "| Op | Missing targets |");
    let _ = writeln!(out, "|---|---|");
    for gap in &ledger.availability_gaps {
        let missing = gap
            .missing
            .iter()
            .map(|t| md_code(t))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(out, "| {} | {} |", md_code(&gap.op), missing);
    }
    let _ = writeln!(out);
}

fn render_notes(out: &mut String, ledger: &PortabilityLedger) {
    let _ = writeln!(out, "## Declared canonicalisation intent (inactive)\n");
    let _ = writeln!(
        out,
        "The compiler **does not** apply these rewrites in strict mode. They are recorded so a \
         future measured optimizer has an explicit, reviewable eligibility rule.\n"
    );
    if ledger.declared_rewrites.is_empty() {
        let _ = writeln!(out, "None.\n");
    } else {
        for note in &ledger.declared_rewrites {
            let _ = writeln!(out, "- **{}** — {}", note.op, md_text(&note.note));
        }
        let _ = writeln!(out);
    }

    let _ = writeln!(out, "## Target caveats and discrepancies\n");
    if ledger.caveats.is_empty() {
        let _ = writeln!(out, "None.\n");
    } else {
        for note in &ledger.caveats {
            let _ = writeln!(out, "- **{}** — {}", note.op, md_text(&note.note));
        }
        let _ = writeln!(out);
    }
}

fn md_text(value: &str) -> String {
    value.replace('|', "\\|").replace('\n', "<br>")
}

fn md_code(value: &str) -> String {
    format!("`{}`", value.replace('|', "\\|").replace('`', "\\`"))
}

#[cfg(test)]
mod tests {
    use super::super::registry::{BadIsa, BadRegisters, ImmHandling, LoweringForm};
    use super::*;

    fn ledger() -> PortabilityLedger {
        PortabilityLedger::load().expect("built-in portability ledger must load")
    }

    fn op<'a>(ledger: &'a PortabilityLedger, name: &str) -> &'a OpInfo {
        ledger
            .ops
            .iter()
            .find(|o| o.op == name)
            .unwrap_or_else(|| panic!("missing op {name}"))
    }

    fn lowering<'a>(op: &'a OpInfo, target: &str) -> &'a LoweringInfo {
        op.lowerings
            .iter()
            .find(|l| l.target == target)
            .unwrap_or_else(|| panic!("{} has no {target} lowering", op.op))
    }

    fn register<'a>(ledger: &'a PortabilityLedger, name: &str) -> &'a RegisterInfo {
        ledger
            .registers
            .iter()
            .find(|r| r.register == name)
            .unwrap_or_else(|| panic!("missing register {name}"))
    }

    #[test]
    fn ledger_covers_every_core_operation_and_target() {
        let ledger = ledger();
        let isa = BadIsa::load();
        assert_eq!(ledger.ops.len(), isa.descriptors().len());
        assert!(ledger.ops.len() >= 90, "expected the full .bad core ISA");
        assert_eq!(ledger.targets.len(), 5);
        assert!(ledger.registers.len() >= 70);
        for op in &ledger.ops {
            assert!(!op.category.is_empty(), "{} category", op.op);
            assert!(!op.contract.is_empty(), "{} contract", op.op);
            assert!(!op.flags.is_empty(), "{} flags", op.op);
            for l in &op.lowerings {
                assert!(
                    ledger.targets.iter().any(|t| t.family == l.target),
                    "{} lowering target {} not in target summary",
                    op.op,
                    l.target
                );
            }
        }
        for target in &ledger.targets {
            assert!(target.word_bits > 0);
            assert!(!target.allocator.is_empty());
            assert!(!target.backend.is_empty());
            assert!(!target.evidence.is_empty());
        }
        for row in &ledger.registers {
            assert!(!row.bindings.is_empty(), "{} has no bindings", row.register);
        }
    }

    #[test]
    fn lowering_selection_matches_the_shared_classifier() {
        let isa = BadIsa::load();
        let ledger = ledger();
        let mut total = 0;
        for (name, op) in isa.descriptors() {
            let op_info = op_ref(&ledger, name);
            assert_eq!(op_info.lowerings.len(), op.lowerings.len());
            for lower in &op.lowerings {
                total += 1;
                assert_eq!(lower.select(false).form, LoweringForm::Reg);
                let expected = match lower.imm {
                    ImmHandling::Shared => LoweringForm::Reg,
                    ImmHandling::Form(_) => LoweringForm::Imm,
                    ImmHandling::Illegal => LoweringForm::Materialize,
                };
                let selected = lower.select(true);
                assert_eq!(selected.form, expected, "{} on {}", name, lower.target);
                let expected_template = match &lower.imm {
                    ImmHandling::Form(t) => t.as_str(),
                    _ => lower.reg_form.as_str(),
                };
                assert_eq!(selected.template, expected_template);
            }
        }
        let ledger_lowerings: usize = ledger.ops.iter().map(|o| o.lowerings.len()).sum();
        assert_eq!(ledger_lowerings, total);
    }

    fn op_ref<'a>(ledger: &'a PortabilityLedger, name: &str) -> &'a OpInfo {
        ledger
            .ops
            .iter()
            .find(|o| o.op == name)
            .unwrap_or_else(|| panic!("missing op {name}"))
    }

    #[test]
    fn representative_rows_cover_contract_edges() {
        let ledger = ledger();

        let shl = op(&ledger, "shl");
        let shl_x86 = lowering(shl, "x86_64");
        assert!(shl_x86.register_form.contains("shlq"));
        assert_eq!(shl_x86.immediate_policy, "distinct immediate form");
        assert_eq!(shl_x86.input_order, "@count=1");
        let high = lowering(op(&ledger, "mulhi"), "x86_64");
        assert_eq!(high.input_order, "@accumulate=0");
        assert!(high.materializes_immediate);
        assert!(shl_x86.immediate_form.as_deref().unwrap().contains("shlq"));
        assert!(shl.clobbers.iter().any(|c| c == "r1"));

        let mul = op(&ledger, "mul");
        assert!(
            ledger
                .declared_rewrites
                .iter()
                .any(|n| { n.op == "mul" && n.note.contains("positive power-of-two") })
        );
        let mul_a64 = lowering(mul, "aarch64");
        assert!(mul_a64.materializes_immediate);
        assert_eq!(mul_a64.materialize_scratch, vec!["r10", "r11"]);
        assert!(mul_a64.expansion.contains("materialization move"));
        assert_eq!(lowering(mul, "x86_64").input_order, "@commute");

        let div = op(&ledger, "div");
        assert!(
            ledger
                .caveats
                .iter()
                .any(|n| { n.op == "div" && n.note.contains("div.u64") })
        );
        let div_ptx = lowering(div, "ptx");
        assert!(div_ptx.register_form.contains("div.u64"));
        assert_eq!(div_ptx.immediate_policy, "shared register/immediate form");
        assert!(div.clobbers.iter().any(|c| c == "r0"));
        assert!(div.clobbers.iter().any(|c| c == "r2"));

        let modulo = op(&ledger, "mod");
        assert!(modulo.lowerings.iter().all(|l| l.target != "ptx"));
        let gap = ledger
            .availability_gaps
            .iter()
            .find(|g| g.op == "mod")
            .expect("mod has a PTX gap");
        assert!(gap.missing.iter().any(|t| t == "ptx"));
        let mod_a64 = lowering(modulo, "aarch64");
        assert!(mod_a64.register_form.contains("msub"));
        assert!(mod_a64.register_form.contains("$quot"));
        assert!(modulo.clobbers.iter().all(|c| c != "r8" && c != "r9"));
        assert!(
            ledger
                .caveats
                .iter()
                .any(|n| n.op == "mod" && n.note.contains("no PTX row"))
        );

        let sextb = lowering(op(&ledger, "sextb"), "riscv64");
        assert_eq!(sextb.register_instructions, 2);
        assert!(sextb.register_form.contains("srai"));
        assert!(sextb.materializes_immediate);
        assert_eq!(sextb.materialize_scratch, vec!["r10", "r11"]);

        let sexth = lowering(op(&ledger, "sexth"), "riscv64");
        assert_eq!(sexth.register_instructions, 2);
        assert!(sexth.register_form.contains("srai"));

        let f2 = register(&ledger, "f2");
        assert_eq!(f2.class, "float");
        let f2_tokens: Vec<&str> = f2.bindings.iter().map(|b| b.token.as_str()).collect();
        assert!(f2_tokens.contains(&"%xmm2"));
        assert!(f2_tokens.contains(&"d2"));
        assert!(f2_tokens.contains(&"fa2"));
        assert!(f2_tokens.contains(&"%f2"));

        let sp = register(&ledger, "sp");
        assert_eq!(sp.class, "special");
        let sp_targets: Vec<&str> = sp.bindings.iter().map(|b| b.target.as_str()).collect();
        assert!(sp_targets.contains(&"x86_64"));
        assert!(sp_targets.contains(&"aarch64"));
        assert!(sp_targets.contains(&"riscv64"));
        assert!(sp_targets.contains(&"thumb"));
        assert!(!sp_targets.contains(&"ptx"));

        let arg = op(&ledger, "arg");
        assert!(arg.general_routine);
        assert_eq!(arg.targets.len(), 5);
        assert!(arg.lowerings.is_empty());
    }

    #[test]
    fn target_filter_narrows_to_one_family() {
        let full = ledger();
        let x86 = full
            .clone()
            .filtered("x86_64-unknown-linux-gnu")
            .expect("x86_64 filter");
        assert_eq!(x86.targets.len(), 1);
        assert_eq!(x86.targets[0].family, "x86_64");
        assert_eq!(x86.ops.len(), full.ops.len());
        assert!(
            x86.ops
                .iter()
                .all(|o| o.lowerings.iter().all(|l| l.target == "x86_64"))
        );
        assert!(
            x86.registers
                .iter()
                .all(|r| r.bindings.iter().all(|b| b.target == "x86_64"))
        );
        assert!(x86.registers.len() < full.registers.len());
        assert!(
            x86.availability_gaps
                .iter()
                .all(|g| g.missing == vec!["x86_64"])
        );

        let thumb = full
            .clone()
            .filtered("thumbv7em-none-eabi")
            .expect("thumb filter");
        assert_eq!(thumb.targets[0].family, "thumb");
        assert!(thumb.registers.iter().all(|r| r.register != "r13"));
        assert!(thumb.registers.iter().any(|r| r.register == "r12"));

        let err = full.filtered("mips64").unwrap_err();
        assert!(err.contains("unknown target `mips64`"));
        assert!(err.contains("known target families"));
    }

    #[test]
    fn metadata_validation_rejects_missing_extra_duplicate_and_malformed_rows() {
        let isa = BadIsa::load();
        let regs = BadRegisters::load();

        let without_mov = PORTABILITY_CONFIG
            .lines()
            .filter(|line| !line.starts_with("mov:"))
            .collect::<Vec<_>>()
            .join("\n");
        let err = PortabilityLedger::from_sources(&isa, &regs, &without_mov).unwrap_err();
        assert!(err.contains("missing metadata for core op `mov`"), "{err}");

        let extra = format!(
            "{PORTABILITY_CONFIG}\nnot_a_real_op: \"category test\"; \"contract test\"; \"flags none\";\n"
        );
        let err = PortabilityLedger::from_sources(&isa, &regs, &extra).unwrap_err();
        assert!(err.contains("names no core .bad op"), "{err}");

        let duplicate =
            format!("{PORTABILITY_CONFIG}\nmov: \"category x\"; \"contract x\"; \"flags none\";\n");
        let err = PortabilityLedger::from_sources(&isa, &regs, &duplicate).unwrap_err();
        assert!(err.contains("duplicate key `mov`"), "{err}");

        let no_ptx = PORTABILITY_CONFIG
            .lines()
            .filter(|line| !line.starts_with("target_ptx:"))
            .collect::<Vec<_>>()
            .join("\n");
        let err = PortabilityLedger::from_sources(&isa, &regs, &no_ptx).unwrap_err();
        assert!(err.contains("missing `target_ptx` row"), "{err}");

        let malformed = PORTABILITY_CONFIG
            .lines()
            .map(|line| {
                if line.starts_with("mov:") {
                    line.replacen("\"contract ", "\"bogus ", 1)
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let err = PortabilityLedger::from_sources(&isa, &regs, &malformed).unwrap_err();
        assert!(err.contains("unknown field"), "{err}");

        let no_policy = PORTABILITY_CONFIG
            .lines()
            .filter(|line| !line.starts_with("policy:"))
            .collect::<Vec<_>>()
            .join("\n");
        let err = PortabilityLedger::from_sources(&isa, &regs, &no_policy).unwrap_err();
        assert!(err.contains("missing `policy` row"), "{err}");
    }

    #[test]
    fn json_and_markdown_are_deterministic_and_contain_required_sections() {
        let first = ledger();
        let second = ledger();
        assert_eq!(first.to_markdown(), second.to_markdown());
        let json = first.to_json_pretty().unwrap();
        assert_eq!(json, second.to_json_pretty().unwrap());

        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["schema"], LEDGER_SCHEMA);
        assert_eq!(value["strict_default"], true);
        assert!(value["external_optimizer"].is_null());
        assert!(value["ops"].as_array().unwrap().len() >= 90);
        assert_eq!(value["targets"].as_array().unwrap().len(), 5);
        assert!(value["registers"].as_array().unwrap().len() >= 70);

        let markdown = first.to_markdown();
        for needle in [
            "## Strict default selection policy",
            "## Targets",
            "## Portable register bindings",
            "## Addressing and allocation",
            "## Core operation semantics",
            "## Per-target lowerings",
            "## Availability gaps",
            "## Declared canonicalisation intent (inactive)",
            "## Target caveats and discrepancies",
            "`r0.w8`",
            "`f2`",
            "`sp`",
            "`shl`",
            "`mul`",
            "`div`",
            "`mod`",
            "`sextb`",
            "`sexth`",
            "positive power-of-two",
            "div.u64",
        ] {
            assert!(
                markdown.contains(needle),
                "ledger markdown missing {needle}"
            );
        }
    }
}
