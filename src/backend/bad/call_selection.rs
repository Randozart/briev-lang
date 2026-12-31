//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Compare complete target lowerings. A shared body may pay for itself
//! only when several sites change together, so try groups before singles.
use super::{
    call_frames,
    lower::Lowerer,
    registry::{BadIsa, BadRegisters},
};
use crate::ast::bad::{BadBodyItem, BadProgram, BadTopLevel};
use crate::parser::bad::script::{self, Calls, Site};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

const LIMIT: usize = 32;

#[derive(Clone, Copy, Serialize)]
struct Cost {
    instructions: usize,
    stack_ops: usize,
    calls: usize,
    score: usize,
}

fn estimate(program: &BadProgram, asm: &str) -> Cost {
    let instructions = asm
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && !line.starts_with(['.', '#', '@'])
                && !line.starts_with("//")
                && !line.starts_with("__bad_data_")
                && !line.starts_with("__bad_vector.")
                && !line.ends_with(':')
        })
        .count();
    let ops = program
        .items
        .iter()
        .filter_map(|item| match item {
            BadTopLevel::Label(l) => Some(l.body.iter()),
            _ => None,
        })
        .flatten()
        .filter_map(|op| match op {
            BadBodyItem::Instr(i) => Some(i.mnemonic.as_str()),
            _ => None,
        });
    let mut stack_ops = 0;
    let mut calls = 0;
    for op in ops {
        match op {
            "push" | "pop" | "storeoff" | "loadoff" => stack_ops += 1,
            "call" => calls += 1,
            _ => {}
        }
    }
    Cost {
        instructions,
        stack_ops,
        calls,
        score: instructions + stack_ops + 3 * calls,
    }
}

#[derive(Serialize)]
struct Trial {
    offsets: Vec<usize>,
    alternative: &'static str,
    before: Cost,
    candidate: Option<Cost>,
    accepted: bool,
    reason: String,
}

pub(super) struct Selection {
    pub program: BadProgram,
    assets: BTreeMap<String, script::Dependency>,
    plan: Calls,
    trials: Vec<Trial>,
    cost: Cost,
}

pub(super) struct Inputs<'a> {
    pub scratch: (&'a str, Option<&'a str>),
    pub base_dir: Option<&'a std::path::Path>,
}

struct Compiler<'a> {
    source: &'a str,
    target: &'a str,
    family: &'a str,
    isa: &'a mut BadIsa,
    assets: script::Assets<'a>,
    scratch: (&'a str, Option<&'a str>),
}

impl Compiler<'_> {
    fn compile(
        &mut self,
        regs: &mut BadRegisters,
        outlined: BTreeSet<usize>,
    ) -> Result<Option<Selection>, String> {
        let mut plan = Calls {
            outlined,
            ..Calls::default()
        };
        let Some((script, pins)) = script::standalone(
            self.source,
            self.target,
            &mut self.assets,
            (self.isa, regs),
            &mut plan,
        )?
        else {
            return Ok(None);
        };
        self.isa.install_memory(self.family);
        let mut program = crate::backend::bld::alloc::allocate_script(
            script,
            self.isa,
            regs,
            self.family,
            Some(&pins),
        )?;
        call_frames::finish(&mut program, regs, self.family);
        let mut lower = Lowerer::new(self.isa, regs, self.family);
        lower.restrict_scratch(self.scratch.0, self.scratch.1)?;
        let cost = estimate(&program, &lower.run(&program)?);
        Ok(Some(Selection {
            program,
            assets: BTreeMap::new(),
            plan,
            cost,
            trials: Vec::new(),
        }))
    }

    fn compare(&mut self, best: &mut Selection, regs: &mut BadRegisters, offsets: Vec<usize>) {
        let mut choice = best.plan.outlined.clone();
        let inline = choice.contains(&offsets[0]);
        for id in &offsets {
            if inline {
                choice.remove(id);
            } else {
                choice.insert(*id);
            }
        }
        let mut trial = Trial {
            offsets,
            alternative: if inline { "INLINE" } else { "CALL" },
            before: best.cost,
            candidate: None,
            accepted: false,
            reason: String::new(),
        };
        let mut trial_regs = regs.clone();
        match self.compile(&mut trial_regs, choice) {
            Ok(Some(candidate)) => {
                trial.candidate = Some(candidate.cost);
                if candidate.cost.score < best.cost.score {
                    best.program = candidate.program;
                    best.plan = candidate.plan;
                    best.cost = candidate.cost;
                    *regs = trial_regs;
                    trial.accepted = true;
                    trial.reason = "lower estimated score".into();
                } else {
                    trial.reason = "no estimated improvement".into();
                }
            }
            Err(error) => trial.reason = error,
            Ok(None) => unreachable!("a site choice cannot change script ownership"),
        }
        best.trials.push(trial);
    }
}

fn alternatives(sites: &BTreeMap<usize, Site>) -> Vec<Vec<usize>> {
    let mut groups: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let mut singles = Vec::new();
    for (&id, site) in sites {
        if site.request == "auto" {
            groups.entry(&site.callee).or_default().push(id);
            singles.push(vec![id]);
        }
    }
    groups
        .into_values()
        .filter(|v| v.len() > 1)
        .chain(singles)
        .collect()
}

pub(super) fn select(
    source: &str,
    target: &str,
    isa: &mut BadIsa,
    regs: &mut BadRegisters,
    inputs: Inputs,
) -> Result<Option<Selection>, String> {
    let family = target.split('-').next().unwrap_or(target);
    let mut compiler = Compiler {
        source,
        target,
        family,
        isa,
        scratch: inputs.scratch,
        assets: script::Assets::default(),
    };
    compiler.assets.root = inputs.base_dir;
    let Some(mut best) = compiler.compile(regs, BTreeSet::new())? else {
        return Ok(None);
    };
    for group in alternatives(&best.plan.sites).into_iter().take(LIMIT) {
        compiler.compare(&mut best, regs, group);
    }
    compiler.assets.expand(&mut best.program);
    best.assets = compiler.assets.manifest;
    Ok(Some(best))
}

#[derive(Serialize)]
struct Decision<'a> {
    offset: usize,
    #[serde(flatten)]
    site: &'a Site,
    selected: &'static str,
    reason: &'static str,
}

#[derive(Serialize)]
struct Report<'a> {
    schema: &'static str,
    target: &'a str,
    estimate: &'static str,
    trial_limit: usize,
    cost: Cost,
    sites: Vec<Decision<'a>>,
    trials: &'a [Trial],
    assets: &'a BTreeMap<String, script::Dependency>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pipelines: &'a BTreeMap<usize, script::pipeline::Decision>,
    packed: &'a BTreeMap<usize, script::packed::Decision>,
    hints: &'a BTreeMap<usize, script::hints::Decision>,
}

impl Selection {
    fn report<'a>(&'a self, target: &'a str) -> Report<'a> {
        let tried: BTreeSet<_> = self
            .trials
            .iter()
            .flat_map(|t| t.offsets.iter().copied())
            .collect();
        let sites = self
            .plan
            .sites
            .iter()
            .map(|(&offset, site)| {
                let selected = if site.request == "CALL" || self.plan.outlined.contains(&offset) {
                    "CALL"
                } else {
                    "INLINE"
                };
                let reason = match site.request {
                    "auto" if tried.contains(&offset) => "bounded static comparison",
                    "auto" => "trial limit, retained inline baseline",
                    _ => "explicit boundary",
                };
                Decision {
                    offset,
                    site,
                    selected,
                    reason,
                }
            })
            .collect();
        Report {
            schema: "bad-call-ledger/v1",
            target,
            estimate: "assembly instruction lines + stack operations + 3 per machine call, no runtime profile",
            trial_limit: LIMIT,
            cost: self.cost,
            sites,
            trials: &self.trials,
            assets: &self.assets,
            pipelines: &self.plan.pipelines,
            packed: &self.plan.packed,
            hints: &self.plan.hints,
        }
    }
}

pub fn ledger(source: &str, target: &str, format: &str) -> Result<String, String> {
    ledger_at(source, target, format, None)
}

pub fn ledger_at(
    source: &str,
    target: &str,
    format: &str,
    base_dir: Option<&std::path::Path>,
) -> Result<String, String> {
    let (mut isa, mut regs) = super::registries();
    let best = select(
        source,
        target,
        &mut isa,
        &mut regs,
        Inputs {
            scratch: ("auto", None),
            base_dir,
        },
    )?
    .ok_or("use a standalone Linux integer script for the call ledger")?;
    let report = best.report(target);
    match format {
        "json" => serde_json::to_string_pretty(&report).map_err(|e| e.to_string()),
        "markdown" | "md" => Ok(markdown(&report)),
        _ => Err("choose markdown or json for the call ledger".into()),
    }
}

fn markdown(report: &Report<'_>) -> String {
    use std::fmt::Write;
    let mut out = format!(
        "# .bad call ledger for {}\n\nStatic estimate of {}. Selected score {}. Up to {} trials.\n\n| Line | Offset | Function | Request | Selected | Reason |\n|---|---|---|---|---|---|\n",
        report.target, report.estimate, report.cost.score, report.trial_limit
    );
    for d in &report.sites {
        writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} |",
            d.site.line, d.offset, d.site.callee, d.site.request, d.selected, d.reason
        )
        .unwrap();
    }
    out.push_str("\n## Whole-program trials\n\n");
    for t in report.trials {
        let score = t
            .candidate
            .map(|c| c.score.to_string())
            .unwrap_or_else(|| "unavailable".into());
        writeln!(
            out,
            "- Offsets {:?} tried {} against {}, scored {} ({})",
            t.offsets, t.alternative, t.before.score, score, t.reason
        )
        .unwrap();
    }
    if !report.pipelines.is_empty() {
        out.push_str("\n## Scalar pipelines by source offset\n\n");
        for (offset, p) in report.pipelines {
            writeln!(out, "- Line {} ({offset}) {} = {} ({} bits, virtual intermediates, one destination write)",
                p.line, p.destination, p.stages.join(" → "), p.width).unwrap();
        }
    }
    if !report.packed.is_empty() {
        out.push_str("\n## Packed operations by source offset\n\n");
        for (offset, d) in report.packed {
            let extent = match &d.count {
                Some(n) => format!("nx32 count {n}"),
                None => format!("{}x32", d.lanes),
            };
            writeln!(
                out,
                "- Line {} ({offset}) {} {}.{extent} → {}",
                d.line, d.request, d.operation, d.recipe
            )
            .unwrap();
        }
    }
    if !report.hints.is_empty() {
        out.push_str("\n## Cache hints by source offset\n\n");
        for (offset, h) in report.hints {
            writeln!(
                out,
                "- Line {} ({offset}) {} {} → {} ({})",
                h.line,
                h.request,
                h.operation,
                h.outcome,
                h.recipe.as_deref().unwrap_or("no baseline recipe")
            )
            .unwrap();
        }
    }
    if !report.assets.is_empty() {
        out.push_str("\n## Embedded files\n\n");
        for (path, file) in report.assets {
            writeln!(
                out,
                "    {path:?}  {} bytes  BLAKE3 {}",
                file.bytes, file.blake3
            )
            .unwrap();
        }
    }
    out
}
