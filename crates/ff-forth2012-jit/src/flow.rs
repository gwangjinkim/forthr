use forthling::native::{Op, Primitive};

const MAX_CODE: usize = 4_096;
const MAX_DEPTH: usize = 64;
const MAX_LOOPS: usize = 32;
const MAX_STORES: usize = 8;
const MAX_CACHED_CELLS: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Shape {
    pub depth: usize,
    /// PCs of the active DOs, innermost last.
    pub loops: Vec<usize>,
}

pub(crate) struct Plan {
    pub shapes: Vec<Option<Shape>>,
    /// Explicit control transfers per PC, excluding fallthrough.
    pub incoming: Vec<usize>,
    pub inputs: usize,
    pub outputs: usize,
    pub max_depth: usize,
    /// Every cell address that native execution may overwrite. The caller
    /// snapshots these bytes before it tries a speculative invocation.
    pub stores: Vec<usize>,
    /// Fixed reads inside a region with no partially overlapping writes.
    pub cached_cells: Vec<usize>,
    pub cached_slots: Vec<Option<usize>>,
}

#[derive(Clone, PartialEq, Eq)]
struct RelativeShape {
    depth: i32,
    loops: Vec<usize>,
}

/// Determine the required input suffix and reject joins whose stack depth or
/// active counted-loop list changes with the path used to reach them.
pub(crate) fn plan(code: &[Op]) -> Option<Plan> {
    if code.is_empty() || code.len() > MAX_CODE {
        return None;
    }

    let mut incoming = vec![0; code.len()];
    for op in code {
        match *op {
            Op::Jump(target)
            | Op::BranchZero(target)
            | Op::Do { exit: target, .. }
            | Op::Loop(target) => *incoming.get_mut(target)? += 1,
            _ => {}
        }
    }

    let mut relative = vec![None; code.len()];
    let entry = RelativeShape {
        depth: 0,
        loops: Vec::new(),
    };
    let mut pending = vec![(0, entry)];
    let mut required = 0;
    let mut peak = 0;
    let mut exit_depth = None;
    let mut stores = Vec::new();
    while let Some((pc, mut state)) = pending.pop() {
        let slot = relative.get_mut(pc)?;
        if let Some(previous) = slot {
            if *previous != state {
                return None;
            }
            continue;
        }
        *slot = Some(state.clone());

        let op = code[pc];
        let (consumed, produced) = arity(op);
        required = required.max(consumed - state.depth);
        peak = peak.max(state.depth);
        state.depth += produced - consumed;
        peak = peak.max(state.depth);
        if usize::try_from(required + peak).ok()? > MAX_DEPTH {
            return None;
        }

        let next = pc + 1;
        match op {
            Op::End => {
                if !state.loops.is_empty() || exit_depth.is_some_and(|depth| depth != state.depth) {
                    return None;
                }
                exit_depth = Some(state.depth);
            }
            Op::Jump(target) => pending.push((target, state)),
            Op::BranchZero(target) => {
                pending.push((target, state.clone()));
                pending.push((next, state));
            }
            Op::Do { exit, skip_equal } => {
                if state.loops.len() >= MAX_LOOPS || exit <= next {
                    return None;
                }
                if skip_equal {
                    pending.push((exit, state.clone()));
                }
                state.loops.push(pc);
                pending.push((next, state));
            }
            Op::Loop(target) => {
                let &owner = state.loops.last()?;
                let Op::Do { exit, .. } = code[owner] else {
                    return None;
                };
                if target != owner + 1 || exit != next {
                    return None;
                }
                pending.push((target, state.clone()));
                state.loops.pop();
                pending.push((next, state));
            }
            Op::Prim(Primitive::Index | Primitive::OuterIndex) => {
                let needed = if matches!(op, Op::Prim(Primitive::Index)) {
                    1
                } else {
                    2
                };
                if state.loops.len() < needed {
                    return None;
                }
                pending.push((next, state));
            }
            Op::Prim(Primitive::Store) => {
                // A direct literal is valid on every path precisely when all
                // control transfers to STORE must pass its fallthrough.
                let address = fixed_cell(code, &incoming, pc)?;
                if !stores.contains(&address) {
                    if stores.len() == MAX_STORES {
                        return None;
                    }
                    stores.push(address);
                }
                pending.push((next, state));
            }
            _ => pending.push((next, state)),
        }
    }

    let normalize = |depth| usize::try_from(required + depth).ok();
    let shapes = relative
        .into_iter()
        .map(|state| match state {
            Some(state) => Some(Some(Shape {
                depth: normalize(state.depth)?,
                loops: state.loops,
            })),
            None => Some(None),
        })
        .collect::<Option<Vec<_>>>()?;
    stores.sort_unstable();
    let (cached_cells, cached_slots) = cache_cells(code, &shapes, &incoming, &stores);
    Some(Plan {
        shapes,
        incoming,
        inputs: normalize(0)?,
        outputs: normalize(exit_depth?)?,
        max_depth: normalize(peak)?,
        stores,
        cached_cells,
        cached_slots,
    })
}

fn fixed_cell(code: &[Op], incoming: &[usize], pc: usize) -> Option<usize> {
    if incoming[pc] != 0 {
        return None;
    }
    let Op::Literal(address) = *code.get(pc.checked_sub(1)?)? else {
        return None;
    };
    let address = usize::try_from(address).ok()?;
    address.checked_add(size_of::<i64>())?;
    Some(address)
}

fn cache_cells(
    code: &[Op],
    shapes: &[Option<Shape>],
    incoming: &[usize],
    stores: &[usize],
) -> (Vec<usize>, Vec<Option<usize>>) {
    let mut cells = Vec::new();
    if code.iter().enumerate().any(|(pc, op)| {
        shapes[pc].is_some()
            && matches!(*op, Op::Jump(target) | Op::BranchZero(target) | Op::Loop(target) if target <= pc)
    }) {
        for (pc, op) in code.iter().enumerate() {
            if *op == Op::Prim(Primitive::Fetch)
                && shapes[pc].is_some()
                && let Some(address) = fixed_cell(code, incoming, pc)
                && stores.iter().all(|&store| {
                    store == address || store.abs_diff(address) >= size_of::<i64>()
                })
                && !cells.contains(&address)
            {
                cells.push(address);
                if cells.len() == MAX_CACHED_CELLS {
                    break;
                }
            }
        }
    }
    let slots = code
        .iter()
        .enumerate()
        .map(|(pc, op)| {
            if !cells.is_empty() && matches!(op, Op::Prim(Primitive::Fetch | Primitive::Store)) {
                let address = fixed_cell(code, incoming, pc)?;
                return cells.iter().position(|&cell| cell == address);
            }
            None
        })
        .collect();
    (cells, slots)
}

pub(crate) fn arity(op: Op) -> (i32, i32) {
    use Primitive::{
        Add, And, Drop, Dup, Equal, Fetch, Greater, Index, Invert, LeftShift, Less, MinusRot, Mul,
        Or, OuterIndex, Over, RightShift, Rot, Store, Sub, Swap, UnsignedLess, Xor, ZeroEqual,
        ZeroLess,
    };
    match op {
        Op::Tick | Op::Jump(_) | Op::Loop(_) | Op::End => (0, 0),
        Op::Literal(_) | Op::Prim(Index | OuterIndex) => (0, 1),
        Op::BranchZero(_) | Op::Prim(Drop) => (1, 0),
        Op::Do { .. } | Op::Prim(Store) => (2, 0),
        Op::Prim(Dup) => (1, 2),
        Op::Prim(Over) => (2, 3),
        Op::Prim(Swap) => (2, 2),
        Op::Prim(Rot | MinusRot) => (3, 3),
        Op::Prim(Invert | ZeroEqual | ZeroLess | Fetch) => (1, 1),
        Op::Prim(
            Add | Sub | Mul | And | Or | Xor | Equal | Less | Greater | UnsignedLess | LeftShift
            | RightShift,
        ) => (2, 1),
    }
}
