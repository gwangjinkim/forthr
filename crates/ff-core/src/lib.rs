#![forbid(unsafe_code)]

//! Verified reference engine for the typed Forth dialect.

use serde::{Deserialize, Serialize};

mod buffer;
mod engine;
mod lexer;
pub mod portable;
mod scalar;
mod snapshot;

pub use buffer::{Handle, PortableBuffers};
pub use engine::{
    Candidate, Check, CheckState, HostSpec, PublishedModule, Session, Signature, VerifiedModule,
    WordInfo, WordVersionId,
};
pub use snapshot::{SnapshotError, snapshot_hash};

pub const SEMANTIC_VERSION: u32 = 1;
pub const FUEL_MODEL_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Type {
    I64,
    Bool,
    BufI64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "type", content = "value", rename_all = "kebab-case")]
pub enum Value {
    I64(i64),
    Bool(bool),
    BufI64(Handle),
}

impl Value {
    pub fn ty(self) -> Type {
        match self {
            Self::I64(_) => Type::I64,
            Self::Bool(_) => Type::Bool,
            Self::BufI64(_) => Type::BufI64,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    pub fn line_column(self, source: &str) -> Option<(usize, usize)> {
        let prefix = source.get(..self.start)?;
        let line = prefix.bytes().filter(|&byte| byte == b'\n').count() + 1;
        let column = prefix.rsplit('\n').next()?.chars().count() + 1;
        Some((line, column))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Code {
    LexError,
    ParseError,
    Incomplete,
    UnknownWord,
    UnsupportedFeature,
    MissingSignature,
    StackUnderflow,
    TypeMismatch,
    SignatureMismatch,
    BranchMismatch,
    LoopMismatch,
    DivisionByZero,
    IntegerOverflow,
    InvalidHandle,
    StaleHandle,
    OutOfBounds,
    CapabilityDenied,
    FuelExhausted,
    StackLimit,
    CallDepthLimit,
    HeapLimit,
    OutputLimit,
    CompileLimit,
    BackendUnavailable,
    BackendUnsupported,
    EngineResourceLimit,
    ContextMismatch,
    HostFailure,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    pub code: Code,
    pub span: Span,
    pub message: String,
    pub expected: Vec<Type>,
    pub actual: Vec<Type>,
}

impl Diagnostic {
    pub fn new(code: Code, span: Span, message: impl Into<String>) -> Self {
        Self {
            code,
            span,
            message: message.into(),
            expected: Vec::new(),
            actual: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Limits {
    pub source_bytes: usize,
    pub tokens: usize,
    pub nesting: usize,
    pub definitions: usize,
    pub operations: usize,
    pub compile_work: usize,
    pub type_stack: usize,
    pub operand_stack: usize,
    pub call_frames: usize,
    pub heap_bytes: usize,
    pub objects: usize,
    pub output_bytes: usize,
    pub trace_events: usize,
    pub fuel: u64,
    pub snapshot_bytes: usize,
    pub dictionary_versions: usize,
    pub dictionary_operations: usize,
    pub dictionary_source_bytes: usize,
    pub host_operations: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            source_bytes: 1 << 20,
            tokens: 100_000,
            nesting: 128,
            definitions: 4_096,
            operations: 100_000,
            compile_work: 1_000_000,
            type_stack: 16_384,
            operand_stack: 4_096,
            call_frames: 256,
            heap_bytes: 16 << 20,
            objects: 16_384,
            output_bytes: 1 << 20,
            trace_events: 20_000,
            fuel: 1_000_000,
            snapshot_bytes: 16 << 20,
            dictionary_versions: 16_384,
            dictionary_operations: 400_000,
            dictionary_source_bytes: 8 << 20,
            host_operations: 256,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    pub stack: Vec<Value>,
    pub output: String,
    pub fuel_used: u64,
    pub fuel_remaining: u64,
    pub engine: &'static str,
    pub semantic_version: u32,
    pub fuel_model_version: u32,
    pub effects: Effects,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Effects {
    pub live_objects: usize,
    pub live_bytes: usize,
    pub host_calls: u64,
    pub replayable: bool,
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            live_objects: 0,
            live_bytes: 0,
            host_calls: 0,
            replayable: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuntimeError {
    pub code: Code,
    pub span: Span,
    pub word_version: Option<WordVersionId>,
    pub source_id: u64,
    pub output: String,
    pub fuel_used: u64,
    pub fuel_remaining: u64,
    pub effects: Effects,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TraceEvent {
    pub source_id: u64,
    pub span: Span,
    pub word_version: Option<WordVersionId>,
    pub reservation: u64,
    pub fuel_before: u64,
    pub operand_depth: usize,
    pub call_depth: usize,
}

#[derive(Debug, Serialize)]
pub struct TraceReport {
    pub result: Result<Report, RuntimeError>,
    pub events: Vec<TraceEvent>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "phase", content = "detail", rename_all = "snake_case")]
pub enum Error {
    Compile(Diagnostic),
    Runtime(RuntimeError),
}

pub fn eval(source: &str, limits: Limits) -> Result<Report, Error> {
    Session::new(limits).eval(source)
}

/// Names of the built-in scalar stack and arithmetic operations.
pub fn scalar_words() -> &'static [&'static str] {
    scalar::Prim::names()
}
