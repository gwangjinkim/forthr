use ff_core::{Code, Limits, Session, Type, Value};

fn compare(source: &str, inputs: &[Value], limits: Limits) {
    let mut session = Session::new(limits);
    let types: Vec<_> = inputs.iter().map(|value| value.ty()).collect();
    let verified = session.compile(source, &types).unwrap();
    let published = session.publish(verified).unwrap();
    let projection = session.scalar_program(&published).unwrap();
    let compiled = ff_cranelift::compile(&projection).expect("supported verified scalar program");
    let actual = compiled.run(inputs, limits);
    let expected = session.run(&published, inputs);
    match (actual, expected) {
        (Ok(mut actual), Ok(expected)) => {
            assert_eq!(actual.engine, "cranelift");
            actual.engine = "reference";
            assert_eq!(actual, expected);
        }
        (actual, expected) => assert_eq!(actual, expected, "{source}"),
    }
}

#[test]
fn scalar_arithmetic_matches_reference() {
    let limits = Limits::default();
    compare(
        "swap dup * + 3 *",
        &[Value::I64(i64::MIN), Value::I64(i64::MAX)],
        limits,
    );
    compare(
        "not and or",
        &[Value::Bool(false), Value::Bool(true), Value::Bool(true)],
        limits,
    );
    for source in [
        "-7 3 /",
        "-7 3 mod",
        "2 0 /",
        "-9223372036854775808 -1 /",
        "-9223372036854775808 -1 mod",
    ] {
        compare(source, &[], limits);
    }
}

#[test]
fn branches_loops_and_calls_preserve_canonical_observations() {
    let filter = include_str!("../../../benchmarks/filter-calls.ff");
    for inputs in [[3, 0], [3, 3], [0, 0], [64, 32]] {
        compare(filter, &inputs.map(Value::I64), Limits::default());
    }
    let trap = "if 2 0 / else 4 then";
    compare(trap, &[Value::Bool(false)], Limits::default());
    compare(trap, &[Value::Bool(true)], Limits::default());
    compare(
        "begin true while repeat",
        &[],
        Limits {
            fuel: 19,
            ..Limits::default()
        },
    );
}

#[test]
fn fuel_and_logical_resource_checks_keep_location_and_precedence() {
    for (fuel, operand_stack, call_frames) in [(3, 1, 0), (4, 1, 0), (4, 1, 1), (4, 2, 1)] {
        compare(
            "2 3 +",
            &[],
            Limits {
                fuel,
                operand_stack,
                call_frames,
                ..Limits::default()
            },
        );
    }
    compare(
        "1 2 3 drop drop drop",
        &[],
        Limits {
            operand_stack: 2,
            ..Limits::default()
        },
    );
    let chain =
        ": leaf ( i64 -- i64 ) 1 + ; : mid ( i64 -- i64 ) leaf ; : head ( i64 -- i64 ) mid ; head";
    for call_frames in [1, 3, 4] {
        compare(
            chain,
            &[Value::I64(41)],
            Limits {
                call_frames,
                ..Limits::default()
            },
        );
    }
    let syntax = ": grow ( i64 -- i64 ) dup + ; grow";
    compare(
        syntax,
        &[Value::I64(1)],
        Limits {
            operand_stack: 1,
            ..Limits::default()
        },
    );
}

#[test]
fn compiled_code_owns_immutable_word_versions() {
    let limits = Limits::default();
    let compiled = {
        let mut session = Session::new(limits);
        let old = session
            .compile(": answer ( -- i64 ) 1 ; answer", &[])
            .unwrap();
        let old = session.publish(old).unwrap();
        let program = session.scalar_program(&old).unwrap();
        let compiled = ff_cranelift::compile(&program).unwrap();
        let new = session
            .compile(": answer ( -- i64 ) 2 ; answer", &[])
            .unwrap();
        let new = session.publish(new).unwrap();
        assert_eq!(session.run(&new, &[]).unwrap().stack, [Value::I64(2)]);
        compiled
    };
    assert_eq!(compiled.run(&[], limits).unwrap().stack, [Value::I64(1)]);
}

#[test]
fn recursion_and_output_are_explicitly_unsupported() {
    for source in ["1 .", ": recurse_forever ( -- ) recurse ; recurse_forever"] {
        let mut session = Session::new(Limits::default());
        let verified = session.compile(source, &[]).unwrap();
        let published = session.publish(verified).unwrap();
        let program = session.scalar_program(&published).unwrap();
        assert_eq!(
            ff_cranelift::compile(&program).err(),
            Some(Code::BackendUnsupported)
        );
    }
}

#[test]
fn malformed_embedding_input_is_rejected_before_entering_native_code() {
    let mut session = Session::new(Limits::default());
    let verified = session.compile("2 +", &[Type::I64]).unwrap();
    let published = session.publish(verified).unwrap();
    let program = session.scalar_program(&published).unwrap();
    let compiled = ff_cranelift::compile(&program).unwrap();
    let limits = Limits {
        fuel: 0,
        ..Limits::default()
    };
    let error = compiled.run(&[Value::Bool(true)], limits).unwrap_err();
    assert_eq!(error.code, Code::TypeMismatch);
    assert_eq!(error.fuel_used, 0);
}

#[test]
fn generated_programs_match_independent_wrapping_oracles() {
    let limits = Limits::default();
    let mut seed = 0x92f8_a67b_1045_3774_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as i64
    };
    for _ in 0..20 {
        let bias = next();
        let factor = next();
        let source = format!("dup 0 < if {bias} + else {bias} - then {factor} *");
        let mut session = Session::new(limits);
        let verified = session.compile(&source, &[Type::I64]).unwrap();
        let published = session.publish(verified).unwrap();
        let program = session.scalar_program(&published).unwrap();
        let compiled = ff_cranelift::compile(&program).unwrap();
        for input in [i64::MIN, i64::MAX, 0, next(), next(), next()] {
            let inputs = [Value::I64(input)];
            let actual = compiled.run(&inputs, limits).unwrap();
            let reference = session.run(&published, &inputs).unwrap();
            let expected = if input < 0 {
                input.wrapping_add(bias)
            } else {
                input.wrapping_sub(bias)
            }
            .wrapping_mul(factor);
            assert_eq!(actual.stack, [Value::I64(expected)]);
            assert_eq!(actual.stack, reference.stack);
            assert_eq!(actual.fuel_used, 9 + u64::from(input < 0));
            assert_eq!(actual.fuel_used, reference.fuel_used);
        }
    }
}

#[test]
fn dynamic_division_and_boolean_bits_follow_reference() {
    let limits = Limits::default();
    for (left, right) in [(i64::MIN, -1), (2, 0), (-7, 3), (7, -3)] {
        for source in ["/", "mod"] {
            compare(source, &[Value::I64(left), Value::I64(right)], limits);
        }
    }
    compare(
        "swap over rot",
        &[Value::I64(41), Value::Bool(true), Value::Bool(false)],
        limits,
    );
}

#[test]
fn spilling_native_code_executes_on_bounded_worker_stack() {
    let limits = Limits::default();
    let mut session = Session::new(limits);
    let verified = session.compile("1 +", &[Type::I64; 48]).unwrap();
    let published = session.publish(verified).unwrap();
    let program = session.scalar_program(&published).unwrap();
    let compiled = ff_cranelift::compile(&program).unwrap();
    assert!(compiled.native_stack_bytes() <= 4096);
    assert!((1..=256 * 1024).contains(&compiled.code_bytes()));

    let inputs = [Value::I64(2); 48];
    let expected = session.run(&published, &inputs).unwrap();
    let result = std::thread::Builder::new()
        .stack_size(64 * 1024)
        .spawn(move || compiled.run(&inputs, limits))
        .unwrap()
        .join()
        .unwrap()
        .unwrap();
    assert_eq!(result.stack, expected.stack);
    assert_eq!(result.fuel_used, expected.fuel_used);
}

#[test]
fn excessive_virtual_depth_is_outside_the_native_profile() {
    let source = ["0 ".repeat(65), "drop ".repeat(65)].concat();
    let mut session = Session::new(Limits::default());
    let verified = session.compile(&source, &[]).unwrap();
    let published = session.publish(verified).unwrap();
    assert!(session.run(&published, &[]).is_ok());
    let program = session.scalar_program(&published).unwrap();
    assert_eq!(
        ff_cranelift::compile(&program).err(),
        Some(Code::BackendUnsupported)
    );
}

#[test]
fn guest_names_never_select_native_symbols() {
    let limits = Limits::default();
    compare(": malloc ( -- i64 ) 41 1 + ; malloc", &[], limits);
    let session = Session::new(limits);
    assert_eq!(
        session.compile("malloc", &[]).err().unwrap().code,
        Code::UnknownWord
    );
}
