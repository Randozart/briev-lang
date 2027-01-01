// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Plan loads for a single execution of a straight-line lane or group.
//! Registers are caller-saved and disjoint from mask, multiply and loop scratch.
use super::Chain;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Use {
    pub reg: usize,
    pub load: bool,
}

pub(super) struct Plan {
    pub splats: Vec<(usize, usize)>,
    pub stages: Vec<Use>,
}

impl Chain {
    pub(super) fn vector_plan(&self, x86: bool) -> Plan {
        // XMM0 and XMM4 hold odd products. V8..15 are partially preserved.
        let pool = if x86 {
            (5..16).chain(3..4)
        } else {
            (16..32).chain(3..8)
        };
        let regs: Vec<_> = pool.collect();
        let mut counts = vec![0; self.indices.len()];
        for &(_, i) in &self.stages {
            counts[i] += 1;
        }
        // Keep room for repeated arrays. A capture used once per group
        // still saves one splat on every subsequent iteration.
        let mut scalars: Vec<_> = (0..counts.len())
            .filter(|&i| !self.inputs[2 + i].starts_with('['))
            .collect();
        scalars.sort_by_key(|&i| std::cmp::Reverse(counts[i]));
        let arrays = self.inputs[2..]
            .iter()
            .enumerate()
            .filter(|(i, s)| s.starts_with('[') && counts[*i] > 1)
            .count();
        let capacity = regs.len().saturating_sub(arrays);
        let splats: Vec<_> = scalars
            .into_iter()
            .zip(regs.iter().copied())
            .take(capacity)
            .collect();
        let mut fixed = vec![None; counts.len()];
        for &(i, reg) in &splats {
            fixed[i] = Some(reg);
        }
        let stages = self.schedule(&regs[splats.len()..], 2, &fixed);
        Plan { splats, stages }
    }

    pub(super) fn scalar_plan(&self, family: &str) -> Vec<Use> {
        // Masked x86 needs both r9 and r10. The other integer registers
        // carry the accumulator, pointers, count, byte cursor and scratch.
        let (regs, scratch): (&[usize], usize) = match family {
            "x86_64" if self.mask.is_none() => (&[9, 10], 8),
            "x86_64" => (&[], 8),
            "aarch64" => (&[10, 11, 12, 13, 14, 15, 16, 17], 6),
            _ => (&[3, 4, 5, 6], 1),
        };
        self.schedule(regs, scratch, &vec![None; self.indices.len()])
    }

    fn schedule(&self, regs: &[usize], scratch: usize, fixed: &[Option<usize>]) -> Vec<Use> {
        let mut next = vec![usize::MAX; self.indices.len()];
        let mut future = vec![usize::MAX; self.stages.len()];
        for (pos, &(_, idx)) in self.stages.iter().enumerate().rev() {
            future[pos] = std::mem::replace(&mut next[idx], pos);
        }
        // Each occupied slot names the exact next stage that can reuse it.
        // Overwriting that position also invalidates the old value.
        let mut resident = vec![usize::MAX; regs.len()];
        self.stages
            .iter()
            .enumerate()
            .map(|(pos, &(_, idx))| {
                if let Some(reg) = fixed[idx] {
                    return Use { reg, load: false };
                }
                let later = future[pos];
                if let Some(slot) = resident.iter().position(|&n| n == pos) {
                    resident[slot] = later;
                    return Use {
                        reg: regs[slot],
                        load: false,
                    };
                }
                if let Some((slot, n)) = resident.iter_mut().enumerate().max_by_key(|(_, n)| **n)
                    && later < *n
                {
                    *n = later;
                    return Use {
                        reg: regs[slot],
                        load: true,
                    };
                }
                Use {
                    reg: scratch,
                    load: true,
                }
            })
            .collect()
    }
}
