use ff_core::portable::{ScalarOp, ScalarPrim, ScalarProgram};
use ff_core::{Code, Span, Type, Value, WordVersionId};

pub(crate) const MAX_STACK: usize = 64;
const MAX_STEPS: usize = 2048;
const MAX_BODIES: usize = 256;
const MAX_CALL_CHAIN: usize = 24;

#[derive(Clone, Copy, Default)]
pub(crate) struct Location {
    pub span: Span,
    pub version: Option<WordVersionId>,
    pub source_id: u64,
}

#[derive(Clone, Copy)]
pub(crate) enum Op {
    Push(Value),
    Primitive(ScalarPrim),
    CallCheck(usize),
    InlineReturn,
    BranchFalse(usize),
    Jump(usize),
    Return,
}

impl Op {
    pub(crate) fn arity(self) -> (usize, usize) {
        use ScalarPrim::{
            Add, And, Div, Drop, Dup, Eq, Ge, Gt, Le, Lt, Mod, Mul, Ne, Negate, Not, Or, Over,
            Print, Rot, Sub, Swap,
        };
        match self {
            Self::Push(_) => (0, 1),
            Self::Primitive(Dup) => (1, 2),
            Self::Primitive(Drop | Print) | Self::BranchFalse(_) => (1, 0),
            Self::Primitive(Over) => (2, 3),
            Self::Primitive(Swap) => (2, 2),
            Self::Primitive(Rot) => (3, 3),
            Self::Primitive(Negate | Not) => (1, 1),
            Self::Primitive(
                Add | Sub | Mul | Div | Mod | Eq | Ne | Lt | Le | Gt | Ge | And | Or,
            ) => (2, 1),
            Self::CallCheck(_) | Self::InlineReturn | Self::Jump(_) | Self::Return => (0, 0),
        }
    }

    fn successors(self, index: usize) -> [Option<usize>; 2] {
        match self {
            Self::BranchFalse(target) => [Some(index + 1), Some(target)],
            Self::Jump(target) => [Some(target), None],
            Self::Return => [None, None],
            _ => [Some(index + 1), None],
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Step {
    pub op: Op,
    pub charge: usize,
    pub location: Location,
}

pub(crate) struct Graph {
    pub steps: Vec<Step>,
    pub depths: Vec<Option<usize>>,
}

impl Graph {
    pub(crate) fn from_verified(program: &ScalarProgram) -> Result<Self, Code> {
        let bodies = program.bodies();
        if bodies.is_empty() || bodies.len() > MAX_BODIES {
            return Err(Code::BackendUnsupported);
        }
        if bodies[0].inputs != program.inputs() || bodies[0].outputs != program.outputs() {
            return Err(Code::BackendUnsupported);
        }
        for body in bodies {
            if body.steps.is_empty()
                || body.steps.len() > MAX_STEPS
                || body.steps[0].charge == 0
                || !matches!(
                    body.steps.last().map(|step| step.op),
                    Some(ScalarOp::Return)
                )
                || body.inputs.len() > MAX_STACK
                || body.outputs.len() > MAX_STACK
                || body.inputs.contains(&Type::BufI64)
                || body.outputs.contains(&Type::BufI64)
            {
                return Err(Code::BackendUnsupported);
            }
        }
        let mut steps = Vec::new();
        append_body(program, 0, &mut Vec::new(), &mut steps)?;
        let depths = depths(&steps, program.inputs().len(), program.outputs().len())?;
        Ok(Self { steps, depths })
    }
}

fn append_body(
    program: &ScalarProgram,
    body_index: usize,
    containing: &mut Vec<usize>,
    steps: &mut Vec<Step>,
) -> Result<(), Code> {
    if containing.len() >= MAX_CALL_CHAIN || containing.contains(&body_index) {
        return Err(Code::BackendUnsupported);
    }
    let body = program
        .bodies()
        .get(body_index)
        .ok_or(Code::BackendUnsupported)?;
    // This function is called only for acyclic, bounded inline expansion.
    containing.push(body_index);
    let mut targets = Vec::new();
    let mut offsets = Vec::with_capacity(body.steps.len());
    for (index, original) in body.steps.iter().enumerate() {
        if steps.len() >= MAX_STEPS || original.charge > MAX_STEPS {
            return Err(Code::BackendUnsupported);
        }
        offsets.push(steps.len());
        let location = Location {
            span: original.span,
            version: body.version,
            source_id: body.source_id,
        };
        let op = match original.op {
            ScalarOp::Push(value @ (Value::I64(_) | Value::Bool(_))) => Op::Push(value),
            ScalarOp::Primitive(primitive) if primitive != ScalarPrim::Print => {
                Op::Primitive(primitive)
            }
            ScalarOp::Call(callee) => {
                steps.push(Step {
                    op: Op::CallCheck(containing.len() + 1),
                    charge: original.charge,
                    location,
                });
                append_body(program, callee, containing, steps)?;
                continue;
            }
            ScalarOp::BranchFalse(target) => {
                targets.push((steps.len(), target));
                Op::BranchFalse(target)
            }
            ScalarOp::Jump(target) => {
                targets.push((steps.len(), target));
                Op::Jump(target)
            }
            ScalarOp::Return if index + 1 == body.steps.len() => {
                if containing.len() == 1 {
                    Op::Return
                } else {
                    Op::InlineReturn
                }
            }
            _ => return Err(Code::BackendUnsupported),
        };
        steps.push(Step {
            op,
            charge: original.charge,
            location,
        });
    }
    for (step, target) in targets {
        let absolute = *offsets.get(target).ok_or(Code::BackendUnsupported)?;
        if program.bodies()[body_index].steps[target].charge == 0 {
            return Err(Code::BackendUnsupported);
        }
        match &mut steps[step].op {
            Op::BranchFalse(target) | Op::Jump(target) => *target = absolute,
            _ => return Err(Code::BackendUnsupported),
        }
    }
    containing.pop();
    Ok(())
}

fn depths(steps: &[Step], input: usize, output: usize) -> Result<Vec<Option<usize>>, Code> {
    let mut depths = vec![None; steps.len()];
    let mut pending = vec![(0, input)];
    while let Some((index, incoming)) = pending.pop() {
        let slot = depths.get_mut(index).ok_or(Code::BackendUnsupported)?;
        if let Some(previous) = *slot {
            if previous != incoming {
                return Err(Code::BackendUnsupported);
            }
            continue;
        }
        *slot = Some(incoming);
        let op = steps[index].op;
        let (consumed, produced) = op.arity();
        let outgoing = incoming
            .checked_sub(consumed)
            .and_then(|remaining| remaining.checked_add(produced))
            .ok_or(Code::BackendUnsupported)?;
        if outgoing > MAX_STACK || (matches!(op, Op::Return) && incoming != output) {
            return Err(Code::BackendUnsupported);
        }
        for target in op.successors(index).into_iter().flatten() {
            pending.push((target, outgoing));
        }
    }
    Ok(depths)
}
