use std::process::Command;

use serde_json::Value;

fn jit(args: &[&str]) -> (i32, Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_forth"))
        .args(["jit", "--json"])
        .args(args)
        .output()
        .unwrap();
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

#[cfg(not(feature = "jit"))]
#[test]
fn builtin_jit_route_reports_when_the_feature_is_absent() {
    let (exit, reply) = jit(&["2 3 +"]);
    assert_eq!(exit, 4, "{reply}");
    assert_eq!(reply["phase"], "engine");
    assert_eq!(reply["error"]["code"], "BackendUnavailable");
}

#[cfg(feature = "jit")]
#[test]
fn builtin_jit_route_uses_cranelift_and_preserves_language_fuel() {
    let (exit, reply) = jit(&["--fuel", "4", "2 3 +"]);
    assert_eq!(exit, 0, "{reply}");
    assert_eq!(reply["engine"], "cranelift");
    assert_eq!(reply["stack"][0]["value"], 5);
    assert_eq!(reply["fuel_remaining"], 0);

    let (exit, reply) = jit(&["--fuel", "3", "2 3 +"]);
    assert_eq!(exit, 3, "{reply}");
    assert_eq!(reply["detail"]["code"], "FuelExhausted");
    assert_eq!(reply["detail"]["fuel_remaining"], 3);
}

#[cfg(feature = "jit")]
#[test]
fn requesting_jit_does_not_fall_back_for_unsupported_programs() {
    for source in [": recur ( -- ) recurse ; recur", "1 ."] {
        let (exit, reply) = jit(&[source]);
        assert_eq!(exit, 4, "{reply}");
        assert_eq!(reply["phase"], "engine");
        assert_eq!(reply["error"]["code"], "BackendUnsupported");
    }

    let (exit, reply) = jit(&["true 1 +"]);
    assert_eq!(exit, 2, "{reply}");
    assert_eq!(reply["phase"], "compile");
    assert_eq!(reply["detail"]["code"], "TypeMismatch");
}
