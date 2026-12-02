//! Closed forms for pure unit countdowns with a single threshold test.

use crate::flow::Plan;
use cranelift_codegen::ir::condcodes::{CondCode, IntCC};
use cranelift_codegen::ir::{Block, InstBuilder, Value, types::I64};
use cranelift_frontend::FunctionBuilder;
use forthling::{
    Cell,
    native::{Op, Primitive, STEP_LIMIT},
};

const MAX_LOOP_OPS: usize = 128;
const MAX_NATIVE_STEPS: i64 = STEP_LIMIT as i64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operand {
    Literal(Cell),
    Slot(usize, Cell),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Symbol {
    Cell(Operand),
    Test(IntCC, Operand, Operand),
}

struct Arm {
    delta: Cell,
    steps: i64,
    peak_bit: i64,
}

pub(crate) struct Reduction {
    exit: usize,
    counter: usize,
    accumulator: usize,
    relation: IntCC,
    threshold: Operand,
    header_steps: i64,
    header_peak_bit: i64,
    nonzero: Arm,
    zero: Arm,
}

pub(crate) fn plan(code: &[Op], flow: &Plan) -> Vec<Option<Reduction>> {
    let mut reductions: Vec<Option<Reduction>> = (0..code.len()).map(|_| None).collect();
    for (pc, &op) in code.iter().enumerate() {
        if let Op::Jump(header) = op
            && header < pc
            && pc - header < MAX_LOOP_OPS
            && let Some(reduction) = prove(code, flow, header, pc)
        {
            reductions[header] = Some(reduction);
        }
    }
    reductions
}

fn prove(code: &[Op], flow: &Plan, header: usize, back: usize) -> Option<Reduction> {
    let exit = back + 1;
    let depth = flow.shapes[header].as_ref()?.depth;
    let entry: Vec<_> = (0..depth)
        .map(|slot| Symbol::Cell(Operand::Slot(slot, 0)))
        .collect();
    let mut stack = entry.clone();
    let header_branch = next_branch(code, header, back)?;
    if code[header_branch] != Op::BranchZero(exit) {
        return None;
    }
    translate(&code[header..header_branch], &mut stack)?;
    let (counter, relation, threshold) = counter_test(stack.pop()?, None)?;
    if relation != IntCC::SignedGreaterThan || threshold != Operand::Literal(0) || stack != entry {
        return None;
    }

    let body = header_branch + 1;
    let branch = next_branch(code, body, back)?;
    let Op::BranchZero(otherwise) = code[branch] else {
        return None;
    };
    let true_start = branch + 1;
    if otherwise < true_start || otherwise > back {
        return None;
    }
    let (true_end, join) = match code[otherwise - 1] {
        Op::Jump(join) if join >= otherwise && join <= back => (otherwise - 1, join),
        Op::Jump(_) => return None,
        _ => (otherwise, otherwise),
    };
    if !(header + 1..=back).all(|pc| {
        flow.incoming[pc]
            == usize::from(pc == otherwise) + usize::from(true_end != otherwise && pc == join)
    }) {
        return None;
    }
    translate(&code[body..branch], &mut stack)?;
    let (_, relation, threshold) = counter_test(stack.pop()?, Some(counter))?;
    let mut nonzero = stack.clone();
    translate(&code[true_start..true_end], &mut nonzero)?;
    translate(&code[otherwise..join], &mut stack)?;
    translate(&code[join..back], &mut nonzero)?;
    translate(&code[join..back], &mut stack)?;
    if nonzero.len() != depth || stack.len() != depth {
        return None;
    }

    let mut accumulator = None;
    for (slot, (when_true, when_false)) in nonzero.into_iter().zip(stack).enumerate() {
        let Symbol::Cell(Operand::Slot(true_slot, true_delta)) = when_true else {
            return None;
        };
        let Symbol::Cell(Operand::Slot(false_slot, false_delta)) = when_false else {
            return None;
        };
        if true_slot != slot || false_slot != slot {
            return None;
        }
        if slot == counter {
            if (true_delta, false_delta) != (-1, -1) {
                return None;
            }
        } else if (true_delta, false_delta) != (0, 0) {
            if accumulator.is_some() || threshold == Operand::Slot(slot, 0) {
                return None;
            }
            accumulator = Some((slot, true_delta, false_delta));
        }
    }
    let (accumulator, true_delta, false_delta) = accumulator?;
    let peak = |start: usize, end: usize| {
        flow.shapes[start..end]
            .iter()
            .flatten()
            .map(|shape| shape.depth)
            .max()
            .unwrap_or(0)
    };
    let common_peak = peak(header, true_start).max(peak(join, exit));
    let common_steps = true_start - header + exit - join;
    Some(Reduction {
        exit,
        counter,
        accumulator,
        relation,
        threshold,
        header_steps: i64::try_from(body - header).ok()?,
        header_peak_bit: depth_bit(peak(header, body)),
        nonzero: Arm {
            delta: true_delta,
            steps: i64::try_from(common_steps + otherwise - true_start).ok()?,
            peak_bit: depth_bit(common_peak.max(peak(true_start, otherwise))),
        },
        zero: Arm {
            delta: false_delta,
            steps: i64::try_from(common_steps + join - otherwise).ok()?,
            peak_bit: depth_bit(common_peak.max(peak(otherwise, join))),
        },
    })
}

fn next_branch(code: &[Op], from: usize, to: usize) -> Option<usize> {
    code[from..to]
        .iter()
        .position(|op| matches!(op, Op::BranchZero(_)))
        .map(|position| from + position)
}

fn counter_test(symbol: Symbol, required: Option<usize>) -> Option<(usize, IntCC, Operand)> {
    let Symbol::Test(relation, left, right) = symbol else {
        return None;
    };
    for (counter, cutoff, relation) in
        [(left, right, relation), (right, left, relation.swap_args())]
    {
        if let Operand::Slot(slot, 0) = counter
            && required.is_none_or(|required| required == slot)
            && matches!(cutoff, Operand::Literal(_) | Operand::Slot(_, 0))
            && counter != cutoff
        {
            return Some((slot, relation, cutoff));
        }
    }
    None
}

fn depth_bit(depth: usize) -> i64 {
    depth.checked_sub(1).map_or(0, |shift| 1i64 << shift)
}

fn translate(code: &[Op], stack: &mut Vec<Symbol>) -> Option<()> {
    use Primitive::*;
    for &op in code {
        match op {
            Op::Tick => {}
            Op::Literal(literal) => stack.push(Symbol::Cell(Operand::Literal(literal))),
            Op::Prim(Dup | Over) => {
                let distance = if op == Op::Prim(Dup) { 1 } else { 2 };
                stack.push(stack[stack.len().checked_sub(distance)?]);
            }
            Op::Prim(Drop) => {
                stack.pop()?;
            }
            Op::Prim(Swap | Rot | MinusRot) => {
                let count = if op == Op::Prim(Swap) { 2 } else { 3 };
                let start = stack.len().checked_sub(count)?;
                if op == Op::Prim(MinusRot) {
                    stack[start..].rotate_right(1);
                } else {
                    stack[start..].rotate_left(1);
                }
            }
            Op::Prim(Add | Sub) => {
                let Symbol::Cell(right) = stack.pop()? else {
                    return None;
                };
                let Symbol::Cell(left) = stack.pop()? else {
                    return None;
                };
                let result = match (op, left, right) {
                    (Op::Prim(Add), Operand::Literal(delta), operand)
                    | (Op::Prim(Add), operand, Operand::Literal(delta)) => add(operand, delta),
                    (Op::Prim(Sub), operand, Operand::Literal(delta)) => {
                        add(operand, delta.wrapping_neg())
                    }
                    _ => return None,
                };
                stack.push(Symbol::Cell(result));
            }
            Op::Prim(Equal | Less | Greater | UnsignedLess | ZeroEqual | ZeroLess) => {
                let relation = match op {
                    Op::Prim(Equal | ZeroEqual) => IntCC::Equal,
                    Op::Prim(Less | ZeroLess) => IntCC::SignedLessThan,
                    Op::Prim(Greater) => IntCC::SignedGreaterThan,
                    Op::Prim(UnsignedLess) => IntCC::UnsignedLessThan,
                    _ => unreachable!(),
                };
                let right = if matches!(op, Op::Prim(ZeroEqual | ZeroLess)) {
                    Symbol::Cell(Operand::Literal(0))
                } else {
                    stack.pop()?
                };
                let left = stack.pop()?;
                let comparison = match (left, right) {
                    (Symbol::Cell(left), Symbol::Cell(right)) => {
                        Symbol::Test(relation, left, right)
                    }
                    (Symbol::Test(test, left, right), Symbol::Cell(Operand::Literal(0)))
                        if relation == IntCC::Equal =>
                    {
                        Symbol::Test(test.complement(), left, right)
                    }
                    _ => return None,
                };
                stack.push(comparison);
            }
            _ => return None,
        }
    }
    Some(())
}

fn add(operand: Operand, delta: Cell) -> Operand {
    match operand {
        Operand::Literal(value) => Operand::Literal(value.wrapping_add(delta)),
        Operand::Slot(slot, offset) => Operand::Slot(slot, offset.wrapping_add(delta)),
    }
}

impl Reduction {
    pub(crate) fn emit(
        &self,
        builder: &mut FunctionBuilder<'_>,
        retry: Block,
        stack: &mut [Value],
        steps: &mut Value,
        depths: &mut Value,
    ) -> usize {
        let zero = builder.ins().iconst(I64, 0);
        let counter = stack[self.counter];
        let iterations = builder.ins().smax(counter, zero);
        // Every iteration charges at least one step, so this bound is
        // necessary and makes all subsequent step arithmetic overflow-free.
        let bounded =
            builder
                .ins()
                .icmp_imm_u(IntCC::UnsignedLessThanOrEqual, iterations, MAX_NATIVE_STEPS);
        guard(builder, retry, bounded);

        let threshold = match self.threshold {
            Operand::Literal(value) => builder.ins().iconst(I64, value),
            Operand::Slot(slot, _) => stack[slot],
        };
        let nonzero_count = count_matches(builder, self.relation, iterations, threshold, zero);
        let zero_count = builder.ins().isub(iterations, nonzero_count);
        let nonzero_steps = builder.ins().imul_imm_s(nonzero_count, self.nonzero.steps);
        let zero_steps = builder.ins().imul_imm_s(zero_count, self.zero.steps);
        let loop_steps = builder.ins().iadd(nonzero_steps, zero_steps);
        let charged = builder.ins().iadd(*steps, loop_steps);
        let within_limit =
            builder
                .ins()
                .icmp_imm_u(IntCC::UnsignedLessThanOrEqual, charged, MAX_NATIVE_STEPS);
        let empty = builder.ins().icmp_imm_s(IntCC::Equal, iterations, 0);
        let allowed = builder.ins().bor(within_limit, empty);
        // The final histogram accounts for exactly the same taken backedges.
        // The last header test is after the guard and always executes.
        guard(builder, retry, allowed);
        *steps = builder.ins().iadd_imm_s(charged, self.header_steps);

        let nonzero_delta = builder.ins().imul_imm_s(nonzero_count, self.nonzero.delta);
        let zero_delta = builder.ins().imul_imm_s(zero_count, self.zero.delta);
        let delta = builder.ins().iadd(nonzero_delta, zero_delta);
        stack[self.accumulator] = builder.ins().iadd(stack[self.accumulator], delta);
        stack[self.counter] = builder.ins().isub(counter, iterations);

        *depths = builder.ins().bor_imm_s(*depths, self.header_peak_bit);
        for (count, arm) in [(nonzero_count, &self.nonzero), (zero_count, &self.zero)] {
            if arm.peak_bit != self.header_peak_bit {
                let visited = builder.ins().icmp_imm_s(IntCC::NotEqual, count, 0);
                let bit = builder.ins().iconst(I64, arm.peak_bit);
                let peak = builder.ins().select(visited, bit, zero);
                *depths = builder.ins().bor(*depths, peak);
            }
        }
        self.exit
    }
}

fn count_matches(
    builder: &mut FunctionBuilder<'_>,
    relation: IntCC,
    iterations: Value,
    threshold: Value,
    zero: Value,
) -> Value {
    use IntCC::*;
    // The visited indices are 1..=iterations. Count the lower interval
    // with a clamp, and subtract that count for its complement.
    if matches!(relation, Equal | NotEqual) {
        let positive = builder.ins().icmp_imm_s(SignedGreaterThan, threshold, 0);
        let below = builder
            .ins()
            .icmp(SignedLessThanOrEqual, threshold, iterations);
        let present = builder.ins().band(positive, below);
        let count = builder.ins().uextend(I64, present);
        return if relation == Equal {
            count
        } else {
            builder.ins().isub(iterations, count)
        };
    }
    let strict = matches!(
        relation,
        SignedLessThan | SignedGreaterThanOrEqual | UnsignedLessThan | UnsignedGreaterThanOrEqual
    );
    let signed = matches!(
        relation,
        SignedLessThan | SignedLessThanOrEqual | SignedGreaterThan | SignedGreaterThanOrEqual
    );
    let floor = if strict {
        builder.ins().iconst(I64, 1)
    } else {
        zero
    };
    let lower = if signed {
        builder.ins().smax(threshold, floor)
    } else if strict {
        builder.ins().umax(threshold, floor)
    } else {
        threshold
    };
    let bound = if strict {
        builder.ins().iadd_imm_s(lower, -1)
    } else {
        lower
    };
    let lower_count = builder.ins().umin(iterations, bound);
    if matches!(
        relation,
        SignedGreaterThan
            | SignedGreaterThanOrEqual
            | UnsignedGreaterThan
            | UnsignedGreaterThanOrEqual
    ) {
        builder.ins().isub(iterations, lower_count)
    } else {
        lower_count
    }
}

fn guard(builder: &mut FunctionBuilder<'_>, retry: Block, condition: Value) {
    let proceed = builder.create_block();
    builder.ins().brif(condition, proceed, &[], retry, &[]);
    builder.switch_to_block(proceed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use forthling::native::Op::*;
    use forthling::native::Primitive::*;

    // Header stack: accumulator cutoff counter. The true arm adds three,
    // the false arm adds one, and both carry every other cell unchanged.
    const WEIGHTED_SCAN: [Op; 26] = [
        Prim(Dup),
        Literal(0),
        Prim(Greater),
        BranchZero(25),
        Prim(Over),
        Prim(Over),
        Prim(Less),
        BranchZero(14),
        Prim(Rot),
        Literal(3),
        Prim(Add),
        Prim(Rot),
        Prim(Rot),
        Jump(19),
        Prim(Rot),
        Literal(1),
        Prim(Add),
        Prim(Rot),
        Prim(Rot),
        Literal(1),
        Prim(Sub),
        Tick,
        Tick,
        Tick,
        Jump(0),
        End,
    ];

    #[test]
    fn matches_an_affine_threshold_reduction() {
        let flow = crate::flow::plan(&WEIGHTED_SCAN).unwrap();
        assert!(plan(&WEIGHTED_SCAN, &flow)[0].is_some());
    }

    #[test]
    fn rejects_a_different_stride_and_memory_access() {
        let mut code = WEIGHTED_SCAN;
        code[19] = Literal(2);
        let flow = crate::flow::plan(&code).unwrap();
        assert!(plan(&code, &flow)[0].is_none());

        code = WEIGHTED_SCAN;
        code[17] = Prim(Fetch);
        let flow = crate::flow::plan(&code).unwrap();
        assert!(plan(&code, &flow)[0].is_none());
    }

    #[test]
    #[cfg(all(
        any(target_os = "macos", target_os = "linux"),
        any(target_arch = "aarch64", target_arch = "x86_64")
    ))]
    fn oversize_scan_retries_without_changing_its_inputs() {
        use forthling::native::Backend;

        let mut compiler = crate::Compiler::new().unwrap();
        let code = compiler.compile(&WEIGHTED_SCAN).unwrap();
        for count in [MAX_NATIVE_STEPS, i64::MAX] {
            let original = vec![1, 2, count];
            let mut input = original.clone();
            let mut memory = [12];
            assert!(code.run(&mut input, &mut memory).is_none());
            assert_eq!(input, original);
            assert_eq!(memory, [12]);
        }
    }
}
