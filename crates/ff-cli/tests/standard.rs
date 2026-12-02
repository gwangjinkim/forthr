use std::io::Write;
use std::process::{Command, Output, Stdio};

fn run_standard(source: &str, options: &[&str]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_forth"))
        .arg("standard")
        .args(options)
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
fn executes_conventional_forth_from_standard_input() {
    let output = run_standard(
        ": Square ( n -- n-squared ) DUP * ; 5 sQUARE .\n\
         : choice IF 7 ELSE 9 THEN ; 0 choice . -1 choice .\n\
         : counter CREATE , DOES> DUP @ 1+ DUP ROT ! ;\n\
         11 counter ticket ticket . ticket .\n\
         : twice POSTPONE DUP POSTPONE + ; IMMEDIATE : f 21 twice ; f . CR\n",
        &[],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"25 9 7 12 13 42 \n");
}

#[test]
fn refills_the_terminal_source_while_assembling() {
    let output = run_standard(
        "CODE double-value\nDUP ADD END-CODE\n21 double-value . CR\n",
        &[],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"42 \n");
}

#[test]
fn sizes_data_space_for_larger_programs() {
    let output = run_standard(
        "2 1024 * 1024 * ALLOCATE THROW FREE THROW 42 . CR\n",
        &["--memory", "4M"],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"42 \n");
}
