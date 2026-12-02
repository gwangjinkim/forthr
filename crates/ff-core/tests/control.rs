use ff_core::{CheckState, Code, Error, Limits, Session, Type, Value, eval};

fn compile_code(source: &str) -> Code {
    match eval(source, Limits::default()).unwrap_err() {
        Error::Compile(error) => error.code,
        other => panic!("expected compile error, got {other:?}"),
    }
}

#[test]
fn c001_verified_nested_branches_and_nonidentity_loop_exit() {
    let source = ": countdown ( i64 -- i64 ) begin dup 0 > while 1 - repeat ; \
        true if 5 countdown false if 9 + then else 7 then \
        begin 8 false while drop repeat";
    assert_eq!(
        eval(source, Limits::default()).unwrap().stack,
        [Value::I64(0), Value::I64(8)]
    );
}

#[test]
fn mismatched_joins_and_incomplete_control() {
    assert_eq!(
        compile_code("true if 1 else false then"),
        Code::BranchMismatch
    );
    assert_eq!(compile_code("true if 1 then"), Code::BranchMismatch);
    assert_eq!(
        compile_code("begin 7 false while drop true repeat"),
        Code::LoopMismatch
    );
    assert_eq!(compile_code("1 if then"), Code::TypeMismatch);
    assert_eq!(compile_code("true if"), Code::Incomplete);
    assert_eq!(
        compile_code(": x ( -- ) begin false while ;"),
        Code::ParseError
    );
}

#[test]
fn recursion_and_empty_loop_have_bounded_logical_execution() {
    let depth = Limits {
        call_frames: 2,
        ..Limits::default()
    };
    let Err(Error::Runtime(error)) = eval(": again ( -- ) recurse ; again", depth) else {
        panic!("depth")
    };
    assert_eq!(error.code, Code::CallDepthLimit);
    assert_eq!(error.word_version, Some(0));
    assert_eq!(error.fuel_used, 2);
    let Err(Error::Runtime(error)) = eval("begin true while repeat", Limits { fuel: 5, ..depth })
    else {
        panic!("fuel")
    };
    assert_eq!(error.code, Code::FuelExhausted);
    assert_eq!(error.fuel_used, 5);
}

#[test]
fn early_feedback_reports_branch_obligations() {
    let session = Session::new(Limits::default());
    let result = session.check(": choose ( bool -- i64 ) if 1 else");
    assert_eq!(result.state, CheckState::Incomplete);
    assert_eq!(result.stack, Vec::<Type>::new());
    assert!(
        result
            .obligations
            .iter()
            .any(|obligation| obligation.contains("branch"))
    );
    assert!(session.describe_word("choose").is_none());
}

#[test]
fn reports_the_effective_parser_nesting_limit() {
    let session = Session::new(Limits {
        nesting: usize::MAX,
        ..Limits::default()
    });
    assert_eq!(session.limits().nesting, 128);

    let session = Session::new(Limits {
        nesting: 1,
        ..Limits::default()
    });
    assert_eq!(session.limits().nesting, 1);
    let check = session.check("true if true if then then");
    assert_eq!(check.diagnostic.unwrap().code, Code::CompileLimit);
}
