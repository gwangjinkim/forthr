use ff_core::{
    CheckState, Code, HostSpec, Limits, PublishedModule, Session, Signature, Type, Value,
};
use std::fmt::{Debug, Write};

const READINGS: [i64; 8] = [23, 30, 31, 34, 35, 41, 28, 44];
const DRAFT: &str = ": hot? ( i64 -- bool ) 35 if 0 > else drop false then ;";
const COUNTER: &str = r"
: count-hot ( buf-i64 -- i64 )
  0 swap dup buf.len
  ( Loop stack is count, buffer, remaining. )
  begin dup 0 > while
    1 -
    over over buf.get hot?
    if rot 1 + rot rot then
  repeat
  drop drop
;";

fn checked<T, E: Debug>(result: Result<T, E>) -> Result<T, String> {
    result.map_err(|error| format!("{error:?}"))
}

fn publish(
    session: &mut Session,
    source: &str,
    inputs: &[Type],
) -> Result<PublishedModule, String> {
    let module = checked(session.compile(source, inputs))?;
    checked(session.publish(module))
}

fn acquire_readings(limits: Limits) -> Result<Vec<Value>, String> {
    let mut intake = Session::new(limits);
    checked(intake.register_host(
        HostSpec {
            name: "sensor.read".into(),
            signature: Signature {
                inputs: vec![Type::I64],
                outputs: vec![Type::I64],
            },
            capability: "telemetry.read".into(),
            version: 1,
            max_cost: 1,
            deterministic: true,
        },
        |_| Ok(1),
        |args| {
            let [Value::I64(index)] = args else {
                return Err(Code::TypeMismatch);
            };
            let index = usize::try_from(*index).map_err(|_| Code::OutOfBounds)?;
            let reading = READINGS.get(index).ok_or(Code::OutOfBounds)?;
            Ok(vec![Value::I64(*reading)])
        },
    ))?;
    assert_eq!(
        intake.check("0 sensor.read").diagnostic.unwrap().code,
        Code::CapabilityDenied
    );
    checked(intake.set_capability("telemetry.read", true))?;
    let mut source = String::new();
    for index in 0..READINGS.len() {
        writeln!(source, "{index} sensor.read").expect("write to String");
    }
    let module = publish(&mut intake, &source, &[])?;
    let report = checked(intake.run(&module, &[]))?;
    assert_eq!(report.effects.host_calls, READINGS.len() as u64);
    checked(intake.set_capability("telemetry.read", false))?;
    let denied = intake
        .run(&module, &[])
        .expect_err("a revoked capability must stop the job");
    assert_eq!(
        (denied.code, denied.effects.host_calls),
        (Code::CapabilityDenied, 0)
    );
    println!(
        "Rust supplied {} readings and revoked access.",
        READINGS.len()
    );
    Ok(report.stack)
}

fn batch_source(count: usize) -> String {
    let mut source = format!("{count} buf.new\n");
    for index in (0..count).rev() {
        writeln!(source, "swap over {index} rot buf.set").expect("write to String");
    }
    source.push_str("dup deployed-count swap dup count-hot swap buf.free");
    source
}

fn main() -> Result<(), String> {
    let limits = Limits::default();
    let readings = acquire_readings(limits)?;
    let input_types: Vec<_> = readings.iter().map(|value| value.ty()).collect();
    let mut policies = Session::new(limits);
    checked(policies.eval(": hot? ( i64 -- bool ) 30 >= ;"))?;
    checked(policies.eval(COUNTER))?;
    checked(policies.eval(
        ": deployed-count ( buf-i64 -- i64 ) count-hot ; : deployed? ( i64 -- bool ) hot? ;",
    ))?;

    let version = policies
        .describe_word("hot?")
        .expect("deployed rule")
        .version;
    let check = policies.check(DRAFT);
    assert_eq!(check.state, CheckState::Invalid);
    assert!(
        check.applicable.iter().any(|word| word.name == ">="),
        "the checker should surface a comparison for two integers"
    );
    let error = check.diagnostic.expect("structured draft diagnostic");
    assert_eq!(error.code, Code::TypeMismatch);
    assert_eq!(error.expected, [Type::Bool]);
    assert_eq!(error.actual, [Type::I64]);
    assert_eq!(
        policies
            .describe_word("hot?")
            .expect("deployed rule")
            .version,
        version
    );
    println!(
        "Draft rejected at bytes {}–{}. if expected {:?} and received {:?}.",
        error.span.start, error.span.end, error.expected, error.actual
    );
    println!("The checker lists >= as applicable to the two integers on the stack.");

    checked(policies.eval(": hot? ( i64 -- bool ) 35 >= ;"))?;
    checked(policies.eval(COUNTER))?;
    let batch = batch_source(readings.len());
    let module = publish(&mut policies, &batch, &input_types)?;
    let original = policies.run_traced(&module, &readings);
    let report = original
        .result
        .as_ref()
        .map_err(|error| format!("{error:?}"))?;
    let count = |threshold| {
        READINGS
            .iter()
            .filter(|&&reading| reading >= threshold)
            .count() as i64
    };
    let (deployed, candidate) = (count(30), count(35));
    assert_eq!(report.stack, [Value::I64(deployed), Value::I64(candidate)]);
    assert_eq!(
        (report.effects.live_objects, report.effects.live_bytes),
        (0, 0)
    );
    println!(
        "Same batch produced {deployed} deployed alerts and {candidate} candidate alerts using {} fuel. All buffers freed.",
        report.fuel_used
    );

    let snapshot = checked(policies.snapshot())?;
    let hash = ff_core::snapshot_hash(&snapshot);
    let mut fresh = checked(Session::restore(&snapshot, Some(&hash), limits))?;
    let replay = publish(&mut fresh, &batch, &input_types)?;
    let replay = fresh.run_traced(&replay, &readings);
    assert!(!original.truncated && !replay.truncated);
    assert_eq!(original.result, replay.result);
    assert_eq!(original.events, replay.events);
    println!(
        "A fresh session reproduced the result and all {} trace events.",
        replay.events.len()
    );

    let short = Limits {
        fuel: readings.len() as u64 + 1,
        ..limits
    };
    let mut constrained = checked(Session::restore(&snapshot, Some(&hash), short))?;
    let constrained_batch = publish(&mut constrained, &batch, &input_types)?;
    let failure = constrained
        .run(&constrained_batch, &readings)
        .expect_err("fuel limit");
    assert_eq!(
        (failure.code, failure.effects.live_objects),
        (Code::FuelExhausted, 0)
    );
    println!(
        "With {} fuel, execution stopped before buffer allocation.",
        short.fuel
    );

    #[cfg(feature = "wasm")]
    {
        let portable = checked(policies.wasm_program(&module))?;
        let wasm = checked(ff_wasm::run(&portable, &readings, limits))?;
        assert_eq!(
            (&wasm.stack, wasm.fuel_used),
            (&report.stack, report.fuel_used)
        );
        assert_eq!(wasm.effects, report.effects);
        println!("Wasmtime matched the batch result, fuel and buffer effects");
    }
    #[cfg(feature = "jit")]
    {
        let scalar = publish(&mut policies, "dup deployed? swap hot?", &[Type::I64])?;
        let input = [Value::I64(31)];
        let reference = checked(policies.run(&scalar, &input))?;
        let program = checked(policies.scalar_program(&scalar))?;
        let native = checked(checked(ff_cranelift::compile(&program))?.run(&input, limits))?;
        assert_eq!(native.stack, [Value::Bool(true), Value::Bool(false)]);
        assert_eq!(
            (native.stack, native.fuel_used),
            (reference.stack, reference.fuel_used)
        );
        println!("Cranelift matched both scalar decisions at 31 degrees and their fuel");
    }
    Ok(())
}
