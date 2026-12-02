use ff_core::{Limits, PublishedModule, Report, Session, Type, Value};
use std::hint::black_box;
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
enum Workload {
    Scalar,
    Filter,
    Calls,
    Buffer,
}

const WORKLOADS: [Workload; 4] = [
    Workload::Scalar,
    Workload::Filter,
    Workload::Calls,
    Workload::Buffer,
];
const COLD_ITERATIONS: usize = 128;

struct Input {
    arguments: Vec<Value>,
    expected: i64,
    fuel: u64,
}

impl Workload {
    fn name(self) -> &'static str {
        match self {
            Self::Scalar => "scalar",
            Self::Filter => "filter",
            Self::Calls => "filter_calls",
            Self::Buffer => "buffer",
        }
    }

    fn source(self) -> &'static str {
        match self {
            Self::Scalar => include_str!("../../../benchmarks/scalar.ff"),
            Self::Filter => include_str!("../../../benchmarks/filter.ff"),
            Self::Calls => include_str!("../../../benchmarks/filter-calls.ff"),
            Self::Buffer => include_str!("../../../benchmarks/buffer.ff"),
        }
    }

    fn input_types(self) -> &'static [Type] {
        if matches!(self, Self::Buffer) {
            &[Type::I64]
        } else {
            &[Type::I64, Type::I64]
        }
    }

    fn warm_iterations(self) -> usize {
        match self {
            Self::Scalar => 20_000,
            Self::Filter | Self::Calls => 64,
            Self::Buffer => 32,
        }
    }

    fn input(self, index: usize) -> Input {
        let index = i64::try_from(index).unwrap();
        match self {
            Self::Scalar => {
                let x = 2_013_001_853i64.wrapping_mul(index + 40);
                let y = i64::MAX.wrapping_sub(index);
                Input {
                    arguments: vec![Value::I64(x), Value::I64(y)],
                    expected: x.wrapping_mul(x).wrapping_add(y).wrapping_mul(3),
                    fuel: 7,
                }
            }
            Self::Filter | Self::Calls => {
                let n = 8192 + (index & 31);
                let cutoff = 4096 + (index & 63);
                let higher = n - cutoff;
                let per_item = if matches!(self, Self::Calls) { 18 } else { 16 };
                Input {
                    arguments: vec![Value::I64(n), Value::I64(cutoff)],
                    expected: n + 2 * higher,
                    fuel: u64::try_from(12 + per_item * n + higher).unwrap(),
                }
            }
            Self::Buffer => {
                let n = 4096 + (index & 31);
                Input {
                    arguments: vec![Value::I64(n)],
                    expected: n,
                    fuel: u64::try_from(13 + 19 * n).unwrap(),
                }
            }
        }
    }
}

fn prepare(workload: Workload) -> (Session, PublishedModule) {
    let mut session = Session::new(Limits::default());
    let verified = session
        .compile(black_box(workload.source()), workload.input_types())
        .expect("verify benchmark source");
    let published = session.publish(verified).expect("publish benchmark source");
    (session, published)
}

fn run(session: &mut Session, module: &PublishedModule, input: &Input) -> (i64, u64) {
    let Report {
        stack,
        output,
        fuel_used,
        fuel_remaining,
        engine,
        ..
    } = session
        .run(module, black_box(&input.arguments))
        .expect("run benchmark source");
    assert!(output.is_empty());
    assert_eq!(engine, "reference");
    assert_eq!(fuel_remaining + fuel_used, session.limits().fuel);
    let [Value::I64(answer)] = stack.as_slice() else {
        panic!("expected one i64 benchmark result")
    };
    (black_box(*answer), black_box(fuel_used))
}

fn validate(workload: Workload) {
    let (mut session, module) = prepare(workload);
    for index in [0, 1, 31, 63] {
        let input = workload.input(index);
        assert_eq!(
            run(&mut session, &module, &input),
            (input.expected, input.fuel),
            "{} at input {index}",
            workload.name()
        );
    }
}

fn warm(workload: Workload, inputs: &[Input], repetitions: usize) -> (Vec<f64>, (i64, u64)) {
    let (mut session, module) = prepare(workload);
    let expected = inputs.iter().fold((0i64, 0), |(sum, fuel), input| {
        (sum.wrapping_add(input.expected), fuel + input.fuel)
    });

    for input in inputs.iter().take(4) {
        assert_eq!(
            run(&mut session, &module, input),
            (input.expected, input.fuel)
        );
    }

    let mut samples = Vec::with_capacity(repetitions);
    for _ in 0..repetitions {
        let start = Instant::now();
        let observed = inputs.iter().fold((0i64, 0), |(sum, fuel), input| {
            let (value, charge) = run(&mut session, &module, input);
            (sum.wrapping_add(value), fuel + charge)
        });
        samples.push(per_iteration(start.elapsed(), inputs.len()));
        assert_eq!(observed, expected);
    }
    (samples, expected)
}

fn cold(workload: Workload, input: &Input, repetitions: usize) -> (Vec<f64>, Vec<f64>) {
    let mut compile = Vec::with_capacity(repetitions);
    let mut first = Vec::with_capacity(repetitions);
    for _ in 0..repetitions {
        let mut compile_elapsed = Duration::ZERO;
        let mut first_elapsed = Duration::ZERO;
        for _ in 0..COLD_ITERATIONS {
            let start = Instant::now();
            let (mut session, published) = prepare(workload);
            compile_elapsed += start.elapsed();

            let start = Instant::now();
            let observed = run(&mut session, &published, input);
            first_elapsed += start.elapsed();
            assert_eq!(observed, (input.expected, input.fuel));
        }
        compile.push(per_iteration(compile_elapsed, COLD_ITERATIONS));
        first.push(per_iteration(first_elapsed, COLD_ITERATIONS));
    }
    (compile, first)
}

fn host_filter(n: i64, cutoff: i64) -> i64 {
    (1..=n)
        .map(|score| if score > cutoff { 3 } else { 1 })
        .sum()
}

fn rust_filter(inputs: &[Input], repetitions: usize, expected: i64) -> Vec<f64> {
    let mut samples = Vec::with_capacity(repetitions);
    for _ in 0..repetitions {
        let start = Instant::now();
        let observed = inputs.iter().fold(0i64, |sum, input| {
            let [Value::I64(n), Value::I64(cutoff)] = black_box(input.arguments.as_slice()) else {
                panic!("expected filter inputs")
            };
            sum.wrapping_add(black_box(host_filter(*n, *cutoff)))
        });
        samples.push(per_iteration(start.elapsed(), inputs.len()));
        assert_eq!(observed, expected);
    }
    samples
}

fn per_iteration(time: Duration, iterations: usize) -> f64 {
    time.as_secs_f64() * 1e9 / iterations as f64
}

fn statistics(workload: &str, phase: &str, mut samples: Vec<f64>, iterations: usize) {
    samples.sort_unstable_by(f64::total_cmp);
    let median = samples[samples.len() / 2];
    let mut deviations: Vec<_> = samples
        .iter()
        .map(|sample| (sample - median).abs())
        .collect();
    deviations.sort_unstable_by(f64::total_cmp);
    let mad = deviations[deviations.len() / 2];
    println!(
        "{workload},{phase},{},{iterations},{median:.1},{mad:.1},{:.1},{:.1}",
        samples.len(),
        samples[0],
        samples[samples.len() - 1]
    );
}

fn main() {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    let option = |flag| {
        arguments
            .windows(2)
            .find_map(|pair| (pair[0] == flag).then_some(pair[1].as_str()))
    };
    let selected = option("--only");
    let verify_only = arguments.iter().any(|argument| argument == "--test");
    let warm_only = arguments.iter().any(|argument| argument == "--warm-only");
    let repetitions = option("--samples")
        .map(|count| count.parse::<usize>().expect("invalid sample count"))
        .unwrap_or(9);
    assert!((1..=101).contains(&repetitions));

    if !verify_only {
        println!("workload,phase,samples,iterations,median_ns,mad_ns,min_ns,max_ns");
    }
    for workload in WORKLOADS {
        let name = workload.name();
        if selected.is_some_and(|selected| selected != name) {
            continue;
        }
        validate(workload);
        if verify_only {
            continue;
        }
        let iterations = workload.warm_iterations();
        let inputs: Vec<_> = (0..iterations).map(|index| workload.input(index)).collect();
        let (samples, (checksum, fuel)) = warm(workload, &inputs, repetitions);
        statistics(name, "reference_warm", samples, iterations);
        eprintln!("{name} warm sample checked checksum={checksum} fuel={fuel}");
        if !warm_only {
            let (compile, first) = cold(workload, &inputs[0], repetitions);
            statistics(name, "fresh_compile_publish", compile, COLD_ITERATIONS);
            statistics(name, "first_run", first, COLD_ITERATIONS);
            if matches!(workload, Workload::Filter) {
                statistics(
                    name,
                    "rust_unmetered_warm",
                    rust_filter(&inputs, repetitions, checksum),
                    iterations,
                );
            }
        }
    }
}
