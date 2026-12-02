use std::io::Write;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

fn forth() -> Command {
    Command::new(env!("CARGO_BIN_EXE_forth"))
}

fn run_stdin(bytes: &[u8]) -> Output {
    let mut child = forth()
        .args(["eval", "--json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(bytes).unwrap();
    child.wait_with_output().unwrap()
}

fn result_json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "{error}; CLI output was {:?}",
            String::from_utf8_lossy(&output.stdout)
        );
    })
}

#[test]
fn eval_json_reports_typed_values_and_exact_fuel() {
    let output = forth()
        .args(["eval", "--json", "--fuel", "4", "2 3 +"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
    let result = result_json(&output);
    assert_eq!(result["stack"], json!([{"type": "i64", "value": 5}]));
    assert_eq!(result["fuel_used"], 4);
    assert_eq!(result["fuel_remaining"], 0);
}

#[test]
fn eval_human_shows_output_before_the_typed_stack() {
    let output = forth().args(["eval", "7 . -2 true"]).output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"7 \n[i64(-2), bool(true)]\n");
    assert!(output.stderr.is_empty());
}

#[test]
fn eval_uses_stdin_when_source_is_omitted() {
    let output = run_stdin("(é)\n7 3 -".as_bytes());
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        result_json(&output)["stack"],
        json!([{"type": "i64", "value": 4}])
    );
}

#[test]
fn compile_error_is_structured_and_does_not_emit_guest_output() {
    let output = forth()
        .args(["eval", "--json", "1 . true 1 +"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stderr.is_empty());
    let result = result_json(&output);
    assert_eq!(result["phase"], "compile");
    assert_eq!(result["detail"]["code"], "TypeMismatch");
    assert_eq!(result["detail"]["span"], json!({"start": 11, "end": 12}));
    assert!(result.get("output").is_none());
}

#[test]
fn runtime_failure_reports_committed_output() {
    let output = forth()
        .args(["eval", "--json", "1 . 2 0 /"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    assert!(output.stderr.is_empty());
    let result = result_json(&output);
    assert_eq!(result["phase"], "runtime");
    assert_eq!(result["detail"]["code"], "DivisionByZero");
    assert_eq!(result["detail"]["output"], "1 ");
}

#[test]
fn insufficient_fuel_is_distinguished_from_usage_errors() {
    let output = forth()
        .args(["eval", "--json", "--fuel", "3", "2 3 +"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    let result = result_json(&output);
    assert_eq!(result["detail"]["code"], "FuelExhausted");
    assert_eq!(result["detail"]["fuel_remaining"], 3);

    let output = forth()
        .args(["eval", "--fuel", "-2", "1"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(64));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--fuel"));
}

#[test]
fn invalid_utf8_and_oversized_stdin_are_transport_errors() {
    for (bytes, message) in [
        (vec![0xff], "UTF-8"),
        (vec![b' '; (1 << 20) + 1], "source byte limit"),
    ] {
        let output = run_stdin(&bytes);
        assert_eq!(output.status.code(), Some(64));
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains(message));
    }
}
