use crate::buffer::{Arena, BufferOp};
use crate::lexer::{Token, lex};
use crate::portable::{ScalarBody, ScalarControl, ScalarOp, ScalarProgram, ScalarStep};
use crate::scalar::Prim;
use crate::snapshot::{self, SnapshotData, SnapshotError, SnapshotWord};
use crate::{
    Code, Diagnostic, Effects, Error, FUEL_MODEL_VERSION, Limits, Report, RuntimeError,
    SEMANTIC_VERSION, Span, TraceEvent, TraceReport, Type, Value,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub type WordVersionId = usize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signature {
    pub inputs: Vec<Type>,
    pub outputs: Vec<Type>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WordInfo {
    pub name: String,
    pub version: WordVersionId,
    pub signature: Signature,
    pub dependencies: Vec<WordVersionId>,
    pub capabilities: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Candidate {
    pub name: String,
    pub version: Option<WordVersionId>,
    pub signature: Signature,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    Verified,
    Incomplete,
    Invalid,
}

#[derive(Debug, Serialize)]
pub struct Check {
    pub state: CheckState,
    pub diagnostic: Option<Diagnostic>,
    pub stack: Vec<Type>,
    pub obligations: Vec<String>,
    pub applicable: Vec<Candidate>,
    pub dictionary_revision: usize,
    pub session_id: u64,
    pub host_revision: usize,
}

#[derive(Clone, Copy)]
enum Op {
    Push(Value),
    Primitive(Prim),
    Buffer(BufferOp),
    Host(usize),
    Call(WordVersionId),
    BranchFalse(usize),
    Jump(usize),
    Return,
}

#[derive(Clone, Copy)]
struct Step {
    op: Op,
    span: Span,
    charge: usize,
}

#[derive(Debug)]
struct Identity(u64);

#[derive(Default)]
struct Body {
    steps: Vec<Step>,
    dependencies: BTreeSet<WordVersionId>,
    block_start: usize,
    source_id: u64,
    capabilities: BTreeSet<String>,
    controls: Vec<ScalarControl>,
}

impl Body {
    fn push(&mut self, op: Op, span: Span) {
        if let Op::Call(id) = op {
            self.dependencies.insert(id);
        }
        self.steps.push(Step {
            op,
            span,
            charge: 0,
        });
    }

    fn split(&mut self) {
        let end = self.steps.len();
        if let Some(first) = self.steps.get_mut(self.block_start) {
            first.charge = end - self.block_start;
            self.block_start = end;
        }
    }

    fn emit(&mut self, op: Op, span: Span) {
        let barrier = matches!(op, Op::Call(_) | Op::Buffer(_) | Op::Host(_))
            || matches!(op, Op::Primitive(primitive) if primitive.barrier());
        if barrier {
            self.split();
        }
        self.push(op, span);
        if barrier {
            self.split();
        }
    }
}

struct Word {
    info: WordInfo,
    body: Body,
    source: String,
}

pub struct VerifiedModule {
    identity: Arc<Identity>,
    revision: usize,
    host_revision: usize,
    inputs: Vec<Type>,
    outputs: Vec<Type>,
    entry: Body,
    definitions: Vec<Word>,
    names: BTreeMap<String, WordVersionId>,
}

pub struct PublishedModule {
    identity: Arc<Identity>,
    host_revision: usize,
    inputs: Vec<Type>,
    outputs: Vec<Type>,
    entry: Body,
}

/// A persistent dictionary and interactive operand stack owned by one host.
pub struct Session {
    identity: Arc<Identity>,
    limits: Limits,
    versions: Vec<Word>,
    names: BTreeMap<String, WordVersionId>,
    dictionary_operations: usize,
    dictionary_source_bytes: usize,
    arena: Arena,
    hosts: Vec<HostWord>,
    host_names: BTreeMap<String, usize>,
    capabilities: BTreeSet<String>,
    stack: Vec<Value>,
}

#[derive(Clone, Debug, Serialize)]
pub struct HostSpec {
    pub name: String,
    pub signature: Signature,
    pub capability: String,
    pub version: u32,
    pub max_cost: u64,
    pub deterministic: bool,
}

type HostCost = dyn Fn(&[Value]) -> Result<u64, Code>;
type HostCallback = dyn Fn(&[Value]) -> Result<Vec<Value>, Code>;

struct HostWord {
    spec: HostSpec,
    cost: Box<HostCost>,
    callback: Box<HostCallback>,
}

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);
const MAX_PARSER_NESTING: usize = 128;

impl Session {
    pub fn new(mut limits: Limits) -> Self {
        limits.nesting = limits.nesting.min(MAX_PARSER_NESTING);
        let id = NEXT_SESSION
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .expect("session identity space exhausted");
        Self {
            identity: Arc::new(Identity(id)),
            limits,
            versions: Vec::new(),
            names: BTreeMap::new(),
            dictionary_operations: 0,
            dictionary_source_bytes: 0,
            arena: Arena::new(id),
            hosts: Vec::new(),
            host_names: BTreeMap::new(),
            capabilities: BTreeSet::new(),
            stack: Vec::new(),
        }
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    pub fn id(&self) -> u64 {
        self.identity.0
    }

    pub fn dictionary_revision(&self) -> usize {
        self.versions.len()
    }

    pub fn stack(&self) -> &[Value] {
        &self.stack
    }

    /// True when dictionary source and scalar stack inputs suffice to start a replay.
    pub fn is_portable_replay_boundary(&self) -> bool {
        self.arena.live_objects() == 0
            && self.hosts.is_empty()
            && self.stack.iter().all(|value| value.ty() != Type::BufI64)
    }

    pub fn host_revision(&self) -> usize {
        self.hosts.len()
    }

    pub fn host_schema(&self) -> impl Iterator<Item = &HostSpec> {
        self.hosts.iter().map(|entry| &entry.spec)
    }

    /// Registers a trusted, bounded, non-blocking scalar callback.
    pub fn register_host(
        &mut self,
        spec: HostSpec,
        cost: impl Fn(&[Value]) -> Result<u64, Code> + 'static,
        callback: impl Fn(&[Value]) -> Result<Vec<Value>, Code> + 'static,
    ) -> Result<(), Code> {
        if self.host_names.contains_key(&spec.name)
            || !plain_name(&spec.name)
            || Prim::from_name(&spec.name).is_some()
            || BufferOp::from_name(&spec.name).is_some()
            || spec.capability.is_empty()
            || spec.capability.len() > 128
            || spec.signature.inputs.len() > 64
            || spec.signature.outputs.len() > 64
            || spec
                .signature
                .inputs
                .iter()
                .chain(&spec.signature.outputs)
                .any(|ty| *ty == Type::BufI64)
        {
            return Err(Code::HostFailure);
        }
        if self.hosts.len() >= self.limits.host_operations {
            return Err(Code::CompileLimit);
        }
        self.host_names.insert(spec.name.clone(), self.hosts.len());
        self.hosts.push(HostWord {
            spec,
            cost: Box::new(cost),
            callback: Box::new(callback),
        });
        Ok(())
    }

    pub fn set_capability(&mut self, capability: &str, granted: bool) -> Result<(), Code> {
        if !self
            .hosts
            .iter()
            .any(|entry| entry.spec.capability == capability)
        {
            return Err(Code::CapabilityDenied);
        }
        if granted {
            self.capabilities.insert(capability.to_owned());
        } else {
            self.capabilities.remove(capability);
        }
        Ok(())
    }

    pub fn describe_word(&self, name: &str) -> Option<&WordInfo> {
        let index = self.names.get(name)?;
        self.word_version(*index)
    }

    pub fn word_version(&self, id: WordVersionId) -> Option<&WordInfo> {
        self.versions.get(id).map(|word| &word.info)
    }

    pub fn word_source(&self, id: WordVersionId) -> Option<&str> {
        self.versions.get(id).map(|word| word.source.as_str())
    }

    /// Returns the dictionary's checked source graph, excluding live state.
    pub fn snapshot(&self) -> Result<Vec<u8>, SnapshotError> {
        if self
            .versions
            .iter()
            .any(|word| !word.info.capabilities.is_empty())
        {
            return Err(SnapshotError::VerificationFailed);
        }
        let words = self
            .versions
            .iter()
            .map(|word| SnapshotWord {
                id: word.info.version,
                name: word.info.name.clone(),
                signature: word.info.signature.clone(),
                dependencies: word.info.dependencies.clone(),
                source: word.source.clone(),
            })
            .collect();
        snapshot::encode(
            &SnapshotData {
                words,
                latest: self.names.clone(),
            },
            self.limits,
        )
    }

    /// Builds a fresh dictionary by verifying each historical definition in order.
    pub fn restore(
        bytes: &[u8],
        expected_hash: Option<&str>,
        limits: Limits,
    ) -> Result<Self, SnapshotError> {
        let data = snapshot::decode(bytes, expected_hash, limits)?;
        let mut session = Self::new(limits);
        for expected in data.words {
            let module = session
                .compile(&expected.source, &[])
                .map_err(|_| SnapshotError::VerificationFailed)?;
            let [definition] = module.definitions.as_slice() else {
                return Err(SnapshotError::VerificationFailed);
            };
            let info = &definition.info;
            if module.entry.steps.len() != 1
                || !matches!(module.entry.steps[0].op, Op::Return)
                || info.name != expected.name
                || info.version != expected.id
                || info.signature != expected.signature
                || info.dependencies != expected.dependencies
                || definition.source != expected.source
            {
                return Err(SnapshotError::VerificationFailed);
            }
            session
                .publish(module)
                .map_err(|_| SnapshotError::VerificationFailed)?;
        }
        if session.names != data.latest {
            return Err(SnapshotError::VerificationFailed);
        }
        Ok(session)
    }

    pub fn list_words(&self) -> impl Iterator<Item = &WordInfo> {
        self.names.values().filter_map(|id| self.word_version(*id))
    }

    pub fn scalar_program(&self, module: &PublishedModule) -> Result<ScalarProgram, Code> {
        self.project(module, false)
    }

    pub fn wasm_program(&self, module: &PublishedModule) -> Result<ScalarProgram, Code> {
        self.project(module, true)
    }

    fn project(&self, module: &PublishedModule, buffers: bool) -> Result<ScalarProgram, Code> {
        if !Arc::ptr_eq(&self.identity, &module.identity)
            || module.host_revision != self.hosts.len()
        {
            return Err(Code::ContextMismatch);
        }
        if module.inputs.contains(&Type::BufI64) || module.outputs.contains(&Type::BufI64) {
            return Err(Code::BackendUnsupported);
        }
        let mut ids = BTreeMap::new();
        let mut pending: Vec<_> = module.entry.dependencies.iter().copied().collect();
        let mut index = 0;
        while let Some(&id) = pending.get(index) {
            index += 1;
            if ids.contains_key(&id) {
                continue;
            }
            let word = self.versions.get(id).ok_or(Code::ContextMismatch)?;
            if !buffers
                && (word.info.signature.inputs.contains(&Type::BufI64)
                    || word.info.signature.outputs.contains(&Type::BufI64))
            {
                return Err(Code::BackendUnsupported);
            }
            ids.insert(id, ids.len() + 1);
            pending.extend(word.body.dependencies.iter().copied());
        }
        let mut versions: Vec<_> = ids.iter().collect();
        versions.sort_unstable_by_key(|(_, index)| **index);
        let mut bodies = vec![project_body(
            &module.entry,
            None,
            &ids,
            &module.inputs,
            &module.outputs,
            buffers,
        )?];
        for (&id, _) in versions {
            let word = &self.versions[id];
            bodies.push(project_body(
                &word.body,
                Some(id),
                &ids,
                &word.info.signature.inputs,
                &word.info.signature.outputs,
                buffers,
            )?);
        }
        Ok(ScalarProgram::new(
            bodies,
            module.inputs.clone(),
            module.outputs.clone(),
        ))
    }

    pub fn compile(&self, source: &str, inputs: &[Type]) -> Result<VerifiedModule, Diagnostic> {
        let mut compiler = Compiler::new(self, source, inputs);
        let entry = compiler.module()?;
        Ok(VerifiedModule {
            identity: Arc::clone(&self.identity),
            revision: self.versions.len(),
            host_revision: self.hosts.len(),
            inputs: inputs.to_vec(),
            outputs: compiler.stack,
            entry,
            definitions: compiler.definitions,
            names: compiler.names,
        })
    }

    pub fn check(&self, source: &str) -> Check {
        let input: Vec<_> = self.stack.iter().map(|value| value.ty()).collect();
        let mut compiler = Compiler::new(self, source, &input);
        let diagnostic = compiler.module().err();
        let state = match diagnostic.as_ref().map(|error| error.code) {
            None => CheckState::Verified,
            Some(Code::Incomplete) => CheckState::Incomplete,
            Some(_) => CheckState::Invalid,
        };
        Check {
            state,
            diagnostic,
            applicable: compiler.suggestions(),
            stack: compiler.stack,
            obligations: compiler.obligations,
            dictionary_revision: self.versions.len(),
            session_id: self.id(),
            host_revision: self.hosts.len(),
        }
    }

    pub fn publish(&mut self, module: VerifiedModule) -> Result<PublishedModule, Diagnostic> {
        if !Arc::ptr_eq(&self.identity, &module.identity)
            || module.revision != self.versions.len()
            || module.host_revision != self.hosts.len()
        {
            return Err(Diagnostic::new(
                Code::ContextMismatch,
                Span::default(),
                "verified module belongs to another session or dictionary revision",
            ));
        }
        self.versions
            .try_reserve(module.definitions.len())
            .map_err(|_| {
                Diagnostic::new(
                    Code::EngineResourceLimit,
                    Span::default(),
                    "dictionary allocation failed",
                )
            })?;
        self.dictionary_operations += module
            .definitions
            .iter()
            .map(|word| word.body.steps.len())
            .sum::<usize>();
        self.dictionary_source_bytes += module
            .definitions
            .iter()
            .map(|word| word.source.len())
            .sum::<usize>();
        self.versions.extend(module.definitions);
        self.names.extend(module.names);
        Ok(PublishedModule {
            identity: module.identity,
            host_revision: module.host_revision,
            inputs: module.inputs,
            outputs: module.outputs,
            entry: module.entry,
        })
    }

    pub fn run(
        &mut self,
        module: &PublishedModule,
        inputs: &[Value],
    ) -> Result<Report, RuntimeError> {
        self.run_inner::<false>(module, inputs, &mut TraceLog::default())
    }

    pub fn run_traced(&mut self, module: &PublishedModule, inputs: &[Value]) -> TraceReport {
        let mut trace = TraceLog::default();
        let result = self.run_inner::<true>(module, inputs, &mut trace);
        TraceReport {
            result,
            events: trace.events,
            truncated: trace.truncated,
        }
    }

    fn run_inner<const TRACING: bool>(
        &mut self,
        module: &PublishedModule,
        inputs: &[Value],
        trace: &mut TraceLog,
    ) -> Result<Report, RuntimeError> {
        let mut execution = Execution::new(
            self.limits,
            &mut self.arena,
            &self.hosts,
            &self.capabilities,
        );
        if !Arc::ptr_eq(&self.identity, &module.identity)
            || module.host_revision != self.hosts.len()
        {
            return Err(execution.failure(Code::ContextMismatch, Location::default()));
        }
        if !inputs
            .iter()
            .map(|value| value.ty())
            .eq(module.inputs.iter().copied())
        {
            return Err(execution.failure(Code::TypeMismatch, Location::default()));
        }
        if let Err((code, location)) =
            execution.run::<TRACING>(&module.entry, &self.versions, inputs, trace)
        {
            return Err(execution.failure(code, location));
        }
        Ok(execution.report())
    }

    pub fn eval(&mut self, source: &str) -> Result<Report, Error> {
        let types: Vec<_> = self.stack.iter().map(|value| value.ty()).collect();
        let module = self.compile(source, &types).map_err(Error::Compile)?;
        let published = self.publish(module).map_err(Error::Compile)?;
        let inputs = std::mem::take(&mut self.stack);
        let report = self.run(&published, &inputs).map_err(Error::Runtime)?;
        self.stack.clone_from(&report.stack);
        Ok(report)
    }

    pub fn eval_traced(&mut self, source: &str) -> Result<TraceReport, Diagnostic> {
        let types: Vec<_> = self.stack.iter().map(|value| value.ty()).collect();
        let module = self.compile(source, &types)?;
        let published = self.publish(module)?;
        let inputs = std::mem::take(&mut self.stack);
        let report = self.run_traced(&published, &inputs);
        if let Ok(result) = &report.result {
            self.stack.clone_from(&result.stack);
        }
        Ok(report)
    }
}

struct Compiler<'a> {
    session: &'a Session,
    source: &'a str,
    source_id: u64,
    tokens: std::vec::IntoIter<Token<'a>>,
    lex_error: Option<Diagnostic>,
    end: Span,
    definitions: Vec<Word>,
    names: BTreeMap<String, WordVersionId>,
    stack: Vec<Type>,
    obligations: Vec<String>,
    operations: usize,
    work: usize,
    depth: usize,
    current: Option<(WordVersionId, Signature)>,
    dictionary_operations: usize,
    dictionary_source_bytes: usize,
}

impl<'a> Compiler<'a> {
    fn new(session: &'a Session, source: &'a str, inputs: &[Type]) -> Self {
        let end = Span::new(source.len(), source.len());
        let (tokens, lex_error) = if inputs.len() > session.limits.type_stack {
            (
                Vec::new(),
                Some(Diagnostic::new(
                    Code::CompileLimit,
                    end,
                    "input type-stack limit exceeded",
                )),
            )
        } else {
            lex(source, &session.limits)
        };
        Self {
            session,
            source,
            source_id: if source.len() <= session.limits.source_bytes {
                source_identity(source)
            } else {
                0
            },
            tokens: tokens.into_iter(),
            lex_error,
            end,
            definitions: Vec::new(),
            names: BTreeMap::new(),
            stack: inputs
                .iter()
                .take(session.limits.type_stack)
                .copied()
                .collect(),
            obligations: Vec::new(),
            operations: 0,
            work: 0,
            depth: 0,
            current: None,
            dictionary_operations: session.dictionary_operations,
            dictionary_source_bytes: session.dictionary_source_bytes,
        }
    }

    fn module(&mut self) -> Result<Body, Diagnostic> {
        let mut body = Body {
            source_id: self.source_id,
            ..Body::default()
        };
        while let Some(token) = self.tokens.next() {
            if token.text == ":" {
                self.definition(token.span)?;
            } else {
                self.statement(&mut body, &token)?;
            }
        }
        if let Some(error) = self.lex_error.take() {
            return Err(error);
        }
        self.emit(&mut body, Op::Return, self.end)?;
        body.split();
        Ok(body)
    }

    fn next(&mut self, expected: &str) -> Result<Token<'a>, Diagnostic> {
        self.tokens.next().ok_or_else(|| {
            self.lex_error.take().unwrap_or_else(|| {
                Diagnostic::new(Code::Incomplete, self.end, format!("expected {expected}"))
            })
        })
    }

    fn parenthesized(&mut self) -> Result<Token<'a>, Diagnostic> {
        let raw = self.next("parenthesized text")?;
        let end = self.next(")")?;
        debug_assert_eq!(end.text, ")");
        Ok(raw)
    }

    fn definition(&mut self, opening: Span) -> Result<(), Diagnostic> {
        let limits = self.session.limits;
        if self.definitions.len() == limits.definitions
            || self
                .session
                .versions
                .len()
                .saturating_add(self.definitions.len())
                >= limits.dictionary_versions
        {
            return Err(Diagnostic::new(
                Code::CompileLimit,
                opening,
                "dictionary version limit exceeded",
            ));
        }
        self.obligations
            .push("finish the word definition with ;".to_owned());
        let name = self.next("a word name")?;
        if !plain_name(name.text) {
            return Err(Diagnostic::new(
                Code::ParseError,
                name.span,
                "invalid definition name",
            ));
        }
        let signature = self.next("a stack signature")?;
        if signature.text != "(" {
            return Err(Diagnostic::new(
                Code::MissingSignature,
                signature.span,
                "definition requires a checked stack signature",
            ));
        }
        let raw = self.parenthesized()?;
        let signature = parse_signature(&raw)?;
        let version = self.session.versions.len() + self.definitions.len();
        self.current = Some((version, signature.clone()));
        if signature.inputs.len() > limits.type_stack || signature.outputs.len() > limits.type_stack
        {
            return Err(Diagnostic::new(
                Code::CompileLimit,
                raw.span,
                "signature exceeds abstract stack limit",
            ));
        }
        let previous_stack = std::mem::replace(&mut self.stack, signature.inputs.clone());
        let mut body = Body {
            source_id: self.source_id,
            ..Body::default()
        };
        let end = loop {
            let token = self.next(";")?;
            if token.text == ";" {
                break token.span;
            }
            self.statement(&mut body, &token)?;
        };
        if self.stack != signature.outputs {
            return Err(Diagnostic {
                code: Code::SignatureMismatch,
                span: end,
                message: "word exits with a different stack from its signature".to_owned(),
                expected: signature.outputs,
                actual: self.stack.clone(),
            });
        }
        self.stack = previous_stack;
        self.current = None;
        self.emit(&mut body, Op::Return, end)?;
        body.split();
        self.dictionary_operations = self
            .dictionary_operations
            .checked_add(body.steps.len())
            .filter(|count| *count <= limits.dictionary_operations)
            .ok_or_else(|| {
                Diagnostic::new(
                    Code::CompileLimit,
                    opening,
                    "retained dictionary operation limit exceeded",
                )
            })?;
        let source = &self.source[opening.start..end.end];
        self.dictionary_source_bytes = self
            .dictionary_source_bytes
            .checked_add(source.len())
            .filter(|count| *count <= limits.dictionary_source_bytes)
            .ok_or_else(|| {
                Diagnostic::new(
                    Code::CompileLimit,
                    opening,
                    "retained dictionary source limit exceeded",
                )
            })?;
        body.source_id = source_identity(source);
        for step in &mut body.steps {
            step.span.start -= opening.start;
            step.span.end -= opening.start;
        }
        let info = WordInfo {
            name: name.text.to_owned(),
            version,
            signature,
            dependencies: body.dependencies.iter().copied().collect(),
            capabilities: body.capabilities.iter().cloned().collect(),
        };
        self.names.insert(info.name.clone(), version);
        self.definitions.push(Word {
            info,
            body,
            source: source.to_owned(),
        });
        self.obligations.pop();
        Ok(())
    }

    fn resolve(&self, name: &str) -> Option<&WordInfo> {
        let id = *self
            .names
            .get(name)
            .or_else(|| self.session.names.get(name))?;
        if let Some(offset) = id.checked_sub(self.session.versions.len()) {
            self.definitions.get(offset).map(|word| &word.info)
        } else {
            self.session.word_version(id)
        }
    }

    fn statement(&mut self, body: &mut Body, token: &Token<'_>) -> Result<(), Diagnostic> {
        if token.text == "(" {
            self.parenthesized()?;
            return Ok(());
        }
        self.operation_budget(token.span)?;
        let limit = self.session.limits.type_stack;
        let op = match token.text {
            "true" | "false" => {
                check_depth(self.stack.len(), 1, limit, token.span)?;
                self.stack.push(Type::Bool);
                Op::Push(Value::Bool(token.text == "true"))
            }
            text if numeric(text) => {
                let integer = text.parse().map_err(|_| {
                    Diagnostic::new(
                        Code::IntegerOverflow,
                        token.span,
                        "literal is outside signed i64",
                    )
                })?;
                check_depth(self.stack.len(), 1, limit, token.span)?;
                self.stack.push(Type::I64);
                Op::Push(Value::I64(integer))
            }
            "if" => return self.control(body, token.span, Self::branch),
            "begin" => return self.control(body, token.span, Self::cycle),
            "recurse" => {
                let Some((id, signature)) = self.current.clone() else {
                    return Err(Diagnostic::new(
                        Code::ParseError,
                        token.span,
                        "recurse requires a current definition",
                    ));
                };
                self.consume_work(signature.inputs.len() + signature.outputs.len(), token.span)?;
                apply(&mut self.stack, &signature, limit, token.span)?;
                Op::Call(id)
            }
            "else" | "then" | "while" | "repeat" => {
                return Err(Diagnostic::new(
                    Code::ParseError,
                    token.span,
                    "unexpected control delimiter",
                ));
            }
            ")" | ":" | ";" => {
                return Err(Diagnostic::new(
                    Code::ParseError,
                    token.span,
                    "unexpected delimiter",
                ));
            }
            name => {
                if let Some(info) = self.resolve(name) {
                    let version = info.version;
                    let signature = info.signature.clone();
                    for capability in &info.capabilities {
                        self.require_capability(capability, token.span)?;
                    }
                    body.capabilities.extend(info.capabilities.iter().cloned());
                    self.consume_work(
                        signature.inputs.len() + signature.outputs.len(),
                        token.span,
                    )?;
                    apply(&mut self.stack, &signature, limit, token.span)?;
                    Op::Call(version)
                } else if let Some(prim) = Prim::from_name(name) {
                    check_depth(self.stack.len(), prim.growth(), limit, token.span)?;
                    prim.check(&mut self.stack).map_err(|error| Diagnostic {
                        code: error.code,
                        span: token.span,
                        message: format!("invalid stack inputs for {name}"),
                        expected: error.expected,
                        actual: error.actual,
                    })?;
                    Op::Primitive(prim)
                } else if let Some(operation) = BufferOp::from_name(name) {
                    let (inputs, outputs) = operation.signature();
                    apply_types(&mut self.stack, inputs, outputs, limit, token.span)?;
                    Op::Buffer(operation)
                } else if let Some(&index) = self.session.host_names.get(name) {
                    let spec = &self.session.hosts[index].spec;
                    self.require_capability(&spec.capability, token.span)?;
                    body.capabilities.insert(spec.capability.clone());
                    apply(&mut self.stack, &spec.signature, limit, token.span)?;
                    Op::Host(index)
                } else {
                    return Err(Diagnostic::new(
                        Code::UnknownWord,
                        token.span,
                        "unknown word",
                    ));
                }
            }
        };
        self.emit(body, op, token.span)
    }

    fn operation_budget(&self, span: Span) -> Result<(), Diagnostic> {
        let limits = self.session.limits;
        if self.operations >= limits.operations {
            Err(Diagnostic::new(
                Code::CompileLimit,
                span,
                "operation limit exceeded",
            ))
        } else {
            Ok(())
        }
    }

    fn require_capability(&self, capability: &str, span: Span) -> Result<(), Diagnostic> {
        if self.session.capabilities.contains(capability) {
            Ok(())
        } else {
            Err(Diagnostic::new(
                Code::CapabilityDenied,
                span,
                "host capability is unavailable",
            ))
        }
    }

    fn emit(&mut self, body: &mut Body, op: Op, span: Span) -> Result<(), Diagnostic> {
        self.operation_budget(span)?;
        self.consume_work(1, span)?;
        self.operations += 1;
        body.emit(op, span);
        Ok(())
    }

    fn consume_work(&mut self, amount: usize, span: Span) -> Result<(), Diagnostic> {
        self.work = self
            .work
            .checked_add(amount)
            .filter(|work| *work <= self.session.limits.compile_work)
            .ok_or_else(|| {
                Diagnostic::new(Code::CompileLimit, span, "verification work limit exceeded")
            })?;
        Ok(())
    }

    fn control(
        &mut self,
        body: &mut Body,
        span: Span,
        parse: fn(&mut Self, &mut Body, Span) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        if self.depth >= self.session.limits.nesting {
            return Err(Diagnostic::new(
                Code::CompileLimit,
                span,
                "control nesting limit exceeded",
            ));
        }
        self.depth += 1;
        let result = parse(self, body, span);
        self.depth -= 1;
        result
    }

    fn sequence(&mut self, body: &mut Body, stop: &[&str]) -> Result<Token<'a>, Diagnostic> {
        loop {
            let token = self.next(stop[0])?;
            if stop.contains(&token.text) {
                return Ok(token);
            }
            self.statement(body, &token)?;
        }
    }

    fn condition(&mut self, span: Span) -> Result<(), Diagnostic> {
        if self.stack.last() == Some(&Type::Bool) {
            self.stack.pop();
            return Ok(());
        }
        Err(Diagnostic {
            code: if self.stack.is_empty() {
                Code::StackUnderflow
            } else {
                Code::TypeMismatch
            },
            span,
            message: "control condition requires bool".to_owned(),
            expected: vec![Type::Bool],
            actual: self.stack.last().copied().into_iter().collect(),
        })
    }

    fn edge(&mut self, body: &mut Body, op: Op, span: Span) -> Result<usize, Diagnostic> {
        let index = body.steps.len();
        self.emit(body, op, span)?;
        body.split();
        Ok(index)
    }

    fn branch(&mut self, body: &mut Body, span: Span) -> Result<(), Diagnostic> {
        self.condition(span)?;
        self.consume_work(self.stack.len(), span)?;
        let inputs = self.stack.clone();
        let branch = self.edge(body, Op::BranchFalse(0), span)?;
        self.obligations
            .push("branch exits must have the same stack shape at then".to_owned());
        let terminator = self.sequence(body, &["then", "else"])?;
        if terminator.text == "else" {
            let exit = self.edge(body, Op::Jump(0), terminator.span)?;
            body.steps[branch].op = Op::BranchFalse(body.steps.len());
            let left = std::mem::replace(&mut self.stack, inputs);
            let end = self.sequence(body, &["then"])?;
            self.require_stack(left, Code::BranchMismatch, end.span)?;
            body.split();
            body.steps[exit].op = Op::Jump(body.steps.len());
            body.controls.push(ScalarControl::If {
                condition: branch,
                else_edge: Some(exit),
                join: body.steps.len(),
            });
        } else {
            self.require_stack(inputs, Code::BranchMismatch, terminator.span)?;
            body.split();
            body.steps[branch].op = Op::BranchFalse(body.steps.len());
            body.controls.push(ScalarControl::If {
                condition: branch,
                else_edge: None,
                join: body.steps.len(),
            });
        }
        self.obligations.pop();
        Ok(())
    }

    fn cycle(&mut self, body: &mut Body, span: Span) -> Result<(), Diagnostic> {
        self.consume_work(self.stack.len(), span)?;
        let header = self.stack.clone();
        body.split();
        let start = body.steps.len();
        self.obligations
            .push("loop predicate must leave bool before while".to_owned());
        let predicate = self.sequence(body, &["while"])?;
        self.condition(predicate.span)?;
        self.consume_work(self.stack.len(), predicate.span)?;
        let outputs = self.stack.clone();
        let exit = self.edge(body, Op::BranchFalse(0), predicate.span)?;
        self.obligations.pop();
        self.obligations
            .push("loop body must restore the begin stack at repeat".to_owned());
        let end = self.sequence(body, &["repeat"])?;
        self.require_stack(header, Code::LoopMismatch, end.span)?;
        let back_edge = self.edge(body, Op::Jump(start), end.span)?;
        body.steps[exit].op = Op::BranchFalse(body.steps.len());
        body.controls.push(ScalarControl::Loop {
            header: start,
            predicate: exit,
            back_edge,
            exit: body.steps.len(),
        });
        self.stack = outputs;
        self.obligations.pop();
        Ok(())
    }

    fn require_stack(
        &mut self,
        expected: Vec<Type>,
        code: Code,
        span: Span,
    ) -> Result<(), Diagnostic> {
        self.consume_work(expected.len().min(self.stack.len()), span)?;
        if self.stack == expected {
            return Ok(());
        }
        Err(Diagnostic {
            code,
            span,
            message: "control paths leave different stack shapes".to_owned(),
            expected,
            actual: self.stack.clone(),
        })
    }

    fn suggestions(&self) -> Vec<Candidate> {
        const MAX: usize = 64;
        let mut choices: Vec<_> = self
            .names
            .keys()
            .chain(
                self.session
                    .names
                    .keys()
                    .filter(|name| !self.names.contains_key(*name)),
            )
            .filter_map(|name| {
                let info = self.resolve(name)?;
                (self.stack.ends_with(&info.signature.inputs)
                    && info
                        .capabilities
                        .iter()
                        .all(|capability| self.session.capabilities.contains(capability)))
                .then(|| Candidate {
                    name: name.to_owned(),
                    version: Some(info.version),
                    signature: info.signature.clone(),
                })
            })
            .take(MAX)
            .collect();
        for &name in Prim::names() {
            if choices.len() == MAX || self.resolve(name).is_some() {
                continue;
            }
            let prim = Prim::from_name(name).expect("catalog contains only primitives");
            for count in 0..=self.stack.len().min(3) {
                let input = &self.stack[self.stack.len() - count..];
                let mut output = input.to_vec();
                if prim.check(&mut output).is_ok() {
                    choices.push(Candidate {
                        name: name.to_owned(),
                        version: None,
                        signature: Signature {
                            inputs: input.to_vec(),
                            outputs: output,
                        },
                    });
                    break;
                }
            }
        }
        let buffered = BufferOp::names().iter().filter_map(|&name| {
            let (inputs, outputs) = BufferOp::from_name(name)?.signature();
            Some((name, inputs, outputs))
        });
        let hosted = self
            .session
            .host_schema()
            .filter(|spec| self.session.capabilities.contains(&spec.capability))
            .map(|spec| {
                (
                    spec.name.as_str(),
                    spec.signature.inputs.as_slice(),
                    spec.signature.outputs.as_slice(),
                )
            });
        for (name, inputs, outputs) in buffered.chain(hosted) {
            if choices.len() == MAX {
                break;
            }
            if self.resolve(name).is_none() && self.stack.ends_with(inputs) {
                choices.push(Candidate {
                    name: name.to_owned(),
                    version: None,
                    signature: Signature {
                        inputs: inputs.to_vec(),
                        outputs: outputs.to_vec(),
                    },
                });
            }
        }
        choices
    }
}

fn numeric(token: &str) -> bool {
    let digits = token.strip_prefix('-').unwrap_or(token);
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

fn source_identity(source: &str) -> u64 {
    // A stable diagnostic label, never an authority for loading or execution.
    source.bytes().fold(0xcbf29ce484222325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    })
}

fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.bytes().all(|byte| {
            byte.is_ascii()
                && !byte.is_ascii_whitespace()
                && !matches!(byte, b':' | b';' | b'(' | b')' | b'\\')
        })
        && !numeric(name)
        && !matches!(
            name,
            "true"
                | "false"
                | "i64"
                | "bool"
                | "buf-i64"
                | "--"
                | "if"
                | "else"
                | "then"
                | "begin"
                | "while"
                | "repeat"
                | "recurse"
        )
}

fn parse_signature(raw: &Token<'_>) -> Result<Signature, Diagnostic> {
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    let mut separator = false;
    for descriptor in raw.text.split_ascii_whitespace() {
        let ty = match descriptor {
            "--" if !separator => {
                separator = true;
                continue;
            }
            "i64" => Type::I64,
            "bool" => Type::Bool,
            "buf-i64" => Type::BufI64,
            _ => {
                return Err(Diagnostic::new(
                    Code::ParseError,
                    raw.span,
                    "unknown type or repeated -- in signature",
                ));
            }
        };
        if inputs.len() + outputs.len() == 256 {
            return Err(Diagnostic::new(
                Code::CompileLimit,
                raw.span,
                "signature type count exceeded",
            ));
        }
        if separator {
            outputs.push(ty);
        } else {
            inputs.push(ty);
        }
    }
    if !separator {
        return Err(Diagnostic::new(
            Code::ParseError,
            raw.span,
            "signature requires --",
        ));
    }
    Ok(Signature { inputs, outputs })
}

fn check_depth(base: usize, used: usize, limit: usize, span: Span) -> Result<(), Diagnostic> {
    if base.checked_add(used).is_none_or(|depth| depth > limit) {
        Err(Diagnostic::new(
            Code::CompileLimit,
            span,
            "abstract stack limit exceeded",
        ))
    } else {
        Ok(())
    }
}

fn apply(
    stack: &mut Vec<Type>,
    signature: &Signature,
    limit: usize,
    span: Span,
) -> Result<(), Diagnostic> {
    apply_types(stack, &signature.inputs, &signature.outputs, limit, span)
}

fn apply_types(
    stack: &mut Vec<Type>,
    inputs: &[Type],
    outputs: &[Type],
    limit: usize,
    span: Span,
) -> Result<(), Diagnostic> {
    let base = stack.len().checked_sub(inputs.len());
    if let Some(base) = base
        && stack[base..] == *inputs
    {
        check_depth(base, outputs.len(), limit, span)?;
        stack.truncate(base);
        stack.extend_from_slice(outputs);
        return Ok(());
    }
    Err(Diagnostic {
        code: if base.is_some() {
            Code::TypeMismatch
        } else {
            Code::StackUnderflow
        },
        span,
        message: "invalid stack inputs for a word call".to_owned(),
        expected: inputs.to_vec(),
        actual: stack[base.unwrap_or(0)..].to_vec(),
    })
}

#[derive(Clone, Copy, Default)]
struct Location {
    span: Span,
    word_version: Option<WordVersionId>,
    source_id: u64,
}

struct Frame<'a> {
    body: &'a Body,
    version: Option<WordVersionId>,
    pc: usize,
}

#[derive(Default)]
struct TraceLog {
    events: Vec<TraceEvent>,
    truncated: bool,
}

struct Execution<'a> {
    arena: &'a mut Arena,
    hosts: &'a [HostWord],
    capabilities: &'a BTreeSet<String>,
    limits: Limits,
    fuel: u64,
    stack: Vec<Value>,
    output: String,
    host_calls: u64,
    replayable: bool,
}

impl<'a> Execution<'a> {
    fn new(
        limits: Limits,
        arena: &'a mut Arena,
        hosts: &'a [HostWord],
        capabilities: &'a BTreeSet<String>,
    ) -> Self {
        Self {
            arena,
            hosts,
            capabilities,
            limits,
            fuel: limits.fuel,
            stack: Vec::new(),
            output: String::new(),
            host_calls: 0,
            replayable: true,
        }
    }

    fn effects(&self) -> Effects {
        Effects {
            live_objects: self.arena.live_objects(),
            live_bytes: self.arena.live_bytes(),
            host_calls: self.host_calls,
            replayable: self.replayable,
        }
    }

    fn report(self) -> Report {
        let effects = self.effects();
        Report {
            stack: self.stack,
            output: self.output,
            fuel_used: self.limits.fuel - self.fuel,
            fuel_remaining: self.fuel,
            engine: "reference",
            semantic_version: SEMANTIC_VERSION,
            fuel_model_version: FUEL_MODEL_VERSION,
            effects,
        }
    }

    fn failure(self, code: Code, location: Location) -> RuntimeError {
        let effects = self.effects();
        RuntimeError {
            code,
            span: location.span,
            source_id: location.source_id,
            word_version: location.word_version,
            output: self.output,
            fuel_used: self.limits.fuel - self.fuel,
            fuel_remaining: self.fuel,
            effects,
        }
    }

    fn reserve(&mut self, cost: u64) -> Result<(), Code> {
        self.fuel = self.fuel.checked_sub(cost).ok_or(Code::FuelExhausted)?;
        Ok(())
    }

    fn run<const TRACING: bool>(
        &mut self,
        entry: &Body,
        versions: &[Word],
        inputs: &[Value],
        trace: &mut TraceLog,
    ) -> Result<(), (Code, Location)> {
        let mut entering = true;
        let mut frames = vec![Frame {
            body: entry,
            version: None,
            pc: 0,
        }];
        while let Some(frame) = frames.last_mut() {
            let step = frame.body.steps[frame.pc];
            let location = Location {
                span: step.span,
                word_version: frame.version,
                source_id: frame.body.source_id,
            };
            frame.pc += 1;
            let at = |code| (code, location);
            if TRACING {
                if trace.events.len() < self.limits.trace_events
                    && trace.events.try_reserve(1).is_ok()
                {
                    trace.events.push(TraceEvent {
                        source_id: location.source_id,
                        span: location.span,
                        word_version: location.word_version,
                        reservation: step.charge as u64,
                        fuel_before: self.fuel,
                        operand_depth: if entering {
                            inputs.len()
                        } else {
                            self.stack.len()
                        },
                        call_depth: frames.len(),
                    });
                } else {
                    trace.truncated = true;
                }
            }
            self.reserve(step.charge as u64).map_err(at)?;
            if entering {
                entering = false;
                self.enter(inputs).map_err(at)?;
            }
            self.step(step.op, &mut frames, versions).map_err(at)?;
        }
        Ok(())
    }

    fn enter(&mut self, inputs: &[Value]) -> Result<(), Code> {
        if self.limits.call_frames == 0 {
            return Err(Code::CallDepthLimit);
        }
        self.grow(inputs.len())?;
        self.stack.extend_from_slice(inputs);
        Ok(())
    }

    fn grow(&mut self, additional: usize) -> Result<(), Code> {
        if self
            .stack
            .len()
            .checked_add(additional)
            .is_none_or(|size| size > self.limits.operand_stack)
        {
            return Err(Code::StackLimit);
        }
        self.stack
            .try_reserve(additional)
            .map_err(|_| Code::EngineResourceLimit)
    }

    fn step<'code>(
        &mut self,
        op: Op,
        frames: &mut Vec<Frame<'code>>,
        versions: &'code [Word],
    ) -> Result<(), Code> {
        match op {
            Op::Push(value) => {
                self.grow(1)?;
                self.stack.push(value);
            }
            Op::Primitive(prim) => prim.run(
                &mut self.stack,
                &mut self.output,
                self.limits.output_bytes,
                self.limits.operand_stack,
            )?,
            Op::Buffer(operation) => {
                operation.run(self.arena, &mut self.stack, &self.limits, &mut self.fuel)?
            }
            Op::Host(id) => self.host(id)?,
            Op::Call(id) => {
                if frames.len() >= self.limits.call_frames {
                    return Err(Code::CallDepthLimit);
                }
                frames
                    .try_reserve(1)
                    .map_err(|_| Code::EngineResourceLimit)?;
                frames.push(Frame {
                    body: &versions[id].body,
                    version: Some(id),
                    pc: 0,
                });
            }
            Op::BranchFalse(target) => match self.stack.pop() {
                Some(Value::Bool(true)) => {}
                Some(Value::Bool(false)) => {
                    frames.last_mut().ok_or(Code::EngineResourceLimit)?.pc = target
                }
                Some(_) => return Err(Code::TypeMismatch),
                None => return Err(Code::StackUnderflow),
            },
            Op::Jump(target) => frames.last_mut().ok_or(Code::EngineResourceLimit)?.pc = target,
            Op::Return => {
                frames.pop();
            }
        }
        Ok(())
    }

    fn host(&mut self, id: usize) -> Result<(), Code> {
        let word = &self.hosts[id];
        let signature = &word.spec.signature;
        let base = self
            .stack
            .len()
            .checked_sub(signature.inputs.len())
            .ok_or(Code::StackUnderflow)?;
        self.grow(
            signature
                .outputs
                .len()
                .saturating_sub(signature.inputs.len()),
        )?;
        let args = &self.stack[base..];
        if !args
            .iter()
            .map(|value| value.ty())
            .eq(signature.inputs.iter().copied())
        {
            return Err(Code::TypeMismatch);
        }
        if !self.capabilities.contains(&word.spec.capability) {
            return Err(Code::CapabilityDenied);
        }
        let cost = (word.cost)(args)?;
        if cost > word.spec.max_cost {
            return Err(Code::HostFailure);
        }
        self.fuel = self.fuel.checked_sub(cost).ok_or(Code::FuelExhausted)?;
        self.host_calls += 1;
        self.replayable &= word.spec.deterministic;
        let results = (word.callback)(args)?;
        if !results
            .iter()
            .map(|value| value.ty())
            .eq(signature.outputs.iter().copied())
        {
            return Err(Code::HostFailure);
        }
        self.stack.truncate(base);
        self.stack.extend(results);
        Ok(())
    }
}

fn project_body(
    body: &Body,
    version: Option<WordVersionId>,
    ids: &BTreeMap<WordVersionId, usize>,
    inputs: &[Type],
    outputs: &[Type],
    buffers: bool,
) -> Result<ScalarBody, Code> {
    let steps = body
        .steps
        .iter()
        .map(|step| {
            let op = match step.op {
                Op::Push(value) => ScalarOp::Push(value),
                Op::Primitive(prim) => ScalarOp::Primitive(prim),
                Op::Call(id) => ScalarOp::Call(*ids.get(&id).ok_or(Code::ContextMismatch)?),
                Op::BranchFalse(target) => ScalarOp::BranchFalse(target),
                Op::Jump(target) => ScalarOp::Jump(target),
                Op::Return => ScalarOp::Return,
                Op::Buffer(operation) if buffers => ScalarOp::Buffer(operation),
                Op::Buffer(_) | Op::Host(_) => return Err(Code::BackendUnsupported),
            };
            Ok(ScalarStep {
                op,
                span: step.span,
                charge: step.charge,
            })
        })
        .collect::<Result<_, _>>()?;
    Ok(ScalarBody {
        steps,
        version,
        source_id: body.source_id,
        controls: body.controls.clone(),
        inputs: inputs.to_vec(),
        outputs: outputs.to_vec(),
    })
}
