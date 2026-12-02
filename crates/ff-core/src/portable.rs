//! Read-only verified scalar projection for optional execution backends.

use crate::{Span, Type, Value, WordVersionId};

pub use crate::buffer::BufferOp as PortableBufferOp;
pub use crate::scalar::Prim as ScalarPrim;

#[derive(Clone, Copy, Debug)]
pub enum ScalarOp {
    Push(Value),
    Primitive(ScalarPrim),
    Buffer(PortableBufferOp),
    Call(usize),
    BranchFalse(usize),
    Jump(usize),
    Return,
}

#[derive(Clone, Copy, Debug)]
pub struct ScalarStep {
    pub op: ScalarOp,
    pub span: Span,
    pub charge: usize,
}

#[derive(Clone, Copy, Debug)]
pub enum ScalarControl {
    If {
        condition: usize,
        else_edge: Option<usize>,
        join: usize,
    },
    Loop {
        header: usize,
        predicate: usize,
        back_edge: usize,
        exit: usize,
    },
}

#[derive(Debug)]
pub struct ScalarBody {
    pub steps: Vec<ScalarStep>,
    pub version: Option<WordVersionId>,
    pub source_id: u64,
    pub controls: Vec<ScalarControl>,
    pub inputs: Vec<Type>,
    pub outputs: Vec<Type>,
}

#[derive(Debug)]
pub struct ScalarProgram {
    bodies: Vec<ScalarBody>,
    inputs: Vec<Type>,
    outputs: Vec<Type>,
}

impl ScalarProgram {
    pub(crate) fn new(bodies: Vec<ScalarBody>, inputs: Vec<Type>, outputs: Vec<Type>) -> Self {
        Self {
            bodies,
            inputs,
            outputs,
        }
    }

    pub fn bodies(&self) -> &[ScalarBody] {
        &self.bodies
    }
    pub fn inputs(&self) -> &[Type] {
        &self.inputs
    }
    pub fn outputs(&self) -> &[Type] {
        &self.outputs
    }
}
