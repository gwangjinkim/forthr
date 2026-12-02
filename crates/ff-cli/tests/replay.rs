use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

fn exchange(requests: &[Value]) -> Vec<Value> {
    let mut process = Command::new(env!("CARGO_BIN_EXE_forth"))
        .arg("protocol")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = process.stdin.take().unwrap();
    for request in requests {
        writeln!(input, "{request}").unwrap();
    }
    drop(input);
    let output = process.wait_with_output().unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn portable_replay_retains_old_bindings_in_another_process() {
    let answers = exchange(&[
        json!({"version": 1, "op": "run", "source": ": value ( -- i64 ) 1 ; : old ( -- i64 ) value ; : value ( -- i64 ) 2 ; 90"}),
        json!({"version": 1, "op": "snapshot"}),
    ]);
    let portable = &answers[1]["result"];
    let request = json!({
        "version": 1, "op": "replay", "source": "old value",
        "snapshot": portable["snapshot"], "expected_hash": portable["sha256"],
        "inputs": [{"type": "bool", "value": true}],
    });
    let answers = exchange(&[request]);
    assert_eq!(
        answers[0]["result"]["result"]["Ok"]["stack"],
        json!([{"type": "bool", "value": true}, {"type": "i64", "value": 1}, {"type": "i64", "value": 2}])
    );
    assert!(answers[0]["result"]["events"].as_array().unwrap().len() > 3);
}

#[test]
fn traced_failure_reports_committed_output_and_clears_interactive_stack() {
    let answers = exchange(&[
        json!({"version": 1, "op": "trace", "source": "3 . 99 1 0 /"}),
        json!({"version": 1, "op": "check", "source": ""}),
    ]);
    assert_eq!(
        answers[0]["result"]["result"]["Err"]["code"],
        "DivisionByZero"
    );
    assert_eq!(answers[0]["result"]["result"]["Err"]["output"], "3 ");
    assert_eq!(answers[1]["result"]["stack"], json!([]));
}

#[test]
fn recorded_attempt_replays_from_the_earlier_dictionary_and_stack() {
    let answers = exchange(&[
        json!({"version": 1, "op": "run", "source": ": value ( -- i64 ) 5 ; 4"}),
        json!({"version": 1, "op": "run", "source": "value +", "record": true, "evaluator": "frozen-demo"}),
        json!({"version": 1, "op": "run", "source": ": value ( -- i64 ) 60 ; drop"}),
        json!({"version": 1, "op": "replay_attempt", "index": 0}),
        json!({"version": 1, "op": "attempts", "index": 0}),
        json!({"version": 1, "op": "check", "source": "value", "record": true, "parent_attempt_id": 0}),
        json!({"version": 1, "op": "attempts", "index": 1}),
    ]);
    assert_eq!(
        answers[3]["result"]["result"]["Ok"]["stack"],
        json!([{"type": "i64", "value": 9}])
    );
    assert_eq!(answers[4]["result"]["portable_replay"], true);
    assert!(
        answers[4]["result"]["source_hash"]
            .as_str()
            .is_some_and(|hash| hash.len() == 64)
    );
    assert!(answers[4]["result"]["telemetry"]["elapsed_ns"].is_u64());
    assert_eq!(answers[6]["result"]["parent_attempt_id"], 0);
}
