use super::Lower;
use cranelift_codegen::ir::condcodes::{CondCode, IntCC};
use cranelift_codegen::ir::types::I64;
use cranelift_codegen::ir::{InstBuilder, InstructionData, Opcode, Value, ValueDef};
use cranelift_frontend::FunctionBuilder;

impl Lower<'_, '_> {
    pub(super) fn and_cells(&mut self, left: Value, right: Value) -> Value {
        and_cells(self.builder, left, right)
    }

    pub(super) fn or_cells(&mut self, left: Value, right: Value) -> Value {
        or_cells(self.builder, left, right)
    }
}

fn or_cells(builder: &mut FunctionBuilder<'_>, left: Value, right: Value) -> Value {
    if let (Some(mut low), Some(mut high)) =
        (selected_bit(builder, left), selected_bit(builder, right))
        && low.1 != high.1
    {
        if low.1 > high.1 {
            std::mem::swap(&mut low, &mut high);
        }
        // Set the lower bit conditionally on an already full-width cell.
        // This lets the native backend avoid widening a combined narrow flag.
        let zero = builder.ins().iconst(I64, 0);
        let bit = builder.ins().iconst(I64, 1i64 << high.1);
        let high_value = builder.ins().select(high.0, bit, zero);
        let both = builder.ins().bor_imm_s(high_value, 1i64 << low.1);
        return builder.ins().select(low.0, both, high_value);
    }
    builder.ins().bor(left, right)
}

fn selected_bit(builder: &FunctionBuilder<'_>, value: Value) -> Option<(Value, u32)> {
    let dfg = &builder.func.dfg;
    let ValueDef::Result(widen, _) = dfg.value_def(value) else {
        return None;
    };
    if dfg.insts[widen].opcode() != Opcode::Uextend {
        return None;
    }
    let mut condition = dfg.inst_args(widen)[0];
    let mut shift = 0;
    if let ValueDef::Result(inst, _) = dfg.value_def(condition)
        && dfg.insts[inst].opcode() == Opcode::Ishl
    {
        let [arg, amount] = *dfg.inst_args(inst) else {
            return None;
        };
        let ValueDef::Result(constant, _) = dfg.value_def(amount) else {
            return None;
        };
        let InstructionData::UnaryImm {
            opcode: Opcode::Iconst,
            imm,
        } = dfg.insts[constant]
        else {
            return None;
        };
        shift = u32::try_from(imm.bits()).ok()?;
        if shift >= dfg.value_type(condition).bits() {
            return None;
        }
        condition = arg;
    }
    let ValueDef::Result(inst, _) = dfg.value_def(condition) else {
        return None;
    };
    (dfg.insts[inst].opcode() == Opcode::Icmp).then_some((condition, shift))
}

fn and_cells(builder: &mut FunctionBuilder<'_>, left: Value, right: Value) -> Value {
    match (
        flag_predicate(builder, left),
        flag_predicate(builder, right),
    ) {
        (Some(left), Some(right)) => {
            let condition = signed_interval(builder, left, right)
                .unwrap_or_else(|| builder.ins().band(left, right));
            builder.ins().bmask(I64, condition)
        }
        (Some(predicate), None) => predicate_and_cell(builder, predicate, right),
        (None, Some(predicate)) => predicate_and_cell(builder, predicate, left),
        (None, None) => builder.ins().band(left, right),
    }
}

fn flag_predicate(builder: &mut FunctionBuilder<'_>, mask: Value) -> Option<Value> {
    let dfg = &builder.func.dfg;
    let ValueDef::Result(inst, _) = dfg.value_def(mask) else {
        return None;
    };
    if dfg.insts[inst].opcode() != Opcode::Bmask {
        return None;
    }
    let predicate = dfg.inst_args(inst)[0];
    if let ValueDef::Result(producer, _) = dfg.value_def(predicate)
        && dfg.insts[producer].opcode() == Opcode::Icmp
    {
        return Some(predicate);
    }
    // A bmask accepts any nonzero integer. Normalize an unfamiliar producer
    // before treating the predicate as a zero-or-one value.
    Some(builder.ins().icmp_imm_s(IntCC::NotEqual, predicate, 0))
}

fn predicate_and_cell(builder: &mut FunctionBuilder<'_>, predicate: Value, cell: Value) -> Value {
    if let Some(bits) = literal(builder, cell).map(|value| value as u64)
        && bits.is_power_of_two()
    {
        let shift = bits.trailing_zeros();
        // Keep small bit masks narrow so Cranelift can combine their ORs
        // before widening once. Widen first when the bit needs more room.
        let narrow = shift < builder.func.dfg.value_type(predicate).bits();
        let bit = if narrow {
            predicate
        } else {
            builder.ins().uextend(I64, predicate)
        };
        let masked = if shift == 0 {
            bit
        } else {
            builder.ins().ishl_imm_u(bit, i64::from(shift))
        };
        return if narrow {
            builder.ins().uextend(I64, masked)
        } else {
            masked
        };
    }
    let zero = builder.ins().iconst(I64, 0);
    builder.ins().select(predicate, cell, zero)
}

enum Bound {
    Lower(i128),
    Upper(i128),
}

fn signed_interval(builder: &mut FunctionBuilder<'_>, left: Value, right: Value) -> Option<Value> {
    let (cell, first) = signed_bound(builder, left)?;
    let (other, second) = signed_bound(builder, right)?;
    if cell != other {
        return None;
    }
    let (low, high) = match (first, second) {
        (Bound::Lower(low), Bound::Upper(high)) | (Bound::Upper(high), Bound::Lower(low)) => {
            (low, high)
        }
        _ => return None,
    };
    let ty = builder.func.dfg.value_type(left);
    if low > high {
        return Some(builder.ins().iconst(ty, 0));
    }
    // Rotate the signed interval so that its lower endpoint is zero. The
    // unsigned distance then accepts precisely the cells in that interval.
    let Ok(width) = u64::try_from(high - low + 1) else {
        return Some(builder.ins().iconst(ty, 1));
    };
    let low = i64::try_from(low).expect("nonempty signed interval");
    let distance = builder.ins().iadd_imm_s(cell, low.wrapping_neg());
    Some(
        builder
            .ins()
            .icmp_imm_u(IntCC::UnsignedLessThan, distance, width as i64),
    )
}

fn signed_bound(builder: &FunctionBuilder<'_>, predicate: Value) -> Option<(Value, Bound)> {
    let dfg = &builder.func.dfg;
    let ValueDef::Result(inst, _) = dfg.value_def(predicate) else {
        return None;
    };
    let InstructionData::IntCompare { cond, args, .. } = dfg.insts[inst] else {
        return None;
    };
    let (cell, bound, cond) = if let Some(bound) = literal(builder, args[1]) {
        (args[0], bound, cond)
    } else {
        (args[1], literal(builder, args[0])?, cond.swap_args())
    };
    let bound = i128::from(bound);
    let bound = match cond {
        IntCC::SignedGreaterThan => Bound::Lower(bound + 1),
        IntCC::SignedGreaterThanOrEqual => Bound::Lower(bound),
        IntCC::SignedLessThan => Bound::Upper(bound - 1),
        IntCC::SignedLessThanOrEqual => Bound::Upper(bound),
        _ => return None,
    };
    Some((cell, bound))
}

pub(super) fn literal(builder: &FunctionBuilder<'_>, value: Value) -> Option<i64> {
    let dfg = &builder.func.dfg;
    let ValueDef::Result(inst, _) = dfg.value_def(value) else {
        return None;
    };
    match dfg.insts[inst] {
        InstructionData::UnaryImm {
            opcode: Opcode::Iconst,
            imm,
        } if dfg.value_type(value) == I64 => Some(imm.bits()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Compiler;
    use cranelift_codegen::ir::Function;
    use cranelift_frontend::FunctionBuilderContext;
    use forthling::native::{Backend, Op, Primitive};

    #[test]
    fn only_combines_disjoint_predicate_bits_with_selects() {
        let mut function = Function::new();
        let mut context = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut function, &mut context);
        let block = builder.create_block();
        let left = builder.append_block_param(block, I64);
        let right = builder.append_block_param(block, I64);
        builder.switch_to_block(block);
        let left_predicate = builder.ins().icmp_imm_s(IntCC::SignedLessThan, left, 0);
        let right_predicate = builder.ins().icmp_imm_s(IntCC::SignedLessThan, right, 0);
        let one = builder.ins().iconst(I64, 1);
        let higher_bit = builder.ins().iconst(I64, 1 << 7);
        let left_bit = predicate_and_cell(&mut builder, left_predicate, one);
        let right_bit = predicate_and_cell(&mut builder, right_predicate, higher_bit);
        let overlapping = predicate_and_cell(&mut builder, right_predicate, one);
        let disjoint = or_cells(&mut builder, left_bit, right_bit);
        let shared = or_cells(&mut builder, left_bit, overlapping);
        let arbitrary = or_cells(&mut builder, left_bit, right);
        let dfg = &builder.func.dfg;
        for (value, expected) in [
            (disjoint, Opcode::Select),
            (shared, Opcode::Bor),
            (arbitrary, Opcode::Bor),
        ] {
            let ValueDef::Result(inst, _) = dfg.value_def(value) else {
                panic!("expected a generated instruction");
            };
            assert_eq!(dfg.insts[inst].opcode(), expected);
        }
    }

    #[test]
    fn lowers_a_signed_interval_to_one_unsigned_test() {
        let mut function = Function::new();
        let mut context = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut function, &mut context);
        let block = builder.create_block();
        let cell = builder.append_block_param(block, I64);
        builder.switch_to_block(block);
        let lower = builder
            .ins()
            .icmp_imm_s(IntCC::SignedGreaterThan, cell, -37);
        let upper = builder.ins().icmp_imm_s(IntCC::SignedLessThan, cell, 251);
        let lower = builder.ins().bmask(I64, lower);
        let upper = builder.ins().bmask(I64, upper);
        let result = and_cells(&mut builder, lower, upper);
        let dfg = &builder.func.dfg;
        let ValueDef::Result(mask, _) = dfg.value_def(result) else {
            panic!("expected mask")
        };
        assert_eq!(dfg.insts[mask].opcode(), Opcode::Bmask);
        let ValueDef::Result(comparison, _) = dfg.value_def(dfg.inst_args(mask)[0]) else {
            panic!("expected comparison")
        };
        assert!(matches!(
            dfg.insts[comparison],
            InstructionData::IntCompare {
                cond: IntCC::UnsignedLessThan,
                ..
            }
        ));
    }

    #[test]
    fn folded_flags_preserve_signed_endpoints_and_their_full_cell_width() {
        use Op::{End, Literal, Prim};
        use Primitive::{And, Dup, Greater, Less, Swap, ZeroLess};

        let Some(mut compiler) = Compiler::new() else {
            return;
        };
        for (low, high) in [(i64::MIN, i64::MAX), (-1, 1), (10, 20), (20, 10), (0, 0)] {
            let region = compiler
                .compile(&[
                    Prim(Dup),
                    Literal(low),
                    Prim(Greater),
                    Prim(Swap),
                    Literal(high),
                    Prim(Less),
                    Prim(And),
                    End,
                ])
                .unwrap();
            for value in [
                i64::MIN,
                i64::MIN + 1,
                -2,
                -1,
                0,
                1,
                9,
                10,
                11,
                19,
                20,
                21,
                i64::MAX - 1,
                i64::MAX,
            ] {
                let mut stack = vec![value];
                region.run(&mut stack, &mut []).unwrap();
                assert_eq!(stack, [if value > low && value < high { -1 } else { 0 }]);
            }
        }

        let dynamic = compiler.compile(&[Prim(ZeroLess), Prim(And), End]).unwrap();
        for bits in [0, 2, -1, i64::MIN, 0x7100_aaff] {
            let single_bit = compiler
                .compile(&[Prim(ZeroLess), Literal(bits), Prim(And), End])
                .unwrap();
            for value in [-1, 0, 1] {
                let mut dynamic_stack = vec![bits, value];
                let mut literal_stack = vec![value];
                let expected = [if value < 0 { bits } else { 0 }];
                dynamic.run(&mut dynamic_stack, &mut []).unwrap();
                single_bit.run(&mut literal_stack, &mut []).unwrap();
                assert_eq!(dynamic_stack, expected);
                assert_eq!(literal_stack, expected);
            }
        }
    }

    #[test]
    fn combines_predicate_masks_across_the_narrow_cell_boundary() {
        use Op::{End, Literal, Prim};
        use Primitive::{And, Or, Swap, ZeroLess};

        let Some(mut compiler) = Compiler::new() else {
            return;
        };
        for (left_bit, right_bit) in [
            (1, 2),
            (1 << 3, 1 << 7),
            (1 << 7, 1 << 3),
            (1 << 7, 1 << 8),
            (1 << 7, 1 << 7),
            (1, i64::MIN),
        ] {
            let code = compiler
                .compile(&[
                    Prim(ZeroLess),
                    Literal(right_bit),
                    Prim(And),
                    Prim(Swap),
                    Prim(ZeroLess),
                    Literal(left_bit),
                    Prim(And),
                    Prim(Or),
                    End,
                ])
                .unwrap();
            for left in [-1, 0, 1] {
                for right in [-1, 0, 1] {
                    let mut stack = vec![left, right];
                    code.run(&mut stack, &mut []).unwrap();
                    let expected = (if left < 0 { left_bit } else { 0 })
                        | (if right < 0 { right_bit } else { 0 });
                    assert_eq!(stack, [expected]);
                }
            }
        }

        let mixed = compiler
            .compile(&[Prim(ZeroLess), Literal(2), Prim(And), Prim(Or), End])
            .unwrap();
        for mask in [0, 2, i64::MIN, -1] {
            for value in [i64::MIN, 0, i64::MAX] {
                let mut stack = vec![mask, value];
                mixed.run(&mut stack, &mut []).unwrap();
                assert_eq!(stack, [mask | if value < 0 { 2 } else { 0 }]);
            }
        }
    }
}
