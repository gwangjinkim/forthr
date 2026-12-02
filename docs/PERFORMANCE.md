# Reference interpreter performance

For the conventional `forth standard` mode, see the separate [Forth 2012 cross-engine measurements](PERFORMANCE-FORTH2012.md).

The threshold filter processed 8,192–8,223 scores in **0.801 ms per invocation** at the median, approximately 98 ns per score. Compile and publication took 2.32 µs. The repeated checked filter spends over 99% of these two measured phases in execution. This is a workload for testing native scalar lowering. Its practical latency target remains unmeasured.

| Workload | Warm median | Warm MAD | Fresh compile and publication | First run |
| --- | ---: | ---: | ---: | ---: |
| Wrapping scalar arithmetic | 137 ns | 12 ns | 495 ns | 161 ns |
| Threshold filter | 0.801 ms | 3.2 µs | 2.32 µs | 0.799 ms |
| Threshold filter with guest calls | 0.861 ms | 1.1 µs | 2.97 µs | 0.863 ms |
| Checked buffer set and get | 0.323 ms | 1.0 µs | 2.36 µs | 0.324 ms |

The filter weighs scores above a runtime cutoff by 3 and other scores by 1. The call workload moves the same branch into an independently verified word. The buffer workload allocates and checks 4,096–4,127 i64 elements, writes and reads each element, then frees the handle. The scalar calculation exercises signed wrapping using runtime arguments.

The matched filter batch returned a checksum of 1,047,520 over 64 varied invocations. The inline version spent 8,666,368 language fuel units and the call version spent 9,716,928. The scalar checksum was 5,080,347,523,406,651,232 with 140,000 fuel units over 20,000 invocations. The buffer checksum was 131,568 with 2,500,208 units over 32 invocations. A Rust formula supplies independent expected outputs. The harness counts canonical charges separately from that formula and verifies typed results, output, and fuel accounting.

The direct Rust implementation of the filter ran in 1.93 µs median per invocation. Gforth 0.7.3 ran the same guest arithmetic and branches over 64-bit cells in 96.7 µs median per invocation, with 0.7 µs median absolute deviation and a 95.1–115.4 µs range. Both reproduced the filter checksum. These are unmetered application and traditional Forth baselines. They do not pay the same language checks, capability restrictions or fuel costs. Raw Gforth sample totals in microseconds were 6188, 6208, 6174, 6292, 7387, 6085, 6233, 6121 and 6172.

## Interpreter experiment

A scratch variant skipped the fuel-reservation function on uncharged operations. It passed all 26 release reference tests in the measured core and reproduced every benchmark checksum and fuel total. An interleaved baseline/variant/variant/baseline sequence showed higher median time for the variant in both filter, call and buffer runs. The scalar timings overlapped across sequence positions. The reference keeps its uniform reservation path. See [sample summaries](../benchmarks/nonzero-charge-aarch64-macos.csv).

System sampling was attempted twice. The sandbox denied the Instruments cache creation needed by `xctrace` and `sample` could not attach to its sibling benchmark process. Attribution here uses the measured phase and workload comparisons. No stack-sampling result is claimed.

## Reproduction and environment

```sh
cargo bench --locked --offline -p forthr-core --bench reference
cargo bench --locked --offline -p forthr-core --bench reference -- --only filter --warm-only
gforth benchmarks/filter.gforth.fs -e '1 cells . cr : samples 9 0 do 64 filter-sample loop ; samples bye'
```

Use the pinned Rust toolchain via the rustup shims. The measured copy was built on macOS 15.5 (24F74), Apple M3 Max (12 performance and 4 efficiency cores), 128 GB RAM, AC power. Thermal readings were unavailable. Rust and Cargo were 1.99.0, target `aarch64-apple-darwin`, with Cargo's default optimized benchmark profile and no extra Rust flags. The locked dependency graph's SHA-256 was `147b7c74addc7a22f1c1bac08585bf5be49a1b0fb3cd734b280cc80d786ce793`. At copy time the branch head was `d483a2d`, and the reference engine source included in-progress control flow and buffer commits. The measured `engine.rs` SHA-256 was `3e7faaa6ea0e79c40d05ac5b9f4cec4981a504915a1a54e92f434a35a99e7c5c`.

See [timings and dispersion](../benchmarks/reference-aarch64-macos.csv) for the nine-sample medians, median absolute deviations and ranges. A sample averages its invocations. Fresh sessions for compile and first-run samples share an already-running process. Process startup, profiling attribution, memory use, other machines and equivalent backend timings were outside this measurement.

## Cranelift scalar experiment

The native backend ran the threshold filter with guest calls in **30.9 µs per invocation** at the median, versus **897 µs** for the paired reference interpreter on the same workload. Each run used the same reference-oracle inputs and reproduced the checksum of 1,047,520 and charge of 9,716,928 over 64 invocations. This was about 29× faster on the tested checked scalar workload. It does not measure buffer or host work.

The median native compilation and finalization time was 396 µs after portable projection, with 4.1 µs median absolute deviation. The 716-byte generated body reported a 256-byte native frame allowance. This code size excludes metadata, runtime libraries and page-mapping overhead. The benchmark alternated the order of warmed engine samples and reports compile samples separately. See the [native sample summaries](../benchmarks/cranelift-aarch64-macos.csv).

```sh
cargo bench --locked --offline -p forthr-cranelift --bench native
```

The native runs used the same macOS AArch64 machine and pinned toolchain as above, with Cranelift 0.135.10 and the locked graph SHA-256 `1d4f6c51c9903142162125694fc3c5baac94c0b6fb85cb3bde7b478f9397d18b`. Linux x86-64 and allocation and process startup were not measured. The local Docker socket and Podman machine were inaccessible from the sandbox.

## SBCL external baseline

SBCL 2.6.9 on the same macOS arm64 machine ran the 64-input threshold batch with checked signed 63-bit fixnums at speed 3 and safety 3. The equivalent input domain bounds every intermediate value. Explicit invalid-range invocations raised `TYPE-ERROR`, and disassembly showed native AArch64 comparisons, selection and accumulator range checking. The workload independently checked every input's output and reproduced checksum 1,047,520 in all nine timed groups.

Median warm time was **2.953 µs per threshold invocation**, with a 0.0156 µs MAD and a 2.891–3.141 µs range. The timer ticks at 1 MHz. The warm timings exclude startup and native compilation. This measures the shared bounded input domain without Forth fuel, and says nothing about arbitrary wrapping i64 arithmetic. See [benchmark source](../benchmarks/filter.sbcl.lisp) and [samples](../benchmarks/sbcl-aarch64-macos.csv).
