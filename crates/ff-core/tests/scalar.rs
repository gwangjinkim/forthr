use ff_core::{Code, Error, Limits, Value, eval};

#[test]
fn l001_typed_addition() {
    let result = eval("2 3 +", Limits::default()).expect("addition must execute");
    assert_eq!(result.stack, [Value::I64(5)]);
    assert_eq!(result.fuel_used, 4);
}

fn compile_code(source: &str) -> Code {
    match eval(source, Limits::default()).unwrap_err() {
        Error::Compile(error) => error.code,
        other => panic!("expected compile error, got {other:?}"),
    }
}

#[test]
fn scalar_arithmetic_and_shuffles() {
    for (source, expected) in [
        ("7 3 -", vec![Value::I64(4)]),
        ("9223372036854775807 1 +", vec![Value::I64(i64::MIN)]),
        ("-9223372036854775808 negate", vec![Value::I64(i64::MIN)]),
        ("-7 3 / -7 3 mod", vec![Value::I64(-2), Value::I64(-1)]),
        (
            "10 true 30 rot",
            vec![Value::Bool(true), Value::I64(30), Value::I64(10)],
        ),
        (
            "10 true over swap",
            vec![Value::I64(10), Value::I64(10), Value::Bool(true)],
        ),
        ("2 3 < true and false or not", vec![Value::Bool(false)]),
    ] {
        assert_eq!(
            eval(source, Limits::default()).unwrap().stack,
            expected,
            "{source}"
        );
    }
}

#[test]
fn scalar_compile_failures() {
    assert_eq!(compile_code("7 . true 1 +"), Code::TypeMismatch);
    assert_eq!(compile_code("+"), Code::StackUnderflow);
    assert_eq!(compile_code("9223372036854775808"), Code::IntegerOverflow);
    assert_eq!(compile_code("6 (unclosed"), Code::Incomplete);
    assert_eq!(compile_code("6 )"), Code::ParseError);
    assert_eq!(compile_code("6 α"), Code::LexError);
    assert_eq!(
        eval("6(λ)2 +\\ ignored", Limits::default()).unwrap().stack,
        [Value::I64(8)]
    );
}

#[test]
fn division_traps_preserve_output_and_spend_reserved_fuel() {
    for (source, code) in [
        ("1 . 2 0 /", Code::DivisionByZero),
        ("1 . 2 0 mod", Code::DivisionByZero),
        ("1 . -9223372036854775808 -1 /", Code::IntegerOverflow),
        ("1 . -9223372036854775808 -1 mod", Code::IntegerOverflow),
    ] {
        let Err(Error::Runtime(error)) = eval(source, Limits::default()) else {
            panic!("expected runtime trap for {source}");
        };
        assert_eq!(error.code, code);
        assert_eq!(error.output, "1 ");
        assert_eq!(error.fuel_used, 5);
    }
}

#[test]
fn fuel_and_output_limits_precede_effects() {
    let limits = Limits {
        fuel: 3,
        ..Limits::default()
    };
    let Err(Error::Runtime(error)) = eval("2 3 +", limits) else {
        panic!("fuel")
    };
    assert_eq!(error.code, Code::FuelExhausted);
    assert_eq!(error.fuel_remaining, 3);
    assert_eq!(error.span.start, 0);
    assert_eq!(
        eval("2 3 +", Limits { fuel: 4, ..limits })
            .unwrap()
            .fuel_remaining,
        0
    );
    let Err(Error::Runtime(error)) = eval("1 .", Limits { fuel: 1, ..limits }) else {
        panic!("effect")
    };
    assert_eq!(error.span.start, 2);
    assert!(error.output.is_empty());
    let Err(Error::Runtime(error)) = eval(
        "1 . 22 .",
        Limits {
            output_bytes: 4,
            ..Limits::default()
        },
    ) else {
        panic!("output")
    };
    assert_eq!(error.code, Code::OutputLimit);
    assert_eq!(error.output, "1 ");
}

#[test]
fn logical_operand_growth_occurs_at_canonical_operation() {
    let limits = Limits {
        operand_stack: 2,
        fuel: 7,
        ..Limits::default()
    };
    let Err(Error::Runtime(error)) = eval("1 2 3 drop drop drop", limits) else {
        panic!("stack")
    };
    assert_eq!(error.code, Code::StackLimit);
    assert_eq!(error.span.start, 4);
    assert_eq!(error.fuel_used, 7);
}
