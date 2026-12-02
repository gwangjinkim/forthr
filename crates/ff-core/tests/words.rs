use ff_core::{Limits, Value, eval};

#[test]
fn w001_definitions_and_early_bindings() {
    let source = "
        : square ( i64 -- i64 ) dup * ;
        : sumsq ( i64 i64 -- i64 ) square swap square + ;
        : value ( -- i64 ) 1 ;
        : caller ( -- i64 ) value ;
        : value ( -- i64 ) 2 ;
        3 4 sumsq caller value
    ";
    let report = eval(source, Limits::default()).expect("definitions must execute");
    assert_eq!(report.stack, [Value::I64(25), Value::I64(1), Value::I64(2)]);
}

#[test]
fn invalid_submissions_do_not_change_a_session() {
    use ff_core::{CheckState, Code, Error, Session, Type};
    let mut session = Session::new(Limits::default());
    session.eval("true 11").unwrap();
    let check = session.check(": hidden ( i64 -- i64 ) drop + ;");
    assert_eq!(check.state, CheckState::Invalid);
    assert_eq!(check.diagnostic.unwrap().code, Code::StackUnderflow);
    assert!(session.describe_word("hidden").is_none());
    let Err(Error::Compile(error)) = session.eval(": hidden ( -- i64 ) 7 ; true +") else {
        panic!("compile")
    };
    assert_eq!(error.code, Code::TypeMismatch);
    assert!(session.describe_word("hidden").is_none());
    assert_eq!(session.stack(), [Value::Bool(true), Value::I64(11)]);
    let check = session.check(": good ( i64 -- i64 ) dup");
    assert_eq!(check.state, CheckState::Incomplete);
    assert_eq!(check.stack, [Type::I64, Type::I64]);
    assert!(check.applicable.iter().any(|word| word.name == "+"));
    assert!(!check.applicable.iter().any(|word| word.name == "and"));
    let Err(Error::Runtime(error)) = session.eval(": kept ( -- i64 ) 7 ; 1 . 1 0 /") else {
        panic!("runtime")
    };
    assert_eq!(error.output, "1 ");
    assert!(session.stack().is_empty());
    assert!(session.describe_word("kept").is_some());
}

#[test]
fn verified_artifacts_are_bound_to_one_dictionary() {
    use ff_core::{Code, Session};
    let mut first = Session::new(Limits::default());
    let mut second = Session::new(Limits::default());
    first.eval(": foo ( -- i64 ) 1 ;").unwrap();
    second.eval(": foo ( -- i64 ) 2 ;").unwrap();
    let module = first.compile("foo", &[]).unwrap();
    assert_eq!(
        second.publish(module).err().unwrap().code,
        Code::ContextMismatch
    );
    let module = first.compile("foo", &[]).unwrap();
    let published = first.publish(module).unwrap();
    assert_eq!(
        second.run(&published, &[]).unwrap_err().code,
        Code::ContextMismatch
    );
    first.eval(": foo ( -- i64 ) 3 ;").unwrap();
    assert_eq!(first.run(&published, &[]).unwrap().stack, [Value::I64(1)]);
}

#[test]
fn aggregate_limits_bound_retained_versions_and_verifier_work() {
    use ff_core::{CheckState, Code, Session};
    let limits = Limits {
        dictionary_versions: 2,
        compile_work: 8,
        ..Limits::default()
    };
    let mut session = Session::new(limits);
    session.eval(": x ( -- i64 ) 1 ;").unwrap();
    session.eval(": x ( -- i64 ) 2 ;").unwrap();
    assert_eq!(
        session.check(": x ( -- i64 ) 3 ;").diagnostic.unwrap().code,
        Code::CompileLimit
    );
    assert_eq!(
        session.check("1 2 3 4 5 6 7 8 9").state,
        CheckState::Invalid
    );
}

#[test]
fn scalar_standard_library_can_be_loaded_as_source() {
    let mut session = ff_core::Session::new(Limits::default());
    session
        .eval(include_str!("../../../stdlib/scalar.fth"))
        .unwrap();
    assert_eq!(session.eval("3 4 sumsq").unwrap().stack, [Value::I64(25)]);
}
