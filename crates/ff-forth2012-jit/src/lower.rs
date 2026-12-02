use crate::flow::Plan;
mod checked_interval;
mod checked_pair;
mod checked_scan;
mod predicates;

use crate::interval::{self, Interval};
use crate::reduction::{self, Reduction};
use crate::scan::{self, Scan};
use cranelift_codegen::ir::condcodes::{CondCode, IntCC};
use cranelift_codegen::ir::types::{I32, I64};
use cranelift_codegen::ir::{
    Block, BlockArg, Endianness, InstBuilder, InstructionData, MemFlagsData, Opcode, Value,
    ValueDef,
};
use cranelift_frontend::FunctionBuilder;
use forthling::native::{Op, Primitive, STEP_LIMIT};

const MAX_NATIVE_STEPS: i64 = STEP_LIMIT as i64;
const MAX_DIAMOND_OPS: usize = 16;

pub(crate) fn lower(
    builder: &mut FunctionBuilder<'_>,
    code: &[Op],
    plan: &Plan,
) -> Option<Box<[u8]>> {
    let entry = builder.create_block();
    builder.append_block_params_for_function_params(entry);
    let [scratch, memory, last_cell, telemetry] = builder.block_params(entry) else {
        unreachable!("standard native ABI");
    };
    let (scratch, memory, last_cell, telemetry) = (*scratch, *memory, *last_cell, *telemetry);
    let retry = builder.create_block();
    builder.set_cold_block(retry);
    let starts = leaders(code);
    let (diamonds, skipped) = diamonds(code, &plan.incoming);
    let mut blocks = vec![None; code.len()];
    for (index, shape) in plan.shapes.iter().enumerate() {
        if let Some(shape) = shape
            && starts[index]
            && !skipped[index]
        {
            let block = builder.create_block();
            // Telemetry, stack, counted-loop pairs, then forwarded guest cells.
            for _ in 0..2 + shape.depth + 2 * shape.loops.len() + plan.cached_cells.len() {
                builder.append_block_param(block, I64);
            }
            blocks[index] = Some(block);
        }
    }
    builder.switch_to_block(entry);
    let mut lower = Lower {
        builder,
        retry,
        blocks,
        diamonds,
        reductions: reduction::plan(code, plan),
        intervals: interval::plan(code, plan),
        scans: scan::plan(code, plan),
        scratch,
        memory,
        telemetry,
        last_cell,
        cached_pointers: Vec::new(),
        probe_costs: None,
    };

    if let Some(&last_fixed) = plan.cached_cells.iter().max() {
        let valid = lower.builder.ins().icmp_imm_u(
            IntCC::UnsignedGreaterThanOrEqual,
            last_cell,
            count(last_fixed),
        );
        lower.guard(valid);
    }

    let depths = lower.builder.ins().iconst(I64, depth_bit(plan.inputs));
    let steps = lower.builder.ins().iconst(I64, 0);
    let mut initial = State {
        steps,
        depths,
        stack: Vec::with_capacity(plan.max_depth),
        loops: Vec::new(),
        cached: Vec::new(),
    };
    for &cell in &plan.cached_cells {
        let pointer = lower.builder.ins().iadd_imm_s(memory, count(cell));
        lower.cached_pointers.push(pointer);
        initial
            .cached
            .push(lower.builder.ins().load(I64, guest_flags(), pointer, 0));
    }
    for slot in 0..plan.inputs {
        initial.stack.push(lower.builder.ins().load(
            I64,
            MemFlagsData::trusted(),
            scratch,
            offset(slot),
        ));
    }
    lower.jump(0, &initial);

    let indices: Vec<_> = starts
        .iter()
        .enumerate()
        .filter_map(|(index, start)| start.then_some(index))
        .chain(std::iter::once(code.len()))
        .collect();
    for range in indices.windows(2) {
        let start = range[0];
        if lower.blocks[start].is_some() {
            lower.basic_block(start, range[1], code, plan);
        }
    }
    lower.builder.switch_to_block(retry);
    let status = lower.builder.ins().iconst(I32, 1);
    lower.builder.ins().return_(&[status]);
    lower.probe_costs
}

fn count(depth: usize) -> i64 {
    i64::try_from(depth).expect("planned depth or block size fits a cell")
}

fn depth_bit(depth: usize) -> i64 {
    depth.checked_sub(1).map_or(0, |shift| 1i64 << shift)
}

fn offset(slot: usize) -> i32 {
    i32::try_from(slot).expect("planned scratch slot fits an offset") * 8
}

fn leaders(code: &[Op]) -> Vec<bool> {
    let mut leaders = vec![false; code.len()];
    leaders[0] = true;
    for (index, instruction) in code.iter().enumerate() {
        match *instruction {
            Op::Jump(target) | Op::BranchZero(target) | Op::Loop(target) => leaders[target] = true,
            Op::Do { exit, .. } => leaders[exit] = true,
            Op::End => {}
            _ => continue,
        }
        if let Some(next) = leaders.get_mut(index + 1) {
            *next = true;
        }
    }
    leaders
}

#[derive(Clone, Copy)]
struct Diamond {
    start: usize,
    otherwise: usize,
    join: usize,
    true_jump: bool,
}

/// Select only small, forward, single-entry diamonds. Every arm is a
/// straight-line sequence of total operations on the VM's SSA cells.
fn diamonds(code: &[Op], incoming: &[usize]) -> (Vec<Option<Diamond>>, Vec<bool>) {
    let mut diamonds = vec![None; code.len()];
    let mut skipped = vec![false; code.len()];
    for (branch, &op) in code.iter().enumerate() {
        let Op::BranchZero(otherwise) = op else {
            continue;
        };
        let start = branch + 1;
        if otherwise <= start || otherwise - start > MAX_DIAMOND_OPS {
            continue;
        }
        let (join, true_jump) = match code[otherwise - 1] {
            Op::Jump(target) if target > otherwise => (target, true),
            Op::Jump(_) => continue,
            _ => (otherwise, false),
        };
        let true_end = otherwise - usize::from(true_jump);
        if join - start > MAX_DIAMOND_OPS
            || !(start..join).all(|pc| incoming[pc] == usize::from(pc == otherwise))
            || !code[start..true_end].iter().copied().all(pure_arm_op)
            || !code[otherwise..join].iter().copied().all(pure_arm_op)
        {
            continue;
        }
        skipped[start..join].fill(true);
        diamonds[branch] = Some(Diamond {
            start,
            otherwise,
            join,
            true_jump,
        });
    }
    (diamonds, skipped)
}

fn pure_arm_op(op: Op) -> bool {
    use Primitive::*;
    matches!(
        op,
        Op::Tick
            | Op::Literal(_)
            | Op::Prim(
                Dup | Drop
                    | Swap
                    | Over
                    | Rot
                    | MinusRot
                    | Add
                    | Sub
                    | Mul
                    | And
                    | Or
                    | Xor
                    | Invert
                    | Equal
                    | Less
                    | Greater
                    | UnsignedLess
                    | ZeroEqual
                    | ZeroLess
                    | LeftShift
                    | RightShift
                    | Index
                    | OuterIndex
            )
    )
}

#[derive(Clone)]
struct State {
    steps: Value,
    // Each bit records a visited depth. Decode the maximum when returning.
    depths: Value,
    stack: Vec<Value>,
    loops: Vec<(Value, Value)>,
    cached: Vec<Value>,
}

impl State {
    fn args_with_loops(&self, loops: usize) -> Vec<BlockArg> {
        [self.steps, self.depths]
            .into_iter()
            .chain(self.stack.iter().copied())
            .chain(
                self.loops[..loops]
                    .iter()
                    .flat_map(|&(index, limit)| [index, limit]),
            )
            .chain(self.cached.iter().copied())
            .map(BlockArg::from)
            .collect()
    }

    fn args(&self) -> Vec<BlockArg> {
        self.args_with_loops(self.loops.len())
    }

    fn pop(&mut self) -> Value {
        self.stack.pop().expect("planned stack operands")
    }
}

struct Lower<'a, 'function> {
    builder: &'a mut FunctionBuilder<'function>,
    retry: Block,
    blocks: Vec<Option<Block>>,
    diamonds: Vec<Option<Diamond>>,
    reductions: Vec<Option<Reduction>>,
    intervals: Vec<Option<Interval>>,
    scans: Vec<Option<Scan>>,
    scratch: Value,
    memory: Value,
    telemetry: Value,
    last_cell: Value,
    cached_pointers: Vec<Value>,
    probe_costs: Option<Box<[u8]>>,
}

impl Lower<'_, '_> {
    fn basic_block(&mut self, start: usize, end: usize, code: &[Op], plan: &Plan) {
        let block = self.block(start);
        self.builder.switch_to_block(block);
        let shape = plan.shapes[start].as_ref().expect("reachable block");
        let params = self.builder.block_params(block);
        let (stack, loop_params) = params[2..].split_at(shape.depth);
        let (loop_params, cached) = loop_params.split_at(2 * shape.loops.len());
        let mut state = State {
            steps: params[0],
            depths: params[1],
            stack: stack.to_vec(),
            loops: loop_params
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&[index, limit]| (index, limit))
                .collect(),
            cached: cached.to_vec(),
        };

        if let Some(reduction) = &self.reductions[start] {
            let exit = reduction.emit(
                self.builder,
                self.retry,
                &mut state.stack,
                &mut state.steps,
                &mut state.depths,
            );
            self.jump(exit, &state);
            return;
        }

        if let Some(interval) = self.intervals[start] {
            self.checked_interval(interval, state);
            return;
        }

        let block_peak = self.charge_depth(&mut state, plan, start, end);
        state.steps = self
            .builder
            .ins()
            .iadd_imm_s(state.steps, count(end - start));

        for (index, instruction) in code.iter().copied().enumerate().take(end).skip(start) {
            let next = index + 1;
            match instruction {
                Op::Tick => {}
                Op::Literal(value) => state.stack.push(self.builder.ins().iconst(I64, value)),
                Op::Prim(primitive) => {
                    if let Some(slot) = plan.cached_slots[index] {
                        self.cached_memory(primitive, slot, &mut state);
                    } else {
                        self.primitive(primitive, &mut state);
                    }
                }
                Op::Jump(target) => {
                    self.backedge(index, target, state.steps);
                    self.jump(target, &state);
                    return;
                }
                Op::BranchZero(target) => {
                    let value = state.pop();
                    let condition = self.branch_zero(value);
                    if let Some(diamond) = self.diamonds[index] {
                        self.select_diamond(diamond, condition, state, block_peak, code, plan);
                        return;
                    }
                    self.backedge(index, target, state.steps);
                    let args = state.args();
                    self.branch(condition, target, &args, next, &args);
                    return;
                }
                Op::Do { exit, skip_equal } => {
                    let loop_index = state.pop();
                    let limit = state.pop();
                    if let Some(scan) = self.scans[index].take() {
                        self.checked_scan(
                            &scan,
                            &code[next..exit - 1],
                            exit,
                            state,
                            [loop_index, limit],
                            skip_equal,
                        );
                        return;
                    }
                    if self.probe_costs.is_none()
                        && let Some(pair) = interval::pair(code, plan, &self.intervals, next, exit)
                        && let Some(width) = checked_interval::literal_hint(
                            self.builder,
                            state.stack[pair.width_slot],
                        )
                        .and_then(|value| usize::try_from(value).ok())
                        .filter(|width| (16..interval::MAX_COST_RANKS).contains(width))
                    {
                        self.checked_pair(
                            pair,
                            &code[pair.interval.exit..exit - 1],
                            exit,
                            state,
                            [loop_index, limit],
                            (width, skip_equal),
                        );
                        return;
                    }
                    state.loops.push((loop_index, limit));
                    if skip_equal {
                        let condition = self.builder.ins().icmp(IntCC::Equal, loop_index, limit);
                        let skipped = state.args_with_loops(state.loops.len() - 1);
                        self.branch(condition, exit, &skipped, next, &state.args());
                    } else {
                        self.jump(next, &state);
                    }
                    return;
                }
                Op::Loop(target) => {
                    self.backedge(index, target, state.steps);
                    let (loop_index, limit) = state.loops.last_mut().expect("planned loop");
                    *loop_index = self.builder.ins().iadd_imm_s(*loop_index, 1);
                    let more = self
                        .builder
                        .ins()
                        .icmp(IntCC::NotEqual, *loop_index, *limit);
                    let finished = state.args_with_loops(state.loops.len() - 1);
                    self.branch(more, target, &state.args(), next, &finished);
                    return;
                }
                Op::End => {
                    debug_assert_eq!(state.stack.len(), plan.outputs);
                    self.success(state);
                    return;
                }
            }
        }
        self.jump(end, &state);
    }

    fn arm(&mut self, ops: &[Op], mut state: State) -> Vec<Value> {
        for &op in ops {
            match op {
                Op::Literal(value) => state.stack.push(self.builder.ins().iconst(I64, value)),
                Op::Prim(primitive) => self.primitive(primitive, &mut state),
                Op::Tick => {}
                _ => unreachable!("planned pure diamond arm"),
            }
        }
        state.stack
    }

    fn charge_depth(&mut self, state: &mut State, plan: &Plan, start: usize, end: usize) -> usize {
        let peak = plan.shapes[start..end]
            .iter()
            .map(|shape| shape.as_ref().expect("reachable instruction").depth)
            .max()
            .expect("nonempty block");
        if peak > plan.inputs {
            state.depths = self.builder.ins().bor_imm_s(state.depths, depth_bit(peak));
        }
        peak
    }

    fn branch_zero(&mut self, cell: Value) -> Value {
        // Preserve the all-bits-set flag for stack users and use the original
        // predicate directly when a branch is its consumer.
        let dfg = &self.builder.func.dfg;
        if let ValueDef::Result(mask, _) = dfg.value_def(cell)
            && dfg.insts[mask].opcode() == Opcode::Bmask
            && let ValueDef::Result(comparison, _) = dfg.value_def(dfg.inst_args(mask)[0])
            && let InstructionData::IntCompare { cond, args, .. } = dfg.insts[comparison]
        {
            return self.builder.ins().icmp(cond.complement(), args[0], args[1]);
        }
        self.builder.ins().icmp_imm_s(IntCC::Equal, cell, 0)
    }

    fn select_const(&mut self, condition: Value, zero: i64, nonzero: i64) -> Value {
        let zero_value = self.builder.ins().iconst(I64, zero);
        if zero == nonzero {
            zero_value
        } else {
            let nonzero_value = self.builder.ins().iconst(I64, nonzero);
            self.builder
                .ins()
                .select(condition, zero_value, nonzero_value)
        }
    }

    fn select_diamond(
        &mut self,
        diamond: Diamond,
        condition: Value,
        mut state: State,
        block_peak: usize,
        code: &[Op],
        plan: &Plan,
    ) {
        let Diamond {
            start,
            otherwise,
            join,
            true_jump,
        } = diamond;
        let when_nonzero = self.arm(
            &code[start..otherwise - usize::from(true_jump)],
            state.clone(),
        );
        let when_zero = self.arm(&code[otherwise..join], state.clone());
        debug_assert_eq!(when_nonzero.len(), when_zero.len());
        state.stack = when_zero
            .into_iter()
            .zip(when_nonzero)
            .map(|(zero, nonzero)| {
                if zero == nonzero {
                    zero
                } else {
                    self.builder.ins().select(condition, zero, nonzero)
                }
            })
            .collect();

        // The leading block charged the branch. The nonzero arm also
        // executes its original jump around ELSE, when present.
        let arm_steps =
            self.select_const(condition, count(join - otherwise), count(otherwise - start));
        state.steps = self.builder.ins().iadd(state.steps, arm_steps);

        let arm_peak = |from, to| {
            plan.shapes[from..to]
                .iter()
                .map(|shape| shape.as_ref().expect("reachable diamond arm").depth)
                .max()
                .unwrap_or(0)
                .max(block_peak)
        };
        let zero_peak = arm_peak(otherwise, join);
        let nonzero_peak = arm_peak(start, otherwise);
        if zero_peak.max(nonzero_peak) > block_peak {
            let depth = self.select_const(condition, depth_bit(zero_peak), depth_bit(nonzero_peak));
            state.depths = self.builder.ins().bor(state.depths, depth);
        }
        self.jump(join, &state);
    }

    fn block(&self, index: usize) -> Block {
        self.blocks[index].expect("reachable control-flow target")
    }

    fn jump(&mut self, target: usize, state: &State) {
        let block = self.block(target);
        self.builder.ins().jump(block, &state.args());
    }

    fn branch(
        &mut self,
        condition: Value,
        yes: usize,
        yes_args: &[BlockArg],
        no: usize,
        no_args: &[BlockArg],
    ) {
        let yes = self.block(yes);
        let no = self.block(no);
        self.builder
            .ins()
            .brif(condition, yes, yes_args, no, no_args);
    }

    fn guard(&mut self, condition: Value) {
        let proceed = self.builder.create_block();
        self.builder
            .ins()
            .brif(condition, proceed, &[], self.retry, &[]);
        self.builder.switch_to_block(proceed);
    }

    fn backedge(&mut self, source: usize, target: usize, steps: Value) {
        if target <= source {
            let allowed = self.builder.ins().icmp_imm_u(
                IntCC::UnsignedLessThanOrEqual,
                steps,
                MAX_NATIVE_STEPS,
            );
            self.guard(allowed);
        }
    }

    fn guest_cell(&mut self, address: Value) -> Value {
        let valid =
            self.builder
                .ins()
                .icmp(IntCC::UnsignedLessThanOrEqual, address, self.last_cell);
        self.guard(valid);
        self.builder.ins().iadd(self.memory, address)
    }

    fn cached_memory(&mut self, primitive: Primitive, slot: usize, state: &mut State) {
        state.pop(); // The planner proved the address and the entry checked its bounds.
        match primitive {
            Primitive::Fetch => state.stack.push(state.cached[slot]),
            Primitive::Store => {
                let value = state.pop();
                state.cached[slot] = value;
                // Dynamic reads can still alias this cell, so write through.
                self.builder
                    .ins()
                    .store(guest_flags(), value, self.cached_pointers[slot], 0);
            }
            _ => unreachable!("planned guest memory operation"),
        }
    }

    fn success(&mut self, state: State) {
        for (slot, value) in state.stack.into_iter().enumerate() {
            self.builder
                .ins()
                .store(MemFlagsData::trusted(), value, self.scratch, offset(slot));
        }
        let width = self.builder.ins().iconst(I64, 64);
        let leading = self.builder.ins().clz(state.depths);
        let peak = self.builder.ins().isub(width, leading);
        for (slot, value) in [state.steps, peak].into_iter().enumerate() {
            self.builder
                .ins()
                .store(MemFlagsData::trusted(), value, self.telemetry, offset(slot));
        }
        let status = self.builder.ins().iconst(I32, 0);
        self.builder.ins().return_(&[status]);
    }

    fn primitive(&mut self, primitive: Primitive, state: &mut State) {
        use Primitive::*;
        match primitive {
            Dup => state.stack.push(state.stack[state.stack.len() - 1]),
            Drop => {
                state.pop();
            }
            Over => state.stack.push(state.stack[state.stack.len() - 2]),
            Swap | Rot | MinusRot => {
                let depth = state.stack.len();
                let count = if matches!(primitive, Swap) { 2 } else { 3 };
                let slice = &mut state.stack[depth - count..];
                if matches!(primitive, MinusRot) {
                    slice.rotate_right(1);
                } else {
                    slice.rotate_left(1);
                }
            }
            Index | OuterIndex => {
                let depth = if matches!(primitive, Index) { 1 } else { 2 };
                state.stack.push(state.loops[state.loops.len() - depth].0);
            }
            Fetch => {
                let pointer = self.guest_cell(state.pop());
                let value = self.builder.ins().load(I64, guest_flags(), pointer, 0);
                state.stack.push(value);
            }
            Store => {
                let address = state.pop();
                let value = state.pop();
                let pointer = self.guest_cell(address);
                self.builder.ins().store(guest_flags(), value, pointer, 0);
            }
            Invert | ZeroEqual | ZeroLess => {
                let value = state.pop();
                let output = match primitive {
                    Invert => self.builder.ins().bnot(value),
                    ZeroEqual => self.test_zero(IntCC::Equal, value),
                    ZeroLess => self.test_zero(IntCC::SignedLessThan, value),
                    _ => unreachable!(),
                };
                state.stack.push(output);
            }
            primitive => {
                let right = state.pop();
                let left = state.pop();
                let result = self.binary(primitive, left, right);
                state.stack.push(result);
            }
        }
    }

    fn test_zero(&mut self, relation: IntCC, value: Value) -> Value {
        let condition = self.builder.ins().icmp_imm_s(relation, value, 0);
        self.builder.ins().bmask(I64, condition)
    }

    fn wrapping_product(&mut self, left: Value, right: Value) -> Value {
        let literal = predicates::literal(self.builder, right)
            .map(|factor| (left, factor))
            .or_else(|| predicates::literal(self.builder, left).map(|factor| (right, factor)));
        if let Some((value, factor)) = literal
            && factor.count_ones() == 2
        {
            // Factoring the low power of two exposes a shared odd product
            // when neighboring multipliers differ by a shift.
            let low = factor.trailing_zeros();
            let high = 63 - factor.leading_zeros();
            let shifted = self.builder.ins().ishl_imm_s(value, i64::from(high - low));
            let odd_product = self.builder.ins().iadd(value, shifted);
            return if low == 0 {
                odd_product
            } else {
                self.builder.ins().ishl_imm_s(odd_product, i64::from(low))
            };
        }
        self.builder.ins().imul(left, right)
    }

    fn binary(&mut self, primitive: Primitive, left: Value, right: Value) -> Value {
        use Primitive::*;
        let compare = match primitive {
            Add => return self.builder.ins().iadd(left, right),
            Sub => return self.builder.ins().isub(left, right),
            Mul => return self.wrapping_product(left, right),
            And => return self.and_cells(left, right),
            Or => return self.or_cells(left, right),
            Xor => return self.builder.ins().bxor(left, right),
            Equal => IntCC::Equal,
            Less => IntCC::SignedLessThan,
            Greater => IntCC::SignedGreaterThan,
            UnsignedLess => IntCC::UnsignedLessThan,
            LeftShift | RightShift => {
                let valid = self
                    .builder
                    .ins()
                    .icmp_imm_u(IntCC::UnsignedLessThan, right, 64);
                let zero = self.builder.ins().iconst(I64, 0);
                let shifted = if matches!(primitive, LeftShift) {
                    self.builder.ins().ishl(left, right)
                } else {
                    self.builder.ins().ushr(left, right)
                };
                return self.builder.ins().select(valid, shifted, zero);
            }
            _ => unreachable!("binary primitive"),
        };
        let condition = self.builder.ins().icmp(compare, left, right);
        self.builder.ins().bmask(I64, condition)
    }
}

fn guest_flags() -> MemFlagsData {
    // Guest cells are little-endian and may be unaligned.
    MemFlagsData::new().with_endianness(Endianness::Little)
}

#[cfg(test)]
mod tests {
    use crate::Compiler;
    use forthling::native::{Backend, Op, Primitive};

    #[test]
    fn strength_reduced_literal_products_wrap_at_cell_width() {
        let Some(mut compiler) = Compiler::new() else {
            return;
        };
        for factor in [3, 10, i64::MIN + 1, i64::MIN + 4] {
            let code = [Op::Literal(factor), Op::Prim(Primitive::Mul), Op::End];
            let compiled = compiler.compile(&code).unwrap();
            for value in [i64::MIN, -91, 0, 47, i64::MAX] {
                let mut stack = vec![value];
                compiled.run(&mut stack, &mut []).unwrap();
                assert_eq!(stack, [value.wrapping_mul(factor)]);
            }
        }
    }
}
