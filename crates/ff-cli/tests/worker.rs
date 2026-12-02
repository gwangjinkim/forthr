use std::io::{ErrorKind, Write};
use std::process::{Command, Stdio};

use serde_json::Value;

fn worker(args: &[&str], source: &[u8]) -> (i32, Value) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_forth"))
        .arg("worker")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let output = std::thread::scope(|scope| {
        let writer = scope.spawn(move || input.write_all(source));
        let output = child.wait_with_output().unwrap();
        if let Err(error) = writer.join().unwrap() {
            assert_eq!(error.kind(), ErrorKind::BrokenPipe);
        }
        output
    });
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    (
        output.status.code().unwrap(),
        serde_json::from_slice(&output.stdout).unwrap(),
    )
}

#[cfg(not(all(feature = "wasm", any(target_os = "linux", target_os = "macos"))))]
#[test]
fn worker_without_a_supported_backend_reports_engine_unavailable() {
    let (exit, reply) = worker(&[], b"2 3 +");
    assert_eq!(exit, 4);
    assert_eq!(reply["phase"], "engine");
    assert_eq!(reply["error"]["code"], "BackendUnavailable");
}

#[cfg(all(feature = "wasm", any(target_os = "linux", target_os = "macos")))]
#[test]
fn worker_runs_source_in_wasmtime_and_reports_language_failures() {
    let (exit, reply) = worker(&["--fuel", "4"], b"2 3 +");
    assert_eq!(exit, 0, "{reply}");
    assert_eq!(reply["phase"], "complete");
    assert_eq!(reply["report"]["engine"], "wasmtime");
    assert_eq!(reply["report"]["stack"][0]["value"], 5);
    assert_eq!(reply["report"]["fuel_remaining"], 0);

    let (exit, reply) = worker(&["--fuel", "3"], b"2 3 +");
    assert_eq!(exit, 3, "{reply}");
    assert_eq!(reply["phase"], "runtime");
    assert_eq!(reply["error"]["code"], "FuelExhausted");

    let (exit, reply) = worker(&[], b"true 1 +");
    assert_eq!(exit, 2, "{reply}");
    assert_eq!(reply["phase"], "compile");
    assert_eq!(reply["error"]["code"], "TypeMismatch");
}

#[cfg(all(feature = "wasm", any(target_os = "linux", target_os = "macos")))]
#[test]
fn worker_supports_checked_buffers_that_do_not_cross_the_process_boundary() {
    let (exit, reply) = worker(
        &[],
        b"3 buf.new dup 0 42 buf.set dup 0 buf.get swap buf.free",
    );
    assert_eq!(exit, 0, "{reply}");
    assert_eq!(reply["report"]["stack"][0]["value"], 42);
    assert_eq!(reply["report"]["effects"]["live_objects"], 0);
}

#[cfg(all(feature = "wasm", any(target_os = "linux", target_os = "macos")))]
#[test]
fn worker_distinguishes_engine_support_from_termination() {
    let (exit, reply) = worker(&[], b"1 buf.new");
    assert_eq!(exit, 4, "{reply}");
    assert_eq!(reply["phase"], "engine");
    assert_eq!(reply["error"]["code"], "BackendUnsupported");

    let (exit, reply) = worker(&["--timeout-ms", "0"], b"2 3 +");
    assert_eq!(exit, 5, "{reply}");
    assert_eq!(reply["phase"], "worker");
    assert_eq!(reply["error"]["code"], "DeadlineExceeded");
}

#[cfg(all(feature = "wasm", any(target_os = "linux", target_os = "macos")))]
#[test]
fn worker_rejects_input_at_the_transport_boundary() {
    let (exit, reply) = worker(&[], &vec![b' '; (1 << 20) + 1]);
    assert_eq!(exit, 64, "{reply}");
    assert_eq!(reply["phase"], "input");
    assert_eq!(reply["error"]["code"], "InputTooLarge");

    let (exit, reply) = worker(&[], &[0xff]);
    assert_eq!(exit, 64, "{reply}");
    assert_eq!(reply["phase"], "input");
    assert_eq!(reply["error"]["code"], "InvalidUtf8");
}
