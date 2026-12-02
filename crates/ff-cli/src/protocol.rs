use std::io::{self, BufRead, Write};
use std::time::Instant;

use ff_core::{
    FUEL_MODEL_VERSION, Limits, SEMANTIC_VERSION, Session, Type, Value, WordInfo, WordVersionId,
    snapshot_hash,
};
use serde::{Deserialize, Serialize};

use crate::transport::{Line, bounded_json, read_line};

const PROTOCOL_VERSION: u32 = 1;
const MAX_REQUEST_BYTES: usize = (1 << 20) + 4096;
const MAX_RESULT_BYTES: usize = 4 << 20;
// The record contains the supplied source, the bounded reply, and small session metadata.
const MAX_RECORD_BYTES: usize = MAX_REQUEST_BYTES + MAX_RESULT_BYTES + (384 << 10);
const MAX_RETAINED_BYTES: usize = 16 << 20;
const MAX_RECORDS: usize = 64;
const MAX_WORDS_PER_PAGE: usize = 64;
const MAX_REPLAY_SNAPSHOT: usize = 256 << 10;
const MAX_REPLAY_BYTES: usize = MAX_REPLAY_SNAPSHOT + MAX_REQUEST_BYTES + (128 << 10);

#[derive(Deserialize)]
struct Request {
    version: u32,
    #[serde(flatten)]
    operation: Operation,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Operation {
    Check {
        source: String,
        #[serde(default)]
        record: bool,
        evaluator: Option<String>,
        parent_attempt_id: Option<usize>,
    },
    Run {
        source: String,
        #[serde(default)]
        record: bool,
        evaluator: Option<String>,
        parent_attempt_id: Option<usize>,
    },
    DescribeWord {
        name: Option<String>,
        word_version: Option<WordVersionId>,
    },
    ListWords {
        #[serde(default)]
        offset: usize,
        limit: Option<usize>,
    },
    Attempts {
        index: Option<usize>,
    },
    Trace {
        source: String,
    },
    Snapshot,
    Replay {
        source: String,
        snapshot: Option<String>,
        expected_hash: Option<String>,
        #[serde(default)]
        inputs: Vec<ReplayValue>,
    },
    ReplayAttempt {
        index: usize,
    },
}

#[derive(Deserialize)]
#[serde(
    tag = "type",
    content = "value",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
enum ReplayValue {
    I64(i64),
    Bool(bool),
}

impl From<ReplayValue> for Value {
    fn from(value: ReplayValue) -> Self {
        match value {
            ReplayValue::I64(value) => Value::I64(value),
            ReplayValue::Bool(value) => Value::Bool(value),
        }
    }
}

#[derive(Serialize)]
struct Payload<T> {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<T>,
}

impl<T> Payload<T> {
    fn new(ok: bool, data: T) -> Self {
        if ok {
            Self {
                ok,
                result: Some(data),
                error: None,
            }
        } else {
            Self {
                ok,
                result: None,
                error: Some(data),
            }
        }
    }
}

#[derive(Serialize)]
struct Envelope<T> {
    version: u32,
    #[serde(flatten)]
    payload: Payload<T>,
}

impl<T> Envelope<T> {
    fn new(ok: bool, data: T) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            payload: Payload::new(ok, data),
        }
    }
}

#[derive(Serialize)]
struct Problem {
    code: &'static str,
    message: &'static str,
}

#[derive(Serialize)]
struct Words<'a> {
    words: Vec<&'a WordInfo>,
    next_offset: Option<usize>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Check,
    Run,
}

#[derive(Serialize)]
struct AttemptContext<'a> {
    schema_version: u32,
    index: usize,
    operation: Action,
    source: &'a str,
    source_hash: String,
    dictionary_snapshot_hash: Option<String>,
    dependency_lock_hash: String,
    build_commit: Option<&'static str>,
    host_revision: usize,
    portable_replay: bool,
    parent_attempt_id: Option<usize>,
    evaluator: Option<&'a str>,
    session_id: u64,
    dictionary_revision_before: usize,
    visible_word_versions: Vec<WordVersionId>,
    input_types: Vec<Type>,
    semantic_version: u32,
    fuel_model_version: u32,
    limits: Limits,
    build: &'static str,
    platform: Platform,
    unavailable: Unavailable,
    #[serde(skip)]
    replay: Option<ReplayBundle>,
    #[serde(skip)]
    started_at: Instant,
}

#[derive(Serialize)]
struct Platform {
    os: &'static str,
    arch: &'static str,
}

#[derive(Serialize)]
struct Unavailable {
    dictionary_snapshot_hash: &'static str,
    model: &'static str,
    telemetry: &'static str,
    build_commit: &'static str,
    evaluator: Option<&'static str>,
}

#[derive(Serialize)]
struct Attempt<'a, T> {
    #[serde(flatten)]
    context: AttemptContext<'a>,
    dictionary_revision_after: usize,
    published_word_versions: std::ops::Range<usize>,
    telemetry: Telemetry,
    #[serde(flatten)]
    payload: &'a Payload<T>,
}

#[derive(Serialize)]
struct Telemetry {
    elapsed_ns: u64,
}

#[derive(Serialize)]
struct AttemptSummary {
    count: usize,
    retained_bytes: usize,
    count_limit: usize,
    byte_limit: usize,
}

struct Protocol {
    session: Session,
    records: Vec<StoredAttempt>,
    retained_bytes: usize,
}

struct ReplayBundle {
    source: String,
    snapshot: String,
    inputs: Vec<Value>,
}

impl ReplayBundle {
    fn retained_bytes(&self) -> usize {
        self.source.len() + self.snapshot.len() + std::mem::size_of_val(self.inputs.as_slice())
    }
}

struct StoredAttempt {
    record: Box<[u8]>,
    replay: Option<ReplayBundle>,
}

pub(crate) fn run(
    input: &mut impl BufRead,
    output: &mut impl Write,
    limits: Limits,
) -> io::Result<()> {
    let mut protocol = Protocol {
        session: Session::new(limits),
        records: Vec::new(),
        retained_bytes: 0,
    };
    let mut line = Vec::new();
    loop {
        match read_line(input, &mut line, MAX_REQUEST_BYTES)? {
            Line::Eof => return Ok(()),
            Line::Ready => protocol.handle(&line, output)?,
            Line::TooLong => problem(
                output,
                "RequestTooLarge",
                "JSON request exceeds the byte limit",
            )?,
        }
        output.flush()?;
    }
}

impl Protocol {
    fn handle(&mut self, line: &[u8], output: &mut impl Write) -> io::Result<()> {
        let Ok(request) = serde_json::from_slice::<Request>(line) else {
            return problem(
                output,
                "MalformedRequest",
                "expected a complete JSON protocol request",
            );
        };
        if request.version != PROTOCOL_VERSION {
            return problem(
                output,
                "UnsupportedProtocolVersion",
                "expected protocol version 1",
            );
        }
        match request.operation {
            Operation::Check {
                source,
                record,
                evaluator,
                parent_attempt_id,
            } => self.evaluate(
                Action::Check,
                &source,
                record,
                evaluator.as_deref(),
                parent_attempt_id,
                output,
            ),
            Operation::Run {
                source,
                record,
                evaluator,
                parent_attempt_id,
            } => self.evaluate(
                Action::Run,
                &source,
                record,
                evaluator.as_deref(),
                parent_attempt_id,
                output,
            ),
            Operation::DescribeWord { name, word_version } => {
                let word = match (name, word_version) {
                    (Some(name), None) => self.session.describe_word(&name),
                    (None, Some(version)) => self.session.word_version(version),
                    _ => {
                        return problem(
                            output,
                            "InvalidRequest",
                            "provide one word name or version",
                        );
                    }
                };
                if let Some(word) = word {
                    send(output, &Envelope::new(true, word))
                } else {
                    problem(
                        output,
                        "WordNotFound",
                        "the word is absent from this session",
                    )
                }
            }
            Operation::ListWords { offset, limit } => self.words(offset, limit, output),
            Operation::Attempts { index } => self.attempts(index, output),
            Operation::Trace { source } => match self.session.eval_traced(&source) {
                Ok(report) => send(output, &Envelope::new(true, report)),
                Err(error) => send(output, &Envelope::new(false, error)),
            },
            Operation::Snapshot => match self.session.snapshot() {
                Ok(bytes) => {
                    let hash = snapshot_hash(&bytes);
                    let snapshot = String::from_utf8(bytes).map_err(io::Error::other)?;
                    send(
                        output,
                        &Envelope::new(
                            true,
                            serde_json::json!({ "snapshot": snapshot, "sha256": hash }),
                        ),
                    )
                }
                Err(error) => send(output, &Envelope::new(false, error)),
            },
            Operation::Replay {
                source,
                snapshot,
                expected_hash,
                inputs,
            } => replay(
                self.session.limits(),
                &source,
                snapshot.as_deref(),
                expected_hash.as_deref(),
                inputs.into_iter().map(Value::from).collect(),
                output,
            ),
            Operation::ReplayAttempt { index } => {
                let Some(attempt) = self.records.get(index) else {
                    return problem(
                        output,
                        "AttemptNotFound",
                        "the recorded attempt does not exist",
                    );
                };
                let Some(bundle) = &attempt.replay else {
                    return problem(
                        output,
                        "ReplayUnavailable",
                        "the attempt did not retain a portable starting state",
                    );
                };
                replay(
                    self.session.limits(),
                    &bundle.source,
                    Some(&bundle.snapshot),
                    None,
                    bundle.inputs.clone(),
                    output,
                )
            }
        }
    }

    fn evaluate(
        &mut self,
        action: Action,
        source: &str,
        record: bool,
        evaluator: Option<&str>,
        parent_attempt_id: Option<usize>,
        output: &mut impl Write,
    ) -> io::Result<()> {
        if parent_attempt_id.is_some_and(|parent| !record || parent >= self.records.len()) {
            return problem(
                output,
                "InvalidRequest",
                "the parent must refer to a retained earlier attempt",
            );
        }
        if record
            && (self.records.len() == MAX_RECORDS
                || self.retained_bytes > MAX_RETAINED_BYTES - MAX_RECORD_BYTES - MAX_REPLAY_BYTES)
        {
            return problem(
                output,
                "AttemptLimit",
                "the recorded attempt would exceed retention limits",
            );
        }
        let context = record.then(|| {
            let snapshot = self.session.snapshot().ok();
            let dictionary_snapshot_hash = snapshot.as_ref().map(|bytes| snapshot_hash(bytes));
            let replay = snapshot.filter(|bytes| {
                matches!(action, Action::Run) && bytes.len() <= MAX_REPLAY_SNAPSHOT
                    && self.session.is_portable_replay_boundary()
                    && std::mem::size_of_val(self.session.stack()) <= 128 << 10
            }).and_then(|bytes| String::from_utf8(bytes).ok()).map(|snapshot| ReplayBundle {
                source: source.to_owned(), snapshot, inputs: self.session.stack().to_vec(),
            });
            AttemptContext {
            schema_version: 1,
            index: self.records.len(),
            operation: action,
            source,
            source_hash: snapshot_hash(source.as_bytes()),
            dictionary_snapshot_hash,
            dependency_lock_hash: snapshot_hash(include_bytes!(concat!(env!("OUT_DIR"), "/dependency-lock"))),
            build_commit: option_env!("FF_BUILD_COMMIT"),
            host_revision: self.session.host_revision(),
            portable_replay: replay.is_some(),
                parent_attempt_id,
            evaluator,
            session_id: self.session.id(),
            dictionary_revision_before: self.session.dictionary_revision(),
            visible_word_versions: self.session.list_words().map(|word| word.version).collect(),
            input_types: self
                .session
                .stack()
                .iter()
                .map(|value| value.ty())
                .collect(),
            semantic_version: SEMANTIC_VERSION,
            fuel_model_version: FUEL_MODEL_VERSION,
            limits: self.session.limits(),
            build: concat!(env!("CARGO_PKG_NAME"), "@", env!("CARGO_PKG_VERSION")),
            platform: Platform {
                os: std::env::consts::OS,
                arch: std::env::consts::ARCH,
            },
            unavailable: Unavailable {
                dictionary_snapshot_hash: "a null hash indicates that the dictionary could not be snapshotted",
                model: "no model runs inside this protocol",
                    telemetry: "phase timings and peak memory are unavailable",
                build_commit: "a null commit indicates FF_BUILD_COMMIT was not set when building",
                evaluator: evaluator
                    .is_none()
                    .then_some("no evaluator identity was supplied"),
            },
            replay,
                started_at: Instant::now(),
        }});
        match action {
            Action::Check => {
                let report = self.session.check(source);
                self.finish(output, context, Envelope::new(true, report))
            }
            Action::Run => match self.session.eval(source) {
                Ok(report) => self.finish(output, context, Envelope::new(true, report)),
                Err(error) => self.finish(output, context, Envelope::new(false, error)),
            },
        }
    }

    fn finish<T: Serialize>(
        &mut self,
        output: &mut impl Write,
        context: Option<AttemptContext<'_>>,
        reply: Envelope<T>,
    ) -> io::Result<()> {
        if let Some(bytes) = bounded_json(&reply, MAX_RESULT_BYTES)? {
            self.append(context, &reply.payload)?;
            send_bytes(output, &bytes)
        } else {
            let reply = too_large();
            self.append(context, &reply.payload)?;
            send(output, &reply)
        }
    }

    fn append<T: Serialize>(
        &mut self,
        context: Option<AttemptContext<'_>>,
        payload: &Payload<T>,
    ) -> io::Result<()> {
        let Some(mut context) = context else {
            return Ok(());
        };
        let replay = context.replay.take();
        let dictionary_revision_after = self.session.dictionary_revision();
        let record = Attempt {
            published_word_versions: context.dictionary_revision_before..dictionary_revision_after,
            telemetry: Telemetry {
                elapsed_ns: u64::try_from(context.started_at.elapsed().as_nanos())
                    .unwrap_or(u64::MAX),
            },
            context,
            dictionary_revision_after,
            payload,
        };
        let bytes = bounded_json(&record, MAX_RECORD_BYTES)?
            .ok_or_else(|| io::Error::other("attempt exceeded the reserved record size"))?;
        self.retained_bytes +=
            bytes.len() + replay.as_ref().map_or(0, ReplayBundle::retained_bytes);
        self.records.push(StoredAttempt {
            record: bytes.into_boxed_slice(),
            replay,
        });
        Ok(())
    }

    fn words(
        &self,
        offset: usize,
        requested: Option<usize>,
        output: &mut impl Write,
    ) -> io::Result<()> {
        let limit = requested.unwrap_or(MAX_WORDS_PER_PAGE);
        if limit == 0 || limit > MAX_WORDS_PER_PAGE {
            return problem(
                output,
                "InvalidRequest",
                "word page limit must be between 1 and 64",
            );
        }
        let mut words: Vec<_> = self
            .session
            .list_words()
            .skip(offset)
            .take(limit + 1)
            .collect();
        let next_offset = if words.len() > limit {
            words.pop();
            Some(offset + limit)
        } else {
            None
        };
        send(output, &Envelope::new(true, Words { words, next_offset }))
    }

    fn attempts(&self, index: Option<usize>, output: &mut impl Write) -> io::Result<()> {
        match index {
            None => send(
                output,
                &Envelope::new(
                    true,
                    AttemptSummary {
                        count: self.records.len(),
                        retained_bytes: self.retained_bytes,
                        count_limit: MAX_RECORDS,
                        byte_limit: MAX_RETAINED_BYTES,
                    },
                ),
            ),
            Some(index) => {
                let Some(record) = self.records.get(index) else {
                    return problem(
                        output,
                        "AttemptNotFound",
                        "the recorded attempt does not exist",
                    );
                };
                write!(
                    output,
                    "{{\"version\":{PROTOCOL_VERSION},\"ok\":true,\"result\":"
                )?;
                output.write_all(&record.record)?;
                output.write_all(b"}\n")
            }
        }
    }
}

fn replay(
    limits: Limits,
    source: &str,
    snapshot: Option<&str>,
    expected_hash: Option<&str>,
    inputs: Vec<Value>,
    output: &mut impl Write,
) -> io::Result<()> {
    if inputs.len() > limits.operand_stack || (snapshot.is_none() && expected_hash.is_some()) {
        return problem(
            output,
            "InvalidRequest",
            "replay inputs exceed the stack limit or a hash was provided without a snapshot",
        );
    }
    let mut session = match snapshot {
        Some(bytes) => match Session::restore(bytes.as_bytes(), expected_hash, limits) {
            Ok(session) => session,
            Err(error) => return send(output, &Envelope::new(false, error)),
        },
        None => Session::new(limits),
    };
    let types: Vec<Type> = inputs.iter().map(|value| value.ty()).collect();
    let verified = match session.compile(source, &types) {
        Ok(module) => module,
        Err(error) => return send(output, &Envelope::new(false, error)),
    };
    let published = match session.publish(verified) {
        Ok(module) => module,
        Err(error) => return send(output, &Envelope::new(false, error)),
    };
    let report = session.run_traced(&published, &inputs);
    send(output, &Envelope::new(true, report))
}

fn too_large() -> Envelope<Problem> {
    Envelope::new(
        false,
        Problem {
            code: "ResponseTooLarge",
            message: "response exceeds the byte limit",
        },
    )
}

fn problem(output: &mut impl Write, code: &'static str, message: &'static str) -> io::Result<()> {
    send(output, &Envelope::new(false, Problem { code, message }))
}

fn send(output: &mut impl Write, envelope: &impl Serialize) -> io::Result<()> {
    let bytes = match bounded_json(envelope, MAX_RESULT_BYTES)? {
        Some(bytes) => bytes,
        None => serde_json::to_vec(&too_large()).map_err(io::Error::other)?,
    };
    send_bytes(output, &bytes)
}

fn send_bytes(output: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    output.write_all(bytes)?;
    output.write_all(b"\n")
}
