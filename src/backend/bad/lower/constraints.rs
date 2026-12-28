// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Validate expanded source operands before staging can hide a class mismatch.
use super::{BadInstr, BadOperand, Bound, HashMap, Lowerer, TokReq};

impl Lowerer<'_> {
    pub(super) fn check_operands(
        &self,
        instr: &BadInstr,
        env: &HashMap<String, Bound>,
        slots: &[String],
    ) -> Result<(), String> {
        for (i, (op, slot)) in instr.operands.iter().zip(slots).enumerate() {
            let (class, encoding) = slot.split_once('/').unwrap_or((slot, slot));
            let valid = match op {
                BadOperand::Float(_) => encoding == "float",
                BadOperand::Int(n) => fits(encoding, *n),
                BadOperand::Expr(e) => fits(encoding, self.eval_operand_expr(e, env, instr)?),
                BadOperand::Name(name) => {
                    match env.get(name).or_else(|| self.param_env.get(name)) {
                        Some(Bound::Imm(n)) => fits(encoding, *n),
                        binding => {
                            let (token, param) = match binding {
                                Some(Bound::Token(t)) => (t.as_str(), Some(name.as_str())),
                                _ => (name.as_str(), None),
                            };
                            if self.consts.contains_key(token) {
                                fits(encoding, self.const_value(token, &[])?)
                            } else {
                                self.accepts_name(
                                    class,
                                    TokReq {
                                        name: token,
                                        width: None,
                                        allow_symbols: matches!(class, "symbol" | "csr"),
                                        instr,
                                        param,
                                    },
                                )?
                            }
                        }
                    }
                }
            };
            if !valid {
                let help = match encoding {
                    "symbol" => "expected a label or symbol, use `mov` for values",
                    "s12" => "expected -2048 through 2047",
                    "neg12" => "expected -2047 through 2048 before negation",
                    "s32" => "expected -2147483648 through 2147483647",
                    "bit64" => "expected a constant bit index from 0 through 63",
                    "bit32" => "expected a constant bit index from 0 through 31",
                    "shift64" => "expected a count from 0 through 63",
                    "cr" => "expected control register number 0, 2, 3, 4 or 8",
                    "add12" => "expected magnitude 0 through 4095, optionally shifted left by 12",
                    _ => {
                        "check the register class or load a large constant into a register where permitted"
                    }
                };
                return Err(format!(
                    "`{}` (line {}) operand {} `{}` on {} requires {slot} - {help}",
                    instr.mnemonic,
                    instr.span.line,
                    i + 1,
                    super::op_debug_name(op),
                    self.family
                ));
            }
        }
        Ok(())
    }

    fn accepts_name(&self, class: &str, req: TokReq<'_>) -> Result<bool, String> {
        let name = req.name;
        if class == "syscall" {
            return self.syscall_number_token(name, req.instr).map(|_| true);
        }
        self.token_for(&req)?;
        let canonical = self.aliases.get(name).map(String::as_str).unwrap_or(name);
        let alias = self.regs.resolve_alias(canonical, &self.family);
        if self.resolve_register(name).is_none() {
            if let Some(local) = name.strip_prefix('.')
                && !self.current_locals.contains(local)
            {
                return Err(format!(
                    "line {}: missing local label `{name}`",
                    req.instr.span.line
                ));
            }
            return Ok(req.allow_symbols);
        }
        let reg = if self.regs.exists(canonical, &self.family) {
            canonical
        } else {
            let Some((base, None)) = &alias else {
                return Ok(false);
            };
            base
        };
        Ok(match class {
            "g" => reg.starts_with('r'),
            "base" => reg.starts_with('r') || reg == "sp",
            "fp" => reg.starts_with('f'),
            _ => false,
        })
    }
}

fn fits(encoding: &str, n: i64) -> bool {
    match encoding {
        "int" => true,
        "s12" => (-2048..=2047).contains(&n),
        "neg12" => (-2047..=2048).contains(&n),
        "s32" => i32::try_from(n).is_ok(),
        "u8" => u8::try_from(n).is_ok(),
        "u12" => (0..4096).contains(&n),
        "u16" => u16::try_from(n).is_ok(),
        "u32" => u32::try_from(n).is_ok(),
        "byte" => (-128..=255).contains(&n),
        "half" => (-32768..=65535).contains(&n),
        "word32" => i32::try_from(n).is_ok() || u32::try_from(n).is_ok(),
        "cr" => matches!(n, 0 | 2 | 3 | 4 | 8),
        "bit32" => (0..32).contains(&n),
        "bit64" | "shift64" => (0..64).contains(&n),
        "left32" => (0..32).contains(&n),
        "right32" => (1..=32).contains(&n),
        "offset32" => (-255..=4095).contains(&n),
        "offset64" => (-256..=255).contains(&n) || (n % 8 == 0 && (0..=32760).contains(&n)),
        "add12" => n.unsigned_abs() < 4096 || (n % 4096 == 0 && n.unsigned_abs() <= 4095 << 12),
        "mask64" => logical_mask(n as u64),
        "mod32" => (i32::try_from(n).is_ok() || u32::try_from(n).is_ok()) && modified(n as u32),
        _ => false,
    }
}

// One circular run of ones per repeated element gives two transitions per element.
fn logical_mask(bits: u64) -> bool {
    let edges = (bits ^ bits.rotate_left(1)).count_ones();
    [2, 4, 8, 16, 32, 64]
        .into_iter()
        .any(|width| bits.rotate_left(width) == bits && edges == 128 / width)
}

// ThumbExpandImm uses a byte, replicated bytes, or a shifted eight-bit window.
fn modified(bits: u32) -> bool {
    let byte = bits & 255;
    bits == byte * 0x01010101
        || bits == byte * 0x00010001
        || bits == (bits >> 8 & 255) * 0x01000100
        || bits == 0
        || bits >> bits.trailing_zeros() <= 255
}

#[cfg(test)]
mod tests {
    use crate::backend::bad::{assemble, generate, test_dir, toolchain_available};

    fn boundaries(target: &str, good: &[&str], bad: &[&str]) {
        for line in bad {
            let src = format!("entry:\n    {line}\n    ret\n");
            let err = generate(&src, target).expect_err(line);
            assert!(
                err.contains("operand") || err.contains("missing local") || err.contains("index"),
                "{line}: {err}"
            );
        }
        let src = format!(
            "section .text\nentry:\n    {}\n    ret\n",
            good.join("\n    ")
        );
        let asm = generate(&src, target).unwrap();
        if toolchain_available(target.split('-').next().unwrap()) {
            let path = test_dir(&format!("encoding_{}_{}", good.len(), bad.len()))
                .join(format!("{target}.o"));
            assemble(&asm, target, &path).unwrap_or_else(|e| panic!("{asm}\n{e}"));
        }
    }

    #[test]
    fn register_classes_and_symbol_positions() {
        boundaries(
            "x86_64",
            &[
                "mov rax, rcx",
                "addr r0, external",
                "call external",
                "fmov f0, 1.5",
                "outb 255, 65535",
            ],
            &[
                "jeq bogus, 0, entry",
                "jeq r0, bogus, entry",
                "jmp .absent",
                "jmp r0",
                "addr f0, external",
                "mov r0, f1",
                "mov 4, r1",
                "mov pc, r0",
                "add r0, 1, r2",
                "fadd f0, f1, r0",
                "fmov r0, 1.5",
                "fmov f1, 1",
                "int r1",
                "loadoff r0, r1, r2",
                "arg r0, 9223372036854775807",
            ],
        );
        let src = ".const EDGE 2047\nentry:\n    add r0, r1, EDGE + 1\n";
        assert!(generate(src, "riscv64").unwrap_err().contains("s12"));
    }

    #[test]
    fn x86_fields() {
        boundaries(
            "x86_64",
            &[
                "add r0, r1, -2147483648",
                "mul r0, r1, 2147483647",
                "int 0",
                "int 255",
                "readcr r0, 8",
                "writecr 0, r0",
                "stb -128, r1",
                "stb 255, r1",
                "sth -32768, r1",
                "sth 65535, r1",
                "shl r0, r0, 63",
                "shr r0, r0, 0",
            ],
            &[
                "add r0, r1, -2147483649",
                "mul r0, r1, 2147483648",
                "int -1",
                "int 256",
                "readcr r0, 1",
                "writecr 9, r0",
                "stb -129, r1",
                "stb 256, r1",
                "sth -32769, r1",
                "sth 65536, r1",
                "shl r0, r1, 64",
            ],
        );
    }

    #[test]
    fn bit_branch_bounds_and_operand_classes() {
        for target in ["x86_64", "aarch64", "riscv64"] {
            boundaries(
                target,
                &["jset r0, 0, entry", "jclear r0, 63, entry"],
                &[
                    "jset r0, 64, entry",
                    "jclear r0, -1, entry",
                    "jset r0, r1, entry",
                    "jclear f0, 0, entry",
                    "jset r0, 1, .missing",
                ],
            );
        }
        boundaries(
            "thumbv7m-none-eabi",
            &["jset r1, 31, entry", "jclear r1, 0, entry"],
            &["jset r0, 32, entry", "jclear r1, -1, entry"],
        );
    }

    #[test]
    fn rv_signed_fields() {
        boundaries(
            "riscv64",
            &[
                "add r0, r1, -2048",
                "xor r0, r1, 2047",
                "sub r0, r1, -2047",
                "sub r0, r1, 2048",
                "loadoff r0, sp, -2048",
                "storeoff r0, sp, 2047",
                "csrr r0, 0",
                "csrw 4095, r0",
                "csrr r0, cycle",
                "jeq r0, 2048, entry",
                "sar r0, r1, 63",
                "shl r0, r1, 0",
            ],
            &[
                "add r0, r1, -2049",
                "xor r0, r1, 2048",
                "sub r0, r1, -2048",
                "sub r0, r1, 2049",
                "loadoff r0, sp, 2048",
                "storeoff r0, sp, -2049",
                "csrr r0, -1",
                "csrw 4096, r0",
                "csrw cycle, 1",
                "sar r0, r1, 64",
                "shl r0, r1, -1",
            ],
        );
    }

    #[test]
    fn arm_masks_scaled_offsets_and_pools() {
        boundaries(
            "aarch64",
            &[
                "add r0, r1, 4095",
                "sub r0, r1, 4096",
                "cmp r1, 16773120",
                "add r0, r1, -16773120",
                "loadoff r0, sp, -256",
                "storeoff r0, sp, 255",
                "loadoff r0, sp, 32760",
                "and r0, r1, 71777214294589695",
                "or r0, r1, -2",
                "mov r0, 4294967297",
                "fmov f0, f1",
                "fmov f1, 2.5",
                "shl r0, r1, 63",
            ],
            &[
                "add r0, r1, 4097",
                "sub r0, r1, 16777216",
                "cmp r1, -16773121",
                "loadoff r0, sp, -257",
                "storeoff r0, sp, 257",
                "loadoff r0, sp, 32768",
                "and r0, r1, 0",
                "or r0, r1, -1",
                "xor r0, r1, 5",
                "shl r0, r1, 64",
            ],
        );
        boundaries(
            "thumbv7m-none-eabi",
            &[
                "mov r0, 4294967295",
                "add r0, r1, 256",
                "cmp r1, 16711935",
                "loadoff r0, r1, -255",
                "storeoff r0, r1, 4095",
                "shl r0, r1, 0",
                "shl r0, r1, 31",
                "sar r0, r1, 1",
                "shr r0, r1, 32",
                "mul r0, r1, r2",
            ],
            &[
                "mov r0, 4294967296",
                "add r0, r1, 257",
                "cmp r1, 4095",
                "loadoff r0, r1, -256",
                "storeoff r0, r1, 4096",
                "shl r0, r1, 32",
                "shr r0, r1, 0",
                "sar r0, r1, 33",
            ],
        );
    }
}
