use crate::graph::{Graph, Op, Step};
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::types::{I32, I64};
use cranelift_codegen::ir::{Block, BlockArg, InstBuilder, MemFlagsData, Value};
use cranelift_frontend::FunctionBuilder;
use ff_core::portable::ScalarPrim;
use ff_core::{Code, Value as GuestValue};

#[derive(Clone, Copy)]
#[repr(u32)]
pub(crate) enum Fault {
    Fuel = 1,
    OperandStack = 2,
    CallDepth = 3,
    DivisionByZero = 4,
    IntegerOverflow = 5,
}

impl Fault {
    pub(crate) fn code(status: u32) -> Option<Code> {
        use Fault::*;
        Some(match status {
            value if value == Fuel as u32 => Code::FuelExhausted,
            value if value == OperandStack as u32 => Code::StackLimit,
            value if value == CallDepth as u32 => Code::CallDepthLimit,
            value if value == DivisionByZero as u32 => Code::DivisionByZero,
            value if value == IntegerOverflow as u32 => Code::IntegerOverflow,
            _ => return None,
        })
    }
}

pub(crate) fn lower(
    builder: &mut FunctionBuilder<'_>,
    graph: &Graph,
    input_count: usize,
) -> Result<(), Code> {
    let entry = builder.create_block();
    builder.append_block_params_for_function_params(entry);
    let &[inputs, outputs, state, fuel, operand_limit, frame_limit] = builder.block_params(entry)
    else {
        return Err(Code::BackendUnavailable);
    };
    let fault = builder.create_block();
    builder.append_block_param(fault, I32);
    builder.append_block_param(fault, I64);
    builder.append_block_param(fault, I64);
    let mut blocks = Vec::with_capacity(graph.steps.len());
    for depth in &graph.depths {
        blocks.push(depth.map(|depth| {
            let block = builder.create_block();
            for _ in 0..=depth {
                builder.append_block_param(block, I64);
            }
            block
        }));
    }

    builder.switch_to_block(entry);
    let mut lower = Lower {
        builder,
        fault,
        blocks,
        outputs,
        state,
        operand_limit,
        frame_limit,
    };
    // Entry limits apply once, including when a loop branches back to the first
    // canonical operation. Failed entry limits still spend the initial charge.
    let after_first_charge = lower.reserve(graph.steps[0].charge, fuel, 0);
    lower.check_limit(frame_limit, 1, Fault::CallDepth, after_first_charge, 0);
    lower.check_limit(
        operand_limit,
        input_count,
        Fault::OperandStack,
        after_first_charge,
        0,
    );
    let values = (0..input_count)
        .map(|index| {
            lower
                .builder
                .ins()
                .load(I64, MemFlagsData::trusted(), inputs, byte_offset(index))
        })
        .collect::<Vec<_>>();
    lower.jump(0, fuel, &values)?;

    for (index, step) in graph.steps.iter().copied().enumerate() {
        if let Some(block) = lower.blocks[index] {
            lower.step(index, step, block)?;
        }
    }
    lower.builder.switch_to_block(fault);
    let &[status, remaining, location] = lower.builder.block_params(fault) else {
        return Err(Code::BackendUnavailable);
    };
    lower.finish(status, remaining, location);
    Ok(())
}

struct Lower<'a, 'function> {
    builder: &'a mut FunctionBuilder<'function>,
    fault: Block,
    blocks: Vec<Option<Block>>,
    outputs: Value,
    state: Value,
    operand_limit: Value,
    frame_limit: Value,
}

impl Lower<'_, '_> {
    fn step(&mut self, index: usize, step: Step, block: Block) -> Result<(), Code> {
        self.builder.switch_to_block(block);
        let Some((&fuel, incoming)) = self.builder.block_params(block).split_first() else {
            return Err(Code::BackendUnavailable);
        };
        let mut stack = incoming.to_vec();
        let fuel = self.reserve(step.charge, fuel, index);
        let (consumed, produced) = step.op.arity();
        if produced > consumed {
            self.check_limit(
                self.operand_limit,
                stack.len() + produced - consumed,
                Fault::OperandStack,
                fuel,
                index,
            );
        }

        let next = index + 1;
        match step.op {
            Op::Push(GuestValue::I64(value)) => stack.push(self.builder.ins().iconst(I64, value)),
            Op::Push(GuestValue::Bool(value)) => {
                stack.push(self.builder.ins().iconst(I64, i64::from(value)));
            }
            Op::Push(_) => return Err(Code::BackendUnsupported),
            Op::Primitive(primitive) => self.primitive(primitive, &mut stack, fuel, index)?,
            Op::CallCheck(required) => {
                self.check_limit(self.frame_limit, required, Fault::CallDepth, fuel, index);
            }
            Op::InlineReturn => {}
            Op::BranchFalse(target) => {
                let value = stack.pop().ok_or(Code::BackendUnsupported)?;
                let condition = self.builder.ins().icmp_imm_s(IntCC::NotEqual, value, 0);
                let forward = self.block(next)?;
                let alternate = self.block(target)?;
                let arguments = Self::arguments(fuel, &stack);
                self.builder
                    .ins()
                    .brif(condition, forward, &arguments, alternate, &arguments);
                return Ok(());
            }
            Op::Jump(target) => return self.jump(target, fuel, &stack),
            Op::Return => {
                for (index, value) in stack.into_iter().enumerate() {
                    self.builder.ins().store(
                        MemFlagsData::trusted(),
                        value,
                        self.outputs,
                        byte_offset(index),
                    );
                }
                let status = self.builder.ins().iconst(I32, 0);
                let location = self.builder.ins().iconst(I64, 0);
                self.finish(status, fuel, location);
                return Ok(());
            }
        }
        self.jump(next, fuel, &stack)
    }

    fn reserve(&mut self, charge: usize, fuel: Value, step: usize) -> Value {
        if charge == 0 {
            return fuel;
        }
        self.check_limit(fuel, charge, Fault::Fuel, fuel, step);
        self.builder.ins().iadd_imm_s(fuel, -(charge as i64))
    }

    fn check_limit(
        &mut self,
        allowance: Value,
        required: usize,
        fault: Fault,
        fuel: Value,
        step: usize,
    ) {
        let permitted = self.builder.ins().icmp_imm_u(
            IntCC::UnsignedGreaterThanOrEqual,
            allowance,
            required as i64,
        );
        self.guard(permitted, fault, fuel, step);
    }

    fn guard(&mut self, permitted: Value, fault: Fault, fuel: Value, step: usize) {
        let next = self.builder.create_block();
        let status = self.builder.ins().iconst(I32, fault as i64);
        let location = self.builder.ins().iconst(I64, step as i64);
        let error = [status.into(), fuel.into(), location.into()];
        self.builder
            .ins()
            .brif(permitted, next, &[], self.fault, &error);
        self.builder.switch_to_block(next);
    }

    fn finish(&mut self, status: Value, fuel: Value, location: Value) {
        self.builder
            .ins()
            .store(MemFlagsData::trusted(), fuel, self.state, 0);
        self.builder
            .ins()
            .store(MemFlagsData::trusted(), location, self.state, 8);
        self.builder.ins().return_(&[status]);
    }

    fn block(&self, index: usize) -> Result<Block, Code> {
        self.blocks
            .get(index)
            .copied()
            .flatten()
            .ok_or(Code::BackendUnsupported)
    }

    fn arguments(fuel: Value, stack: &[Value]) -> Vec<BlockArg> {
        std::iter::once(fuel)
            .chain(stack.iter().copied())
            .map(BlockArg::from)
            .collect()
    }

    fn jump(&mut self, target: usize, fuel: Value, stack: &[Value]) -> Result<(), Code> {
        let block = self.block(target)?;
        self.builder
            .ins()
            .jump(block, &Self::arguments(fuel, stack));
        Ok(())
    }

    fn primitive(
        &mut self,
        primitive: ScalarPrim,
        stack: &mut Vec<Value>,
        fuel: Value,
        step: usize,
    ) -> Result<(), Code> {
        use ScalarPrim::*;
        let (consumed, _) = Op::Primitive(primitive).arity();
        let base = stack.len() - consumed;
        match primitive {
            Dup | Over => stack.push(stack[base]),
            Swap | Rot => stack[base..].rotate_left(1),
            Drop => stack.truncate(base),
            Print => return Err(Code::BackendUnsupported),
            Negate | Not => {
                let value = stack[base];
                stack[base] = if primitive == Negate {
                    self.builder.ins().ineg(value)
                } else {
                    self.builder.ins().bxor_imm_u(value, 1)
                };
            }
            _ => {
                let lhs = stack[base];
                let rhs = stack[base + 1];
                let result = match primitive {
                    Add => self.builder.ins().iadd(lhs, rhs),
                    Sub => self.builder.ins().isub(lhs, rhs),
                    Mul => self.builder.ins().imul(lhs, rhs),
                    Div | Mod => self.divide(primitive, lhs, rhs, fuel, step),
                    And => self.builder.ins().band(lhs, rhs),
                    Or => self.builder.ins().bor(lhs, rhs),
                    Eq => self.compare(IntCC::Equal, lhs, rhs),
                    Ne => self.compare(IntCC::NotEqual, lhs, rhs),
                    Lt => self.compare(IntCC::SignedLessThan, lhs, rhs),
                    Le => self.compare(IntCC::SignedLessThanOrEqual, lhs, rhs),
                    Gt => self.compare(IntCC::SignedGreaterThan, lhs, rhs),
                    Ge => self.compare(IntCC::SignedGreaterThanOrEqual, lhs, rhs),
                    _ => return Err(Code::BackendUnsupported),
                };
                stack.truncate(base);
                stack.push(result);
            }
        }
        Ok(())
    }

    fn compare(&mut self, relation: IntCC, lhs: Value, rhs: Value) -> Value {
        let result = self.builder.ins().icmp(relation, lhs, rhs);
        self.builder.ins().uextend(I64, result)
    }

    fn divide(
        &mut self,
        primitive: ScalarPrim,
        lhs: Value,
        rhs: Value,
        fuel: Value,
        step: usize,
    ) -> Value {
        let nonzero = self.builder.ins().icmp_imm_s(IntCC::NotEqual, rhs, 0);
        self.guard(nonzero, Fault::DivisionByZero, fuel, step);
        let left_safe = self
            .builder
            .ins()
            .icmp_imm_s(IntCC::NotEqual, lhs, i64::MIN);
        let right_safe = self.builder.ins().icmp_imm_s(IntCC::NotEqual, rhs, -1);
        let safe = self.builder.ins().bor(left_safe, right_safe);
        self.guard(safe, Fault::IntegerOverflow, fuel, step);
        if primitive == ScalarPrim::Div {
            self.builder.ins().sdiv(lhs, rhs)
        } else {
            self.builder.ins().srem(lhs, rhs)
        }
    }
}

fn byte_offset(index: usize) -> i32 {
    (size_of::<i64>() * index) as i32
}
