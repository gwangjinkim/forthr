use std::io::{self, Read, Write};
use std::process::ExitCode;

use ff_core::Limits;
use serde::Serialize;

pub(crate) const DEFAULT_TIMEOUT_MS: u64 = 5_000;
pub(crate) const MAX_TIMEOUT_MS: u64 = 60_000;

#[derive(Serialize)]
struct ErrorReply<T> {
    phase: &'static str,
    error: T,
}

#[derive(Serialize)]
struct Problem {
    code: &'static str,
    message: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    signal: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    process_id: Option<u32>,
}

impl Problem {
    fn new(code: &'static str, message: &'static str) -> Self {
        Self {
            code,
            message,
            exit_code: None,
            signal: None,
            process_id: None,
        }
    }
}

fn error(
    output: &mut impl Write,
    phase: &'static str,
    exit: u8,
    error: impl Serialize,
) -> io::Result<ExitCode> {
    reply(output, exit, &ErrorReply { phase, error })
}

fn reply(output: &mut impl Write, exit: u8, response: &impl Serialize) -> io::Result<ExitCode> {
    serde_json::to_writer(&mut *output, response).map_err(io::Error::other)?;
    writeln!(output)?;
    output.flush()?;
    Ok(ExitCode::from(exit))
}

#[cfg(not(all(feature = "wasm", any(target_os = "linux", target_os = "macos"))))]
pub(crate) fn run(
    _: &mut impl Read,
    output: &mut impl Write,
    _: Limits,
    _: u64,
) -> io::Result<ExitCode> {
    error(
        output,
        "engine",
        4,
        Problem::new(
            "BackendUnavailable",
            "the Wasmtime worker requires a wasm-enabled build on macOS or Linux",
        ),
    )
}

#[cfg(not(all(feature = "wasm", any(target_os = "linux", target_os = "macos"))))]
pub(crate) fn child(
    input: &mut impl Read,
    output: &mut impl Write,
    limits: Limits,
) -> io::Result<ExitCode> {
    run(input, output, limits, DEFAULT_TIMEOUT_MS)
}

#[cfg(all(feature = "wasm", any(target_os = "macos", target_os = "linux")))]
pub(crate) use enabled::{child, run};

#[cfg(all(feature = "wasm", any(target_os = "macos", target_os = "linux")))]
mod enabled {
    use std::os::unix::process::ExitStatusExt;
    use std::process::Command;
    use std::time::Duration;

    use ff_core::{Code, Diagnostic, Report, Session, Span};
    use serde::Deserialize;

    use super::supervisor::{self, Message};
    use super::*;

    // The launcher never interprets guest input. It replaces itself with the worker,
    // so the PID supervised by the parent is the PID that reads and executes the job.
    const LIMIT_SETUP_FAILED: i32 = 71;
    #[cfg(target_os = "linux")]
    const LAUNCH: &str = "ulimit -c 0 && ulimit -S -t 8 && ulimit -H -t 8 && ulimit -S -v 2097152 && ulimit -H -v 2097152 || exit 71; exec \"$@\"";
    #[cfg(target_os = "macos")]
    const LAUNCH: &str = "ulimit -c 0 && ulimit -S -t 8 && ulimit -H -t 8 || exit 71; exec \"$@\"";

    #[derive(Deserialize)]
    struct Header {
        phase: Phase,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum Phase {
        Complete,
        Compile,
        Runtime,
        Engine,
        Input,
    }

    impl Phase {
        fn exit(self) -> u8 {
            match self {
                Self::Complete => 0,
                Self::Compile => 2,
                Self::Runtime => 3,
                Self::Engine => 4,
                Self::Input => 64,
            }
        }
    }

    #[derive(Serialize)]
    struct Complete {
        phase: &'static str,
        report: Report,
    }

    pub(crate) fn run(
        input: &mut impl Read,
        output: &mut impl Write,
        limits: Limits,
        timeout_ms: u64,
    ) -> io::Result<ExitCode> {
        if timeout_ms == 0 {
            return error(
                output,
                "worker",
                5,
                Problem::new("DeadlineExceeded", "the job has no wall-clock budget"),
            );
        }
        let source = match read_source(input, limits.source_bytes) {
            Ok(source) => source,
            Err(problem) => return error(output, "input", 64, problem),
        };
        let executable = match std::env::current_exe() {
            Ok(path) => path,
            Err(_) => {
                return error(
                    output,
                    "worker",
                    5,
                    Problem::new("StartFailed", "the worker executable could not be located"),
                );
            }
        };

        let mut process = Command::new("/bin/sh");
        process
            .arg("-c")
            .arg(LAUNCH)
            .arg("forth-worker")
            .arg(executable)
            .args(["__worker", "--fuel", &limits.fuel.to_string()])
            .env_clear()
            .current_dir("/");
        match supervisor::run(&mut process, &source, Duration::from_millis(timeout_ms)) {
            Ok(message) => accept(output, message),
            Err(failure) => {
                let mut problem = Problem::new(failure.code, failure.message);
                problem.exit_code = failure.status.as_ref().and_then(|status| status.code());
                problem.signal = failure.status.as_ref().and_then(ExitStatusExt::signal);
                problem.process_id = failure.process_id;
                error(output, "worker", 5, problem)
            }
        }
    }

    fn accept(output: &mut impl Write, message: Message) -> io::Result<ExitCode> {
        if message.status.code() == Some(LIMIT_SETUP_FAILED) {
            return error(
                output,
                "worker",
                5,
                Problem::new(
                    "ProcessLimitsUnavailable",
                    "the required process limits could not be applied",
                ),
            );
        }
        let code = serde_json::from_slice::<Header>(&message.bytes)
            .ok()
            .map(|header| header.phase.exit());
        if let Some(code) = code.filter(|&code| Some(i32::from(code)) == message.status.code()) {
            output.write_all(&message.bytes)?;
            output.flush()?;
            return Ok(ExitCode::from(code));
        }
        let mut problem = Problem::new("ProcessExited", "the worker ended without a valid reply");
        problem.exit_code = message.status.code();
        problem.signal = message.status.signal();
        error(output, "worker", 5, problem)
    }

    pub(crate) fn child(
        input: &mut impl Read,
        output: &mut impl Write,
        limits: Limits,
    ) -> io::Result<ExitCode> {
        let source = match read_source(input, limits.source_bytes) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(source) => source,
                Err(_) => {
                    return error(
                        output,
                        "input",
                        64,
                        Problem::new("InvalidUtf8", "source must be valid UTF-8"),
                    );
                }
            },
            Err(problem) => return error(output, "input", 64, problem),
        };
        let mut session = Session::new(limits);
        let module = match session
            .compile(&source, &[])
            .and_then(|verified| session.publish(verified))
        {
            Ok(module) => module,
            Err(diagnostic) => return error(output, "compile", 2, diagnostic),
        };
        let program = match session.wasm_program(&module) {
            Ok(program) => program,
            Err(code) => {
                return error(
                    output,
                    "engine",
                    4,
                    Diagnostic::new(
                        code,
                        Span::default(),
                        "program is outside the supported Wasmtime profile",
                    ),
                );
            }
        };
        match ff_wasm::run(&program, &[], limits) {
            Ok(report) => reply(
                output,
                0,
                &Complete {
                    phase: "complete",
                    report,
                },
            ),
            Err(failure)
                if matches!(
                    failure.code,
                    Code::EngineResourceLimit | Code::BackendUnavailable | Code::BackendUnsupported
                ) =>
            {
                error(output, "engine", 4, failure)
            }
            Err(failure) => error(output, "runtime", 3, failure),
        }
    }

    fn read_source(input: &mut impl Read, limit: usize) -> Result<Vec<u8>, Problem> {
        let mut bytes = Vec::new();
        input
            .take((limit as u64).saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|_| Problem::new("InputReadFailed", "the source could not be read"))?;
        if bytes.len() > limit {
            return Err(Problem::new(
                "InputTooLarge",
                "source exceeds the byte limit",
            ));
        }
        Ok(bytes)
    }
}

#[cfg(all(
    any(test, feature = "wasm"),
    any(target_os = "macos", target_os = "linux")
))]
mod supervisor {
    use std::io::{self, Read, Write};
    use std::process::{Child, Command, ExitStatus, Stdio};
    use std::thread;
    use std::time::{Duration, Instant};

    const MAX_REPLY_BYTES: usize = 2 << 20;
    const POLL: Duration = Duration::from_millis(2);

    #[derive(Debug)]
    pub(super) struct Failure {
        pub code: &'static str,
        pub message: &'static str,
        pub status: Option<ExitStatus>,
        pub process_id: Option<u32>,
    }

    impl Failure {
        fn new(code: &'static str, message: &'static str) -> Self {
            Self {
                code,
                message,
                status: None,
                process_id: None,
            }
        }

        fn finish(mut self, status: ExitStatus) -> Self {
            self.status = Some(status);
            self
        }
    }

    #[derive(Debug)]
    pub(super) struct Message {
        pub status: ExitStatus,
        pub bytes: Vec<u8>,
    }

    struct Process {
        child: Child,
        reaped: bool,
    }

    impl Process {
        fn terminate(&mut self, failure: Failure) -> Failure {
            let status = match self.child.try_wait() {
                Ok(Some(status)) => Ok(status),
                _ => {
                    let _ = self.child.kill();
                    self.child.wait()
                }
            };
            match status {
                Ok(status) => {
                    self.reaped = true;
                    failure.finish(status)
                }
                Err(_) => Failure {
                    process_id: Some(self.child.id()),
                    ..Failure::new("ReapFailed", "worker process cleanup could not be verified")
                },
            }
        }

        fn wait(&mut self, started: Instant, timeout: Duration) -> Result<ExitStatus, Failure> {
            loop {
                if started.elapsed() >= timeout {
                    return Err(Failure::new(
                        "DeadlineExceeded",
                        "the worker exceeded its wall-clock limit",
                    ));
                }
                match self.child.try_wait() {
                    Ok(Some(status)) => {
                        self.reaped = true;
                        return Ok(status);
                    }
                    Ok(None) => thread::sleep(POLL.min(timeout.saturating_sub(started.elapsed()))),
                    Err(_) => {
                        return Err(Failure::new(
                            "WaitFailed",
                            "the worker could not be monitored",
                        ));
                    }
                }
            }
        }
    }

    impl Drop for Process {
        fn drop(&mut self) {
            if !self.reaped {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }
    }

    pub(super) fn run(
        command: &mut Command,
        source: &[u8],
        timeout: Duration,
    ) -> Result<Message, Failure> {
        let started = Instant::now();
        let child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| Failure::new("StartFailed", "the worker process could not be started"))?;
        let mut process = Process {
            child,
            reaped: false,
        };
        let (Some(mut stdin), Some(stdout)) =
            (process.child.stdin.take(), process.child.stdout.take())
        else {
            return Err(process.terminate(io_failure()));
        };

        thread::scope(|scope| {
            let sent = thread::Builder::new()
                .spawn_scoped(scope, move || stdin.write_all(source))
                .map_err(|_| process.terminate(io_failure()))?;
            let received = thread::Builder::new()
                .spawn_scoped(scope, move || {
                    let mut bytes = Vec::new();
                    stdout
                        .take((MAX_REPLY_BYTES + 1) as u64)
                        .read_to_end(&mut bytes)?;
                    Ok::<_, io::Error>(bytes)
                })
                .map_err(|_| process.terminate(io_failure()))?;
            let status = process
                .wait(started, timeout)
                .map_err(|failure| process.terminate(failure))?;
            let sent = sent.join().map_err(|_| io_failure().finish(status))?;
            let bytes = received
                .join()
                .map_err(|_| io_failure().finish(status))?
                .map_err(|_| io_failure().finish(status))?;
            if bytes.len() > MAX_REPLY_BYTES {
                return Err(Failure::new(
                    "OutputTooLarge",
                    "the worker reply exceeded its byte limit",
                )
                .finish(status));
            }
            if sent.is_err_and(|error| error.kind() != io::ErrorKind::BrokenPipe) {
                return Err(io_failure().finish(status));
            }
            Ok(Message { status, bytes })
        })
    }

    fn io_failure() -> Failure {
        Failure::new("ProcessIo", "the worker pipes failed")
    }

    #[cfg(test)]
    mod tests {
        use std::os::unix::process::ExitStatusExt;

        use super::*;

        #[test]
        fn deadline_kills_and_reaps_a_process_blocked_before_reading_source() {
            let mut command = Command::new("/bin/sleep");
            command.arg("30");
            let source = vec![0; 256 << 10];
            let failure = run(&mut command, &source, Duration::from_millis(80)).unwrap_err();
            assert_eq!(failure.code, "DeadlineExceeded");
            assert_eq!(failure.message, "the worker exceeded its wall-clock limit");
            assert!(failure.process_id.is_none());
            assert_eq!(failure.status.and_then(|status| status.signal()), Some(9));
        }

        #[test]
        fn a_flooding_process_is_reaped_with_its_reply_capped() {
            let failure = run(
                &mut Command::new("/usr/bin/yes"),
                &[],
                Duration::from_secs(5),
            )
            .unwrap_err();
            assert_eq!(failure.code, "OutputTooLarge");
            assert!(failure.status.is_some());
        }

        #[test]
        fn the_supervisor_delivers_input_and_collects_a_normal_reply() {
            let message = run(
                &mut Command::new("/bin/cat"),
                b"fixture",
                Duration::from_secs(5),
            )
            .unwrap();
            assert!(message.status.success());
            assert_eq!(message.bytes, b"fixture");
        }

        #[cfg(feature = "wasm")]
        #[test]
        fn the_cpu_limit_terminates_a_worker_in_a_trusted_busy_loop() {
            let mut command = Command::new("/bin/sh");
            command.args([
                "-c",
                "ulimit -S -t 1 && ulimit -H -t 1 || exit 71; exec /bin/sh -c 'while :; do :; done'",
            ]).env_clear();
            let message = run(&mut command, &[], Duration::from_secs(8)).unwrap();
            assert!(matches!(message.status.signal(), Some(9 | 24)));
        }
    }
}
