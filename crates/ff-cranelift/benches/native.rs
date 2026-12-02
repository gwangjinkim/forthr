use ff_core::{Limits, Report, Session, Type, Value};
use std::hint::black_box;
use std::time::{Duration, Instant};

const N_SAMPLES: usize = 9;
const WARM_ITERATIONS: usize = 64;
const COLD_ITERATIONS: usize = 16;
const SOURCE: &str = include_str!("../../../benchmarks/filter-calls.ff");

fn main() {
    let limits = Limits::default();
    let mut session = Session::new(limits);
    let verified = session.compile(SOURCE, &[Type::I64; 2]).unwrap();
    let published = session.publish(verified).unwrap();
    let program = session.scalar_program(&published).unwrap();
    let native = ff_cranelift::compile(&program).unwrap();

    let inputs: Vec<_> = (0..WARM_ITERATIONS)
        .map(|index| {
            let index = index as i64;
            let n = 8192 + (index & 31);
            let cutoff = 4096 + (index & 63);
            [Value::I64(n), Value::I64(cutoff)]
        })
        .collect();
    let expected = (1_047_520, 9_716_928);
    assert_eq!(
        checked_total(&inputs, |input| native.run(input, limits).unwrap()),
        expected
    );
    if std::env::args().any(|argument| argument == "--test") {
        return;
    }
    let mut cold = Vec::new();
    let mut interpreted = Vec::new();
    let mut generated = Vec::new();
    for sample in 0..N_SAMPLES {
        let mut elapsed = Duration::ZERO;
        for _ in 0..COLD_ITERATIONS {
            let start = Instant::now();
            let next = ff_cranelift::compile(black_box(&program)).unwrap();
            elapsed += start.elapsed();
            assert_eq!(native.code_bytes(), next.code_bytes());
            black_box(next);
        }
        cold.push(elapsed.as_secs_f64() * 1e9 / COLD_ITERATIONS as f64);

        let mut baseline = || {
            let (elapsed, observed) =
                sample_warm(&inputs, |input| session.run(&published, input).unwrap());
            assert_eq!(observed, expected);
            interpreted.push(elapsed);
        };
        let mut compiled = || {
            let (elapsed, observed) =
                sample_warm(&inputs, |input| native.run(input, limits).unwrap());
            assert_eq!(observed, expected);
            generated.push(elapsed);
        };
        if sample % 2 == 0 {
            baseline();
            compiled();
        } else {
            compiled();
            baseline();
        }
    }
    println!("phase,samples,iterations,median_ns,mad_ns,min_ns,max_ns");
    statistics("cranelift_compile_finalize", cold, COLD_ITERATIONS);
    statistics("reference_warm", interpreted, WARM_ITERATIONS);
    statistics("cranelift_warm", generated, WARM_ITERATIONS);
    eprintln!(
        "checksum={} fuel={} machine_bytes={} generated_stack_allowance_bytes={}",
        expected.0,
        expected.1,
        native.code_bytes(),
        native.native_stack_bytes(),
    );
}

fn checked_total(
    inputs: &[[Value; 2]],
    mut operation: impl FnMut(&[Value; 2]) -> Report,
) -> (i64, u64) {
    inputs.iter().fold((0, 0), |(sum, charge), input| {
        let report = operation(black_box(input));
        let [Value::I64(result)] = report.stack.as_slice() else {
            panic!("benchmark stack shape")
        };
        (
            sum + black_box(*result),
            charge + black_box(report.fuel_used),
        )
    })
}

fn sample_warm(
    inputs: &[[Value; 2]],
    operation: impl FnMut(&[Value; 2]) -> Report,
) -> (f64, (i64, u64)) {
    let start = Instant::now();
    let observed = checked_total(inputs, operation);
    (
        start.elapsed().as_secs_f64() * 1e9 / inputs.len() as f64,
        observed,
    )
}

fn statistics(phase: &str, mut values: Vec<f64>, iterations: usize) {
    values.sort_unstable_by(f64::total_cmp);
    let median = values[values.len() / 2];
    let mut deviations: Vec<_> = values.iter().map(|value| (value - median).abs()).collect();
    deviations.sort_unstable_by(f64::total_cmp);
    println!(
        "{phase},{},{iterations},{median:.1},{:.1},{:.1},{:.1}",
        values.len(),
        deviations[deviations.len() / 2],
        values[0],
        values[values.len() - 1]
    );
}
