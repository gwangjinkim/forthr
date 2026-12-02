use crate::flow::Plan;
use forthling::native::{Op, Primitive};

const MAX_INTERVAL_OPS: usize = 64;
const MAX_PROBES: usize = 63;
pub(crate) const MAX_COST_RANKS: usize = 1 << 17;

/// A rank identifies exactly one path through the midpoint tree. The table
/// records right turns and whether the path takes one more probe than
/// floor(log2(width + 1)), without any guest data. Splitting the terminal
/// ranks into balanced halves keeps every leaf within those two depths.
pub(crate) fn rank_costs(width: usize) -> Box<[u8]> {
    fn fill(ranks: &mut [u8], base_depth: u8, depth: u8, right_turns: u8) {
        if let [leaf] = ranks {
            *leaf = (right_turns << 1) | (depth - base_depth);
        } else {
            let (left, right) = ranks.split_at_mut(ranks.len().div_ceil(2));
            fill(left, base_depth, depth + 1, right_turns);
            fill(right, base_depth, depth + 1, right_turns + 1);
        }
    }

    assert!(width < MAX_COST_RANKS);
    let base_depth = (width + 1).ilog2() as u8;
    let mut ranks = vec![0; width + 1].into_boxed_slice();
    fill(&mut ranks, base_depth, 0, 0);
    ranks
}

#[cfg(test)]
#[test]
fn rank_costs_cover_unbalanced_widths() {
    assert_eq!(&*rank_costs(6), &[1, 3, 3, 5, 3, 5, 4]);
}

#[cfg(test)]
#[test]
fn rank_costs_match_midpoint_paths_on_large_irregular_widths() {
    for width in [65_535, 65_536, 80_000, 131_070, 131_071] {
        let costs = rank_costs(width);
        assert_eq!(costs.len(), width + 1);
        let base_depth = (width + 1).ilog2();
        for (rank, &cost) in costs.iter().enumerate() {
            let (mut low, mut high) = (0, width);
            let (mut probes, mut right) = (0, 0);
            while low < high {
                let mid = low + (high - low) / 2;
                probes += 1;
                if mid < rank {
                    low = mid + 1;
                    right += 1;
                } else {
                    high = mid;
                }
            }
            assert_eq!(low, rank);
            assert_eq!(
                (base_depth + u32::from(cost & 1), cost >> 1),
                (probes, right)
            );
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    Cached(usize),
    Input(usize),
    Literal(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Interval {
    pub exit: usize,
    pub low_slot: usize,
    pub high_slot: usize,
    pub base_slot: usize,
    pub key: Key,
    pub max_steps: usize,
    pub header_steps: usize,
    pub false_steps: usize,
    pub true_steps: usize,
    pub header_peak: usize,
    pub false_peak: usize,
    pub true_peak: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct Pair {
    pub interval: Interval,
    pub query_slot: usize,
    pub key_slot: usize,
    pub key_address: usize,
    pub width_slot: usize,
    pub fixed_steps: usize,
    pub peak: usize,
}

/// Prove that each key depends only on its loop index, the table and width
/// stay invariant, and only a pure stack computation follows the search.
pub(crate) fn pair(
    code: &[Op],
    flow: &Plan,
    intervals: &[Option<Interval>],
    head: usize,
    exit: usize,
) -> Option<Pair> {
    let backedge = exit.checked_sub(1)?;
    if backedge <= head
        || backedge - head > 2 * MAX_INTERVAL_OPS
        || code[backedge] != Op::Loop(head)
        || flow.incoming[head] != 1
    {
        return None;
    }
    let relative = intervals[head..backedge].iter().position(Option::is_some)?;
    let header = head + relative;
    let interval = intervals[header]?;
    if header == head
        || interval.exit > backedge
        || interval.true_peak != interval.false_peak
        || flow.incoming[head + 1..header].iter().any(|&n| n != 0)
        || flow.incoming[interval.exit] != 1
        || flow.incoming[interval.exit + 1..exit]
            .iter()
            .any(|&n| n != 0)
    {
        return None;
    }
    let Key::Cached(key_slot) = interval.key else {
        return None;
    };
    let store = head
        + code[head..header]
            .iter()
            .position(|&op| op == Op::Prim(Primitive::Store))?;
    if flow.cached_slots[store] != Some(key_slot) || key_slot == interval.base_slot {
        return None;
    }
    let depth = flow.shapes[head].as_ref()?.depth;
    let mut eval = Eval {
        code,
        cached_slots: &flow.cached_slots,
        expressions: (0..depth).map(Expr::Input).collect(),
        fetch: None,
    };
    let initial: Vec<_> = (0..depth).collect();
    let mut stack = initial.clone();
    eval.ops(head..store, &mut stack, true)?;
    stack.pop()?; // The cached store proof fixes the destination.
    let key = stack.pop()?;
    if eval.expressions[key] != Expr::Read {
        return None;
    }
    let index = eval.value(Expr::Index);
    let query_slot = eval.cell_base(eval.fetch?, index)?;
    if query_slot == key_slot {
        return None;
    }
    eval.ops(store + 1..header, &mut stack, false)?;
    if stack.len() != depth + 2
        || stack[..depth] != initial
        || interval.low_slot != depth
        || interval.high_slot != depth + 1
        || eval.expressions[stack[depth]] != Expr::Literal(0)
    {
        return None;
    }
    let Expr::Input(width_slot) = eval.expressions[stack[depth + 1]] else {
        return None;
    };
    stack[depth..].fill(key); // The two bounds are the same final rank.
    eval.ops(interval.exit..backedge, &mut stack, false)?;
    if stack.len() != depth || stack[width_slot] != width_slot {
        return None;
    }
    Some(Pair {
        interval,
        query_slot,
        key_slot,
        key_address: flow.cached_cells[key_slot],
        width_slot,
        fixed_steps: header - head + exit - interval.exit,
        peak: flow.shapes[head..exit]
            .iter()
            .flatten()
            .map(|shape| shape.depth)
            .max()?,
    })
}

/// Prove a read-only narrowing interval. Subject to the entry guard, each
/// iteration chooses either [low, middle) or [middle+1, high). The cell at
/// middle then lies in the initially checked span, and the interval loses at
/// least half its length. Its positive initial width fits in 63 bits.
pub(crate) fn plan(code: &[Op], flow: &Plan) -> Vec<Option<Interval>> {
    let mut intervals = vec![None; code.len()];
    for (backedge, &op) in code.iter().enumerate() {
        if let Op::Jump(header) = op
            && header < backedge
            && backedge - header < MAX_INTERVAL_OPS
            && flow.incoming[header] == 1
        {
            intervals[header] = recognize(code, flow, header, backedge);
        }
    }
    intervals
}

fn recognize(code: &[Op], flow: &Plan, header: usize, backedge: usize) -> Option<Interval> {
    let exit = backedge + 1;
    let branch = header
        + code[header..backedge]
            .iter()
            .position(|&op| op == Op::BranchZero(exit))?;
    let body = branch + 1;
    let choice = body
        + code[body..backedge]
            .iter()
            .position(|op| matches!(op, Op::BranchZero(_)))?;
    let Op::BranchZero(otherwise) = code[choice] else {
        unreachable!("located interval choice")
    };
    if otherwise <= choice + 2 || otherwise >= backedge {
        return None;
    }
    let Op::Jump(join) = code[otherwise - 1] else {
        return None;
    };
    if join <= otherwise
        || join > backedge
        || (header + 1..=backedge)
            .any(|pc| flow.incoming[pc] != usize::from(pc == otherwise || pc == join))
    {
        return None;
    }

    let depth = flow.shapes[header].as_ref()?.depth;
    let mut eval = Eval {
        code,
        cached_slots: &flow.cached_slots,
        expressions: (0..depth).map(Expr::Input).collect(),
        fetch: None,
    };
    let initial: Vec<_> = (0..depth).collect();
    let mut stack = initial.clone();
    eval.ops(header..branch, &mut stack, false)?;
    let Expr::Binary(Primitive::Less, low_slot, high_slot) = eval.expressions[stack.pop()?] else {
        return None;
    };
    if stack != initial || low_slot == high_slot || low_slot >= depth || high_slot >= depth {
        return None;
    }

    eval.ops(body..choice, &mut stack, true)?;
    let Expr::Binary(Primitive::Less, record, key) = eval.expressions[stack.pop()?] else {
        return None;
    };
    if eval.expressions[record] != Expr::Read {
        return None;
    }
    let key = match eval.expressions[key] {
        Expr::Cached(slot) => Key::Cached(slot),
        Expr::Input(slot) if slot != low_slot && slot != high_slot => Key::Input(slot),
        Expr::Literal(value) => Key::Literal(value),
        _ => return None,
    };
    let address = eval.fetch?;
    let one = eval.value(Expr::Literal(1));
    let width = eval.binary(Primitive::Sub, high_slot, low_slot);
    let half = eval.binary(Primitive::RightShift, width, one);
    let middle = eval.binary(Primitive::Add, low_slot, half);
    let base_slot = eval.cell_base(address, middle)?;

    let mut when_true = stack.clone();
    let mut when_false = stack;
    eval.ops(choice + 1..otherwise - 1, &mut when_true, false)?;
    eval.ops(otherwise..join, &mut when_false, false)?;
    eval.ops(join..backedge, &mut when_true, false)?;
    eval.ops(join..backedge, &mut when_false, false)?;
    let mut left = initial.clone();
    let mut right = initial;
    left[high_slot] = middle;
    right[low_slot] = eval.binary(Primitive::Add, middle, one);
    if when_true != right || when_false != left {
        return None;
    }

    let peak = |start: usize, end: usize| {
        flow.shapes[start..end]
            .iter()
            .filter_map(|shape| shape.as_ref().map(|state| state.depth))
            .max()
    };
    let header_steps = body - header;
    let false_steps = choice + 1 - body + exit - otherwise;
    let true_steps = otherwise - body + exit - join;
    Some(Interval {
        exit,
        low_slot,
        high_slot,
        base_slot,
        key,
        max_steps: MAX_PROBES * (header_steps + false_steps.max(true_steps)) + header_steps,
        header_steps,
        false_steps,
        true_steps,
        header_peak: peak(header, body)?,
        false_peak: peak(body, choice + 1)?.max(peak(otherwise, exit)?),
        true_peak: peak(body, otherwise)?.max(peak(join, exit)?),
    })
}

type Symbol = usize;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Expr {
    Input(usize),
    Index,
    Literal(i64),
    Cached(usize),
    Read,
    Binary(Primitive, Symbol, Symbol),
}

struct Eval<'a> {
    code: &'a [Op],
    cached_slots: &'a [Option<usize>],
    expressions: Vec<Expr>,
    fetch: Option<Symbol>,
}

impl Eval<'_> {
    fn value(&mut self, expr: Expr) -> Symbol {
        if let Some(id) = self.expressions.iter().position(|&entry| entry == expr) {
            return id;
        }
        let id = self.expressions.len();
        self.expressions.push(expr);
        id
    }

    fn binary(&mut self, primitive: Primitive, mut left: Symbol, mut right: Symbol) -> Symbol {
        if matches!(primitive, Primitive::Add | Primitive::Mul) && left > right {
            std::mem::swap(&mut left, &mut right);
        }
        self.value(Expr::Binary(primitive, left, right))
    }

    fn cell_base(&self, address: Symbol, middle: Symbol) -> Option<usize> {
        let Expr::Binary(Primitive::Add, left, right) = self.expressions[address] else {
            return None;
        };
        for (base, scale) in [(left, right), (right, left)] {
            let Expr::Cached(slot) = self.expressions[base] else {
                continue;
            };
            match self.expressions[scale] {
                Expr::Binary(Primitive::Mul, a, b)
                    if (a == middle && self.expressions[b] == Expr::Literal(8))
                        || (b == middle && self.expressions[a] == Expr::Literal(8)) =>
                {
                    return Some(slot);
                }
                Expr::Binary(Primitive::LeftShift, a, b)
                    if a == middle && self.expressions[b] == Expr::Literal(3) =>
                {
                    return Some(slot);
                }
                _ => {}
            }
        }
        None
    }

    fn ops(
        &mut self,
        range: std::ops::Range<usize>,
        stack: &mut Vec<Symbol>,
        allow_read: bool,
    ) -> Option<()> {
        use Primitive::*;
        for pc in range {
            match self.code[pc] {
                Op::Tick => {}
                Op::Literal(value) => stack.push(self.value(Expr::Literal(value))),
                Op::Prim(Index) => stack.push(self.value(Expr::Index)),
                Op::Prim(Dup | Over) => {
                    let distance = if self.code[pc] == Op::Prim(Dup) { 1 } else { 2 };
                    stack.push(*stack.get(stack.len().checked_sub(distance)?)?);
                }
                Op::Prim(Drop) => {
                    stack.pop()?;
                }
                Op::Prim(primitive @ (Swap | Rot | MinusRot)) => {
                    let distance = if primitive == Swap { 2 } else { 3 };
                    let start = stack.len().checked_sub(distance)?;
                    if primitive == MinusRot {
                        stack[start..].rotate_right(1);
                    } else {
                        stack[start..].rotate_left(1);
                    }
                }
                Op::Prim(Fetch) if allow_read => {
                    let address = stack.pop()?;
                    let result = if let Some(slot) = self.cached_slots[pc] {
                        Expr::Cached(slot)
                    } else {
                        if self.fetch.replace(address).is_some() {
                            return None;
                        }
                        Expr::Read
                    };
                    stack.push(self.value(result));
                }
                Op::Prim(primitive @ (Add | Sub | Mul | LeftShift | RightShift | Less)) => {
                    let right = stack.pop()?;
                    let left = stack.pop()?;
                    stack.push(self.binary(primitive, left, right));
                }
                _ => return None,
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow;
    use Primitive::*;

    fn narrowing_loop() -> Vec<Op> {
        use Op::{BranchZero, End, Jump, Literal, Prim};
        vec![
            // ( low high )
            Prim(Over),
            Prim(Over),
            Prim(Less),
            BranchZero(30),
            // ( low high middle )
            Prim(Over),
            Prim(Over),
            Prim(Over),
            Prim(Sub),
            Literal(1),
            Prim(RightShift),
            Prim(Add),
            // ( low high middle record )
            Prim(Dup),
            Literal(3),
            Prim(LeftShift),
            Literal(128),
            Prim(Fetch),
            Prim(Add),
            Prim(Fetch),
            Literal(17),
            Prim(Less),
            BranchZero(27),
            // ( middle+1 high )
            Literal(1),
            Prim(Add),
            Prim(Rot),
            Prim(Drop),
            Prim(Swap),
            Jump(29),
            // ( low middle )
            Prim(Swap),
            Prim(Drop),
            Jump(0),
            End,
        ]
    }

    #[test]
    fn proves_a_checked_narrowing_loop_with_exact_accounting() {
        let code = narrowing_loop();
        let flow = flow::plan(&code).unwrap();
        let intervals = plan(&code, &flow);
        assert_eq!(
            intervals[0],
            Some(Interval {
                exit: 30,
                low_slot: 0,
                high_slot: 1,
                base_slot: 0,
                key: Key::Literal(17),
                max_steps: 1_768,
                header_steps: 4,
                false_steps: 20,
                true_steps: 24,
                header_peak: 4,
                false_peak: 5,
                true_peak: 5,
            })
        );
        assert!(intervals[1..].iter().all(Option::is_none));
    }

    #[test]
    fn rejects_lookalike_loops_without_the_required_range_proof() {
        for (pc, other) in [
            (2, Op::Prim(UnsignedLess)),  // unsigned head admits negative cells
            (12, Op::Literal(4)),         // row offset is not eight bytes
            (19, Op::Prim(UnsignedLess)), // the emitted predicate is signed
            (21, Op::Literal(0)),         // the right interval might not shrink
        ] {
            let mut code = narrowing_loop();
            code[pc] = other;
            let flow = flow::plan(&code).unwrap();
            assert!(plan(&code, &flow).iter().all(Option::is_none));
        }

        // A partially overlapping store prevents forwarding the base cell.
        let mut code = narrowing_loop();
        code.pop();
        code.extend([Op::Literal(0), Op::Literal(132), Op::Prim(Store), Op::End]);
        let flow = flow::plan(&code).unwrap();
        assert!(plan(&code, &flow).iter().all(Option::is_none));
    }

    #[test]
    fn fits_a_forwarded_key_read_into_the_true_and_false_counts() {
        let mut code = narrowing_loop();
        // Replace the literal key with the value of a second fixed cell.
        code.insert(19, Op::Prim(Fetch));
        code[3] = Op::BranchZero(31);
        code[21] = Op::BranchZero(28);
        code[27] = Op::Jump(30);
        let flow = flow::plan(&code).unwrap();
        let interval = plan(&code, &flow)[0].unwrap();
        assert_eq!(interval.key, Key::Cached(1));
        assert_eq!(interval.header_steps, 4);
        assert_eq!(interval.true_steps, 25);
        assert_eq!(interval.false_steps, 21);
    }
}
