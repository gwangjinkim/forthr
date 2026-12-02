#![forbid(unsafe_code)]

use std::env;
use std::ffi::OsString;
use std::io::{self, IsTerminal, Read, Write};
use std::process::ExitCode;

use ff_core::{Code, Diagnostic, Error, Limits, Report, RuntimeError, Span, Value, eval};
use serde::Serialize;

mod protocol;
mod repl;
mod standard;
mod transport;
mod worker;

const USAGE: &str = "Usage\n  forth eval [--json] [--fuel N] [SOURCE]\n  forth jit [--json] [--fuel N] [SOURCE]\n  forth protocol [--fuel N]\n  forth repl [--fuel N]\n  forth worker [--fuel N] [--timeout-ms N]\n  forth standard [--jit [--jit-stats]] [--memory SIZE] [--blocks FILE] [FILE ...]\n\nEval and jit read UTF-8 source from standard input when SOURCE is omitted.\nJit uses Cranelift for trusted programs and requires the jit feature.\nProtocol reads newline-delimited JSON requests with version 1.\nREPL commands are ,quit, ,words, ,reset, ,limits, and ,describe NAME.\nWorker reads one source submission from standard input and requires the wasm feature.\nStandard runs conventional Forth with native file access.";
const COMPILE_ERROR: u8 = 2;
const RUNTIME_ERROR: u8 = 3;
const ENGINE_ERROR: u8 = 4;
const CLI_ERROR: u8 = 64;

enum Command {
    Help,
    Eval {
        source: Option<String>,
        json: bool,
        limits: Limits,
        engine: Engine,
    },
    Protocol(Limits),
    Repl(Limits),
    Worker(Limits, u64),
    WorkerChild(Limits),
}

enum Engine {
    Reference,
    Jit,
}

#[derive(Serialize)]
struct EngineReply<T> {
    phase: &'static str,
    error: T,
}

#[derive(Serialize)]
#[serde(untagged)]
enum EvaluationError {
    Language(Error),
    EngineCompile(EngineReply<Diagnostic>),
    #[cfg(feature = "jit")]
    EngineRuntime(EngineReply<Box<RuntimeError>>),
}

impl EvaluationError {
    fn exit_code(&self) -> u8 {
        match self {
            Self::Language(Error::Compile(_)) => COMPILE_ERROR,
            Self::Language(Error::Runtime(_)) => RUNTIME_ERROR,
            _ => ENGINE_ERROR,
        }
    }

    fn engine_compile(code: Code, message: &'static str) -> Self {
        Self::EngineCompile(EngineReply {
            phase: "engine",
            error: Diagnostic::new(code, Span::default(), message),
        })
    }
}

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|argument| argument == "standard") {
        args.next();
        return standard::run(args);
    }
    let command = match parse_args(args) {
        Ok(command) => command,
        Err(error) => {
            let _ = writeln!(io::stderr(), "{error}\n\n{USAGE}");
            return ExitCode::from(CLI_ERROR);
        }
    };
    let result = execute(command, &mut io::stdout().lock(), &mut io::stderr().lock());
    match result {
        Ok(code) => code,
        Err(error) => {
            let _ = writeln!(io::stderr(), "{error}");
            ExitCode::from(CLI_ERROR)
        }
    }
}

fn parse_args(mut args: impl Iterator<Item = OsString>) -> Result<Command, &'static str> {
    let subcommand = args.next().and_then(|argument| argument.into_string().ok());
    let subcommand = match subcommand.as_deref() {
        Some("--help" | "-h") => return Ok(Command::Help),
        Some(name @ ("eval" | "jit" | "protocol" | "repl" | "worker" | "__worker")) => name,
        _ => return Err("expected eval, jit, protocol, repl, standard, or worker"),
    };

    let mut source = None;
    let mut json = false;
    let mut limits = Limits::default();
    let mut timeout_ms = worker::DEFAULT_TIMEOUT_MS;
    let mut options = true;
    let accepts_source = matches!(subcommand, "eval" | "jit");
    while let Some(argument) = args.next() {
        let argument = argument
            .into_string()
            .map_err(|_| "arguments must be valid UTF-8")?;
        if options {
            match argument.as_str() {
                "--help" | "-h" => return Ok(Command::Help),
                "--json" if accepts_source => {
                    json = true;
                    continue;
                }
                "--fuel" => {
                    limits.fuel = args
                        .next()
                        .and_then(|value| value.into_string().ok())
                        .and_then(|value| value.parse().ok())
                        .ok_or("--fuel requires an unsigned 64-bit integer")?;
                    continue;
                }
                "--timeout-ms" if subcommand == "worker" => {
                    timeout_ms = args
                        .next()
                        .and_then(|value| value.into_string().ok())
                        .and_then(|value| value.parse().ok())
                        .filter(|&value| value <= worker::MAX_TIMEOUT_MS)
                        .ok_or("--timeout-ms requires an integer between 0 and 60000")?;
                    continue;
                }
                "--" if accepts_source => {
                    options = false;
                    continue;
                }
                other if other.starts_with("--") => return Err("unknown option"),
                _ => {}
            }
        }
        if !accepts_source {
            return Err("this command reads its input from standard input");
        }
        if source.replace(argument).is_some() {
            return Err("expected one source argument");
        }
    }
    Ok(match subcommand {
        "eval" | "jit" => Command::Eval {
            source,
            json,
            limits,
            engine: if subcommand == "jit" {
                Engine::Jit
            } else {
                Engine::Reference
            },
        },
        "protocol" => Command::Protocol(limits),
        "worker" => Command::Worker(limits, timeout_ms),
        "__worker" => Command::WorkerChild(limits),
        _ => Command::Repl(limits),
    })
}

fn execute(
    command: Command,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> io::Result<ExitCode> {
    match command {
        Command::Eval {
            source,
            json,
            limits,
            engine,
        } => return execute_eval(source, json, limits, engine, stdout, stderr),
        Command::Protocol(limits) => protocol::run(&mut io::stdin().lock(), stdout, limits)?,
        Command::Repl(limits) => {
            let interactive = io::stdin().is_terminal() && io::stdout().is_terminal();
            repl::run(&mut io::stdin().lock(), stdout, stderr, limits, interactive)?;
        }
        Command::Worker(limits, timeout_ms) => {
            return worker::run(&mut io::stdin().lock(), stdout, limits, timeout_ms);
        }
        Command::WorkerChild(limits) => {
            return worker::child(&mut io::stdin().lock(), stdout, limits);
        }
        Command::Help => writeln!(stdout, "{USAGE}")?,
    }
    Ok(ExitCode::SUCCESS)
}

fn execute_eval(
    source: Option<String>,
    json: bool,
    limits: Limits,
    engine: Engine,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> io::Result<ExitCode> {
    let source = load_source(source, limits.source_bytes)?;
    let result = match engine {
        Engine::Reference => eval(&source, limits).map_err(EvaluationError::Language),
        Engine::Jit => evaluate_jit(&source, limits),
    };
    let code = result.as_ref().err().map_or(0, EvaluationError::exit_code);

    if json {
        match &result {
            Ok(report) => serde_json::to_writer(&mut *stdout, report),
            Err(error) => serde_json::to_writer(&mut *stdout, error),
        }
        .map_err(io::Error::other)?;
        writeln!(stdout)?;
    } else {
        match result {
            Ok(report) => display_report(stdout, &report)?,
            Err(EvaluationError::Language(Error::Compile(error))) => {
                display_compile_error(stderr, &source, &error)?;
            }
            Err(EvaluationError::Language(Error::Runtime(error))) => {
                stdout.write_all(error.output.as_bytes())?;
                stdout.flush()?;
                display_runtime_error(stderr, &source, &error)?;
            }
            Err(EvaluationError::EngineCompile(reply)) => {
                writeln!(stderr, "{:?} - {}", reply.error.code, reply.error.message)?;
            }
            #[cfg(feature = "jit")]
            Err(EvaluationError::EngineRuntime(reply)) => {
                display_runtime_error(stderr, &source, &reply.error)?;
            }
        }
    }
    stdout.flush()?;
    Ok(ExitCode::from(code))
}

#[cfg(not(feature = "jit"))]
fn evaluate_jit(_: &str, _: Limits) -> Result<Report, EvaluationError> {
    Err(EvaluationError::engine_compile(
        Code::BackendUnavailable,
        "this executable was built without the jit feature",
    ))
}

#[cfg(feature = "jit")]
fn evaluate_jit(source: &str, limits: Limits) -> Result<Report, EvaluationError> {
    let mut session = ff_core::Session::new(limits);
    let module = session
        .compile(source, &[])
        .and_then(|verified| session.publish(verified))
        .map_err(|diagnostic| EvaluationError::Language(Error::Compile(diagnostic)))?;
    let program = session.scalar_program(&module).map_err(|code| {
        EvaluationError::engine_compile(code, "program is outside the Cranelift scalar profile")
    })?;
    let compiled = ff_cranelift::compile(&program).map_err(|code| {
        EvaluationError::engine_compile(code, "Cranelift could not compile the program")
    })?;
    compiled.run(&[], limits).map_err(|error| {
        if matches!(
            error.code,
            Code::BackendUnavailable | Code::BackendUnsupported | Code::EngineResourceLimit
        ) {
            EvaluationError::EngineRuntime(EngineReply {
                phase: "engine",
                error: Box::new(error),
            })
        } else {
            EvaluationError::Language(Error::Runtime(error))
        }
    })
}

fn display_compile_error(
    output: &mut impl Write,
    source: &str,
    error: &Diagnostic,
) -> io::Result<()> {
    let (line, column) = error.span.line_column(source).unwrap_or((1, 1));
    writeln!(
        output,
        "{:?} at {line}:{column} - {}",
        error.code, error.message
    )
}

fn display_runtime_error(
    output: &mut impl Write,
    source: &str,
    error: &RuntimeError,
) -> io::Result<()> {
    if let Some(version) = error.word_version {
        return writeln!(
            output,
            "{:?} in word @{version} at bytes {}..{}",
            error.code, error.span.start, error.span.end
        );
    }
    let (line, column) = error.span.line_column(source).unwrap_or((1, 1));
    writeln!(output, "{:?} at {line}:{column}", error.code)
}

fn load_source(argument: Option<String>, limit: usize) -> io::Result<String> {
    let limit_error = || io::Error::new(io::ErrorKind::InvalidData, "source byte limit exceeded");
    if let Some(source) = argument {
        if source.len() > limit {
            return Err(limit_error());
        }
        return Ok(source);
    }

    let mut bytes = Vec::new();
    io::stdin()
        .lock()
        .take((limit as u64).saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(limit_error());
    }
    String::from_utf8(bytes)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "source must be valid UTF-8"))
}

fn display_report(output: &mut impl Write, report: &Report) -> io::Result<()> {
    if !report.output.is_empty() {
        writeln!(output, "{}", report.output)?;
    }
    write!(output, "[")?;
    for (index, value) in report.stack.iter().enumerate() {
        if index > 0 {
            write!(output, ", ")?;
        }
        match value {
            Value::I64(value) => write!(output, "i64({value})")?,
            Value::Bool(value) => write!(output, "bool({value})")?,
            Value::BufI64(_) => write!(output, "buf-i64(<opaque>)")?,
        }
    }
    writeln!(output, "]")
}
