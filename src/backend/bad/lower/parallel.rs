// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Resolve simultaneous reads before target templates overwrite their inputs.
use super::{BadInstr, Bound, HashMap, Lowerer, Ref};
use crate::backend::bad::registry::{BadIsaLowering, InputOrder};

struct Copy {
    dst: String,
    src: String,
    text: String,
}

impl Lowerer<'_> {
    fn fixed_token(&self, index: u8) -> Result<String, String> {
        self.regs
            .resolve(&format!("r{index}"), &self.family)
            .map(str::to_owned)
            .ok_or_else(|| format!("unmapped fixed register r{index}"))
    }

    /// Compare physical identities, including macro arguments and register aliases.
    pub(super) fn overlap_recipe(
        &self,
        instr: &BadInstr,
        env: &HashMap<String, Bound>,
        row: &BadIsaLowering,
    ) -> Result<Option<String>, String> {
        let token = |n| {
            self.operand_text(
                instr,
                Ref {
                    n,
                    width: None,
                    bare: false,
                    named: false,
                },
                env,
                false,
            )
        };
        match row.order {
            InputOrder::Tied => {
                let dst = token(1)?;
                if dst == token(3)? && dst != token(2)? {
                    return alternate(row).map(Some);
                }
            }
            InputOrder::Pair([a, b]) => {
                let left = self.fixed_token(a)?;
                let right = self.fixed_token(b)?;
                if token(2)? == left && token(1)? != left {
                    if token(1)? == right {
                        return alternate(row).map(Some);
                    }
                    let mut parts = row.reg_form.splitn(3, ';');
                    let first = parts.next().unwrap();
                    let second = parts.next().ok_or("missing second fixed move")?;
                    let tail = parts.next().ok_or("missing fixed move suffix")?;
                    return Ok(Some(format!("{second}; {first}; {tail}")));
                }
            }
            InputOrder::Parallel(group) => {
                return self.parallel_recipe(instr, env, row, group).map(Some);
            }
            _ => {}
        }
        Ok(None)
    }

    fn parallel_recipe(
        &self,
        instr: &BadInstr,
        env: &HashMap<String, Bound>,
        row: &BadIsaLowering,
        group: [u8; 4],
    ) -> Result<String, String> {
        let mut parts = row.reg_form.splitn(4, ';');
        let mut pending = Vec::new();
        for (i, &dest) in group[..3].iter().enumerate() {
            let text = parts
                .next()
                .ok_or("missing fixed argument move")?
                .trim()
                .to_owned();
            let dst = self.fixed_token(dest)?;
            let n = i + 2;
            let src = self.operand_text(
                instr,
                Ref {
                    n,
                    width: None,
                    bare: false,
                    named: false,
                },
                env,
                false,
            )?;
            if src != dst {
                pending.push(Copy { dst, src, text });
            }
        }
        let number = self.fixed_token(group[3])?;
        let mov = self
            .isa
            .lookup("mov", &self.family)
            .ok_or("missing register move")?;
        let mut scheduled = schedule(pending, &number, &mov.reg_form);
        scheduled.push(
            parts
                .next()
                .ok_or("missing fixed argument suffix")?
                .to_owned(),
        );
        Ok(scheduled.join("; "))
    }
}

fn alternate(row: &BadIsaLowering) -> Result<String, String> {
    row.alternate
        .clone()
        .ok_or_else(|| "missing overlap alternative".into())
}

/// At most three moves. When no leaf remains, every source is a pending
/// destination. The separate number register is now free until the suffix.
fn schedule(mut pending: Vec<Copy>, number: &str, mov: &str) -> Vec<String> {
    let mut result = Vec::new();
    let copy = |dst: &str, src: &str| mov.replace("$1", dst).replace("$2", src);
    while !pending.is_empty() {
        let ready = pending
            .iter()
            .position(|m| !pending.iter().any(|other| other.src == m.dst));
        if let Some(i) = ready {
            result.push(pending.remove(i).text);
            continue;
        }
        let first = &mut pending[0];
        result.push(copy(number, &first.src));
        first.src = number.to_owned();
        first.text = copy(&first.dst, number);
    }
    result
}
