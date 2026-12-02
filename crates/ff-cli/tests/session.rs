use std::io::{ErrorKind, Write};
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

fn invoke(command: &str, bytes: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_forth"))
        .arg(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    std::thread::scope(|scope| {
        let writer = scope.spawn(move || input.write_all(bytes));
        let output = child.wait_with_output().unwrap();
        if let Err(error) = writer.join().unwrap() {
            assert_eq!(error.kind(), ErrorKind::BrokenPipe);
        }
        output
    })
}

fn protocol(requests: &[Value]) -> Vec<Value> {
    let bytes = requests
        .iter()
        .map(|value| format!("{value}\n"))
        .collect::<String>();
    protocol_raw(bytes.as_bytes())
}

fn protocol_raw(bytes: &[u8]) -> Vec<Value> {
    let output = invoke("protocol", bytes);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn checking_never_executes_or_publishes_and_reports_partial_stack() {
    let lines = protocol(&[
        json!({"version":1,"op":"run","source":"true"}),
        json!({"version":1,"op":"check","source":": hidden ( -- ) 7 . ; 8 ."}),
        json!({"version":1,"op":"describe_word","name":"hidden"}),
        json!({"version":1,"op":"check","source":": square ( i64 -- i64 ) dup"}),
        json!({"version":1,"op":"run","source":"1 . true 1 +"}),
        json!({"version":1,"op":"run","source":"2 3 +"}),
    ]);
    assert_eq!(lines[1]["version"], 1);
    assert_eq!(lines[1]["result"]["state"], "verified");
    assert_eq!(lines[1]["result"]["dictionary_revision"], 0);
    assert_eq!(lines[2]["error"]["code"], "WordNotFound");
    let partial = &lines[3]["result"];
    assert_eq!(partial["state"], "incomplete");
    assert_eq!(partial["stack"], json!(["i64", "i64"]));
    let applicable = partial["applicable"].as_array().unwrap();
    assert!(applicable.iter().any(|word| word["name"] == "*"));
    assert!(!applicable.iter().any(|word| word["name"] == "not"));
    let diagnostic = &lines[4]["error"]["detail"];
    assert_eq!(diagnostic["code"], "TypeMismatch");
    assert_eq!(diagnostic["span"], json!({"start":11,"end":12}));
    assert_eq!(diagnostic["expected"], json!(["i64", "i64"]));
    assert_eq!(diagnostic["actual"], json!(["bool", "i64"]));
    assert!(diagnostic.get("output").is_none());
    assert_eq!(
        lines[5]["result"]["stack"],
        json!([{"type":"bool","value":true},{"type":"i64","value":5}])
    );
}

#[test]
fn listing_and_describing_words_retains_historical_versions() {
    let lines = protocol(&[
        json!({"version":1,"op":"run","source":": x ( -- i64 ) 1 ; : caller ( -- i64 ) x ; : x ( -- i64 ) 2 ; caller x"}),
        json!({"version":1,"op":"list_words","limit":1}),
        json!({"version":1,"op":"list_words","limit":1,"offset":1}),
        json!({"version":1,"op":"describe_word","word_version":0}),
    ]);
    assert_eq!(
        lines[0]["result"]["stack"],
        json!([{"type":"i64","value":1},{"type":"i64","value":2}])
    );
    assert_eq!(lines[1]["result"]["words"][0]["name"], "caller");
    assert_eq!(lines[1]["result"]["words"][0]["dependencies"], json!([0]));
    assert_eq!(lines[1]["result"]["next_offset"], 1);
    assert_eq!(lines[2]["result"]["words"][0]["version"], 2);
    assert!(lines[2]["result"]["next_offset"].is_null());
    assert_eq!(lines[3]["result"]["name"], "x");
    assert_eq!(lines[3]["result"]["version"], 0);
}

#[test]
fn protocol_recovers_after_bad_or_oversized_lines() {
    let mut input = b"{\n{\"version\":2,\"op\":\"list_words\"}\n".to_vec();
    input.resize(input.len() + (1 << 20) + 4097, b'x');
    input.extend_from_slice(b"\n{\"version\":1,\"op\":\"run\",\"source\":\"1\"}");
    let lines = protocol_raw(&input);
    assert_eq!(lines[0]["error"]["code"], "MalformedRequest");
    assert_eq!(lines[1]["error"]["code"], "UnsupportedProtocolVersion");
    assert_eq!(lines[2]["error"]["code"], "RequestTooLarge");
    assert_eq!(
        lines[3]["result"]["stack"],
        json!([{"type":"i64","value":1}])
    );
}

#[test]
fn attempt_log_is_opt_in_append_only_and_rejects_before_running_when_full() {
    let mut requests = vec![
        json!({"version":1,"op":"run","source":"1 true +","record":true,"evaluator":"fixed-1"}),
        json!({"version":1,"op":"check","source":""}),
    ];
    requests.extend((0..63).map(|_| json!({"version":1,"op":"run","source":"","record":true})));
    requests.extend([
        json!({"version":1,"op":"attempts","index":0}),
        json!({"version":1,"op":"attempts"}),
        json!({"version":1,"op":"run","source":"1","record":true}),
        json!({"version":1,"op":"run","source":"2"}),
    ]);
    let lines = protocol(&requests);
    let record = &lines[65]["result"];
    assert_eq!(record["source"], "1 true +");
    assert_eq!(record["evaluator"], "fixed-1");
    assert_eq!(record["error"]["detail"]["code"], "TypeMismatch");
    assert!(record["limits"]["fuel"].is_number());
    assert_eq!(lines[66]["result"]["count"], 64);
    assert_eq!(lines[67]["error"]["code"], "AttemptLimit");
    assert_eq!(
        lines[68]["result"]["stack"],
        json!([{"type":"i64","value":2}])
    );
}

#[test]
fn repl_buffers_definitions_and_exposes_session_commands() {
    let output = invoke("repl", b": square ( i64 -- i64 )\n dup *\n;\ntrue\n4 square\ntrue +\ndup\n,describe square\n,limits\n,words\n,reset\n2 3 +\n,quit\n");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("[bool(true), i64(16), i64(16)]"));
    assert!(text.contains("square @0 ( i64 -- i64 )"));
    assert!(text.contains("\"source_bytes\":1048576"));
    assert!(text.ends_with("[i64(5)]\n"));
    assert!(!text.contains("forth>"));
    assert!(String::from_utf8_lossy(&output.stderr).contains("TypeMismatch"));
}

#[test]
fn repl_preserves_output_on_runtime_error_and_clears_operand_stack() {
    let output = invoke("repl", b"true\n1 . 2 0 /\ndup\n,quit\n");
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(text, "[bool(true)]\n1 \n");
    let diagnostics = String::from_utf8(output.stderr).unwrap();
    assert!(diagnostics.contains("DivisionByZero"));
    assert!(diagnostics.contains("StackUnderflow"));
}

#[test]
fn repl_discards_an_oversized_line_and_reports_unfinished_input_at_eof() {
    let mut input = vec![b' '; (1 << 20) + 1];
    input.extend_from_slice(b"\n2 3 +\n: unfinished ( i64 -- i64 )\n");
    let output = invoke("repl", &input);
    assert!(output.status.success());
    assert_eq!(output.stdout, b"[i64(5)]\n");
    let diagnostics = String::from_utf8(output.stderr).unwrap();
    assert!(diagnostics.contains("CompileLimit"));
    assert!(diagnostics.contains("Incomplete"));
}
