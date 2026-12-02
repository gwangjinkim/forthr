//! Private encoding of the verifier's scalar control flow and operation tape.

use ff_core::portable::{
    PortableBufferOp, ScalarBody, ScalarControl, ScalarOp, ScalarPrim, ScalarProgram,
};
use ff_core::{Code, Limits, PortableBuffers, Span, Value, WordVersionId};
use std::cmp::Reverse;
use wasm_encoder::Instruction::{self, *};
use wasm_encoder::{
    BlockType, CodeSection, ConstExpr, EntityType, ExportKind, ExportSection, Function,
    FunctionSection, GlobalSection, GlobalType, ImportSection, MemArg, MemorySection, MemoryType,
    Module, TypeSection, ValType,
};

pub(crate) const PAGE_BYTES: usize = 64 * 1024;
pub(crate) const CELL_BYTES: usize = 8;
pub(crate) const MAX_CELLS: usize = 65_536;
pub(crate) const MAX_FRAMES: usize = 256;
const MAX_BODIES: usize = 4_096;
const MAX_OPERATIONS: usize = 65_536;
const MAX_CONTROL_NESTING: usize = 128;

const DEPTH: u32 = 0;
const FUEL: u32 = 1;
const CURRENT: u32 = 2;
const FRAMES: u32 = 3;
const A: u32 = 0;
const B: u32 = 1;
const C: u32 = 2;
const STATUS: u32 = 3;
const PRINT_IMPORT: u32 = 0;
const BUFFER_IMPORT: u32 = 1;
const BUFFER_OPERATIONS: [PortableBufferOp; 5] = [
    PortableBufferOp::New,
    PortableBufferOp::Len,
    PortableBufferOp::Get,
    PortableBufferOp::Set,
    PortableBufferOp::Free,
];

const CELL: MemArg = MemArg {
    offset: 0,
    align: 3,
    memory_index: 0,
};

// The status values are private to this generated-module ABI.
pub(crate) const OK: i32 = 0;
pub(crate) const FUEL_EXHAUSTED: i32 = 1;
pub(crate) const STACK_LIMIT: i32 = 2;
pub(crate) const CALL_LIMIT: i32 = 3;
pub(crate) const DIV_ZERO: i32 = 4;
pub(crate) const OVERFLOW: i32 = 5;
pub(crate) const OUTPUT_LIMIT: i32 = 6;
pub(crate) const RESOURCE_LIMIT: i32 = 7;
pub(crate) const BUFFER_INVALID: i32 = 8;
pub(crate) const BUFFER_STALE: i32 = 9;
pub(crate) const BUFFER_BOUNDS: i32 = 10;
pub(crate) const BUFFER_HEAP_LIMIT: i32 = 11;

#[derive(Clone, Copy, Default)]
pub(crate) struct Location {
    pub(crate) span: Span,
    pub(crate) source_id: u64,
    pub(crate) word_version: Option<WordVersionId>,
}

pub(crate) struct Encoded {
    pub(crate) bytes: Vec<u8>,
    pub(crate) locations: Vec<Location>,
    pub(crate) memory_bytes: usize,
    pub(crate) has_buffers: bool,
}

pub(crate) fn encode(program: &ScalarProgram, limits: Limits) -> Result<Encoded, Code> {
    let bodies = program.bodies();
    if bodies.is_empty()
        || bodies.len() > MAX_BODIES
        || limits.operand_stack > MAX_CELLS
        || limits.call_frames > MAX_FRAMES
    {
        return Err(Code::BackendUnsupported);
    }
    let operations = bodies.iter().try_fold(0usize, |sum, body| {
        sum.checked_add(body.steps.len())
            .filter(|&number| number <= MAX_OPERATIONS)
            .ok_or(Code::BackendUnsupported)
    })?;
    let has_buffers = bodies.iter().any(|body| {
        body.steps
            .iter()
            .any(|step| matches!(step.op, ScalarOp::Buffer(_)))
    });
    if has_buffers
        && (limits.objects > PortableBuffers::MAX_OBJECTS
            || limits.heap_bytes > PortableBuffers::MAX_BYTES)
    {
        return Err(Code::BackendUnsupported);
    }
    let function_base = if has_buffers { 2 } else { 1 };
    let pages = (limits.operand_stack * CELL_BYTES).div_ceil(PAGE_BYTES);
    let mut types = TypeSection::new();
    types.ty().function([ValType::I64], [ValType::I32]);
    types.ty().function([], [ValType::I32]);
    let mut imports = ImportSection::new();
    imports.import("forth", "print", EntityType::Function(0));
    if has_buffers {
        use ValType::{I32, I64};
        types
            .ty()
            .function([I32, I32, I64, I64, I64, I64], [I32, I64, I64]);
        imports.import("forth", "buffer", EntityType::Function(2));
    }
    let mut functions = FunctionSection::new();
    let mut memories = MemorySection::new();
    memories.memory(MemoryType {
        minimum: pages as u64,
        maximum: Some(pages as u64),
        memory64: false,
        shared: false,
        page_size_log2: None,
    });

    let mut globals = GlobalSection::new();
    let depth = i32::try_from(program.inputs().len()).map_err(|_| Code::BackendUnsupported)?;
    for (ty, value) in [
        (ValType::I32, ConstExpr::i32_const(depth)),
        (ValType::I64, ConstExpr::i64_const(limits.fuel as i64)),
        (ValType::I32, ConstExpr::i32_const(-1)),
        (ValType::I32, ConstExpr::i32_const(1)),
    ] {
        globals.global(
            GlobalType {
                val_type: ty,
                mutable: true,
                shared: false,
            },
            &value,
        );
    }
    let mut exports = ExportSection::new();
    exports.export("run", ExportKind::Func, function_base);
    exports.export("stack", ExportKind::Memory, 0);
    exports.export("depth", ExportKind::Global, DEPTH);
    exports.export("fuel", ExportKind::Global, FUEL);
    exports.export("current", ExportKind::Global, CURRENT);

    let mut code = CodeSection::new();
    let mut locations = Vec::with_capacity(operations);
    for (index, body) in bodies.iter().enumerate() {
        functions.function(1);
        let mut emitter = Emitter::new(
            body,
            locations.len() as i32,
            bodies.len(),
            index,
            function_base,
            limits,
        )?;
        emitter.region(0, body.steps.len(), 0)?;
        // Validation sees the implicit fallthrough even when the terminal operation returns.
        emitter.write([Unreachable, End]);
        code.function(&emitter.function);
        locations.extend(body.steps.iter().map(|step| Location {
            span: step.span,
            source_id: body.source_id,
            word_version: body.version,
        }));
    }
    let mut module = Module::new();
    module
        .section(&types)
        .section(&imports)
        .section(&functions)
        .section(&memories)
        .section(&globals)
        .section(&exports)
        .section(&code);
    Ok(Encoded {
        bytes: module.finish(),
        locations,
        memory_bytes: pages * PAGE_BYTES,
        has_buffers,
    })
}

fn control_extent(control: ScalarControl) -> (usize, usize) {
    match control {
        ScalarControl::If {
            condition, join, ..
        } => (condition, join),
        ScalarControl::Loop { header, exit, .. } => (header, exit),
    }
}

struct Emitter<'a> {
    function: Function,
    body: &'a ScalarBody,
    controls: Vec<Vec<ScalarControl>>,
    location_base: i32,
    body_count: usize,
    function_base: u32,
    entry: bool,
    limits: Limits,
}

impl<'a> Emitter<'a> {
    fn new(
        body: &'a ScalarBody,
        location_base: i32,
        body_count: usize,
        index: usize,
        function_base: u32,
        limits: Limits,
    ) -> Result<Self, Code> {
        if !matches!(
            body.steps.last().map(|step| step.op),
            Some(ScalarOp::Return)
        ) {
            return Err(Code::BackendUnsupported);
        }
        let mut controls = vec![Vec::new(); body.steps.len()];
        for &control in &body.controls {
            let (start, end) = control_extent(control);
            if start >= end || end >= body.steps.len() {
                return Err(Code::BackendUnsupported);
            }
            controls[start].push(control);
        }
        for candidates in &mut controls {
            candidates.sort_unstable_by_key(|control| Reverse(control_extent(*control).1));
        }
        Ok(Self {
            function: Function::new([(3, ValType::I64), (1, ValType::I32)]),
            body,
            controls,
            location_base,
            body_count,
            function_base,
            entry: index == 0,
            limits,
        })
    }

    fn write<'inst>(&mut self, instructions: impl IntoIterator<Item = Instruction<'inst>>) {
        for instruction in instructions {
            self.function.instruction(&instruction);
        }
    }

    fn region(&mut self, mut pc: usize, end: usize, nesting: usize) -> Result<(), Code> {
        if nesting > MAX_CONTROL_NESTING || pc > end {
            return Err(Code::BackendUnsupported);
        }
        while pc < end {
            let control = self.controls[pc]
                .iter()
                .copied()
                .find(|control| control_extent(*control).1 <= end);
            if let Some(control) = control {
                self.control(control, nesting + 1)?;
                pc = control_extent(control).1;
            } else {
                self.operation(pc)?;
                pc += 1;
            }
        }
        Ok(())
    }

    fn control(&mut self, control: ScalarControl, nesting: usize) -> Result<(), Code> {
        match control {
            ScalarControl::If {
                condition,
                else_edge,
                join,
            } => {
                let then_end = else_edge.unwrap_or(join);
                let false_target = else_edge.map_or(join, |edge| edge + 1);
                if condition >= then_end
                    || false_target > join
                    || !matches!(self.body.steps[condition].op, ScalarOp::BranchFalse(target) if target == false_target)
                {
                    return Err(Code::BackendUnsupported);
                }
                self.condition(condition);
                self.write([I64Eqz, I32Eqz, If(BlockType::Empty)]);
                self.region(condition + 1, then_end, nesting)?;
                if let Some(edge) = else_edge {
                    self.jump_checkpoint(edge, join)?;
                    self.write([Else]);
                    self.region(false_target, join, nesting)?;
                }
                self.write([End]);
            }
            ScalarControl::Loop {
                header,
                predicate,
                back_edge,
                exit,
            } => {
                if header > predicate
                    || predicate >= back_edge
                    || back_edge + 1 != exit
                    || !matches!(self.body.steps[predicate].op, ScalarOp::BranchFalse(target) if target == exit)
                {
                    return Err(Code::BackendUnsupported);
                }
                self.write([Block(BlockType::Empty), Loop(BlockType::Empty)]);
                self.region(header, predicate, nesting)?;
                self.condition(predicate);
                self.write([I64Eqz, BrIf(1)]);
                self.region(predicate + 1, back_edge, nesting)?;
                self.jump_checkpoint(back_edge, header)?;
                self.write([Br(0), End, End]);
            }
        }
        Ok(())
    }

    fn jump_checkpoint(&mut self, pc: usize, target: usize) -> Result<(), Code> {
        if !matches!(self.body.steps[pc].op, ScalarOp::Jump(destination) if destination == target) {
            return Err(Code::BackendUnsupported);
        }
        self.checkpoint(pc);
        Ok(())
    }

    fn checkpoint(&mut self, pc: usize) {
        let charge = self.body.steps[pc].charge;
        self.write([I32Const(self.location_base + pc as i32), GlobalSet(CURRENT)]);
        if charge != 0 {
            self.write([GlobalGet(FUEL), I64Const(charge as i64), I64LtU]);
            self.return_if(FUEL_EXHAUSTED);
            self.write([
                GlobalGet(FUEL),
                I64Const(charge as i64),
                I64Sub,
                GlobalSet(FUEL),
            ]);
        }
        if self.entry && pc == 0 {
            if self.limits.call_frames == 0 {
                self.write([I32Const(CALL_LIMIT), Return]);
            }
            self.write([
                GlobalGet(DEPTH),
                I32Const(self.limits.operand_stack as i32),
                I32GtU,
            ]);
            self.return_if(STACK_LIMIT);
        }
    }

    fn return_if(&mut self, status: i32) {
        self.write([If(BlockType::Empty), I32Const(status), Return, End]);
    }

    fn propagate(&mut self) {
        self.write([
            LocalTee(STATUS),
            If(BlockType::Empty),
            LocalGet(STATUS),
            Return,
            End,
        ]);
    }

    fn address(&mut self, offset: i32) {
        self.write([
            GlobalGet(DEPTH),
            I32Const(offset),
            I32Add,
            I32Const(3),
            I32Shl,
        ]);
    }

    fn load(&mut self, offset: i32) {
        self.address(offset);
        self.write([I64Load(CELL)]);
    }

    fn store(&mut self, offset: i32, value: Instruction<'static>) {
        self.address(offset);
        self.write([value, I64Store(CELL)]);
    }

    fn change_depth(&mut self, change: i32) {
        self.write([GlobalGet(DEPTH), I32Const(change), I32Add, GlobalSet(DEPTH)]);
    }

    fn guard_growth(&mut self) {
        self.write([
            GlobalGet(DEPTH),
            I32Const(self.limits.operand_stack as i32),
            I32GeU,
        ]);
        self.return_if(STACK_LIMIT);
    }

    fn condition(&mut self, pc: usize) {
        self.checkpoint(pc);
        self.load(-1);
        self.change_depth(-1);
    }

    fn operation(&mut self, pc: usize) -> Result<(), Code> {
        self.checkpoint(pc);
        match self.body.steps[pc].op {
            ScalarOp::Push(value) => {
                let bits = scalar_bits(value).ok_or(Code::BackendUnsupported)?;
                self.guard_growth();
                self.store(0, I64Const(bits));
                self.change_depth(1);
            }
            ScalarOp::Primitive(primitive) => self.primitive(primitive),
            ScalarOp::Buffer(operation) => self.buffer(operation)?,
            ScalarOp::Call(index) if index > 0 && index < self.body_count => {
                self.write([
                    GlobalGet(FRAMES),
                    I32Const(self.limits.call_frames as i32),
                    I32GeU,
                ]);
                self.return_if(CALL_LIMIT);
                self.write([GlobalGet(FRAMES), I32Const(1), I32Add, GlobalSet(FRAMES)]);
                self.write([Call(index as u32 + self.function_base)]);
                self.propagate();
            }
            ScalarOp::Return => {
                if !self.entry {
                    self.write([GlobalGet(FRAMES), I32Const(1), I32Sub, GlobalSet(FRAMES)]);
                }
                self.write([I32Const(OK), Return]);
            }
            _ => return Err(Code::BackendUnsupported),
        }
        Ok(())
    }

    fn buffer(&mut self, operation: PortableBufferOp) -> Result<(), Code> {
        let tag = BUFFER_OPERATIONS
            .iter()
            .position(|&candidate| candidate == operation)
            .ok_or(Code::BackendUnsupported)?;
        let (inputs, outputs) = operation.signature();
        let arity = inputs.len() as i32;
        self.write([I32Const(tag as i32), I32Const(arity)]);
        for index in 0..3 {
            if index < arity {
                self.load(index - arity);
            } else {
                self.write([I64Const(0)]);
            }
        }
        self.write([
            GlobalGet(FUEL),
            Call(BUFFER_IMPORT),
            GlobalSet(FUEL),
            LocalSet(C),
        ]);
        self.propagate();
        if !outputs.is_empty() {
            self.store(-arity, LocalGet(C));
        }
        let change = outputs.len() as i32 - arity;
        if change != 0 {
            self.change_depth(change);
        }
        Ok(())
    }

    fn primitive(&mut self, operation: ScalarPrim) {
        use ScalarPrim as P;

        match operation {
            P::Dup | P::Over => {
                self.guard_growth();
                self.load(if operation == P::Dup { -1 } else { -2 });
                self.write([LocalSet(A)]);
                self.store(0, LocalGet(A));
                self.change_depth(1);
            }
            P::Drop => self.change_depth(-1),
            P::Swap | P::Rot => {
                self.load(-1);
                self.write([LocalSet(A)]);
                self.load(-2);
                self.write([LocalSet(B)]);
                if operation == P::Rot {
                    self.load(-3);
                    self.write([LocalSet(C)]);
                    self.store(-3, LocalGet(B));
                    self.store(-2, LocalGet(A));
                    self.store(-1, LocalGet(C));
                } else {
                    self.store(-2, LocalGet(A));
                    self.store(-1, LocalGet(B));
                }
            }
            P::Negate | P::Not => {
                self.address(-1);
                if operation == P::Negate {
                    self.write([I64Const(0)]);
                    self.load(-1);
                    self.write([I64Sub]);
                } else {
                    self.load(-1);
                    self.write([I64Eqz, I64ExtendI32U]);
                }
                self.write([I64Store(CELL)]);
            }
            P::Print => {
                self.load(-1);
                self.write([Call(PRINT_IMPORT)]);
                self.propagate();
                self.change_depth(-1);
            }
            P::Div | P::Mod => {
                self.load(-1);
                self.write([LocalTee(B), I64Eqz]);
                self.return_if(DIV_ZERO);
                self.load(-2);
                self.write([
                    LocalTee(A),
                    I64Const(i64::MIN),
                    I64Eq,
                    LocalGet(B),
                    I64Const(-1),
                    I64Eq,
                    I32And,
                ]);
                self.return_if(OVERFLOW);
                self.address(-2);
                self.write([
                    LocalGet(A),
                    LocalGet(B),
                    if operation == P::Div {
                        I64DivS
                    } else {
                        I64RemS
                    },
                    I64Store(CELL),
                ]);
                self.change_depth(-1);
            }
            P::Add => self.binary(I64Add, false),
            P::Sub => self.binary(I64Sub, false),
            P::Mul => self.binary(I64Mul, false),
            P::Lt => self.binary(I64LtS, true),
            P::Le => self.binary(I64LeS, true),
            P::Gt => self.binary(I64GtS, true),
            P::Ge => self.binary(I64GeS, true),
            P::Eq => self.binary(I64Eq, true),
            P::Ne => self.binary(I64Ne, true),
            P::And => self.binary(I64And, false),
            P::Or => self.binary(I64Or, false),
        }
    }

    fn binary(&mut self, operation: Instruction<'static>, comparison: bool) {
        self.address(-2);
        self.load(-2);
        self.load(-1);
        self.write([operation]);
        if comparison {
            self.write([I64ExtendI32U]);
        }
        self.write([I64Store(CELL)]);
        self.change_depth(-1);
    }
}

pub(crate) fn buffer_operation(tag: i32) -> Option<PortableBufferOp> {
    usize::try_from(tag)
        .ok()
        .and_then(|index| BUFFER_OPERATIONS.get(index))
        .copied()
}

pub(crate) fn scalar_bits(value: Value) -> Option<i64> {
    match value {
        Value::I64(integer) => Some(integer),
        Value::Bool(boolean) => Some(i64::from(boolean)),
        Value::BufI64(_) => None,
    }
}
