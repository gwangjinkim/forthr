#![cfg(all(
    feature = "jit",
    any(target_os = "macos", target_os = "linux"),
    any(target_arch = "aarch64", target_arch = "x86_64")
))]

use ff_forth2012::{enable_jit, session};
use forthling::Limits;

#[test]
fn native_calls_preserve_stack_prefix_and_instruction_accounting() {
    let mut interpreted = session();
    let mut native = session();
    enable_jit(&mut native).unwrap();
    let source = ": combine i j + ;\n\
                  : sum 0 3 0 do 2 0 do combine + loop loop ;\n\
                  1234 sum";
    interpreted.interpret(source).unwrap();
    native.interpret(source).unwrap();
    assert_eq!(native.stack(), &[1234, 9]);
    assert_eq!(native.stack(), interpreted.stack());
    assert_eq!(native.steps_used(), interpreted.steps_used());
    assert_eq!(native.max_depth(), interpreted.max_depth());
    assert_eq!(native.native_stats().unwrap().executions, 1);
}

#[test]
fn cached_words_use_the_interpreter_under_tracing_and_limits() {
    let mut forth = session();
    enable_jit(&mut forth).unwrap();
    forth.interpret(": plusone 1+ ; 41 plusone").unwrap();
    let original = forth.native_stats().unwrap().executions;
    assert_eq!(original, 1);

    forth.record_trace(Some(10));
    forth.interpret("9 plusone").unwrap();
    assert!(!forth.take_trace().is_empty());
    forth.record_trace(None);
    assert_eq!(forth.native_stats().unwrap().executions, original);

    forth.set_limits(Limits {
        steps: Some(2),
        ..Limits::default()
    });
    let error = forth.interpret("5 plusone").unwrap_err();
    assert_eq!(error.code, forthling::LIMIT_EXCEEDED);
    assert_eq!(forth.native_stats().unwrap().executions, original);
}

#[test]
fn forwarded_guest_cells_preserve_dynamic_aliases_and_partial_overlaps() {
    let mut interpreted = session();
    let mut native = session();
    enable_jit(&mut native).unwrap();
    let source = "VARIABLE shared
        : read-loop 0 3 0 DO I shared ! OVER @ shared @ + + LOOP NIP ;
        shared read-loop
        CREATE area 16 ALLOT
        : overlap 0 2 0 DO 0 [ area 1+ ] LITERAL ! area @ + LOOP ;
        -1 area ! overlap";
    interpreted.interpret(source).unwrap();
    native.interpret(source).unwrap();
    assert_eq!(native.stack(), &[6, 510]);
    assert_eq!(native.stack(), interpreted.stack());
    assert_eq!(native.steps_used(), interpreted.steps_used());
    assert_eq!(native.max_depth(), interpreted.max_depth());
    assert_eq!(native.native_stats().unwrap().executions, 2);
}

#[test]
fn converted_branches_keep_the_taken_arms_accounting() {
    let definitions = ": choose DUP 0< IF 12 13 + DROP NEGATE ELSE 1+ THEN ;";
    for (input, expected) in [("-7 choose", 7), ("7 choose", 8)] {
        let mut interpreted = session();
        let mut native = session();
        enable_jit(&mut native).unwrap();
        for forth in [&mut interpreted, &mut native] {
            forth.interpret(definitions).unwrap();
            forth.interpret(input).unwrap();
        }
        assert_eq!(native.stack(), &[expected]);
        assert_eq!(native.steps_used(), interpreted.steps_used());
        assert_eq!(native.max_depth(), interpreted.max_depth());
        assert_eq!(native.native_stats().unwrap().executions, 1);
    }
}

#[test]
fn native_branch_leaves_unselected_memory_effects_unexecuted() {
    let mut forth = session();
    enable_jit(&mut forth).unwrap();
    forth
        .interpret(": maybe DUP IF DROP -1 @ THEN ; 0 maybe")
        .unwrap();
    assert_eq!(forth.stack(), &[0]);
    let stats = forth.native_stats().unwrap();
    assert_eq!(stats.executions, 1);
    assert_eq!(stats.retries, 0);
}

#[test]
fn checked_interval_proof_preserves_search_accounting_and_retries_transactionally() {
    let mut interpreted = session();
    let mut native = session();
    enable_jit(&mut native).unwrap();
    for forth in [&mut interpreted, &mut native] {
        forth.interpret(INTERVAL_DEFINITIONS).unwrap();
    }

    // Unsorted and repeated cells still follow the original decision tree.
    for call in [
        "rows probe-base ! -3 0 5 invoke-probe",
        "rows probe-base ! 34 0 5 invoke-probe",
        "-1 probe-base ! 7 0 0 invoke-probe",
    ] {
        interpreted.interpret(call).unwrap();
        native.interpret(call).unwrap();
        assert_eq!(native.stack(), interpreted.stack());
        assert_eq!(native.steps_used(), interpreted.steps_used());
        assert_eq!(native.max_depth(), interpreted.max_depth());
    }
    assert_eq!(native.native_stats().unwrap().executions, 3);
    assert_eq!(native.native_stats().unwrap().retries, 0);

    // The original arithmetic wraps to a valid guest address. The stricter
    // interval proof retries without committing either speculative store.
    let wrapping = "-8 probe-base ! 0 1 2 invoke-probe touched @";
    interpreted.interpret(wrapping).unwrap();
    native.interpret(wrapping).unwrap();
    assert_eq!(native.stack(), interpreted.stack());
    assert_eq!(native.stack().last(), Some(&4));
    assert_eq!(native.steps_used(), interpreted.steps_used());
    // The enclosing word and its nested search can each retry.
    assert!(native.native_stats().unwrap().retries > 0);
}

const INTERVAL_DEFINITIONS: &str = "VARIABLE probe-base VARIABLE probe-key VARIABLE touched
    CREATE rows 33 , -2 , 33 , 0 , 987 , 42 , -4 , 12 , 7 , 8 , 9 ,
    : half OVER - 1 RSHIFT + ;
    : span BEGIN 2DUP < WHILE
        2DUP half DUP CELLS probe-base @ + @ probe-key @ <
        IF 1+ ROT DROP SWAP ELSE SWAP DROP THEN
      REPEAT DROP ;
    : invoke-probe ROT probe-key ! touched @ 1+ touched ! span ;";

#[test]
fn search_strides_preserve_the_decision_tree_on_unsorted_rows() {
    let mut interpreted = session();
    let mut native = session();
    enable_jit(&mut native).unwrap();
    for forth in [&mut interpreted, &mut native] {
        forth.interpret(INTERVAL_DEFINITIONS).unwrap();
        forth.interpret("rows probe-base !").unwrap();
    }

    let rows = [33, -2, 33, 0, 987, 42, -4, 12, 7, 8, 9];
    let mut cases = 0;
    for start in [0usize, 1, 3] {
        for width in [1, 2, 4, 5, 8] {
            for key in [-20, -2, 0, 1, 33, 34, 988] {
                let (mut low, mut high) = (start, start + width);
                while low < high {
                    let middle = (low + high) / 2;
                    if rows[middle] < key {
                        low = middle + 1;
                    } else {
                        high = middle;
                    }
                }
                let call = format!("{key} {start} {} invoke-probe", start + width);
                interpreted.interpret(&call).unwrap();
                native.interpret(&call).unwrap();
                assert_eq!(native.stack().last(), Some(&(low as i64)));
                assert_eq!(native.stack(), interpreted.stack());
                assert_eq!(native.steps_used(), interpreted.steps_used());
                assert_eq!(native.max_depth(), interpreted.max_depth());
                cases += 1;
            }
        }
    }
    assert_eq!(native.native_stats().unwrap().executions, cases);
    assert_eq!(native.native_stats().unwrap().retries, 0);
}
