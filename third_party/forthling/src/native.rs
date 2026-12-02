//! Optional backend for self-contained regions of the threaded interpreter.

use crate::{Cell, Forth, HashMap, Instr, Kind, Limits, MAX_FRAMES};

const MAX_OPS: usize = 4096;
const MAX_DEPTH: usize = 32;
const MAX_ATTEMPTS: usize = 256;
const MAX_COMPILED: usize = 32;

/// Maximum steps at a native loop back edge before retrying in the interpreter.
pub const STEP_LIMIT: u64 = 1 << 28;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Primitive {
    Dup,
    Drop,
    Swap,
    Over,
    Rot,
    MinusRot,
    Add,
    Sub,
    Mul,
    And,
    Or,
    Xor,
    Invert,
    Equal,
    Less,
    Greater,
    UnsignedLess,
    ZeroEqual,
    ZeroLess,
    LeftShift,
    RightShift,
    Fetch,
    Store,
    Index,
    OuterIndex,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Tick,
    Literal(Cell),
    Prim(Primitive),
    Jump(usize),
    BranchZero(usize),
    Do { exit: usize, skip_equal: bool },
    Loop(usize),
    End,
}

pub trait Backend {
    fn compile(&mut self, program: &[Op]) -> Option<Box<dyn Code>>;
}

pub trait Code {
    /// `None` requests an interpreted retry and leaves both buffers intact.
    fn run(&self, stack: &mut Vec<Cell>, memory: &mut [u8]) -> Option<Execution>;
}

pub struct Execution {
    pub steps: u64,
    pub peak: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub attempts: usize,
    pub compiled: usize,
    pub executions: u64,
    pub native_steps: u64,
    pub retries: u64,
}

struct Cached {
    code: Box<dyn Code>,
    frames: usize,
}

pub(crate) struct State {
    backend: Box<dyn Backend>,
    first: usize,
    cache: HashMap<usize, Option<Cached>>,
    stats: Stats,
}

impl Forth {
    /// Enables native compilation for subsequently defined words in this session.
    pub fn enable_native(&mut self, backend: Box<dyn Backend>) {
        self.native = Some(State {
            backend,
            first: self.dict.len(),
            cache: HashMap::new(),
            stats: Stats::default(),
        });
    }

    pub fn native_stats(&self) -> Option<Stats> {
        self.native.as_ref().map(|native| native.stats)
    }

    pub fn native_words(&self) -> Vec<&str> {
        let mut words = Vec::new();
        if let Some(native) = &self.native {
            words.extend(
                native.cache.iter().filter_map(|(&xt, cached)| {
                    cached.as_ref().map(|_| self.dict[xt].name.as_str())
                }),
            );
            words.sort_unstable();
        }
        words
    }

    pub(crate) fn invalidate_native(&mut self) {
        if let Some(native) = &mut self.native {
            native.cache.clear();
        }
    }

    pub(crate) fn try_native(&mut self, xt: usize) -> bool {
        if self.watching || self.limits != Limits::default() || !self.budget.can_run_native() {
            return false;
        }
        let Some(mut native) = self.native.take() else {
            return false;
        };
        let result = self.run_native(xt, &mut native);
        self.native = Some(native);
        result
    }

    fn run_native(&mut self, xt: usize, native: &mut State) -> bool {
        if xt < native.first {
            return false;
        }
        if !native.cache.contains_key(&xt) {
            if native.stats.attempts >= MAX_ATTEMPTS || native.stats.compiled >= MAX_COMPILED {
                return false;
            }
            native.stats.attempts += 1;
            let cached = self.project_native(xt).and_then(|projection| {
                let code = native.backend.compile(&projection.code)?;
                native.stats.compiled += 1;
                Some(Cached {
                    code,
                    frames: projection.high_frames,
                })
            });
            native.cache.insert(xt, cached);
        }
        let Some(Some(cached)) = native.cache.get(&xt) else {
            return false;
        };
        if self.frames.len() + cached.frames > MAX_FRAMES {
            return false;
        }
        if let Some(execution) = cached.code.run(&mut self.stack, &mut self.mem) {
            self.budget.record_native(execution.steps, execution.peak);
            native.stats.executions += 1;
            native.stats.native_steps += execution.steps;
            true
        } else {
            native.stats.retries += 1;
            false
        }
    }

    fn project_native(&self, xt: usize) -> Option<Projection> {
        let mut projection = Projection {
            code: Vec::new(),
            path: Vec::new(),
            high_frames: 0,
        };
        projection.body(self, xt)?;
        Some(projection)
    }
}

struct Projection {
    code: Vec<Op>,
    path: Vec<usize>,
    high_frames: usize,
}

impl Projection {
    fn emit(&mut self, operation: Op) -> Option<()> {
        if self.code.len() == MAX_OPS {
            return None;
        }
        self.code.push(operation);
        Some(())
    }

    fn body(&mut self, forth: &Forth, xt: usize) -> Option<()> {
        let word = forth.dict.get(xt)?;
        let Kind::Colon(instructions) = &word.kind else {
            return None;
        };
        if word.compile_only
            || instructions.len() >= MAX_OPS
            || self.path.len() >= MAX_DEPTH
            || self.path.contains(&xt)
        {
            return None;
        }
        self.path.push(xt);
        self.high_frames = self.high_frames.max(self.path.len());
        let mut addresses = Vec::with_capacity(instructions.len() + 1);
        let mut jumps = Vec::new();
        for instruction in instructions.iter() {
            let mut branch = true;
            addresses.push(self.code.len());
            match *instruction {
                Instr::Call(target) => {
                    self.call(forth, target)?;
                    branch = false;
                }
                Instr::Lit(cell) => {
                    self.emit(Op::Literal(cell))?;
                    branch = false;
                }
                Instr::Branch(pc) => self.emit(Op::Jump(pc))?,
                Instr::ZBranch(pc) => self.emit(Op::BranchZero(pc))?,
                Instr::Do(exit) | Instr::QDo(exit) => self.emit(Op::Do {
                    exit,
                    skip_equal: matches!(instruction, Instr::QDo(_)),
                })?,
                Instr::Loop(pc) => self.emit(Op::Loop(pc))?,
                _ => return None,
            }
            if branch {
                jumps.push(addresses.last().copied()?);
            }
        }
        addresses.push(self.code.len());
        self.path.pop();
        self.emit(if self.path.is_empty() {
            Op::End
        } else {
            Op::Tick
        })?;
        for pc in jumps {
            let target = match &mut self.code[pc] {
                Op::Jump(target) | Op::BranchZero(target) | Op::Loop(target) => target,
                Op::Do { exit, .. } => exit,
                _ => return None,
            };
            *target = *addresses.get(*target)?;
        }
        Some(())
    }

    fn call(&mut self, forth: &Forth, xt: usize) -> Option<()> {
        let word = forth.dict.get(xt)?;
        if word.compile_only {
            return None;
        }
        match word.kind {
            Kind::Colon(_) => {
                self.emit(Op::Tick)?;
                self.body(forth, xt)
            }
            Kind::Constant(cell)
            | Kind::Created {
                addr: cell,
                does: None,
            } => self.emit(Op::Literal(cell)),
            Kind::Prim(_) if xt < forth.primitive_end => {
                self.emit(Op::Prim(primitive(&word.name)?))
            }
            _ => None,
        }
    }
}

fn primitive(name: &str) -> Option<Primitive> {
    use Primitive::*;
    Some(match name {
        "DUP" => Dup,
        "DROP" => Drop,
        "SWAP" => Swap,
        "OVER" => Over,
        "ROT" => Rot,
        "-ROT" => MinusRot,
        "+" => Add,
        "-" => Sub,
        "*" => Mul,
        "AND" => And,
        "OR" => Or,
        "XOR" => Xor,
        "INVERT" => Invert,
        "=" => Equal,
        "<" => Less,
        ">" => Greater,
        "U<" => UnsignedLess,
        "0=" => ZeroEqual,
        "0<" => ZeroLess,
        "LSHIFT" => LeftShift,
        "RSHIFT" => RightShift,
        "@" => Fetch,
        "!" => Store,
        "I" => Index,
        "J" => OuterIndex,
        _ => return None,
    })
}
