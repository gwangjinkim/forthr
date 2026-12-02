use ff_core::{Code, Limits, Report, RuntimeError, Session, Value};

fn both(
    source: &str,
    inputs: &[Value],
    limits: Limits,
) -> (Result<Report, RuntimeError>, Result<Report, RuntimeError>) {
    let mut session = Session::new(limits);
    let types: Vec<_> = inputs.iter().map(|value| value.ty()).collect();
    let module = session.compile(source, &types).unwrap();
    let module = session.publish(module).unwrap();
    let program = session.wasm_program(&module).unwrap();
    (
        ff_wasm::run(&program, inputs, limits),
        session.run(&module, inputs),
    )
}

fn equivalent(source: &str, inputs: &[Value], limits: Limits) -> Result<Report, RuntimeError> {
    let (actual, expected) = both(source, inputs, limits);
    let mut comparable = actual.clone();
    if let Ok(report) = &mut comparable {
        assert_eq!(report.engine, "wasmtime");
        report.engine = "reference";
    }
    assert_eq!(comparable, expected, "source: {source}");
    actual
}

#[test]
fn scalar_arithmetic_runs_as_wasm() {
    let limits = Limits::default();
    let result = equivalent("2 3 +", &[], limits).unwrap();
    assert_eq!(result.stack, [Value::I64(5)]);
    assert_eq!(result.fuel_used, 4);
    let result = equivalent(
        "2 3 +",
        &[],
        Limits {
            fuel: u64::MAX,
            ..limits
        },
    )
    .unwrap();
    assert_eq!(result.fuel_remaining, u64::MAX - 4);
    let result = equivalent(
        "rot over swap drop -7 3 / -7 3 mod 9223372036854775807 1 + negate true not false and true or",
        &[Value::I64(10), Value::Bool(false), Value::I64(30)],
        limits,
    )
    .unwrap();
    assert_eq!(
        result.stack,
        [
            Value::Bool(false),
            Value::I64(30),
            Value::I64(30),
            Value::I64(-2),
            Value::I64(-1),
            Value::I64(i64::MIN),
            Value::Bool(true),
        ]
    );
}

#[test]
fn branches_loops_and_immutable_calls_match_reference() {
    let source = ": countdown ( i64 -- i64 ) begin dup 0 > while 1 - repeat ; \
        : saved ( i64 -- i64 ) countdown ; : countdown ( i64 -- i64 ) drop 42 ; \
        true if 5 saved false if 9 + then else 7 then \
        begin 8 false while drop repeat 3 countdown";
    let result = equivalent(source, &[], Limits::default()).unwrap();
    assert_eq!(result.stack, [Value::I64(0), Value::I64(8), Value::I64(42)]);
    let result = equivalent(
        "begin begin false while repeat true if 1 else 2 then false while drop repeat",
        &[],
        Limits::default(),
    )
    .unwrap();
    assert_eq!(result.stack, [Value::I64(1)]);
    let result = equivalent("false if 3 . else 8 . then", &[], Limits::default()).unwrap();
    assert_eq!(result.output, "8 ");
}

#[test]
fn semantic_failure_order_and_committed_output_match_reference() {
    let cases = [
        ("5 . 1 0 /", Limits::default(), Code::DivisionByZero),
        (
            "5 . -9223372036854775808 -1 mod",
            Limits::default(),
            Code::IntegerOverflow,
        ),
        (
            "5 . -9223372036854775808 -1 /",
            Limits::default(),
            Code::IntegerOverflow,
        ),
        (
            "5 . 123 .",
            Limits {
                output_bytes: 2,
                ..Limits::default()
            },
            Code::OutputLimit,
        ),
        (
            "1 2 3 drop drop drop",
            Limits {
                operand_stack: 2,
                ..Limits::default()
            },
            Code::StackLimit,
        ),
        (
            "5 . 1 2 3",
            Limits {
                fuel: 4,
                ..Limits::default()
            },
            Code::FuelExhausted,
        ),
        (
            "begin true while repeat",
            Limits {
                fuel: 5,
                ..Limits::default()
            },
            Code::FuelExhausted,
        ),
        (
            ": again ( -- ) recurse ; again",
            Limits::default(),
            Code::CallDepthLimit,
        ),
        (
            ": leaf ( -- ) ; : mid ( -- ) leaf ; mid",
            Limits {
                call_frames: 2,
                ..Limits::default()
            },
            Code::CallDepthLimit,
        ),
        (
            "",
            Limits {
                call_frames: 0,
                fuel: 0,
                ..Limits::default()
            },
            Code::FuelExhausted,
        ),
        (
            "",
            Limits {
                call_frames: 0,
                ..Limits::default()
            },
            Code::CallDepthLimit,
        ),
    ];
    for (source, limits, code) in cases {
        assert_eq!(equivalent(source, &[], limits).unwrap_err().code, code);
    }
    let limited = Limits {
        operand_stack: 0,
        ..Limits::default()
    };
    let err = equivalent("drop", &[Value::I64(8)], limited).unwrap_err();
    assert_eq!((err.code, err.fuel_used), (Code::StackLimit, 2));
}

#[test]
fn watchdog_failure_and_unverified_inputs_are_distinct() {
    let limits = Limits::default();
    let mut session = Session::new(limits);
    let module = session.compile("2 +", &[ff_core::Type::I64]).unwrap();
    let module = session.publish(module).unwrap();
    let program = session.scalar_program(&module).unwrap();
    let wrong = ff_wasm::run(&program, &[Value::Bool(true)], limits).unwrap_err();
    assert_eq!(wrong.code, Code::TypeMismatch);
    assert_eq!(wrong.fuel_used, 0);
    let watchdog = ff_wasm::run_with_watchdog(&program, &[Value::I64(3)], limits, 0).unwrap_err();
    assert_eq!(watchdog.code, Code::EngineResourceLimit);
    assert_eq!(watchdog.fuel_used, 0);

    let module = session.compile("5 . begin true while repeat", &[]).unwrap();
    let module = session.publish(module).unwrap();
    let program = session.scalar_program(&module).unwrap();
    let watchdog = ff_wasm::run_with_watchdog(&program, &[], limits, 256).unwrap_err();
    assert_eq!(watchdog.code, Code::EngineResourceLimit);
    assert_eq!(watchdog.output, "5 ");
    assert!((3..limits.fuel).contains(&watchdog.fuel_used));

    let module = session
        .compile("3 buf.new drop begin true while repeat", &[])
        .unwrap();
    let module = session.publish(module).unwrap();
    let program = session.wasm_program(&module).unwrap();
    let watchdog = ff_wasm::run_with_watchdog(&program, &[], limits, 256).unwrap_err();
    assert_eq!(watchdog.code, Code::EngineResourceLimit);
    assert_eq!(watchdog.effects.live_bytes, 24);
    assert!((5..limits.fuel).contains(&watchdog.fuel_used));
}

#[test]
fn deterministic_integer_cases_match_independent_wrapping_arithmetic() {
    use std::fmt::Write as _;

    let mut state = 0x7693d434528678ddu64;
    let mut next = || {
        state = state
            .wrapping_mul(2862933555777941757)
            .wrapping_add(3037000493);
        state as i64
    };
    let mut source = String::new();
    let mut expected = Vec::new();
    for _ in 0..32 {
        let left = next();
        let right = next();
        writeln!(source, "{left} {right} * {right} + {right} {left} <").unwrap();
        expected.push(Value::I64(left.wrapping_mul(right).wrapping_add(right)));
        expected.push(Value::Bool(right < left));
    }
    let report = equivalent(&source, &[], Limits::default()).unwrap();
    assert_eq!(report.stack, expected);
}

#[test]
fn managed_buffers_match_reference_through_typed_internal_calls() {
    let limits = Limits::default();
    let report = equivalent(
        ": stash ( buf-i64 -- buf-i64 i64 ) dup 0 42 buf.set dup 0 buf.get ; \
         3 buf.new stash swap buf.free",
        &[],
        limits,
    )
    .unwrap();
    assert_eq!(report.stack, [Value::I64(42)]);
    assert_eq!(report.effects.live_objects, 0);
    assert_eq!(report.effects.live_bytes, 0);

    let report = equivalent("2 buf.new buf.len", &[], limits).unwrap();
    assert_eq!(report.stack, [Value::I64(2)]);
    assert_eq!(report.effects.live_objects, 1);
    assert_eq!(report.effects.live_bytes, 16);
}

#[test]
fn buffer_failures_preserve_canonical_fuel_and_committed_effects() {
    let limits = Limits::default();
    let stale = equivalent(
        "1 . 1 buf.new dup buf.free 1 buf.new buf.free -1 buf.get",
        &[],
        limits,
    )
    .unwrap_err();
    assert_eq!(stale.code, Code::StaleHandle);
    assert_eq!(stale.output, "1 ");
    assert_eq!(stale.effects.live_objects, 0);

    let bounds = equivalent("2 buf.new 2 buf.get", &[], limits).unwrap_err();
    assert_eq!(bounds.code, Code::OutOfBounds);
    assert_eq!(bounds.effects.live_bytes, 16);

    for (fuel, code, fuel_remaining) in [(6, Code::FuelExhausted, 2), (7, Code::HeapLimit, 0)] {
        let failure = equivalent(
            "5 . 3 buf.new buf.free",
            &[],
            Limits {
                heap_bytes: 0,
                fuel,
                ..limits
            },
        )
        .unwrap_err();
        assert_eq!(failure.code, code);
        assert_eq!(failure.fuel_remaining, fuel_remaining);
        assert_eq!(failure.output, "5 ");
        assert_eq!(failure.effects.live_objects, 0);
    }
    let objects = equivalent(
        "0 buf.new buf.free",
        &[],
        Limits {
            objects: 0,
            ..limits
        },
    )
    .unwrap_err();
    assert_eq!(objects.code, Code::HeapLimit);
}

#[test]
fn the_public_wasm_stack_never_imports_or_exports_buffer_tokens() {
    let mut session = Session::new(Limits::default());
    let output = session.compile("1 buf.new", &[]).unwrap();
    let output = session.publish(output).unwrap();
    assert_eq!(
        session.wasm_program(&output).unwrap_err(),
        Code::BackendUnsupported
    );
    let input = session
        .compile("buf.free", &[ff_core::Type::BufI64])
        .unwrap();
    let input = session.publish(input).unwrap();
    assert_eq!(
        session.wasm_program(&input).unwrap_err(),
        Code::BackendUnsupported
    );
}
