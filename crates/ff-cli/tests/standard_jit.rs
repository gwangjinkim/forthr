#![cfg(all(
    feature = "jit",
    any(target_os = "macos", target_os = "linux"),
    any(target_arch = "aarch64", target_arch = "x86_64")
))]

use std::io::Write;
use std::process::{Command, Output, Stdio};

fn run(source: &str, native: bool) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_forth"));
    command.arg("standard");
    if native {
        command.args(["--jit", "--jit-stats"]);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(source.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn accelerates_calls_under_a_counted_loop_with_forth_2012_flags() {
    let source = ": score dup 4 < if 2 * else 1+ then ;\n\
                  : batch 0 swap 0 ?do i score + loop ;\n\
                  8 batch . 0 batch . CR\n";
    let baseline = run(source, false);
    let native = run(source, true);
    assert!(baseline.status.success());
    let telemetry = String::from_utf8(native.stderr).unwrap();
    assert!(native.status.success(), "{telemetry}");
    assert_eq!(baseline.stdout, b"38 0 \n");
    assert_eq!(baseline.stdout, native.stdout);
    assert!(telemetry.contains("executions=2"), "{telemetry}");
}

#[test]
fn retries_a_fault_after_restoring_guest_memory() {
    let source = "VARIABLE N : failing N @ 1+ N ! -1 @ ;\n\
                  ' failing CATCH N @ . . CR\n";
    let baseline = run(source, false);
    let native = run(source, true);
    let report = String::from_utf8(native.stderr).unwrap();
    assert!(native.status.success(), "{report}");
    assert_eq!(baseline.stdout, b"1 -9 \n");
    assert_eq!(native.stdout, baseline.stdout);
    assert!(report.contains("retries=1"), "{report}");
}

#[test]
fn redefinition_marker_and_defer_keep_their_execution_semantics() {
    let source = "MARKER remove : value 41 ; : calc value 1+ ; calc .\n\
                  remove : value 20 ; : calc value 2* ; calc .\n\
                  : value 99 ; calc .\n\
                  DEFER step : apply-step step ; ' 1+ IS step 5 apply-step .\n\
                  ' 1- IS step 5 apply-step . CR\n";
    let baseline = run(source, false);
    let native = run(source, true);
    let report = String::from_utf8(native.stderr).unwrap();
    assert!(native.status.success(), "{report}");
    assert_eq!(baseline.stdout, b"42 40 40 6 4 \n");
    assert_eq!(native.stdout, baseline.stdout);
    assert!(report.contains("executions=3"), "{report}");
}

#[test]
fn mixes_native_words_with_synonyms_and_standard_assembler_words() {
    let source = ": original + ;\n\
                  SYNONYM + - : alias-call + ;\n\
                  CODE bump LIT 7 ADD END-CODE : cartridge bump ;\n\
                  9 2 original . 9 2 alias-call . 35 cartridge . CR\n";
    let baseline = run(source, false);
    let native = run(source, true);
    let report = String::from_utf8(native.stderr).unwrap();
    assert!(native.status.success(), "{report}");
    assert_eq!(baseline.stdout, b"11 7 42 \n");
    assert_eq!(native.stdout, baseline.stdout);
    assert!(report.contains("executions=1"), "{report}");
}
