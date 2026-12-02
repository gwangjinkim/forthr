use crate::flow::{Plan, arity};
use forthling::native::{Op, Primitive};

const MAX_BODY: usize = 96;

pub(crate) struct Scan {
    pub base: Option<usize>,
    pub stride: i64,
    pub fields: Vec<i32>,
    pub fetch_slots: Vec<usize>,
    pub peak: usize,
    pub accumulator: Option<usize>,
}

/// Prove that all reads in a straight-line counted loop address the same
/// positive-stride row, with a base cell the body leaves unchanged.
pub(crate) fn plan(code: &[Op], flow: &Plan) -> Vec<Option<Scan>> {
    code.iter()
        .enumerate()
        .map(|(pc, op)| match *op {
            Op::Do { exit, .. } => prove(code, flow, pc + 1, exit),
            _ => None,
        })
        .collect()
}

fn prove(code: &[Op], flow: &Plan, head: usize, exit: usize) -> Option<Scan> {
    let backedge = exit.checked_sub(1)?;
    if backedge <= head
        || backedge - head > MAX_BODY
        || code[backedge] != Op::Loop(head)
        || flow.incoming[head] != 1
        || flow.incoming[head + 1..exit]
            .iter()
            .any(|&count| count != 0)
    {
        return None;
    }
    let depth = flow.shapes[head].as_ref()?.depth;
    let mut stack: Vec<_> = (0..depth).map(Symbol::entry).collect();
    let mut addresses = Vec::new();
    for &op in &code[head..backedge] {
        use Primitive::*;
        match op {
            Op::Tick => {}
            Op::Literal(offset) => stack.push(Symbol::index_or_literal(Affine::constant(offset))),
            Op::Prim(Index) => stack.push(Symbol::index_or_literal(Affine {
                stride: 1,
                ..Affine::constant(0)
            })),
            Op::Prim(Dup | Over) => {
                let distance = if op == Op::Prim(Dup) { 1 } else { 2 };
                stack.push(stack[stack.len().checked_sub(distance)?]);
            }
            Op::Prim(Swap | Rot | MinusRot) => {
                let distance = if op == Op::Prim(Swap) { 2 } else { 3 };
                let start = stack.len().checked_sub(distance)?;
                if op == Op::Prim(MinusRot) {
                    stack[start..].rotate_right(1);
                } else {
                    stack[start..].rotate_left(1);
                }
            }
            Op::Prim(primitive @ (Add | Sub | Mul | LeftShift)) => {
                let right = stack.pop()?;
                let left = stack.pop()?;
                stack.push(left.combine(primitive, right));
            }
            Op::Prim(Fetch) => {
                let address = stack.pop()?;
                addresses.push(address.affine?);
                stack.push(Symbol::opaque(address.inputs));
            }
            Op::Prim(Store | OuterIndex) => return None,
            Op::Prim(_) => {
                let (consumed, produced) = arity(op);
                let kept = stack.len().checked_sub(usize::try_from(consumed).ok()?)?;
                let inputs = stack[kept..]
                    .iter()
                    .fold(0, |inputs, item| inputs | item.inputs);
                stack.truncate(kept);
                stack.resize(
                    kept + usize::try_from(produced).ok()?,
                    Symbol::opaque(inputs),
                );
            }
            _ => return None,
        }
    }
    let Affine { base, stride, .. } = *addresses.first()?;
    if stride <= 0 || base.is_some_and(|slot| stack[slot].entry_slot() != Some(slot)) {
        return None;
    }
    let offsets: Vec<_> = addresses
        .into_iter()
        .map(|address| {
            if address.base != base || address.stride != stride || address.offset < 0 {
                return None;
            }
            i32::try_from(address.offset).ok()
        })
        .collect::<Option<_>>()?;
    let mut fields = offsets.clone();
    fields.sort_unstable();
    fields.dedup();
    let fetch_slots = offsets
        .iter()
        .map(|offset| fields.binary_search(offset).unwrap())
        .collect();
    let peak = flow.shapes[head..exit]
        .iter()
        .flatten()
        .map(|shape| shape.depth)
        .max()?;
    Some(Scan {
        base,
        stride,
        fields,
        fetch_slots,
        peak,
        accumulator: independent_sum(&stack),
    })
}

fn independent_sum(stack: &[Symbol]) -> Option<usize> {
    let mut changed = stack
        .iter()
        .enumerate()
        .filter(|&(slot, symbol)| symbol.entry_slot() != Some(slot));
    let (slot, output) = changed.next()?;
    (output.sum == Some(slot) && changed.next().is_none()).then_some(slot)
}

#[derive(Clone, Copy)]
struct Symbol {
    affine: Option<Affine>,
    inputs: u64,
    sum: Option<usize>,
}

impl Symbol {
    fn opaque(inputs: u64) -> Self {
        Self {
            affine: None,
            inputs,
            sum: None,
        }
    }

    fn entry(slot: usize) -> Self {
        Self {
            affine: Some(Affine::base(slot)),
            ..Self::opaque(1 << slot)
        }
    }

    fn index_or_literal(value: Affine) -> Self {
        Self {
            affine: Some(value),
            ..Self::opaque(0)
        }
    }

    fn entry_slot(self) -> Option<usize> {
        let affine = self.affine?;
        (affine.stride == 0 && affine.offset == 0)
            .then_some(affine.base)
            .flatten()
    }

    fn combine(self, primitive: Primitive, rhs: Self) -> Self {
        let affine = self
            .affine
            .zip(rhs.affine)
            .and_then(|(left, right)| left.combine(primitive, right));
        let sum = if primitive == Primitive::Add {
            [(self, rhs), (rhs, self)]
                .into_iter()
                .find_map(|(carry, term)| {
                    let slot = carry.entry_slot()?;
                    (term.inputs & (1 << slot) == 0).then_some(slot)
                })
        } else {
            None
        };
        Self {
            affine,
            inputs: self.inputs | rhs.inputs,
            sum,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Affine {
    base: Option<usize>,
    stride: i64,
    offset: i64,
}

impl Affine {
    fn constant(offset: i64) -> Self {
        Self {
            base: None,
            stride: 0,
            offset,
        }
    }

    fn base(slot: usize) -> Self {
        Self {
            base: Some(slot),
            ..Self::constant(0)
        }
    }

    fn literal(self) -> Option<i64> {
        (self.base.is_none() && self.stride == 0).then_some(self.offset)
    }

    fn scaled(self, factor: i64) -> Option<Self> {
        if self.base.is_some() {
            return None;
        }
        Some(Self {
            base: None,
            stride: self.stride.checked_mul(factor)?,
            offset: self.offset.checked_mul(factor)?,
        })
    }

    fn combine(self, primitive: Primitive, rhs: Self) -> Option<Self> {
        match primitive {
            Primitive::Add if self.base.is_none() || rhs.base.is_none() => Some(Self {
                base: self.base.or(rhs.base),
                stride: self.stride.checked_add(rhs.stride)?,
                offset: self.offset.checked_add(rhs.offset)?,
            }),
            Primitive::Sub if rhs.base.is_none() => Some(Self {
                base: self.base,
                stride: self.stride.checked_sub(rhs.stride)?,
                offset: self.offset.checked_sub(rhs.offset)?,
            }),
            Primitive::Mul => self
                .literal()
                .and_then(|factor| rhs.scaled(factor))
                .or_else(|| rhs.literal().and_then(|factor| self.scaled(factor))),
            Primitive::LeftShift => {
                let shift = u32::try_from(rhs.literal()?).ok()?;
                self.scaled(1i64.checked_shl(shift)?.checked_abs()?)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Op::*;
    use forthling::native::Primitive::*;

    // Carry (base sum) and read one cell from every 24-byte record.
    const SCAN: [Op; 11] = [
        Do {
            exit: 10,
            skip_equal: true,
        },
        Prim(Over),
        Prim(Index),
        Literal(24),
        Prim(Mul),
        Prim(Add),
        Prim(Fetch),
        Prim(Add),
        Tick,
        Loop(1),
        End,
    ];

    #[test]
    fn only_proves_read_only_strides_with_an_invariant_base() {
        let flow = crate::flow::plan(&SCAN).unwrap();
        assert!(plan(&SCAN, &flow)[0].is_some());

        let mut moving_base = SCAN;
        moving_base[8] = Prim(Swap);
        let flow = crate::flow::plan(&moving_base).unwrap();
        assert!(plan(&moving_base, &flow)[0].is_none());
    }

    #[test]
    fn only_splits_an_independent_wrapping_sum() {
        let flow = crate::flow::plan(&SCAN).unwrap();
        assert_eq!(plan(&SCAN, &flow)[0].as_ref().unwrap().accumulator, Some(1));

        let mut recurrence = SCAN;
        recurrence[7] = Prim(Sub);
        let flow = crate::flow::plan(&recurrence).unwrap();
        assert_eq!(
            plan(&recurrence, &flow)[0].as_ref().unwrap().accumulator,
            None
        );

        let mut dependent = SCAN[..7].to_vec();
        dependent[0] = Do {
            exit: 11,
            skip_equal: true,
        };
        dependent.extend([Prim(Over), Prim(Add), Prim(Add), Loop(1), End]);
        let flow = crate::flow::plan(&dependent).unwrap();
        assert_eq!(
            plan(&dependent, &flow)[0].as_ref().unwrap().accumulator,
            None
        );
    }
}
